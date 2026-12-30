// SPDX-License-Identifier: AGPL-3.0-only
//! Selección de ganadores y formación de equipos sobre una lista explícita.
use std::ops::RangeInclusive;

use crate::community::{ChoiceError, SEPARATOR, choices, clean, draw, is_deceptive, visible_key};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DrawAction {
    Raffle,
    Teams,
}

/// Límites en unidades UTF-16, para que cualquier plataforma muestre el resultado entero.
pub const MAX_LIST: u16 = 400;
pub const MAX_NAME: usize = 40;
pub const MAX_PARTICIPANTS: usize = 30;
pub const WINNERS: RangeInclusive<u8> = 1..=10;
pub const TEAMS: RangeInclusive<u8> = 2..=10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DrawError {
    List(ChoiceError),
    /// La lista completa supera `MAX_LIST`.
    TooLong,
    /// Un nombre tiene saltos de línea, texto invertido o caracteres que no se ven.
    Hidden,
    /// La cantidad de ganadores o equipos está fuera del rango permitido.
    Quantity,
    /// Hay menos participantes que ganadores o equipos.
    NotEnough,
}

/// Nombres distintos y legibles, en el orden en que se escribieron.
fn participants(text: &str) -> Result<Vec<String>, DrawError> {
    if text.encode_utf16().count() > MAX_LIST.into() {
        return Err(DrawError::TooLong);
    }
    if text.chars().any(is_deceptive) {
        return Err(DrawError::Hidden);
    }
    // Un lugar vacío es un descuido. Un nombre que no se ve tiene su propio motivo.
    let unseen = |name: &str| clean(name).is_some() && visible_key(name).is_none();
    if text.split(SEPARATOR).any(unseen) {
        return Err(DrawError::Hidden);
    }
    let names = choices(text, MAX_PARTICIPANTS, MAX_NAME).map_err(DrawError::List)?;
    if names
        .iter()
        .any(|name| name.encode_utf16().count() > MAX_NAME)
    {
        return Err(DrawError::List(ChoiceError::TooLong));
    }
    Ok(names)
}

fn quantity(
    value: i64,
    range: &RangeInclusive<u8>,
    participants: usize,
) -> Result<usize, DrawError> {
    let value = u8::try_from(value).map_err(|_| DrawError::Quantity)?;
    if !range.contains(&value) {
        return Err(DrawError::Quantity);
    }
    let value = usize::from(value);
    if value > participants {
        return Err(DrawError::NotEnough);
    }
    Ok(value)
}

/// Extrae `count` nombres sin reponerlos. Todo orden posible tiene la misma probabilidad.
fn extract<'a>(
    names: &'a [String],
    count: usize,
    source: &mut impl FnMut() -> Option<u32>,
) -> Option<Vec<&'a str>> {
    let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
    for index in 0..count {
        let remaining = u32::try_from(names.len().checked_sub(index)?).ok()?;
        let offset = usize::try_from(draw(remaining, source)?).ok()?;
        names.swap(index, index + offset);
    }
    names.truncate(count);
    Some(names)
}

/// Sorteo ya validado. Solo puede fallar la fuente de números al azar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Raffle {
    names: Vec<String>,
    winners: usize,
}

impl Raffle {
    pub fn new(text: &str, winners: i64) -> Result<Self, DrawError> {
        let names = participants(text)?;
        let winners = quantity(winners, &WINNERS, names.len())?;
        Ok(Self { names, winners })
    }

    pub fn participants(&self) -> usize {
        self.names.len()
    }

    /// Ganadores distintos, o `None` si falla la fuente.
    pub fn run(&self, source: &mut impl FnMut() -> Option<u32>) -> Option<Vec<&str>> {
        extract(&self.names, self.winners, source)
    }
}

/// Reparto ya validado. Solo puede fallar la fuente de números al azar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Teams {
    names: Vec<String>,
    count: usize,
}

impl Teams {
    pub fn new(text: &str, count: i64) -> Result<Self, DrawError> {
        let names = participants(text)?;
        let count = quantity(count, &TEAMS, names.len())?;
        Ok(Self { names, count })
    }

