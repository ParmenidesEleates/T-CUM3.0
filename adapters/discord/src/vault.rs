// SPDX-License-Identifier: AGPL-3.0-only
//! Fechas de cumpleaños cifradas en disco.
use std::path::{Path, PathBuf};

use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serenity::all::{GuildId, UserId};
use tokio::sync::Mutex;

use bot_storage::{read_optional, replace};

/// Con alguna preferencia. Una versión anterior lo rechaza sin modificarlo.
const VERSION: u8 = 2;
/// Sin preferencias se sigue usando el formato que leen las versiones anteriores.
const FIRST: u8 = 1;
const UNREADABLE: &str = "No se pudieron descifrar las fechas de cumpleaños. No las modifiqué.";

/// Fecha tal como está guardada. Puede no existir si el archivo tiene un error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Birthday {
    pub day: u8,
    pub month: u8,
}

/// Lo que eligió cada persona. Son independientes y guardar la fecha no acepta el calendario.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choices {
    /// Aceptó aparecer en el calendario, que puede consultar cualquiera.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub calendar: bool,
    /// Pidió que no la saluden.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
}

// No implementar Debug. Contiene datos personales.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    date: Birthday,
    /// Último día en que se le envió un saludo. La versión 0.4.0 ignora este campo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    greeted: Option<String>,
    #[serde(flatten)]
    choices: Choices,
}

impl Record {
    /// Cumple y quiere el saludo.
    fn celebrates(&self, matches: impl Fn(Birthday) -> bool) -> bool {
        !self.choices.quiet && matches(self.date)
    }

    fn greeted_on(&self, day: &str) -> bool {
        self.greeted.as_deref() == Some(day)
    }
}

type People = Vec<(UserId, Record)>;

// No implementar Debug. Contiene datos personales.
#[derive(Clone, Default)]
struct State {
    people: People,
    /// Aumenta cada vez que alguien guarda su fecha.
    enrollments: u64,
    /// La memoria tiene un cambio que no llegó al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct Vault {
    path: PathBuf,
    key: LessSafeKey,
    guild: GuildId,
    state: Mutex<State>,
}

