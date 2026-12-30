// SPDX-License-Identifier: AGPL-3.0-only
//! Decisiones de participación que comparten las plataformas.
use std::ops::RangeInclusive;

use crate::modules::Module;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommunityAction {
    Poll,
    Dice,
    Coin,
    Pick,
}

impl CommunityAction {
    pub const fn module(self) -> Module {
        match self {
            Self::Poll => Module::Polls,
            Self::Dice | Self::Coin | Self::Pick => Module::Utilities,
        }
    }
}

pub const SEPARATOR: char = '|';
pub const MIN_CHOICES: usize = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChoiceError {
    /// Hay un lugar vacío entre separadores.
    Blank,
    TooLong,
    Repeated,
    /// Hay menos o más opciones que las permitidas.
    Count,
}

/// Une los espacios repetidos y los saltos de línea. `None` si no queda texto.
pub fn clean(text: &str) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Forman parte de emojis y de algunos alfabetos, pero solos no se ven.
const fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe0e}' | '\u{fe0f}')
}

/// Permiten que un texto parezca otro, aparezca vacío u ocupe más de una línea.
pub(crate) fn is_deceptive(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0d}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}')
}

/// Clave para comparar textos que se ven iguales. `None` si no queda nada visible.
/// Sirve solo para comparar: lo que se muestra conserva la grafía original.
pub fn visible_key(text: &str) -> Option<String> {
    // Estas etiquetas distinguen banderas, como las de Inglaterra y Escocia.
    let is_tag = |c| matches!(c, '\u{e0020}'..='\u{e007f}');
    let unseen = |c| is_joiner(c) || is_deceptive(c) && !is_tag(c);
    // Los espacios se unen antes, porque un salto de línea también es un carácter de control.
    // Al quitar lo que no se ve pueden quedar otros de más.
    let text = clean(text)?.replace(unseen, "");
    Some(clean(&text)?.to_lowercase())
}

/// Separa opciones distintas y conserva su orden. Cada plataforma fija los máximos.
pub fn choices(
    text: &str,
    max_count: usize,
    max_length: usize,
) -> Result<Vec<String>, ChoiceError> {
    let (mut found, mut seen) = (Vec::new(), Vec::new());
    for choice in text.split(SEPARATOR) {
        let choice = clean(choice).ok_or(ChoiceError::Blank)?;
        if choice.chars().count() > max_length {
            return Err(ChoiceError::TooLong);
        }
        // Dos opciones que se ven iguales o solo cambian en las mayúsculas confunden.
        let key = visible_key(&choice).ok_or(ChoiceError::Blank)?;
        if seen.contains(&key) {
            return Err(ChoiceError::Repeated);
        }
        seen.push(key);
        found.push(choice);
    }
    if (MIN_CHOICES..=max_count).contains(&found.len()) {
        Ok(found)
    } else {
        Err(ChoiceError::Count)
    }
}

/// Descartes seguidos que se toleran. Con una fuente sana, cada uno ocurre menos de la mitad
/// de las veces, así que agotarlos indica una falla.
const MAX_DRAWS: u32 = 64;

