// SPDX-License-Identifier: AGPL-3.0-only
//! Conversión entre un conjunto cerrado de unidades. Los factores son exactos por definición.

use crate::calculator::MAX_VALUE;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Length,
    Mass,
    Volume,
    Speed,
    Temperature,
}

#[derive(Clone, Copy, Debug)]
pub struct Unit {
    pub key: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    /// Valor en la unidad base: metro, kilogramo, litro, metro por segundo o kelvin.
    factor: f64,
    /// Se suma antes de multiplicar. Solo lo usan las temperaturas.
    offset: f64,
}

const fn unit(key: &'static str, name: &'static str, kind: Kind, factor: f64) -> Unit {
    Unit {
        key,
        name,
        kind,
        factor,
        offset: 0.0,
    }
}

const fn degree(key: &'static str, name: &'static str, factor: f64, offset: f64) -> Unit {
    Unit {
        key,
        name,
        kind: Kind::Temperature,
        factor,
        offset,
    }
}

/// Discord admite hasta 25 opciones por lista.
pub const UNITS: [Unit; 23] = [
    unit("mm", "milímetros", Kind::Length, 0.001),
    unit("cm", "centímetros", Kind::Length, 0.01),
    unit("m", "metros", Kind::Length, 1.0),
    unit("km", "kilómetros", Kind::Length, 1000.0),
    unit("in", "pulgadas", Kind::Length, 0.0254),
    unit("ft", "pies", Kind::Length, 0.3048),
    unit("yd", "yardas", Kind::Length, 0.9144),
    unit("mi", "millas", Kind::Length, 1609.344),
    unit("g", "gramos", Kind::Mass, 0.001),
    unit("kg", "kilogramos", Kind::Mass, 1.0),
    unit("t", "toneladas", Kind::Mass, 1000.0),
    unit("oz", "onzas", Kind::Mass, 0.028_349_523_125),
    unit("lb", "libras", Kind::Mass, 0.453_592_37),
    unit("ml", "mililitros", Kind::Volume, 0.001),
    unit("l", "litros", Kind::Volume, 1.0),
    unit("gal", "galones de EE. UU.", Kind::Volume, 3.785_411_784),
    unit("m/s", "metros por segundo", Kind::Speed, 1.0),
    unit("km/h", "kilómetros por hora", Kind::Speed, 1.0 / 3.6),
    unit("mph", "millas por hora", Kind::Speed, 0.447_04),
    unit("kn", "nudos", Kind::Speed, 1852.0 / 3600.0),
    degree("°C", "grados Celsius", 1.0, 273.15),
    degree("°F", "grados Fahrenheit", 5.0 / 9.0, 459.67),
    degree("K", "kelvin", 1.0, 0.0),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnitError {
    Unknown,
    /// Las unidades miden cosas distintas.
    Mismatch,
    TooLarge,
    /// Menos que el cero absoluto.
    TooCold,
}

pub fn find(key: &str) -> Option<&'static Unit> {
    UNITS.iter().find(|unit| unit.key == key)
}

pub fn convert(value: f64, from: &str, to: &str) -> Result<f64, UnitError> {
    let (from, to) = find(from).zip(find(to)).ok_or(UnitError::Unknown)?;
    if from.kind != to.kind {
        return Err(UnitError::Mismatch);
    }
    if !value.is_finite() || value.abs() > MAX_VALUE {
        return Err(UnitError::TooLarge);
    }
    if from.key == to.key && from.kind != Kind::Temperature {
        return Ok(value);
    }
    let base = (value + from.offset) * from.factor;
    if from.kind == Kind::Temperature && base < 0.0 {
        return Err(UnitError::TooCold);
    }
    let result = base / to.factor - to.offset;
    // `-40 °F` daría -39,99999999999997 °C.
    let noise = (to.offset + value.abs()) * 1e-13;
    let result = if (result - result.round()).abs() < noise {
        result.round()
    } else {
        result
    };
    if result.abs() > MAX_VALUE {
        return Err(UnitError::TooLarge);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calculator::display;

    fn shown(value: f64, from: &str, to: &str) -> String {
        display(convert(value, from, to).unwrap(), 10)
    }

    #[test]
    fn known_equivalences() {
        for (value, from, to, expected) in [
            (1.0, "in", "cm", "2,54"),
            (1.0, "mi", "km", "1,609344"),
            (1.0, "mi", "ft", "5280"),
            (1.0, "lb", "g", "453,59237"),
            (16.0, "oz", "lb", "1"),
            (1.0, "gal", "l", "3,785411784"),
            (36.0, "km/h", "m/s", "10"),
            (1.0, "kn", "km/h", "1,852"),
            (100.0, "°C", "°F", "212"),
            (-40.0, "°F", "°C", "-40"),
            (0.0, "K", "°C", "-273,15"),
            (0.0, "°C", "K", "273,15"),
            (36.6, "°C", "°F", "97,88"),
            (1.0, "mm", "mi", "0,0000006213711922"),
            (-3.0, "m", "cm", "-300"),
            (0.1, "m", "m", "0,1"),
        ] {
            assert_eq!(shown(value, from, to), expected, "{value} {from} {to}");
        }
    }

    #[test]
    fn impossible_requests_have_a_reason() {
        for (value, from, to, expected) in [
            (1.0, "km", "kg", UnitError::Mismatch),
            (1.0, "usd", "km", UnitError::Unknown),
            (-1.0, "K", "°C", UnitError::TooCold),
            (-273.16, "°C", "°C", UnitError::TooCold),
            (1e15, "km", "mm", UnitError::TooLarge),
            (f64::NAN, "m", "km", UnitError::TooLarge),
            (f64::INFINITY, "m", "m", UnitError::TooLarge),
            (1e300, "°C", "°F", UnitError::TooLarge),
        ] {
            assert_eq!(convert(value, from, to), Err(expected), "{value} {from}");
        }
    }

    #[test]
    fn every_unit_returns_to_its_value() {
        let mut keys: Vec<_> = UNITS.iter().map(|unit| unit.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), UNITS.len());
        for from in &UNITS {
            for to in UNITS.iter().filter(|to| to.kind == from.kind) {
                let there = convert(12.5, from.key, to.key).unwrap();
                let back = convert(there, to.key, from.key).unwrap();
                assert!((back - 12.5).abs() < 1e-9, "{} {}", from.key, to.key);
            }
        }
    }
}
