// SPDX-License-Identifier: AGPL-3.0-only
//! Formularios de postulación o solicitud. Cada respuesta es para un rol, que se fija al crear el
//! formulario y no cambia. Los identificadores son opacos y el tiempo es Unix, en segundos.

use crate::fold::{fold, line, prose, words};

#[cfg(test)]
mod tests;

pub const MAX_FORMS: usize = 10;
/// Los que admite una ventana de Discord.
pub const MAX_FIELDS: usize = 5;
pub const MAX_REPLIES: usize = 100;
/// Título de la ventana y de cada campo.
pub const MAX_NAME: usize = 45;
pub const MAX_ABOUT: usize = 300;
pub const MAX_ANSWER: u16 = 400;
pub const MAX_DAYS: i64 = 90;
const DAY: i64 = 86_400;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub name: String,
    pub max: u16,
    pub required: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    /// Falta publicarlo, o se editó después.
    Draft,
    Open,
    Closed,
}

// No derivar Debug en lo que sigue. Contiene datos personales.
#[derive(Clone, Eq, PartialEq)]
pub struct Reply {
    pub person: u64,
    pub at: i64,
    /// Una por campo. Vacía si no contestó uno opcional.
    pub answers: Vec<String>,
}

#[derive(Clone, Eq, PartialEq)]
pub struct Form {
    /// Nunca se reutiliza.
    pub id: u32,
    /// Cambia con cada edición. Un envío tiene que nombrar la que vio.
    pub version: u32,
    pub name: String,
    pub about: String,
    /// Único rol que lee las respuestas.
    pub role: u64,
    /// Días que se conserva cada respuesta.
    pub days: i64,
    pub stage: Stage,
    pub fields: Vec<Field>,
    pub replies: Vec<Reply>,
}

impl Form {
    pub fn expires(&self, reply: &Reply) -> i64 {
        reply.at.saturating_add(self.days * DAY)
    }

    pub fn reply_of(&self, person: u64) -> Option<&Reply> {
        self.replies.iter().find(|reply| reply.person == person)
    }

    fn accepts(&self, answers: &[String]) -> Result<Vec<String>, Error> {
        if answers.len() != self.fields.len() {
            return Err(Error::Stale);
        }
        let mut clean = Vec::new();
        for (index, (field, answer)) in self.fields.iter().zip(answers).enumerate() {
            if answer.trim().encode_utf16().count() > usize::from(field.max) {
                return Err(Error::TooLong(index));
            }
            match prose(answer, usize::from(field.max)) {
                Some(answer) => clean.push(answer),
                None if field.required => return Err(Error::Missing(index)),
                None => clean.push(String::new()),
            }
        }
        if clean.iter().all(String::is_empty) {
            return Err(Error::Missing(0));
        }
        Ok(clean)
    }