    /// Equipos cuyos tamaños difieren como máximo en uno, o `None` si falla la fuente.
    pub fn run(&self, source: &mut impl FnMut() -> Option<u32>) -> Option<Vec<Vec<&str>>> {
        let shuffled = extract(&self.names, self.names.len(), source)?;
        let mut teams = vec![Vec::new(); self.count];
        for (index, name) in shuffled.into_iter().enumerate() {
            teams[index % self.count].push(name);
        }
        Some(teams)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Entrega los valores indicados y después falla, como una fuente agotada.
    fn sequence(values: &[u32]) -> impl FnMut() -> Option<u32> {
        let mut values = values.iter().copied();
        move || values.next()
    }

    fn names(count: usize) -> String {
        let names: Vec<String> = (0..count).map(|n| format!("p{n}")).collect();
        names.join("|")
    }

    #[test]
    fn lists_that_could_mislead_are_rejected() {
        use DrawError::{Hidden, List, TooLong};
        let too_long = "ñ".repeat(41);
        // Cada emoji ocupa dos unidades UTF-16.
        let wide = "🎲".repeat(21);
        for (text, expected) in [
            ("", List(ChoiceError::Blank)),
            ("a||b", List(ChoiceError::Blank)),
            ("a", List(ChoiceError::Count)),
            (&names(31), List(ChoiceError::Count)),
            (&format!("a|{too_long}"), List(ChoiceError::TooLong)),
            (&format!("a|{wide}"), List(ChoiceError::TooLong)),
            ("Ana|Beto| ANA ", List(ChoiceError::Repeated)),
            // Se ven iguales aunque una lleve un carácter de unión.
            ("Ana|Beto|Ana\u{200d}", List(ChoiceError::Repeated)),
            ("❤|❤\u{fe0f}", List(ChoiceError::Repeated)),
            // Tampoco los distinguen los espacios que rodeaban a ese carácter.
            ("Ana|Ana \u{200d}", List(ChoiceError::Repeated)),
            ("Ana|\u{200d} Ana", List(ChoiceError::Repeated)),
            ("Ana Lee|Ana \u{200d} Lee", List(ChoiceError::Repeated)),
            ("\u{200d} \u{fe0f}|Ana", Hidden),
            // El motivo más preciso se conserva aunque la lista tenga otro problema.
            ("Ana|Ana|\u{200d}", Hidden),
            // Líneas nuevas, textos invertidos y nombres que no se ven.
            ("Ana\nBeto|Caro", Hidden),
            ("Ana\u{2028}Beto|Caro", Hidden),
            ("Ana\0|Caro", Hidden),
            ("\u{202e}anA|Caro", Hidden),
            ("Ana\u{200b}|Ana", Hidden),
            ("\u{3164}|Ana", Hidden),
            ("\u{2800}|Ana", Hidden),
            ("\u{200d}|Ana", Hidden),
            (&format!("a|b{}", " ".repeat(398)), TooLong),
        ] {
            assert_eq!(Raffle::new(text, 1), Err(expected), "{text:?}");
            assert_eq!(Teams::new(text, 2), Err(expected), "{text:?}");
        }
    }

    #[test]
    fn ordinary_names_are_accepted_up_to_the_limits() {
        for text in [
            &names(30),
            &format!("{}|{}", "ñ".repeat(40), "🎲".repeat(20)),
            &format!("a|b{}", " ".repeat(397)),
            "José | María José | 李 | محمد | 👩\u{200d}🚀 | Ana ❤\u{fe0f}",
        ] {
            assert!(Raffle::new(text, 1).is_ok(), "{text:?}");
        }
        let raffle = Raffle::new(" María   José |Beto", 1).unwrap();
        assert_eq!(raffle.participants(), 2);
        let first = raffle.run(&mut sequence(&[0])).unwrap();
        assert_eq!(first, ["María José"]);
        // El nombre se muestra como se escribió, con los emojis compuestos enteros.
        let raffle = Raffle::new("Ana 👩\u{200d}🚀|Ana ❤\u{fe0f}", 2).unwrap();
        let drawn = raffle.run(&mut sequence(&[0, 0])).unwrap();
        assert_eq!(drawn, ["Ana 👩\u{200d}🚀", "Ana ❤\u{fe0f}"]);
    }

    #[test]
    fn quantities_must_be_possible() {
        use DrawError::{NotEnough, Quantity};
        let ten = names(10);
        for (count, expected) in [
            (1, Ok(())),
            (10, Ok(())),
            (0, Err(Quantity)),
            (11, Err(Quantity)),
            (-1, Err(Quantity)),
            (256 + 1, Err(Quantity)),
            (i64::MAX, Err(Quantity)),
        ] {
            assert_eq!(Raffle::new(&ten, count).map(drop), expected, "{count}");
        }
        for (count, expected) in [
            (1, Err(Quantity)),
            (2, Ok(())),
            (10, Ok(())),
            (11, Err(Quantity)),
        ] {
            assert_eq!(Teams::new(&ten, count).map(drop), expected, "{count}");
        }
        assert_eq!(Raffle::new("a|b", 3), Err(NotEnough));
        assert!(Raffle::new("a|b", 2).is_ok());
        assert_eq!(Teams::new("a|b", 3), Err(NotEnough));
    }

    #[test]
    fn everyone_has_the_same_chance() {
        // Recorre todas las tiradas posibles: 3 opciones para el primero y 2 para el segundo.
        let raffle = Raffle::new("a|b|c", 2).unwrap();
        let teams = Teams::new("a|b|c", 2).unwrap();
        let (mut first, mut wins) = (BTreeMap::new(), BTreeMap::new());
        let (mut results, mut alone) = (BTreeMap::new(), BTreeMap::new());
        for x in 0..3 {
            for y in 0..2 {
                let winners = raffle.run(&mut sequence(&[x, y])).unwrap();
                *first.entry(winners[0]).or_insert(0) += 1;
                for winner in &winners {
                    *wins.entry(*winner).or_insert(0) += 1;
                }
                *results.entry(winners).or_insert(0) += 1;
                let drawn = teams.run(&mut sequence(&[x, y, 0])).unwrap();
                *alone.entry(drawn[1][0]).or_insert(0) += 1;
            }
        }
        assert_eq!(first, BTreeMap::from([("a", 2), ("b", 2), ("c", 2)]));
        assert_eq!(wins, BTreeMap::from([("a", 4), ("b", 4), ("c", 4)]));
        assert_eq!(alone, BTreeMap::from([("a", 2), ("b", 2), ("c", 2)]));
        assert_eq!(results.len(), 6);
    }

    #[test]
    fn teams_are_balanced_and_include_everyone_once() {
        for people in 2..=MAX_PARTICIPANTS {
            let list = names(people);
            let mut expected: Vec<&str> = list.split('|').collect();
            expected.sort_unstable();
            for count in TEAMS.filter(|count| usize::from(*count) <= people) {
                let teams = Teams::new(&list, count.into()).unwrap();
                let mut seed = 7_u32;
                let drawn = teams
                    .run(&mut || {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        Some(seed)
                    })
                    .unwrap();
                assert_eq!(drawn.len(), usize::from(count));
                let sizes = || drawn.iter().map(Vec::len);
                assert!(sizes().max().unwrap() - sizes().min().unwrap() <= 1);
                let mut everyone = drawn.concat();
                everyone.sort_unstable();
                assert_eq!(everyone, expected, "{people} {count}");
            }
        }
    }

    #[test]
    fn a_failed_source_gives_no_partial_result() {
        let raffle = Raffle::new("a|b|c", 2).unwrap();
        assert_eq!(raffle.run(&mut sequence(&[0])), None);
        let teams = Teams::new("a|b|c", 2).unwrap();
        assert_eq!(teams.run(&mut sequence(&[0, 0])), None);
        assert_eq!(teams.run(&mut || Some(u32::MAX)), None);
    }
}
