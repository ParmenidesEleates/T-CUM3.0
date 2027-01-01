// SPDX-License-Identifier: AGPL-3.0-only
//! Catálogo de reglas nativas y ensayo de una frase. No recibe mensajes del servidor: la frase la
//! escribe quien prueba. Quien filtra es la plataforma, así que un ensayo puede quedar en duda.

#[cfg(test)]
mod tests;

/// Caracteres de cada palabra o expresión que admite la plataforma.
pub const MAX_WORD: usize = 60;
/// Palabras de una regla. La plataforma admite más, pero no se podrían revisar.
pub const MAX_WORDS: usize = 100;
/// Letras o números que necesita una palabra. Con menos bloquearía casi todo.
const MIN_LETTERS: usize = 2;
/// Menciones distintas que puede admitir una regla.
pub const MAX_MENTIONS: u8 = 50;

/// Fragmentos que identifican una invitación.
pub const INVITES: [&str; 3] = [
    "*discord.gg/*",
    "*discord.com/invite/*",
    "*discordapp.com/invite/*",
];
pub const LINKS: [&str; 2] = ["*http://*", "*https://*"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Words,
    Mentions,
    Invites,
    Links,
    Spam,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Words,
        Self::Mentions,
        Self::Invites,
        Self::Links,
        Self::Spam,
    ];
}

/// Qué hace una regla cuando algo coincide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Off,
    /// Avisa al equipo y deja pasar el mensaje.
    Observing,
    /// Impide que se publique.
    Protecting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordsError {
    Empty,
    TooMany,
    TooLong,
    /// Tan corta que coincidiría con casi cualquier mensaje.
    TooShort,
    /// Un asterisco solo sirve en los extremos.
    Wildcard,
}

/// Separa por comas o renglones y descarta las repetidas.
pub fn words(text: &str) -> Result<Vec<String>, WordsError> {
    let mut words: Vec<String> = Vec::new();
    for word in text.split([',', '\n']).map(str::trim) {
        if word.is_empty() {
            continue;
        }
        if word.chars().count() > MAX_WORD {
            return Err(WordsError::TooLong);
        }
        let (_, core, _) = parts(word);
        if core.contains('*') {
            return Err(WordsError::Wildcard);
        }
        if core.chars().filter(|c| c.is_alphanumeric()).count() < MIN_LETTERS {
            return Err(WordsError::TooShort);
        }
        // La plataforma no distingue mayúsculas.
        let word = word.to_lowercase();
        if !words.contains(&word) {
            words.push(word);
        }
    }
    match words.len() {
        0 => Err(WordsError::Empty),
        count if count > MAX_WORDS => Err(WordsError::TooMany),
        _ => Ok(words),
    }
}

/// Resultado de un ensayo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    No,
    /// Depende de cómo separe palabras la plataforma.
    Maybe,
    Yes,
}

/// Comodín inicial, texto y comodín final.
fn parts(keyword: &str) -> (bool, &str, bool) {
    let (before, rest) = match keyword.strip_prefix('*') {
        Some(rest) => (true, rest),
        None => (false, keyword),
    };
    match rest.strip_suffix('*') {
        Some(core) => (before, core.trim(), true),
        None => (before, rest.trim(), false),
    }
}

/// Un extremo sin comodín tiene que coincidir con el de una palabra. La documentación habla de
/// espacios. Con un signo pegado, el resultado real puede variar.
fn edge(next: Option<char>) -> Match {
    match next {
        None => Match::Yes,
        Some(c) if c.is_whitespace() => Match::Yes,
        Some(c) if c.is_alphanumeric() => Match::No,
        Some(_) => Match::Maybe,
    }
}

/// Compara una frase con una palabra de una regla.
pub fn matches(keyword: &str, phrase: &str) -> Match {
    let (keyword, phrase) = (keyword.to_lowercase(), phrase.to_lowercase());
    let (open_start, core, open_end) = parts(&keyword);
    if core.is_empty() {
        return Match::No;
    }
    let side = |open: bool, next: Option<char>| if open { Match::Yes } else { edge(next) };
    let mut best = Match::No;
    // `match_indices` saltea las coincidencias superpuestas, y una de ellas podría ser la válida.
    for (start, _) in phrase.char_indices() {
        if phrase[start..].starts_with(core) {
            let before = side(open_start, phrase[..start].chars().next_back());
            let after = side(open_end, phrase[start + core.len()..].chars().next());
            best = best.max(before.min(after));
        }
    }
    best
}

/// Personas y roles distintos que menciona una frase, con la forma que usa la plataforma.
pub fn mentions(phrase: &str) -> usize {
    let mut found: Vec<(bool, &str)> = Vec::new();
    for piece in phrase.split("<@").skip(1) {
        let Some((inside, _)) = piece.split_once('>') else {
            continue;
        };
        let (role, id) = match inside.strip_prefix('&') {
            Some(id) => (true, id),
            None => (false, inside.trim_start_matches('!')),
        };
        let valid = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
        if valid && !found.contains(&(role, id)) {
            found.push((role, id));
        }
    }
    found.len()
}
