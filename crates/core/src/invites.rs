// SPDX-License-Identifier: AGPL-3.0-only
//! Invitaciones que creó el bot y recuento de por dónde entra la gente. El recuento guarda
//! totales, nunca personas, y ante cualquier duda anota un origen desconocido.
use std::collections::BTreeMap;

#[cfg(test)]
mod tests;

pub const MAX_ENTRIES: usize = 50;
/// Límites de Discord, en segundos y en usos.
pub const MAX_AGE: i64 = 7 * 24 * 60 * 60;
pub const MAX_USES: u8 = 100;
const MAX_CODE: usize = 32;
/// Tiempo que se conserva el total de una invitación después de vencer.
const KEPT: i64 = 30 * 24 * 60 * 60;

// No implementar Debug. Quien tiene el código puede entrar.
#[derive(Clone, Eq, PartialEq)]
pub struct Invite {
    pub id: u32,
    pub code: String,
    pub channel: u64,
    pub at: i64,
    pub expires: i64,
    pub max_uses: u8,
    /// Entradas atribuidas con certeza.
    pub joins: u32,
}

impl Invite {
    fn valid(&self) -> bool {
        self.id != 0
            && self.channel != 0
            && self.at >= 0
            && (1..=MAX_AGE).contains(&self.expires.saturating_sub(self.at))
            && (1..=MAX_USES).contains(&self.max_uses)
            && is_code(&self.code)
    }
}

/// Un código nunca lleva otros caracteres. Así no puede cambiar la ruta de un pedido.
pub fn is_code(text: &str) -> bool {
    (1..=MAX_CODE).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Totales de entradas desde que se encendió.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub since: i64,
    /// Con invitaciones que no creó el bot.
    pub others: u32,
    pub unknown: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Full,
}

// No implementar Debug. Contiene códigos vigentes.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Invites {
    last: u32,
    list: Vec<Invite>,
    /// `None` mientras el recuento esté apagado. Empieza así.
    counts: Option<Counts>,
}

impl Invites {
    pub fn restore(last: u32, list: Vec<Invite>, counts: Option<Counts>) -> Result<Self, Error> {
        let ordered = list.windows(2).all(|pair| pair[0].id < pair[1].id);
        let mut codes: Vec<_> = list.iter().map(|invite| &invite.code).collect();
        codes.sort_unstable();
        let valid = ordered
            && codes.windows(2).all(|pair| pair[0] != pair[1])
            && list.len() <= MAX_ENTRIES
            && list.last().is_none_or(|invite| invite.id <= last)
            && list.iter().all(Invite::valid);
        if !valid {
            return Err(Error::Invalid);
        }
        Ok(Self { last, list, counts })
    }

    pub const fn last(&self) -> u32 {
        self.last
    }

    pub fn entries(&self) -> &[Invite] {
        &self.list
    }

    pub const fn counts(&self) -> Option<Counts> {
        self.counts
    }

    pub fn find(&self, id: u32) -> Option<&Invite> {
        self.list.iter().find(|invite| invite.id == id)
    }

    /// Hay lugar para otra. Se consulta antes de crearla en Discord.
    pub fn has_room(&self, now: i64) -> bool {
        // Una vencida deja su lugar aunque todavía se conserve su total.
        self.list.iter().filter(|i| now < i.expires).count() < MAX_ENTRIES
    }

    /// Anota una invitación que Discord ya creó.
    pub fn add(
        &mut self,
        code: String,
        channel: u64,
        at: i64,
        age: i64,
        max_uses: u8,
    ) -> Result<u32, Error> {
        if !self.has_room(at) {
            return Err(Error::Full);
        }
        let invite = Invite {
            id: self.last.checked_add(1).ok_or(Error::Full)?,
            code,
            channel,
            at,
            expires: at.saturating_add(age),
            max_uses,
            joins: 0,
        };
        if !invite.valid() || self.list.iter().any(|old| old.code == invite.code) {
            return Err(Error::Invalid);
        }
        if self.list.len() >= MAX_ENTRIES
            && let Some(oldest) = self.list.iter().position(|old| old.expires <= at)
        {
            self.list.remove(oldest);
        }
        self.last = invite.id;
        self.list.push(invite);
        Ok(self.last)
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.list.len();
        self.list.retain(|invite| invite.id != id);
        before != self.list.len()
    }

    pub fn expire(&mut self, now: i64) -> bool {
        let before = self.list.len();
        self.list
            .retain(|invite| now < invite.expires.saturating_add(KEPT));
        before != self.list.len()
    }