/// Elige un entero menor que `bound` con igual probabilidad para cada uno.
/// La fuente entrega enteros uniformes o `None` si falla. En ese caso no hay resultado.
pub fn draw(bound: u32, source: &mut impl FnMut() -> Option<u32>) -> Option<u32> {
    // Los valores que sobran del último grupo incompleto favorecerían a los primeros resultados.
    let usable = (1_u64 << u32::BITS) / u64::from(bound).max(1) * u64::from(bound);
    for _ in 0..MAX_DRAWS {
        let value = source()?;
        if u64::from(value) < usable {
            return Some(value % bound);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dice {
    sides: u16,
    count: u8,
}

impl Dice {
    pub const SIDES: RangeInclusive<u16> = 2..=1000;
    pub const COUNT: RangeInclusive<u8> = 1..=20;

    pub fn new(sides: i64, count: i64) -> Option<Self> {
        let sides = u16::try_from(sides).ok()?;
        let count = u8::try_from(count).ok()?;
        let valid = Self::SIDES.contains(&sides) && Self::COUNT.contains(&count);
        valid.then_some(Self { sides, count })
    }

    pub const fn sides(self) -> u16 {
        self.sides
    }

    /// Resultado de cada dado, en orden.
    pub fn roll(self, source: &mut impl FnMut() -> Option<u32>) -> Option<Vec<u32>> {
        (0..self.count)
            .map(|_| draw(self.sides.into(), source).map(|value| value + 1))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coin {
    Heads,
    Tails,
}

pub fn flip(source: &mut impl FnMut() -> Option<u32>) -> Option<Coin> {
    pick(&[Coin::Heads, Coin::Tails], source).copied()
}

/// Elige un elemento con igual probabilidad para cada uno.
pub fn pick<'a, T>(items: &'a [T], source: &mut impl FnMut() -> Option<u32>) -> Option<&'a T> {
    let index = draw(u32::try_from(items.len()).ok()?, source)?;
    items.get(usize::try_from(index).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Entrega los valores indicados y después falla, como una fuente agotada.
    fn sequence(values: &[u32]) -> impl FnMut() -> Option<u32> {
        let mut values = values.iter().copied();
        move || values.next()
    }

    #[test]
    fn choices_are_cleaned_and_keep_their_order() {
        let expected = vec!["Sí".to_owned(), "Tal vez".into(), "No".into()];
        assert_eq!(choices(" Sí |Tal \n  vez|No ", 3, 7), Ok(expected));
        let many = |count: usize| {
            let names: Vec<String> = (0..count).map(|n| n.to_string()).collect();
            names.join("|")
        };
        assert_eq!(choices(&many(10), 10, 5).unwrap().len(), 10);
        assert_eq!(choices(&many(11), 10, 5), Err(ChoiceError::Count));
        // La longitud se mide en caracteres, no en bytes.
        assert!(choices("ññ|a", 10, 2).is_ok());
    }

    #[test]
    fn composed_emojis_are_different_choices_and_are_shown_whole() {
        let (england, scotland) = (
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
        );
        let written = [
            "👩\u{200d}🚀",
            "👨\u{200d}🚀",
            "👍🏽",
            "👍🏿",
            "❤\u{fe0f}",
            england,
            scotland,
        ];
        let found = choices(&written.join(" | "), 10, 20).unwrap();
        assert_eq!(found, written);
    }

    #[test]
    fn unusable_choices_are_rejected() {
        for (text, expected) in [
            ("", ChoiceError::Blank),
            ("|", ChoiceError::Blank),
            ("a||b", ChoiceError::Blank),
            ("a|b|", ChoiceError::Blank),
            ("a| \t|b", ChoiceError::Blank),
            ("a", ChoiceError::Count),
            ("a|bbbbb", ChoiceError::TooLong),
            ("a|b|a", ChoiceError::Repeated),
            // La diferencia no se vería al elegir.
            ("ÑU|ñu", ChoiceError::Repeated),
            ("a b|a  b", ChoiceError::Repeated),
            // Se ven iguales aunque una lleve caracteres que no se dibujan.
            ("Sí|Sí\u{200d}", ChoiceError::Repeated),
            ("Sí|sí \u{200d}", ChoiceError::Repeated),
            ("Sí|\u{200b}Sí", ChoiceError::Repeated),
            ("❤|❤\u{fe0f}", ChoiceError::Repeated),
            ("a|\u{200d}", ChoiceError::Blank),
            ("a|\u{200b} \u{200d}", ChoiceError::Blank),
        ] {
            assert_eq!(choices(text, 10, 4), Err(expected), "{text:?}");
        }
    }

    #[test]
    fn values_that_would_favor_a_result_are_discarded() {
        // 2^32 deja resto 1 al dividir por 3: el último valor repetiría el cero.
        assert_eq!(draw(3, &mut sequence(&[u32::MAX, 5])), Some(2));
        assert_eq!(draw(3, &mut sequence(&[u32::MAX - 1])), Some(2));
        // Una potencia de dos aprovecha todos los valores.
        assert_eq!(draw(2, &mut sequence(&[u32::MAX])), Some(1));
        assert_eq!(draw(u32::MAX, &mut sequence(&[u32::MAX, 7])), Some(7));
        assert_eq!(draw(1, &mut sequence(&[9])), Some(0));
        assert_eq!(draw(0, &mut sequence(&[9])), None);
    }

    #[test]
    fn a_failing_or_stuck_source_ends_the_draw() {
        assert_eq!(draw(6, &mut sequence(&[])), None);
        let mut calls = 0;
        let mut stuck = || {
            calls += 1;
            Some(u32::MAX)
        };
        assert_eq!(draw(3, &mut stuck), None);
        assert_eq!(calls, MAX_DRAWS);
        // Si falla en el medio, no hay una tirada parcial.
        let dice = Dice::new(6, 3).unwrap();
        assert_eq!(dice.roll(&mut sequence(&[0, 1])), None);
        assert_eq!(flip(&mut sequence(&[])), None);
        assert_eq!(pick(&["a", "b"], &mut sequence(&[])), None);
    }

    #[test]
    fn dice_cover_every_face_and_only_accept_their_limits() {
        let dice = Dice::new(6, 7).unwrap();
        let rolled = dice.roll(&mut sequence(&[0, 1, 2, 3, 4, 5, 6]));
        assert_eq!(rolled, Some(vec![1, 2, 3, 4, 5, 6, 1]));
        for (sides, count) in [(2, 1), (1000, 20)] {
            assert!(Dice::new(sides, count).is_some());
        }
        for (sides, count) in [
            (1, 1),
            (1001, 1),
            (6, 0),
            (6, 21),
            (-6, 1),
            (6, -1),
            (i64::MAX, 1),
            (6, i64::MIN),
        ] {
            assert_eq!(Dice::new(sides, count), None, "{sides} {count}");
        }
    }

    #[test]
    fn coins_and_picks_can_give_every_result() {
        assert_eq!(flip(&mut sequence(&[0])), Some(Coin::Heads));
        assert_eq!(flip(&mut sequence(&[1])), Some(Coin::Tails));
        let items = ["a", "b", "c"];
        for (value, item) in items.iter().enumerate() {
            let value = u32::try_from(value).unwrap();
            assert_eq!(pick(&items, &mut sequence(&[value])), Some(item));
        }
        assert_eq!(pick::<u8>(&[], &mut sequence(&[0])), None);
    }
}
