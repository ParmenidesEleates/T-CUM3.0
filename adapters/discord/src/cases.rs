// SPDX-License-Identifier: AGPL-3.0-only
//! Casos de soporte cifrados en disco. Cada comunidad tiene su propio archivo.
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{Mutex as Shared, PoisonError, RwLock},
};

use bot_application::support::{
    self, Actor, Area, Author, Case, Delivery, Desk, Move, Note, Notice, Priority, Request,
    Response, Scope, Service, Step, Tag, Template, Track,
};
use ring::{
    aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf::{HKDF_SHA256, Salt},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serenity::all::{GuildId, InteractionId, UserId};
use tokio::sync::{Mutex, Notify};

use bot_storage::{read_optional, replace};

#[cfg(test)]
mod tests;

/// Con áreas, seguimiento o avisos. Una versión anterior lo rechaza sin modificarlo.
const VERSION: u8 = 2;
/// Sin nada de eso se sigue usando el formato que leen las versiones anteriores.
const FIRST: u8 = 1;
const UNREADABLE: &str = "No se pudieron descifrar los casos de soporte. No los modifiqué.";
const FAILED: &str = "No pude guardar el cambio en el equipo del bot. Probá de nuevo.";
const CLOSED: &str = "No se pudo leer el archivo de soporte.";
const PENDING: &str = "No pude terminar de borrar casos de soporte. Voy a reintentarlo.";
const FOREIGN: &str = "El pedido no corresponde a este servidor.";

type Cases = Desk<UserId, InteractionId>;

// Formato del archivo. No implementar Debug. Contienen datos personales.
// Un campo desconocido indica otra versión. Ignorarlo lo perdería al guardar.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved<'a> {
    enabled: bool,
    #[serde(borrow)]
    cases: Vec<SavedCase<'a>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    service: Option<SavedService>,
    /// Instalación que guardó el archivo. Ver `CaseStore::open`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedCase<'a> {
    owner: UserId,
    closed: bool,
    #[serde(borrow)]
    notes: Vec<SavedNote<'a>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    track: Option<SavedTrack>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedService {
    last_area: u32,
    areas: Vec<SavedArea>,
    escalation: Option<u32>,
    /// Nombre y texto.
    templates: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedArea {
    id: u32,
    name: String,
    roles: Vec<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedTrack {
    area: Option<u32>,
    holder: Option<UserId>,
    priority: String,
    tag: Option<String>,
    score: Option<u8>,
    alerts: bool,
    notice: SavedNotice,
    #[serde(default)]
    reservation: u32,
    #[serde(default)]
    assignment: u64,
    moves: Vec<SavedMove>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum SavedNotice {
    #[serde(rename = "ninguno")]
    None,
    #[serde(rename = "pendiente")]
    Pending(i64),
    #[serde(rename = "reservado")]
    Reserved,
    #[serde(rename = "enviado")]
    Sent,
    #[serde(rename = "fallido")]
    Failed,
    #[serde(rename = "incierto")]
    Unsure,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedMove {
    step: String,
    by: SavedAuthor,
    at: i64,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
enum SavedAuthor {
    #[serde(rename = "titular")]
    Owner,
    #[serde(rename = "equipo")]
    Staff(UserId),
    #[serde(rename = "retirado")]
    Gone,
}

/// Claves guardadas en disco, que también usan las opciones y la exportación.
pub fn priority_key(priority: Priority) -> &'static str {
    match priority {
        Priority::Low => "baja",
        Priority::Normal => "normal",
        Priority::High => "alta",
        Priority::Urgent => "urgente",
    }
}

pub fn tag_key(tag: Tag) -> &'static str {
    match tag {
        Tag::Question => "consulta",
        Tag::Problem => "problema",
        Tag::Claim => "reclamo",
        Tag::Suggestion => "sugerencia",
        Tag::Access => "acceso",
    }
}

pub fn step_key(step: Step) -> &'static str {
    match step {
        Step::Taken => "tomado",
        Step::Assigned => "asignado",
        Step::Transferred => "transferido",
        Step::Moved => "area",
        Step::Escalated => "escalado",
        Step::Prioritized => "prioridad",
        Step::Labelled => "etiqueta",
        Step::Closed => "cerrado",
        Step::Reopened => "reabierto",
    }
}

const STEPS: [Step; 9] = [
    Step::Taken,
    Step::Assigned,
    Step::Transferred,
    Step::Moved,
    Step::Escalated,
    Step::Prioritized,
    Step::Labelled,
    Step::Closed,
    Step::Reopened,
];

pub fn priority(key: &str) -> Option<Priority> {
    let mut all = Priority::ALL.into_iter();
    all.find(|priority| priority_key(*priority) == key)
}

pub fn tag(key: &str) -> Option<Tag> {
    Tag::ALL.into_iter().find(|tag| tag_key(*tag) == key)
}

impl From<&Track<UserId>> for SavedTrack {
    fn from(track: &Track<UserId>) -> Self {
        let step = |one: &Move<UserId>| SavedMove {
            step: step_key(one.step).into(),
            by: match one.by {
                Author::Owner => SavedAuthor::Owner,
                Author::Staff(id) => SavedAuthor::Staff(id),
                Author::Gone => SavedAuthor::Gone,
            },
            at: one.at,
        };
        Self {
            area: track.area,
            holder: track.holder,
            priority: priority_key(track.priority).into(),
            tag: track.tag.map(|tag| tag_key(tag).into()),
            score: track.score,
            alerts: track.alerts,
            reservation: track.reservation,
            assignment: track.assignment,
            notice: match track.notice {
                Notice::None => SavedNotice::None,
                Notice::Pending(at) => SavedNotice::Pending(at),
                Notice::Reserved => SavedNotice::Reserved,
                Notice::Sent => SavedNotice::Sent,
                Notice::Failed => SavedNotice::Failed,
                Notice::Unsure => SavedNotice::Unsure,
            },
            moves: track.moves.iter().map(step).collect(),
        }
    }
}

impl SavedTrack {
    fn load(self) -> Option<Track<UserId>> {
        let step = |one: SavedMove| {
            Some(Move {
                step: STEPS.into_iter().find(|step| step_key(*step) == one.step)?,
                by: match one.by {
                    SavedAuthor::Owner => Author::Owner,
                    SavedAuthor::Staff(id) => Author::Staff(id),
                    SavedAuthor::Gone => Author::Gone,
                },
                at: one.at,
            })
        };
        Some(Track {
            area: self.area,
            holder: self.holder,
            priority: priority(&self.priority)?,
            tag: match self.tag {
                Some(key) => Some(tag(&key)?),
                None => None,
            },
            score: self.score,
            alerts: self.alerts,
            reservation: self.reservation,
            assignment: self.assignment,
            notice: match self.notice {
                SavedNotice::None => Notice::None,
                SavedNotice::Pending(at) => Notice::Pending(at),
                SavedNotice::Reserved => Notice::Reserved,
                SavedNotice::Sent => Notice::Sent,
                SavedNotice::Failed => Notice::Failed,
                SavedNotice::Unsure => Notice::Unsure,
            },
            moves: self.moves.into_iter().map(step).collect::<Option<_>>()?,
        })
    }
}

impl From<&Service> for SavedService {
    fn from(service: &Service) -> Self {
        let area = |area: &Area| SavedArea {
            id: area.id,
            name: area.name.to_string(),
            roles: area.roles.clone(),
        };
        let template = |one: &Template| (one.name.to_string(), one.text.to_string());
        Self {
            last_area: service.last_area,
            areas: service.areas.iter().map(area).collect(),
            escalation: service.escalation,
            templates: service.templates.iter().map(template).collect(),
        }
    }
}

impl From<SavedService> for Service {
    fn from(saved: SavedService) -> Self {
        let area = |area: SavedArea| Area {
            id: area.id,
            name: area.name.into(),
            roles: area.roles,
        };
        let template = |(name, text): (String, String)| Template {
            name: name.into(),
            text: text.into(),
        };
        Self {
            last_area: saved.last_area,
            areas: saved.areas.into_iter().map(area).collect(),
            escalation: saved.escalation,
            templates: saved.templates.into_iter().map(template).collect(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedNote<'a> {
    id: InteractionId,
    at: i64,
    staff: bool,
    #[serde(borrow)]
    text: Cow<'a, str>,
}

impl<'a> From<&'a Note<InteractionId>> for SavedNote<'a> {
    fn from(note: &'a Note<InteractionId>) -> Self {
        Self {
            id: note.id,
            at: note.at,
            staff: note.from == Scope::Staff,
            text: Cow::Borrowed(&note.text),
        }
    }
}

fn encode(desk: &Cases, place: Option<u64>) -> Option<Vec<u8>> {
    let cases = desk.cases().iter().map(|case| SavedCase {
        owner: case.owner,
        closed: case.closed,
        notes: case.notes.iter().map(SavedNote::from).collect(),
        track: (case.track != Track::default()).then(|| (&case.track).into()),
    });
    let service = desk.service();
    let saved = Saved {
        enabled: desk.enabled(),
        cases: cases.collect(),
        service: (*service != Service::default()).then(|| service.into()),
        place,
    };
    serde_json::to_vec(&saved).ok()
}

/// El núcleo vuelve a validar los límites y las relaciones entre los casos.
fn decode(data: &[u8]) -> Option<(Cases, Option<u64>)> {
    let saved: Saved = serde_json::from_slice(data).ok()?;
    let note = |note: SavedNote| Note {
        id: note.id,
        at: note.at,
        from: if note.staff {
            Scope::Staff
        } else {
            Scope::Personal
        },
        text: note.text.into(),
    };
    let cases = saved.cases.into_iter().map(|case| {
        Some(Case {
            owner: case.owner,
            closed: case.closed,
            notes: case.notes.into_iter().map(note).collect(),
            track: match case.track {
                Some(track) => track.load()?,
                None => Track::default(),
            },
        })
    });
    let service = saved.service.map(Into::into).unwrap_or_default();
    let desk = Desk::restore(saved.enabled, service, cases.collect::<Option<_>>()?).ok()?;
    Some((desk, saved.place))
}

// No implementar Debug. Contiene datos personales.
#[derive(Default)]
struct State {
    desk: Cases,
    /// La memoria tiene bajas o vencimientos que no llegaron al disco.
    unsaved: bool,
}

// No implementar Debug. Contiene la clave y datos personales.
pub struct CaseStore {
    path: PathBuf,
    key: LessSafeKey,
    guild: GuildId,
    state: Mutex<State>,
    /// Número de esta instalación, al lado del archivo y fuera de las copias.
    marker: PathBuf,
    place: Shared<Option<u64>>,
    /// Roles que atienden algún área, para decidir sin esperar al disco.
    roles: RwLock<Vec<u64>>,
    /// Hay un aviso por mandar.
    pub wake: Notify,
}

/// Deriva una clave propia para cada uso. La original solo cifra los cumpleaños.
pub fn derive(key: &[u8; 32], purpose: &[u8]) -> Option<LessSafeKey> {
    let secret = Salt::new(HKDF_SHA256, b"T-CUM3.0").extract(key);
    let purpose = [purpose];
    let derived = secret.expand(&purpose, &CHACHA20_POLY1305).ok()?;
    Some(LessSafeKey::new(UnboundKey::from(derived)))
}

pub type Outcome = Result<Result<Response<UserId, InteractionId>, support::Error>, &'static str>;

impl CaseStore {
    /// Un almacén nuevo empieza desactivado y no crea el archivo.
    pub fn open(directory: &Path, guild: GuildId, key: [u8; 32]) -> Result<Self, &'static str> {
        let mut store = Self {
            path: directory.join(format!("soporte-{guild}.bin")),
            key: derive(&key, b"soporte").ok_or(UNREADABLE)?,
            guild,
            state: Mutex::default(),
            marker: directory.join(format!("soporte-{guild}.lugar")),
            place: Shared::default(),
            roles: RwLock::default(),
            wake: Notify::new(),
        };
        match read_optional(&store.path) {
            // No reemplazar un archivo ilegible. Puede recuperarse con la clave original.
            Ok(Some(data)) => store.load(data)?,
            Ok(None) => {}
            Err(_) => return Err(CLOSED),
        }
        Ok(store)
    }

    /// Un archivo que llegó de una copia no trae el número de esta instalación. Sus accesos,
    /// responsables y avisos pudieron cambiar después, así que no valen. Abrir nunca escribe.
    fn load(&mut self, data: Vec<u8>) -> Result<(), &'static str> {
        let (mut desk, place) = self.decrypt(data).ok_or(UNREADABLE)?;
        let mut unsaved = false;
        if desk.is_extended() {
            let marker = read_optional(&self.marker).map_err(|_| CLOSED)?;
            let own = marker.and_then(|text| String::from_utf8(text).ok()?.trim().parse().ok());
            if place.is_some() && own == place {
                self.place = Shared::new(place);
            } else {
                desk.relocate();
                unsaved = true;
            }
        }
        unsaved |= desk.resume();
        self.announce(&desk);
        *self.state.get_mut() = State { desk, unsaved };
        Ok(())
    }

    /// Después de cada cambio que ya vale.
    fn announce(&self, desk: &Cases) {
        let areas = desk.service().areas.iter();
        let roles = areas.flat_map(|area| area.roles.iter().copied()).collect();
        *self.roles.write().unwrap_or_else(PoisonError::into_inner) = roles;
        if desk.has_notices() {
            self.wake.notify_one();
        }
    }

    /// Alguno de estos roles atiende un área. No dice qué casos puede ver.
    pub fn attends(&self, roles: impl IntoIterator<Item = u64>) -> bool {
        let known = self.roles.read().unwrap_or_else(PoisonError::into_inner);
        roles.into_iter().any(|role| known.contains(&role))
    }

    /// Liga el contenido a su uso, a su formato y a su servidor. Impide intercambiar archivos.
    fn context(&self, version: u8) -> Aad<String> {
        Aad::from(format!("T-CUM3.0 soporte {version} {}", self.guild))
    }

    fn decrypt(&self, mut data: Vec<u8>) -> Option<(Cases, Option<u64>)> {
        let (version, rest) = data.split_first_mut()?;
        let version = *version;
        if !(FIRST..=VERSION).contains(&version) {
            return None;
        }
        let (nonce, content) = rest.split_at_mut_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let content = self
            .key
            .open_in_place(nonce, self.context(version), content);
        let (desk, place) = decode(content.ok()?)?;
        // El primer formato no conoce nada de esto.
        (version > FIRST || !desk.is_extended() && place.is_none()).then_some((desk, place))
    }

    fn encrypt(&self, desk: &Cases, place: Option<u64>) -> Option<Vec<u8>> {
        let version = if desk.is_extended() { VERSION } else { FIRST };
        let mut nonce = [0; NONCE_LEN];
        SystemRandom::new().fill(&mut nonce).ok()?;
        let mut content = encode(desk, place.filter(|_| version > FIRST))?;
        let unique = Nonce::assume_unique_for_key(nonce);
        self.key
            .seal_in_place_append_tag(unique, self.context(version), &mut content)
            .ok()?;
        Some([&[version], &nonce[..], &content].concat())
    }

    /// Número de esta instalación. Se guarda antes que el archivo que lo nombra.
    fn settle_in(&self) -> Option<u64> {
        let mut place = self.place.lock().unwrap_or_else(PoisonError::into_inner);
        if place.is_none() {
            let mut bytes = [0; 8];
            SystemRandom::new().fill(&mut bytes).ok()?;
            let number = u64::from_le_bytes(bytes);
            replace(&self.marker, number.to_string().as_bytes()).ok()?;
            *place = Some(number);
        }
        *place
    }

    fn save(&self, desk: &Cases) -> Option<()> {
        let place = if desk.is_extended() {
            Some(self.settle_in()?)
        } else {
            None
        };
        replace(&self.path, &self.encrypt(desk, place)?).ok()
    }

    fn persist(&self, state: &mut State) -> Result<(), &'static str> {
        if state.unsaved {
            self.save(&state.desk).ok_or(PENDING)?;
            state.unsaved = false;
        }
        Ok(())
    }

    #[cfg(test)]
    pub async fn handle(
        &self,
        guild: GuildId,
        actor: Actor<'_, UserId>,
        event: InteractionId,
        now: i64,
        request: Request<UserId, InteractionId>,
    ) -> Result<Result<Response<UserId, InteractionId>, support::Error>, &'static str> {
        self.apply(self.state.lock().await, guild, actor, event, now, request)
    }

    /// La comprobación de permisos se repite si hubo que esperar a otra escritura.
    pub async fn checked<F, Fut>(
        &self,
        guild: GuildId,
        event: InteractionId,
        request: Request<UserId, InteractionId>,
        departures: &crate::attendance::Departures,
        check: F,
    ) -> Outcome
    where
        F: Fn() -> Fut,
        Fut: Future<
            Output = Result<(UserId, Option<support::Colleague<UserId>>, i64), &'static str>,
        >,
    {
        loop {
            let (person, own, now) = check().await?;
            if let Ok(state) = self.state.try_lock() {
                let recipient = match &request {
                    Request::Assign { to, .. } | Request::Transfer { to: Some(to), .. } => {
                        Some(to.person)
                    }
                    _ => None,
                };
                if !departures.allows(person, event)
                    || recipient.is_some_and(|id| !departures.allows(id, event))
                {
                    return Err(crate::attendance::UNCHECKED);
                }
                let actor = own
                    .as_ref()
                    .map_or(Actor::Member(person), |who| Actor::Staff(who.agent()));
                return self.apply(state, guild, actor, event, now, request);
            }
            drop(self.state.lock().await);
        }
    }

    /// El resultado exterior informa fallas del almacén. El interior es la decisión del
    /// núcleo. Un cambio solo se confirma y se hace visible después de guardarlo.
    fn apply(
        &self,
        mut state: tokio::sync::MutexGuard<'_, State>,
        guild: GuildId,
        actor: Actor<'_, UserId>,
        event: InteractionId,
        now: i64,
        request: Request<UserId, InteractionId>,
    ) -> Outcome {
        if guild != self.guild {
            return Err(FOREIGN);
        }
        let mut next = state.desk.clone();
        let result = next.execute(actor, event, now, request);
        if matches!(&result, Ok(response) if response.changed()) {
            if self.save(&next).is_none() {
                // El cambio pedido no vale, pero lo vencido no vuelve a mostrarse.
                state.unsaved |= state.desk.expire(now);
                return Err(FAILED);
            }
            self.announce(&next);
            *state = State {
                desk: next,
                unsaved: false,
            };
        } else if matches!(&result, Ok(Response::Read { looked: true, .. })) {
            // Leer no depende del disco. Si no se pudo anotar, `maintain` lo reintenta.
            state.unsaved = self.save(&next).is_none();
            state.desk = next;
        } else if now > 0 {
            state.unsaved |= state.desk.expire(now);
        }
        Ok(result)
    }

    /// Reserva un aviso y lo guarda antes de mandarlo. Si no se pudo guardar, no hay que mandarlo.
    pub async fn claim(
        &self,
        now: i64,
    ) -> Result<Option<(UserId, InteractionId, u32)>, &'static str> {
        let mut state = self.state.lock().await;
        let mut next = state.desk.clone();
        let claimed = next.claim(now);
        if next != state.desk {
            self.save(&next).ok_or(FAILED)?;
            *state = State {
                desk: next,
                unsaved: false,
            };
        }
        Ok(claimed)
    }

    pub async fn has_notices(&self) -> bool {
        self.state.lock().await.desk.has_notices()
    }

    /// El aviso sigue reservado. Deja de estarlo si la persona miró o se fue.
    pub async fn is_reserved(&self, id: InteractionId, reservation: u32) -> bool {
        let state = self.state.lock().await;
        let mut cases = state.desk.cases().iter();
        state.desk.enabled()
            && cases.any(|case| {
                case.notes[0].id == id
                    && case.track.reservation == reservation
                    && case.track.notice == Notice::Reserved
            })
    }

    /// Anota qué pasó con un aviso. Vale en memoria aunque falle el disco.
    pub async fn settle(
        &self,
        id: InteractionId,
        reservation: u32,
        delivery: Delivery,
    ) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        state.unsaved |= state.desk.settle(id, reservation, delivery);
        self.persist(&mut state)
    }

    pub async fn holder(
        &self,
        id: InteractionId,
    ) -> Option<support::Assignment<UserId, InteractionId>> {
        self.state.lock().await.desk.holder(id)
    }

    pub async fn open_holder(
        &self,
        owner: UserId,
    ) -> Option<support::Assignment<UserId, InteractionId>> {
        let state = self.state.lock().await;
        let case = state
            .desk
            .cases()
            .iter()
            .find(|case| case.owner == owner && !case.closed)?;
        state.desk.holder(case.notes[0].id)
    }

    pub fn visible(&self, current: &support::Colleague<UserId>) -> Vec<InteractionId> {
        let Ok(state) = self.state.try_lock() else {
            return Vec::new();
        };
        let service = state.desk.service();
        state
            .desk
            .cases()
            .iter()
            .filter(|case| service.reaches(&current.agent(), case.track.area))
            .map(|case| case.notes[0].id)
            .collect()
    }

    /// Casos vigentes que alguien del equipo tiene o movió, sin sus textos ni sus titulares.
    pub async fn attended(
        &self,
        person: UserId,
        now: i64,
    ) -> Vec<(InteractionId, bool, Vec<Move<UserId>>)> {
        let mut desk = self.state.lock().await.desk.clone();
        desk.expire(now);
        desk.attended(person).collect()
    }

    /// Casos vigentes de una persona, para que pueda llevárselos.
    pub async fn owned(&self, owner: UserId, now: i64) -> Vec<Case<UserId, InteractionId>> {
        let mut desk = self.state.lock().await.desk.clone();
        desk.expire(now);
        let own = desk.cases().iter().filter(|case| case.owner == owner);
        own.cloned().collect()
    }

    /// Borra los casos de quien dejó el servidor o lo pidió y su identidad en los que atendió. Vale en memoria aunque falle el disco,
    /// y `maintain` lo reintenta.
    pub async fn depart(&self, owner: UserId) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        state.unsaved |= state.desk.depart(owner);
        self.persist(&mut state)
    }

    /// Elimina los casos vencidos y reintenta los borrados pendientes. Sin cambios no escribe.
    pub async fn maintain(&self, now: i64) -> Result<(), &'static str> {
        let mut state = self.state.lock().await;
        if now > 0 {
            state.unsaved |= state.desk.expire(now);
        }
        self.persist(&mut state)
    }
}