    /// Encender de nuevo empieza otra cuenta. Apagar borra todos los totales.
    pub fn track(&mut self, now: Option<i64>) {
        if now.is_some() && self.counts.is_some() {
            return;
        }
        for invite in &mut self.list {
            invite.joins = 0;
        }
        self.counts = now.map(|since| Counts {
            since,
            ..Counts::default()
        });
    }

    /// Suma una entrada. No hace nada si el recuento está apagado.
    pub fn count(&mut self, origin: &Origin) -> bool {
        let Some(counts) = &mut self.counts else {
            return false;
        };
        match origin {
            Origin::Unknown => counts.unknown = counts.unknown.saturating_add(1),
            Origin::Code(code) => match self.list.iter_mut().find(|i| i.code == *code) {
                Some(invite) => invite.joins = invite.joins.saturating_add(1),
                None => counts.others = counts.others.saturating_add(1),
            },
        }
        true
    }
}

/// Usos de una invitación y su máximo. Con cero no tiene.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Uses {
    pub now: u64,
    pub max: u64,
}

/// Todas las invitaciones de la comunidad en un momento.
pub type Snapshot = BTreeMap<String, Uses>;

// No implementar Debug. Contiene un código vigente.
#[derive(Clone, Eq, PartialEq)]
pub enum Origin {
    Code(String),
    Unknown,
}

/// Compara los usos antes y después de cada entrada. Vive en memoria.
#[derive(Default)]
pub struct Tracker {
    /// Última lista completa, sin entradas ni cortes posteriores.
    known: Option<Snapshot>,
    /// Entradas que todavía se están consultando.
    open: u32,
    /// Hubo dos a la vez desde la última vez que no había ninguna.
    crossed: bool,
    /// Cambia con cada entrada y cada corte. Una consulta anterior deja de servir.
    turn: u64,
    /// Turno del último corte.
    cut: u64,
}

/// Una entrada en curso.
pub struct Arrival(u64);

/// Una consulta sin ninguna entrada de por medio.
pub struct Survey(u64);

impl Tracker {
    /// Se perdió la conexión o se apagó el recuento. Lo anterior ya no sirve para comparar.
    pub fn reset(&mut self) {
        self.known = None;
        self.turn += 1;
        self.cut = self.turn;
    }

    /// Antes de pedir la lista inicial.
    pub fn survey(&self) -> Survey {
        Survey(self.turn)
    }

    /// Solo vale si no pasó nada durante la consulta.
    pub fn surveyed(&mut self, survey: Survey, list: Snapshot) -> bool {
        let quiet = survey.0 == self.turn && self.open == 0;
        if quiet {
            self.known = Some(list);
        }
        quiet
    }

    /// Alguien entró. Se llama apenas llega el aviso.
    pub fn arrive(&mut self) -> Arrival {
        self.turn += 1;
        self.open += 1;
        self.crossed |= self.open > 1;
        Arrival(self.turn)
    }

    /// `list` es la consulta posterior a la entrada, si se pudo hacer.
    pub fn settle(&mut self, arrival: Arrival, list: Option<Snapshot>) -> Origin {
        self.open = self.open.saturating_sub(1);
        let clean = !self.crossed && arrival.0 > self.cut;
        let origin = match (&self.known, &list) {
            (Some(before), Some(after)) if clean => compare(before, after),
            _ => Origin::Unknown,
        };
        if self.open == 0 {
            // Después de un cruce no se sabe qué entradas incluye la lista.
            self.known = list.filter(|_| clean);
            self.crossed = false;
        }
        origin
    }
}

/// La única invitación con un uso más. Una que desapareció pudo gastar ahí su último uso o
/// pudo borrarla alguien: no hay forma de distinguirlo.
fn compare(before: &Snapshot, after: &Snapshot) -> Origin {
    let spent = before
        .iter()
        .any(|(code, uses)| !after.contains_key(code) && uses.max > 0 && uses.now + 1 >= uses.max);
    if spent {
        return Origin::Unknown;
    }
    let mut found = None;
    for (code, uses) in after {
        let old = before.get(code).map_or(0, |uses| uses.now);
        if uses.now == old {
            continue;
        }
        if uses.now != old + 1 || found.is_some() {
            return Origin::Unknown;
        }
        found = Some(code);
    }
    found.map_or(Origin::Unknown, |code| Origin::Code(code.clone()))
}
