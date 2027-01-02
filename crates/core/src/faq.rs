// SPDX-License-Identifier: AGPL-3.0-only
//! Preguntas frecuentes revisadas por el equipo. Una sugerencia nunca se publica sola.
//! Los identificadores son opacos y el tiempo es Unix, en segundos.

use crate::fold::{fold, line, prose, words};

#[cfg(test)]
mod tests;

pub const MAX_ENTRIES: usize = 50;
pub const MAX_SUGGESTIONS: usize = 50;
pub const PER_PERSON: usize = 3;
pub const MAX_QUESTION: usize = 150;
pub const MAX_ANSWER: usize = 500;
/// Plazo para revisar una sugerencia.
pub const TERM: i64 = 30 * 86_400;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// Nunca se reutiliza.
    pub id: u32,
    pub question: String,
    pub answer: String,
}

// No derivar Debug. Identifica a quien la mandó.
#[derive(Clone, Eq, PartialEq)]
pub struct Suggestion {
    pub id: u32,
    pub person: u64,
    pub at: i64,
    pub question: String,
    /// Vacía si no propuso una respuesta.
    pub answer: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Clock,
    NotFound,
    NoSuggestion,
    /// Otra entrada tiene la misma pregunta.
    Taken(u32),
    Full,
    /// La persona ya tiene demasiadas sin revisar.
    Patience,
    InvalidQuestion,
    InvalidAnswer,
    Same,
    Corrupt,
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Faq {
    last: u32,
    entries: Vec<Entry>,
    suggestions: Vec<Suggestion>,
}

fn question(text: &str) -> Result<String, Error> {
    line(text, MAX_QUESTION).ok_or(Error::InvalidQuestion)
}

fn answer(text: &str) -> Result<String, Error> {
    prose(text, MAX_ANSWER).ok_or(Error::InvalidAnswer)
}

impl Faq {
    pub fn restore(
        last: u32,
        entries: Vec<Entry>,
        suggestions: Vec<Suggestion>,
    ) -> Result<Self, Error> {
        let same = |text: &str, clean: Result<String, Error>| clean.as_deref() == Ok(text);
        let mut ids: Vec<_> = entries.iter().map(|entry| entry.id).collect();
        ids.extend(suggestions.iter().map(|one| one.id));
        ids.sort_unstable();
        let repeated = |(index, entry): (usize, &Entry)| {
            let key = fold(&entry.question);
            entries[..index].iter().any(|e| fold(&e.question) == key)
        };
        if entries.len() > MAX_ENTRIES
            || suggestions.len() > MAX_SUGGESTIONS
            || ids.first() == Some(&0)
            || ids.windows(2).any(|pair| pair[0] == pair[1])
            || ids.last().is_some_and(|id| *id > last)
            || entries.iter().any(|entry| {
                !same(&entry.question, question(&entry.question))
                    || !same(&entry.answer, answer(&entry.answer))
            })
            || entries.iter().enumerate().any(repeated)
            || suggestions.iter().any(|one| {
                one.person == 0
                    || one.at <= 0
                    || !same(&one.question, question(&one.question))
                    || !(one.answer.is_empty() || same(&one.answer, answer(&one.answer)))
            })
        {
            return Err(Error::Corrupt);
        }
        Ok(Self {
            last,
            entries,
            suggestions,
        })
    }