impl Vault {
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let key = UnboundKey::new(&CHACHA20_POLY1305, &key).map_err(|_| UNREADABLE)?;
        let mut vault = Self {
            path: directory.join(format!("cumples-{guild}.bin")),
            key: LessSafeKey::new(key),
            guild,
            state: Mutex::default(),
        };
        match read_optional(&vault.path) {
            Ok(Some(data)) => {
                vault.state.get_mut().people = vault.decrypt(data).ok_or(UNREADABLE)?
            }
            Ok(None) => {}
            Err(_) => return Err("No se pudo leer el archivo de cumpleaños."),
        }
        Ok(vault)
    }

    /// Liga el contenido a su uso y a su servidor. Impide intercambiar archivos.
    fn context(&self, version: u8) -> Aad<String> {
        Aad::from(format!("T-CUM3.0 cumples {version} {}", self.guild))
    }

    fn decrypt(&self, mut data: Vec<u8>) -> Option<People> {
        let (version, rest) = data.split_first_mut()?;
        let version = *version;
        if !(FIRST..=VERSION).contains(&version) || rest.len() < NONCE_LEN {
            return None;
        }
        let (nonce, content) = rest.split_at_mut(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let content = self
            .key
            .open_in_place(nonce, self.context(version), content);
        let mut people: People = serde_json::from_slice(content.ok()?).ok()?;
        if version == FIRST {
            // Ese formato no tenía preferencias. Ninguna se puede dar por aceptada.
            for (_, record) in &mut people {
                record.choices = Choices::default();
            }
        }
        Some(people)
    }

    fn encrypt(&self, people: &[(UserId, Record)]) -> Option<Vec<u8>> {
        let chosen = |(_, record): &(UserId, Record)| record.choices != Choices::default();
        let version = if people.iter().any(chosen) {
            VERSION
        } else {
            FIRST
        };
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut content = serde_json::to_vec(people).ok()?;
        let unique = Nonce::assume_unique_for_key(nonce);
        self.key
            .seal_in_place_append_tag(unique, self.context(version), &mut content)
            .ok()?;
        Some([&[version], &nonce[..], &content].concat())
    }

    fn save(&self, people: &People) -> Result<(), &'static str> {
        const FAILED: &str = "No pude guardar el cambio en el equipo del bot. Probá de nuevo.";
        let data = self.encrypt(people).ok_or(FAILED)?;
        replace(&self.path, &data).map_err(|_| FAILED)
    }

    /// Guarda en disco antes de aplicar el cambio. Incluye lo que estaba pendiente.
    async fn change<T>(&self, change: impl FnOnce(&mut State) -> T) -> Result<T, &'static str> {
        let mut state = self.state.lock().await;
        let mut next = state.clone();
        let result = change(&mut next);
        if state.unsaved || state.people != next.people {
            self.save(&next.people)?;
            next.unsaved = false;
        }
        *state = next;
        Ok(result)
    }

    fn persist(&self, state: &mut State) -> Result<(), &'static str> {
        if state.unsaved {
            self.save(&state.people)
                .map_err(|_| "No pude guardar un cambio de cumpleaños. Voy a reintentarlo.")?;
            state.unsaved = false;
        }
        Ok(())
    }

    /// Reintenta guardar las bajas y anulaciones que solo están en memoria.
    pub async fn flush(&self) -> Result<(), &'static str> {
        self.persist(&mut *self.state.lock().await)
    }

    pub async fn set(&self, user: UserId, date: Birthday) -> Result<(), &'static str> {
        self.change(|state| {
            let people = &mut state.people;
            // Cambiar la fecha no habilita otro saludo en el mismo día.
            let old = people.iter().filter(|(id, _)| *id == user);
            // Tampoco cambia lo que la persona eligió.
            let choices = old.clone().next().map(|(_, record)| record.choices);
            let greeted = old.filter_map(|(_, record)| record.greeted.clone()).max();
            people.retain(|(id, _)| *id != user);
            let choices = choices.unwrap_or_default();
            let record = Record {
                date,
                greeted,
                choices,
            };
            people.push((user, record));
            state.enrollments += 1;
        })
        .await
    }

    /// Cambia lo que eligió la persona. `false` si no tiene una fecha guardada.
    pub async fn choose(
        &self,
        user: UserId,
        edit: impl Fn(&mut Choices),
    ) -> Result<bool, &'static str> {
        self.change(|state| {
            let mut found = false;
            for (_, record) in state.people.iter_mut().filter(|(id, _)| *id == user) {
                edit(&mut record.choices);
                found = true;
            }
            found
        })
        .await
    }

    pub async fn choices(&self, user: UserId) -> Option<Choices> {
        let people = &self.state.lock().await.people;
        let found = people.iter().find(|(id, _)| *id == user);
        found.map(|(_, record)| record.choices)
    }

    /// Quienes aceptaron aparecer en el calendario.
    pub async fn calendar(&self) -> Vec<(UserId, Birthday)> {
        let people = &self.state.lock().await.people;
        let shown = people.iter().filter(|(_, record)| record.choices.calendar);
        shown.map(|(id, record)| (*id, record.date)).collect()
    }

    /// Borrado que pide la persona. Si no se puede guardar, no cambia nada.
    pub async fn remove(&self, user: UserId) -> Result<(), &'static str> {
        self.change(|state| state.people.retain(|(id, _)| *id != user))
            .await
    }

    /// Borra a quien dejó el servidor. Vale en memoria aunque falle el disco, y `flush`
    /// lo reintenta. No guarda aparte a quién corresponde.
    pub async fn remove_departed(&self, user: UserId) -> Result<(), &'static str> {
        self.depart(user, None).await
    }

    /// Como `remove_departed`, salvo que alguien haya guardado una fecha después de `seen`.
    /// Puede ser la misma persona, que volvió mientras se consultaba su ausencia.
    pub async fn remove_absent(&self, user: UserId, seen: u64) -> Result<(), &'static str> {
        self.depart(user, Some(seen)).await
    }

    /// Referencia para `remove_absent`. Se toma antes de consultar.
    pub async fn enrollments(&self) -> u64 {
        self.state.lock().await.enrollments
    }

    async fn depart(&self, user: UserId, seen: Option<u64>) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        if seen.is_some_and(|seen| seen != state.enrollments) {
            return Ok(());
        }
        let before = state.people.len();
        state.people.retain(|(id, _)| *id != user);
        state.unsaved |= state.people.len() != before;
        self.persist(&mut state)
    }

    pub async fn get(&self, user: UserId) -> Option<Birthday> {
        let people = &self.state.lock().await.people;
        let found = people.iter().find(|(id, _)| *id == user);
        found.map(|(_, record)| record.date)
    }

    /// Todo lo guardado sobre una persona: su fecha, el último día en que se la saludó y lo que
    /// eligió.
    pub async fn saved(&self, user: UserId) -> Option<(Birthday, Option<String>, Choices)> {
        let people = &self.state.lock().await.people;
        let found = people.iter().find(|(id, _)| *id == user);
        found.map(|(_, record)| (record.date, record.greeted.clone(), record.choices))
    }

    /// Quienes cumplen y quieren el saludo.
    pub async fn matching(&self, matches: impl Fn(Birthday) -> bool) -> Vec<UserId> {
        let people = &self.state.lock().await.people;
        let found = people
            .iter()
            .filter(|(_, record)| record.celebrates(&matches));
        found.map(|(id, _)| *id).collect()
    }

    /// Como `matching`, sin las personas que ya tienen reservado el saludo de ese día.
    pub async fn pending(&self, day: &str, matches: impl Fn(Birthday) -> bool) -> Vec<UserId> {
        let people = &self.state.lock().await.people;
        let found = people
            .iter()
            .filter(|(_, record)| record.celebrates(&matches) && !record.greeted_on(day));
        found.map(|(id, _)| *id).collect()
    }

    pub async fn greeted(&self, user: UserId, day: &str) -> bool {
        let people = &self.state.lock().await.people;
        people
            .iter()
            .any(|(id, record)| *id == user && record.greeted_on(day))
    }

    /// Reserva el saludo antes de enviarlo, para no repetirlo si algo falla después.
    /// Devuelve solo a quienes conservan su fecha y no tenían reserva.
    pub async fn claim(
        &self,
        users: &[UserId],
        day: &str,
        matches: impl Fn(Birthday) -> bool,
    ) -> Result<Vec<UserId>, &'static str> {
        self.change(|state| {
            let mut claimed = Vec::new();
            for (id, record) in &mut state.people {
                if users.contains(id) && record.celebrates(&matches) && !record.greeted_on(day) {
                    record.greeted = Some(day.into());
                    claimed.push(*id);
                }
            }
            claimed
        })
        .await
    }

    /// Personas reservadas para ese día que todavía conservan una fecha válida para el saludo.
    pub async fn reserved(
        &self,
        users: &[UserId],
        day: &str,
        matches: impl Fn(Birthday) -> bool,
    ) -> Vec<UserId> {
        let people = &self.state.lock().await.people;
        let found = people.iter().filter(|(id, record)| {
            users.contains(id) && record.celebrates(&matches) && record.greeted_on(day)
        });
        found.map(|(id, _)| *id).collect()
    }

    /// Anula una reserva cuyo mensaje no se publicó. Vale en memoria aunque falle el disco,
    /// y `flush` la reintenta.
    pub async fn release(&self, users: &[UserId], day: &str) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        let State {
            people, unsaved, ..
        } = &mut *state;
        for (id, record) in people {
            if users.contains(id) && record.greeted_on(day) {
                record.greeted = None;
                *unsaved = true;
            }
        }
        self.persist(&mut state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::TestDir;
    use std::fs;

    const GUILD: GuildId = GuildId::new(42);
    const KEY: [u8; 32] = [7; 32];

    #[tokio::test]
    async fn dates_are_encrypted_and_only_open_with_their_key_and_server() {
        let parent = TestDir::new("cumples");
        // El primer guardado crea la carpeta.
        let dir = parent.join("nueva");
        let user = UserId::new(123_456_789);
        let date = Birthday { day: 5, month: 3 };
        let vault = Vault::open(&dir, GUILD, KEY).unwrap();
        vault
            .set(user, Birthday { day: 1, month: 1 })
            .await
            .unwrap();
        let first = fs::read(&vault.path).unwrap();
        vault.set(user, date).await.unwrap();
        let data = fs::read(&vault.path).unwrap();
        // Cada escritura usa un valor aleatorio distinto.
        assert_ne!(first[1..=NONCE_LEN], data[1..=NONCE_LEN]);
        assert!(!String::from_utf8_lossy(&data).contains("123456789"));

        let reopened = Vault::open(&dir, GUILD, KEY).unwrap();
        assert_eq!(reopened.get(user).await, Some(date));
        assert_eq!(reopened.matching(|_| true).await, [user]);

        assert!(Vault::open(&dir, GUILD, [8; 32]).is_err());
        fs::copy(&vault.path, dir.join("cumples-43.bin")).unwrap();
        assert!(Vault::open(&dir, GuildId::new(43), KEY).is_err());
        for damaged in [&data[..data.len() - 1], &data[..5], &[]] {
            fs::write(&vault.path, damaged).unwrap();
            assert!(Vault::open(&dir, GUILD, KEY).is_err());
            assert_eq!(fs::read(&vault.path).unwrap(), damaged);
        }

        vault.remove(user).await.unwrap();
        let empty = Vault::open(&dir, GUILD, KEY).unwrap();
        assert_eq!(empty.get(user).await, None);
    }

    /// Archivo creado con el código de la versión 0.4.0, con `GUILD` y `KEY`.
    const OLD: &str = "01d5a7f6c182c6a0f6a1160a9243fb8c803f43fe1e7df5143b19487e58c22ac3b37529e1eb95859cf28cc18ff41d4dbf9d309b499cd683459aa8537984396b5e5d586cb620bba6aab3123f8fddaf42ce7e40572d9be69f";
    const DAY: &str = "2027-03-05";

    fn open(dir: &Path) -> Vault {
        Vault::open(dir, GUILD, KEY).unwrap()
    }

    fn march(date: Birthday) -> bool {
        date.month == 3
    }

    #[tokio::test]
    async fn files_stay_compatible_with_0_4_0_in_both_directions() {
        let dir = TestDir::new("compatible");
        let old: Vec<_> = (0..OLD.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&OLD[at..at + 2], 16).unwrap())
            .collect();
        fs::write(dir.join("cumples-42.bin"), &old).unwrap();
        let vault = open(&dir);
        assert_eq!(fs::read(&vault.path).unwrap(), old);
        let (one, two) = (UserId::new(300), UserId::new(301));
        assert_eq!(vault.get(two).await, Some(Birthday { day: 29, month: 2 }));
        assert_eq!(vault.pending(DAY, march).await, [one]);

        vault.claim(&[one], DAY, march).await.unwrap();
        // La versión 0.4.0 leía exactamente este tipo.
        let content = serde_json::to_vec(&vault.state.lock().await.people).unwrap();
        let read: Vec<(UserId, Birthday)> = serde_json::from_slice(&content).unwrap();
        let expected = [(5, 3), (29, 2)].map(|(day, month)| Birthday { day, month });
        assert_eq!(read, [(one, expected[0]), (two, expected[1])]);
    }

    #[tokio::test]
    async fn saving_replaces_every_previous_record_of_the_person() {
        let dir = TestDir::new("repetidos");
        let vault = open(&dir);
        let user = UserId::new(300);
        let old = Birthday { day: 1, month: 1 };
        let record = |greeted: Option<&str>| Record {
            date: old,
            greeted: greeted.map(Into::into),
            choices: Choices::default(),
        };
        vault.state.lock().await.people = vec![(user, record(None)), (user, record(Some(DAY)))];
        let date = Birthday { day: 5, month: 3 };
        vault.set(user, date).await.unwrap();
        assert_eq!(vault.matching(|_| true).await, [user]);
        assert_eq!(vault.get(user).await, Some(date));
        assert!(vault.greeted(user, DAY).await);
    }

    #[tokio::test]
    async fn a_claimed_greeting_is_not_pending_again_that_day() {
        let dir = TestDir::new("reserva");
        let vault = open(&dir);
        let date = Birthday { day: 5, month: 3 };
        let users = [300, 301, 302].map(UserId::new);
        for user in users {
            vault.set(user, date).await.unwrap();
        }
        // Quien borró su fecha antes del envío ya no participa.
        vault.remove(users[2]).await.unwrap();
        let claimed = vault.claim(&users, DAY, march).await.unwrap();
        assert_eq!(claimed, users[..2]);
        assert!(vault.claim(&users, DAY, march).await.unwrap().is_empty());
        assert_eq!(vault.reserved(&users, DAY, march).await, users[..2]);
        assert!(vault.reserved(&users, DAY, |_| false).await.is_empty());
        assert!(vault.reserved(&users, "2028-03-05", march).await.is_empty());
        // Volver a guardar la fecha no habilita otro saludo.
        vault.set(users[0], date).await.unwrap();

        let vault = open(&dir);
        assert!(vault.greeted(users[0], DAY).await);
        assert!(vault.pending(DAY, march).await.is_empty());
        assert_eq!(vault.pending("2028-03-05", march).await.len(), 2);

        vault.release(&users[..1], DAY).await.unwrap();
        assert_eq!(open(&dir).pending(DAY, march).await, users[..1]);
        assert!(
            !fs::read(&vault.path)
                .unwrap()
                .windows(4)
                .any(|w| w == b"2027")
        );
    }

    #[tokio::test]
    async fn nobody_is_claimed_without_saving_and_a_release_survives_a_full_disk() {
        let dir = TestDir::new("disco");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault
            .set(user, Birthday { day: 5, month: 3 })
            .await
            .unwrap();
        // Una carpeta con el nombre de la copia impide escribir.
        let block = vault.path.with_extension("tmp");
        fs::create_dir(&block).unwrap();
        assert!(vault.claim(&[user], DAY, march).await.is_err());
        assert_eq!(vault.pending(DAY, march).await, [user]);

        fs::remove_dir(&block).unwrap();
        vault.claim(&[user], DAY, march).await.unwrap();
        fs::create_dir(&block).unwrap();
        assert!(vault.release(&[user], DAY).await.is_err());
        assert_eq!(vault.pending(DAY, march).await, [user]);
    }

    /// Una carpeta con el nombre de la copia impide escribir.
    struct Blocked(PathBuf);

    impl Blocked {
        fn new(vault: &Vault) -> Self {
            let path = vault.path.with_extension("tmp");
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn release(self) {
            fs::remove_dir(self.0).unwrap();
        }
    }

    const DATE: Birthday = Birthday { day: 5, month: 3 };

    #[tokio::test]
    async fn a_departure_is_applied_at_once_and_saved_when_the_disk_recovers() {
        let dir = TestDir::new("salida-disco");
        let vault = open(&dir);
        let (gone, other) = (UserId::new(300), UserId::new(301));
        for user in [gone, other] {
            vault.set(user, DATE).await.unwrap();
        }
        let blocked = Blocked::new(&vault);
        assert!(vault.remove_departed(gone).await.is_err());
        assert_eq!(vault.matching(|_| true).await, [other]);
        assert!(vault.flush().await.is_err());
        // Un corte en este momento recupera el archivo anterior.
        assert_eq!(open(&dir).get(gone).await, Some(DATE));
        // Repetir la baja no la da por guardada.
        assert!(vault.remove_departed(gone).await.is_err());
        assert!(vault.remove(gone).await.is_err());

        blocked.release();
        vault.flush().await.unwrap();
        assert_eq!(open(&dir).matching(|_| true).await, [other]);
        // Sin cambios pendientes no se vuelve a escribir.
        let data = fs::read(&vault.path).unwrap();
        vault.flush().await.unwrap();
        vault.remove_departed(gone).await.unwrap();
        assert_eq!(fs::read(&vault.path).unwrap(), data);
    }

    #[tokio::test]
    async fn any_later_save_includes_the_pending_departure() {
        let dir = TestDir::new("salida-guardado");
        let vault = open(&dir);
        let (gone, other) = (UserId::new(300), UserId::new(301));
        for user in [gone, other] {
            vault.set(user, DATE).await.unwrap();
        }
        let blocked = Blocked::new(&vault);
        assert!(vault.remove_departed(gone).await.is_err());
        blocked.release();
        // La persona volvió y pide borrar una fecha que solo queda en el archivo.
        vault.remove(gone).await.unwrap();
        assert_eq!(open(&dir).matching(|_| true).await, [other]);
    }

    #[tokio::test]
    async fn a_new_enrollment_survives_the_pending_departure() {
        let dir = TestDir::new("salida-regreso");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault.set(user, DATE).await.unwrap();
        vault.claim(&[user], DAY, march).await.unwrap();
        let blocked = Blocked::new(&vault);
        assert!(vault.remove_departed(user).await.is_err());
        // Si la nueva inscripción no se guarda, tampoco se aplica.
        let new = Birthday { day: 1, month: 8 };
        assert!(vault.set(user, new).await.is_err());
        assert_eq!(vault.get(user).await, None);

        blocked.release();
        vault.set(user, new).await.unwrap();
        vault.flush().await.unwrap();
        let reopened = open(&dir);
        assert_eq!(reopened.matching(|_| true).await, [user]);
        assert_eq!(reopened.get(user).await, Some(new));
    }

    #[tokio::test]
    async fn an_absence_seen_before_a_new_enrollment_does_not_delete_it() {
        let dir = TestDir::new("ausencia");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault.set(user, DATE).await.unwrap();
        let seen = vault.enrollments().await;
        // Incluso con la misma fecha es un consentimiento nuevo.
        vault.set(user, DATE).await.unwrap();
        vault.remove_absent(user, seen).await.unwrap();
        assert_eq!(open(&dir).get(user).await, Some(DATE));
        let seen = vault.enrollments().await;
        vault.remove_absent(user, seen).await.unwrap();
        assert_eq!(open(&dir).get(user).await, None);
    }

    #[tokio::test]
    async fn a_failed_request_to_delete_changes_nothing() {
        let dir = TestDir::new("borrar-disco");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault.set(user, DATE).await.unwrap();
        let blocked = Blocked::new(&vault);
        assert!(vault.remove(user).await.is_err());
        assert_eq!(vault.get(user).await, Some(DATE));
        blocked.release();
        vault.flush().await.unwrap();
        assert_eq!(open(&dir).get(user).await, Some(DATE));
    }

    #[tokio::test]
    async fn a_release_that_was_not_saved_is_retried() {
        let dir = TestDir::new("anulada");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault.set(user, DATE).await.unwrap();
        vault.claim(&[user], DAY, march).await.unwrap();
        let blocked = Blocked::new(&vault);
        assert!(vault.release(&[user], DAY).await.is_err());
        blocked.release();
        vault.flush().await.unwrap();
        assert_eq!(open(&dir).pending(DAY, march).await, [user]);
    }

    #[tokio::test]
    async fn an_older_file_accepts_nobody_and_only_changes_format_with_a_choice() {
        let dir = TestDir::new("preferencias");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault.set(user, DATE).await.unwrap();
        // Sin preferencias, el archivo es igual a los de la versión 0.12.0.
        assert_eq!(fs::read(&vault.path).unwrap()[0], FIRST);
        let content = serde_json::to_string(&vault.state.lock().await.people).unwrap();
        assert_eq!(content, r#"[["300",{"day":5,"month":3}]]"#);
        assert!(open(&dir).calendar().await.is_empty());
        assert_eq!(open(&dir).matching(|_| true).await, [user]);

        assert!(vault.choose(user, |c| c.calendar = true).await.unwrap());
        assert_eq!(fs::read(&vault.path).unwrap()[0], VERSION);
        // Cambiar la fecha conserva lo elegido.
        vault
            .set(user, Birthday { day: 6, month: 3 })
            .await
            .unwrap();
        assert_eq!(
            open(&dir).calendar().await,
            [(user, Birthday { day: 6, month: 3 })]
        );
        vault
            .choose(user, |c| *c = Choices::default())
            .await
            .unwrap();
        assert_eq!(fs::read(&vault.path).unwrap()[0], FIRST);

        vault.choose(user, |c| c.quiet = true).await.unwrap();
        assert!(vault.pending(DAY, march).await.is_empty());
        assert!(vault.claim(&[user], DAY, march).await.unwrap().is_empty());
        let mut future = fs::read(&vault.path).unwrap();
        future[0] = VERSION + 1;
        fs::write(&vault.path, &future).unwrap();
        assert!(Vault::open(&dir, GUILD, KEY).is_err());
        assert_eq!(fs::read(&vault.path).unwrap(), future);
    }

    #[tokio::test]
    async fn a_choice_is_not_confirmed_with_a_full_disk() {
        let dir = TestDir::new("preferencias-disco");
        let vault = open(&dir);
        let user = UserId::new(300);
        vault.set(user, DATE).await.unwrap();
        let _blocked = Blocked::new(&vault);
        assert!(vault.choose(user, |c| c.calendar = true).await.is_err());
        assert!(vault.calendar().await.is_empty());
    }
}
