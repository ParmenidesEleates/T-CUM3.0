// SPDX-License-Identifier: AGPL-3.0-only
//! Comparación de textos sin distinguir mayúsculas, acentos ni caracteres invisibles. Sirve para
//! buscar y para no repetir nombres. Lo que se muestra conserva la grafía original.

use crate::community::{clean, visible_key};

/// `None` si no queda nada visible.
pub fn fold(text: &str) -> Option<String> {
    let text: String = visible_key(text)?.chars().filter_map(plain).collect();
    (!text.is_empty()).then_some(text)
}

fn plain(c: char) -> Option<char> {
    Some(match c {
        // Algunos teclados escriben la letra y el acento por separado.
        '\u{300}'..='\u{36f}' => return None,
        'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        c => c,
    })
}

/// Palabras que se pueden comparar, sin signos.
pub fn words(text: &str) -> Vec<String> {
    let text = fold(text).unwrap_or_default();
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(Into::into)
        .collect()
}

/// Un solo renglón visible de hasta `max` unidades UTF-16.
pub fn line(text: &str, max: usize) -> Option<String> {
    fold(text)?;
    clean(text).filter(|text| text.encode_utf16().count() <= max)
}

/// Un texto con algo visible y de hasta `max` unidades UTF-16. Conserva los renglones.
pub fn prose(text: &str, max: usize) -> Option<String> {
    fold(text)?;
    let text = text.trim();
    (text.encode_utf16().count() <= max).then(|| text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_accents_and_invisible_characters_do_not_matter() {
        for text in [
            "¿Cómo Entro?",
            "¿COMO  entro?",
            "¿Co\u{301}mo en\u{200b}tro?",
        ] {
            assert_eq!(fold(text).unwrap(), "¿como entro?");
            assert_eq!(words(text), ["como", "entro"]);
        }
        assert_eq!(fold("Ñandú").unwrap(), "nandu");
        for blank in ["", " \n", "\u{200b}\u{200d}", "\u{301}"] {
            assert!(fold(blank).is_none() && line(blank, 9).is_none());
            assert!(prose(blank, 9).is_none());
        }
        assert_eq!(line(" a \n b ", 3).unwrap(), "a b");
        assert!(line("🍰🍰", 3).is_none());
        assert_eq!(prose(" a\n\nb ", 4).unwrap(), "a\n\nb");
    }
}