    pub fn last(&self) -> u32 {
        self.last
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn suggestions(&self) -> &[Suggestion] {
        &self.suggestions
    }

    fn next(&mut self) -> Result<u32, Error> {
        self.last = self.last.checked_add(1).ok_or(Error::Full)?;
        Ok(self.last)
    }

    fn free(&self, question: &str, except: Option<u32>) -> Result<(), Error> {
        let key = fold(question);
        let mut others = self.entries.iter().filter(|entry| Some(entry.id) != except);
        match others.find(|entry| fold(&entry.question) == key) {
            Some(entry) => Err(Error::Taken(entry.id)),
            None => Ok(()),
        }
    }

    fn suggestion(&self, id: Option<u32>, now: i64) -> Result<Option<&Suggestion>, Error> {
        let Some(id) = id else {
            return Ok(None);
        };
        let mut all = self.suggestions.iter();
        all.find(|one| one.id == id && now < one.at.saturating_add(TERM))
            .map(Some)
            .ok_or(Error::NoSuggestion)
    }

    /// Publica una respuesta. Lo que no se escribe se toma de la sugerencia, que se retira.
    pub fn create(
        &mut self,
        text: (Option<&str>, Option<&str>),
        from: Option<u32>,
        now: i64,
    ) -> Result<u32, Error> {
        let base = self.suggestion(from, now)?;
        let asked = question(text.0.or(base.map(|b| &*b.question)).unwrap_or_default())?;
        let answered = answer(text.1.or(base.map(|b| &*b.answer)).unwrap_or_default())?;
        self.free(&asked, None)?;
        if self.entries.len() >= MAX_ENTRIES {
            return Err(Error::Full);
        }
        let id = self.next()?;
        self.entries.push(Entry {
            id,
            question: asked,
            answer: answered,
        });
        self.suggestions.retain(|one| Some(one.id) != from);
        Ok(id)
    }

    /// Cambia una entrada. De la sugerencia solo toma la respuesta, para no perder la pregunta.
    pub fn edit(
        &mut self,
        id: u32,
        text: (Option<&str>, Option<&str>),
        from: Option<u32>,
        now: i64,
    ) -> Result<(), Error> {
        let mut entries = self.entries.iter();
        let index = entries
            .position(|entry| entry.id == id)
            .ok_or(Error::NotFound)?;
        let base = self.suggestion(from, now)?;
        let mut next = self.entries[index].clone();
        if let Some(text) = text.0 {
            next.question = question(text)?;
        }
        if let Some(text) = text.1.or(base.map(|b| &*b.answer)) {
            next.answer = answer(text)?;
        }
        self.free(&next.question, Some(id))?;
        if next == self.entries[index] && from.is_none() {
            return Err(Error::Same);
        }
        self.entries[index] = next;
        self.suggestions.retain(|one| Some(one.id) != from);
        Ok(())
    }

    pub fn remove(&mut self, id: u32) -> Result<(), Error> {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        if before == self.entries.len() {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    pub fn reject(&mut self, id: u32) -> Result<(), Error> {
        let before = self.suggestions.len();
        self.suggestions.retain(|one| one.id != id);
        if before == self.suggestions.len() {
            return Err(Error::NoSuggestion);
        }
        Ok(())
    }

    pub fn suggest(
        &mut self,
        person: u64,
        asked: &str,
        answered: Option<&str>,
        now: i64,
    ) -> Result<(), Error> {
        if now <= 0 {
            return Err(Error::Clock);
        }
        self.expire(now);
        let asked = question(asked)?;
        let answered = answered.map_or(Ok(String::new()), answer)?;
        let own = self.suggestions.iter().filter(|one| one.person == person);
        if own.count() >= PER_PERSON {
            return Err(Error::Patience);
        }
        if self.suggestions.len() >= MAX_SUGGESTIONS {
            return Err(Error::Full);
        }
        let id = self.next()?;
        self.suggestions.push(Suggestion {
            id,
            person,
            at: now,
            question: asked,
            answer: answered,
        });
        Ok(())
    }

    /// Las más parecidas primero. Sin texto, todas.
    pub fn search(&self, text: &str) -> Vec<&Entry> {
        let mut wanted = words(text);
        // Las palabras cortas casi no distinguen, salvo que no haya otras.
        if wanted.iter().any(|word| word.chars().count() > 2) {
            wanted.retain(|word| word.chars().count() > 2);
        }
        if wanted.is_empty() {
            return match fold(text) {
                // Solo signos. No encuentra nada, en lugar de todo.
                Some(_) => Vec::new(),
                None => self.entries.iter().collect(),
            };
        }
        let mut found: Vec<_> = self
            .entries
            .iter()
            .filter_map(|entry| {
                let (title, body) = (words(&entry.question), words(&entry.answer));
                let has = |words: &[String], wanted: &String| {
                    words.iter().any(|word| word.starts_with(wanted.as_str()))
                };
                let (mut hits, mut score) = (0, 0);
                for word in &wanted {
                    let (in_title, in_body) = (has(&title, word), has(&body, word));
                    hits += usize::from(in_title || in_body);
                    score += 3 * usize::from(in_title) + usize::from(in_body);
                }
                (hits * 2 >= wanted.len()).then_some((score, entry))
            })
            .collect();
        found.sort_by_key(|(score, entry)| (std::cmp::Reverse(*score), entry.id));
        found.into_iter().map(|(_, entry)| entry).collect()
    }

    pub fn expire(&mut self, now: i64) -> bool {
        let before = self.suggestions.len();
        self.suggestions
            .retain(|one| now < one.at.saturating_add(TERM));
        before != self.suggestions.len()
    }

    /// Retira lo que una persona sugirió hasta ese momento.
    pub fn depart(&mut self, person: u64, until: i64) -> bool {
        let before = self.suggestions.len();
        self.suggestions
            .retain(|one| one.person != person || one.at > until);
        before != self.suggestions.len()
    }
}
