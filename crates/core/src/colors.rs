// SPDX-License-Identifier: AGPL-3.0-only
//! Colores de 24 bits, sus equivalencias y el contraste que define WCAG 2.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Color {
    pub const WHITE: Self = Self::new(255, 255, 255);
    pub const BLACK: Self = Self::new(0, 0, 0);

    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }

    /// Lee `#RRGGBB` o `#RGB`, con o sin `#`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix('#').unwrap_or(text);
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u32::from_str_radix(text, 16).ok()?;
        let byte = |shift: u32| u8::try_from(value >> shift & 0xff).unwrap_or(0);
        let nibble = |shift: u32| u8::try_from(value >> shift & 0xf).unwrap_or(0) * 17;
        match text.len() {
            6 => Some(Self::new(byte(16), byte(8), byte(0))),
            3 => Some(Self::new(nibble(8), nibble(4), nibble(0))),
            _ => None,
        }
    }

    /// Número con el que Discord guarda el color de un rol.
    pub fn number(self) -> u32 {
        u32::from(self.red) << 16 | u32::from(self.green) << 8 | u32::from(self.blue)
    }

    /// Tono en grados, y saturación y luminosidad de 0 a 100, redondeados.
    pub fn hsl(self) -> (u16, u8, u8) {
        let (red, green, blue) = (
            i32::from(self.red),
            i32::from(self.green),
            i32::from(self.blue),
        );
        let (max, min) = (red.max(green).max(blue), red.min(green).min(blue));
        let (range, sum) = (f64::from(max - min), f64::from(max + min));
        let light = sum / 510.0;
        if max == min {
            return (0, 0, percent(light));
        }
        let saturation = range / (255.0 - (sum - 255.0).abs());
        let side = |a: i32, b: i32| f64::from(a - b) / range;
        let hue = if max == red {
            side(green, blue).rem_euclid(6.0)
        } else if max == green {
            side(blue, red) + 2.0
        } else {
            side(red, green) + 4.0
        };
        let hue = (hue * 60.0).round() as u16 % 360;
        (hue, percent(saturation), percent(light))
    }

    fn luminance(self) -> f64 {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.red) + 0.7152 * linear(self.green) + 0.0722 * linear(self.blue)
    }

    /// Entre 1 y 21, truncado a centésimas para no anunciar un nivel que no se alcanza.
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
        (ratio * 100.0 + 1e-9).floor() / 100.0
    }
}

fn percent(value: f64) -> u8 {
    (value * 100.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hexadecimal_colors_are_read() {
        let orange = Color::new(255, 136, 0);
        for text in ["#FF8800", "ff8800", "#f80", " f80 "] {
            assert_eq!(Color::parse(text), Some(orange), "{text}");
        }
        for text in ["", "#", "#ff88", "+f8800", "ññ", "#ff880g", "##f80", "rojo"] {
            assert_eq!(Color::parse(text), None, "{text}");
        }
        assert_eq!(orange.number(), 16_746_496);
    }

    #[test]
    fn equivalences_and_contrast_match_known_values() {
        for (text, hsl) in [
            ("#000", (0, 0, 0)),
            ("#fff", (0, 0, 100)),
            ("#f00", (0, 100, 50)),
            ("#0f0", (120, 100, 50)),
            ("#00f", (240, 100, 50)),
            ("#5865F2", (235, 86, 65)),
            ("#808080", (0, 0, 50)),
            ("#ff0001", (0, 100, 50)),
        ] {
            assert_eq!(Color::parse(text).unwrap().hsl(), hsl, "{text}");
        }
        let gray = |text| Color::parse(text).unwrap().contrast(Color::WHITE);
        assert_eq!(Color::WHITE.contrast(Color::BLACK), 21.0);
        assert_eq!(Color::BLACK.contrast(Color::BLACK), 1.0);
        // #767676 es el gris más claro que llega a 4,5 sobre blanco.
        assert!(gray("#767676") >= 4.5 && gray("#777777") < 4.5);
    }
}