    fn is_valid(&self) -> bool {
        let repeated = |(index, field): (usize, &Field)| {
            self.fields[..index]
                .iter()
                .any(|f| fold(&f.name) == fold(&field.name))
        };
        let person = |(index, reply): (usize, &Reply)| {
            self.replies[..index]
                .iter()
                .any(|r| r.person == reply.person)
        };
        self.id > 0
            && self.version > 0
            && self.role > 0
            && (1..=MAX_DAYS).contains(&self.days)
            && line(&self.name, MAX_NAME).as_deref() == Some(&*self.name)
            && prose(&self.about, MAX_ABOUT).as_deref() == Some(&*self.about)
            && self.fields.len() <= MAX_FIELDS
            && (self.stage != Stage::Open || !self.fields.is_empty())
            && self.fields.iter().all(|field| {
                line(&field.name, MAX_NAME).as_deref() == Some(&*field.name)
                    && (1..=MAX_ANSWER).contains(&field.max)
            })
            && !self.fields.iter().enumerate().any(repeated)
            && self.replies.len() <= MAX_REPLIES
            && !self.replies.iter().enumerate().any(person)
            && self.replies.iter().all(|reply| {
                reply.person > 0
                    && reply.at > 0
                    && self.accepts(&reply.answers).as_ref() == Ok(&reply.answers)
            })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Clock,
    NotFound,
    Taken,
    Full,
    InvalidName,
    InvalidAbout,
    InvalidTerm,
    InvalidLength,
    /// El nombre del campo pide una contraseña, un token o algo parecido.
    Secret,
    NoFields,
    /// Cambiar las preguntas cambiaría el sentido de lo que ya respondieron.
    HasReplies,
    Draft,
    Closed,
    /// La persona vio otra versión.
    Stale,
    Missing(usize),
    TooLong(usize),
    Corrupt,
}

/// El nombre del campo pide algo que nadie debería escribir en un formulario.
pub fn asks_for_a_secret(name: &str) -> bool {
    const STARTS: [&str; 7] = [
        "contrasen",
        "password",
        "passwd",
        "passphrase",
        "token",
        "credencial",
        "tarjeta",
    ];
    const WHOLE: [&str; 9] = [
        "clave", "claves", "pass", "pin", "cvv", "cvc", "2fa", "otp", "cbu",
    ];
    let words = words(name);
    words
        .iter()
        .any(|word| WHOLE.contains(&&**word) || STARTS.iter().any(|start| word.starts_with(start)))
        || words
            .windows(2)
            .any(|pair| pair[0] == "frase" && pair[1] == "semilla")
        || words.iter().any(|word| word == "codigo")
            && words
                .iter()
                .any(|w| ["verificacion", "seguridad", "respaldo", "acceso"].contains(&&**w))
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Forms {
    last: u32,
    all: Vec<Form>,
}

impl Forms {
    pub fn restore(last: u32, all: Vec<Form>) -> Result<Self, Error> {
        let repeated = |(index, form): (usize, &Form)| {
            all[..index]
                .iter()
                .any(|f| fold(&f.name) == fold(&form.name))
        };
        if all.len() > MAX_FORMS
            || all.windows(2).any(|pair| pair[0].id >= pair[1].id)
            || all.last().is_some_and(|form| form.id > last)
            || !all.iter().all(Form::is_valid)
            || all.iter().enumerate().any(repeated)
        {
            return Err(Error::Corrupt);
        }
        Ok(Self { last, all })
    }

    pub fn entries(&self) -> (u32, &[Form]) {
        (self.last, &self.all)
    }

    pub fn find(&self, id: u32) -> Option<&Form> {
        self.all.iter().find(|form| form.id == id)
    }

    pub fn named(&self, name: &str) -> Option<&Form> {
        let name = fold(name)?;
        let mut all = self.all.iter();
        all.find(|form| fold(&form.name).as_ref() == Some(&name))
    }

    fn of(&mut self, name: &str) -> Result<&mut Form, Error> {
        let id = self.named(name).ok_or(Error::NotFound)?.id;
        self.by_id(id)
    }

    fn by_id(&mut self, id: u32) -> Result<&mut Form, Error> {
        let mut all = self.all.iter_mut();
        all.find(|form| form.id == id).ok_or(Error::NotFound)
    }

    pub fn create(&mut self, name: &str, about: &str, role: u64, days: i64) -> Result<(), Error> {
        let name = line(name, MAX_NAME).ok_or(Error::InvalidName)?;
        let about = prose(about, MAX_ABOUT).ok_or(Error::InvalidAbout)?;
        if !(1..=MAX_DAYS).contains(&days) {
            return Err(Error::InvalidTerm);
        }
        if self.named(&name).is_some() {
            return Err(Error::Taken);
        }
        if self.all.len() >= MAX_FORMS {
            return Err(Error::Full);
        }
        self.last = self.last.checked_add(1).ok_or(Error::Full)?;
        self.all.push(Form {
            id: self.last,
            version: 1,
            name,
            about,
            role,
            days,
            stage: Stage::Draft,
            fields: Vec::new(),
            replies: Vec::new(),
        });
        Ok(())
    }

    fn editable(&mut self, name: &str, now: i64) -> Result<&mut Form, Error> {
        self.expire(now);
        let form = self.of(name)?;
        match form.stage {
            Stage::Closed => Err(Error::Closed),
            _ if !form.replies.is_empty() => Err(Error::HasReplies),
            _ => Ok(form),
        }
    }

    /// Agrega un campo o reemplaza el que tiene el mismo nombre.
    pub fn set_field(&mut self, form: &str, field: Field, now: i64) -> Result<(), Error> {
        let form = self.editable(form, now)?;
        let name = line(&field.name, MAX_NAME).ok_or(Error::InvalidName)?;
        if asks_for_a_secret(&name) {
            return Err(Error::Secret);
        }
        if !(1..=MAX_ANSWER).contains(&field.max) {
            return Err(Error::InvalidLength);
        }
        let version = form.version.checked_add(1).ok_or(Error::Full)?;
        let key = fold(&name);
        let field = Field { name, ..field };
        match form.fields.iter().position(|f| fold(&f.name) == key) {
            Some(index) => form.fields[index] = field,
            None if form.fields.len() >= MAX_FIELDS => return Err(Error::Full),
            None => form.fields.push(field),
        }
        (form.version, form.stage) = (version, Stage::Draft);
        Ok(())
    }

    pub fn drop_field(&mut self, form: &str, field: &str, now: i64) -> Result<(), Error> {
        let form = self.editable(form, now)?;
        let key = fold(field);
        let mut fields = form.fields.iter();
        let index = fields
            .position(|f| fold(&f.name) == key)
            .ok_or(Error::NotFound)?;
        form.version = form.version.checked_add(1).ok_or(Error::Full)?;
        form.fields.remove(index);
        form.stage = Stage::Draft;
        Ok(())
    }

    pub fn publish(&mut self, name: &str) -> Result<Form, Error> {
        let form = self.of(name)?;
        if form.stage == Stage::Closed {
            return Err(Error::Closed);
        }
        if form.fields.is_empty() {
            return Err(Error::NoFields);
        }
        form.stage = Stage::Open;
        Ok(form.clone())
    }

    /// `true` si reemplazó la respuesta anterior de esa persona.
    pub fn submit(
        &mut self,
        (id, version): (u32, u32),
        person: u64,
        answers: &[String],
        now: i64,
    ) -> Result<bool, Error> {
        if now <= 0 {
            return Err(Error::Clock);
        }
        self.expire(now);
        let form = self.by_id(id)?;
        match form.stage {
            Stage::Closed => return Err(Error::Closed),
            _ if form.version != version => return Err(Error::Stale),
            Stage::Draft => return Err(Error::Draft),
            Stage::Open => {}
        }
        let reply = Reply {
            person,
            at: now,
            answers: form.accepts(answers)?,
        };
        match form.replies.iter().position(|r| r.person == person) {
            Some(index) => {
                form.replies[index] = reply;
                Ok(true)
            }
            None if form.replies.len() >= MAX_REPLIES => Err(Error::Full),
            None => {
                form.replies.push(reply);
                Ok(false)
            }
        }
    }

    /// Quien respondió retira lo suyo, también de un formulario cerrado.
    pub fn withdraw(&mut self, id: u32, person: u64) -> Result<(), Error> {
        let form = self.by_id(id)?;
        let before = form.replies.len();
        form.replies.retain(|reply| reply.person != person);
        if before == form.replies.len() {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    pub fn close(&mut self, name: &str) -> Result<(), Error> {
        let form = self.of(name)?;
        if form.stage == Stage::Closed {
            return Err(Error::Closed);
        }
        form.stage = Stage::Closed;
        Ok(())
    }

    /// Elimina el formulario con sus respuestas. Devuelve cuántas tenía.
    pub fn remove(&mut self, name: &str) -> Result<usize, Error> {
        let form = self.of(name)?;
        let (id, count) = (form.id, form.replies.len());
        self.all.retain(|form| form.id != id);
        Ok(count)
    }

    fn retain(&mut self, keep: impl Fn(&Form, &Reply) -> bool) -> bool {
        let mut changed = false;
        for form in &mut self.all {
            let mut replies = std::mem::take(&mut form.replies);
            let before = replies.len();
            replies.retain(|reply| keep(form, reply));
            changed |= before != replies.len();
            form.replies = replies;
        }
        changed
    }

    pub fn expire(&mut self, now: i64) -> bool {
        self.retain(|form, reply| now < form.expires(reply))
    }

    /// Retira lo que una persona respondió hasta ese momento.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        self.retain(|_, reply| reply.person != person || reply.at > until)
    }
}
