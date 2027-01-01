// SPDX-License-Identifier: AGPL-3.0-only
//! Cuentas con números decimales. Lee y calcula en una sola pasada, con límites de largo,
//! profundidad y magnitud. No ejecuta nada ni reserva memoria según lo que se escriba.

#[cfg(test)]
mod tests;

pub const MAX_LENGTH: usize = 200;
/// Paréntesis, signos y potencias encadenadas.
pub const MAX_DEPTH: usize = 30;
/// Hasta este valor, un `f64` representa todos los enteros.
pub const MAX_VALUE: f64 = 1e15;
/// Más cerca de cero que esto, el resultado perdería sentido.
const MIN_VALUE: f64 = 1e-15;
/// Cifras que se conservan al mostrar. Un `f64` no garantiza más.
pub const DIGITS: usize = 15;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalcError {
    Empty,
    TooLong,
    TooDeep,
    /// Carácter que no se esperaba, contado desde 1.
    Unexpected(usize),
    /// Falta un número o un paréntesis al final.
    Unfinished,
    DivisionByZero,
    /// Potencia sin resultado real.
    Undefined,
    TooLarge,
    TooSmall,
}

struct Reader<'a> {
    text: &'a [char],
    at: usize,
    depth: usize,
}

/// Comprueba un resultado intermedio. `exact_zero` indica que el cero es legítimo.
fn checked(value: f64, exact_zero: bool) -> Result<f64, CalcError> {
    if value.is_nan() {
        Err(CalcError::Undefined)
    } else if value.abs() > MAX_VALUE {
        Err(CalcError::TooLarge)
    } else if value.abs() < MIN_VALUE && !exact_zero {
        Err(CalcError::TooSmall)
    } else {
        Ok(value)
    }
}

/// Una resta de decimales casi iguales deja un resto que no existe, como `0,3 - 0,1 - 0,2`.
fn sum(a: f64, b: f64) -> Result<f64, CalcError> {
    let result = a + b;
    let noise = a.abs().max(b.abs()) * f64::EPSILON * 4.0;
    if result.abs() <= noise {
        return Ok(0.0);
    }
    checked(result, false)
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<char> {
        while self.text.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
        self.text.get(self.at).copied()
    }

    fn unexpected(&mut self) -> CalcError {
        match self.peek() {
            Some(_) => CalcError::Unexpected(self.at + 1),
            None => CalcError::Unfinished,
        }
    }

    /// Toda recursión pasa por acá.
    fn deeper(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<f64, CalcError>,
    ) -> Result<f64, CalcError> {
        if self.depth == MAX_DEPTH {
            return Err(CalcError::TooDeep);
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn sum(&mut self) -> Result<f64, CalcError> {
        let mut total = self.product()?;
        while let Some(sign @ ('+' | '-' | '−')) = self.peek() {
            self.at += 1;
            let next = self.product()?;
            total = sum(total, if sign == '+' { next } else { -next })?;
        }
        Ok(total)
    }

    fn product(&mut self) -> Result<f64, CalcError> {
        let mut total = self.signed()?;
        while let Some(sign @ ('*' | '×' | '·' | '/' | '÷' | '%')) = self.peek() {
            self.at += 1;
            let next = self.signed()?;
            total = match sign {
                '*' | '×' | '·' => checked(total * next, total == 0.0 || next == 0.0)?,
                _ if next == 0.0 => return Err(CalcError::DivisionByZero),
                '%' => checked(total % next, true)?,
                _ => checked(total / next, total == 0.0)?,
            };
        }
        Ok(total)
    }

    /// El signo se aplica después de la potencia, así que `-2^2` es -4.
    fn signed(&mut self) -> Result<f64, CalcError> {
        match self.peek() {
            Some(sign @ ('-' | '−' | '+')) => {
                self.at += 1;
                let value = self.deeper(Self::signed)?;
                Ok(if sign == '+' { value } else { -value })
            }
            _ => self.power(),
        }
    }

    /// Agrupa desde la derecha, así que `2^3^2` es `2^9`.
    fn power(&mut self) -> Result<f64, CalcError> {
        let base = self.atom()?;
        if self.peek() != Some('^') {
            return Ok(base);
        }
        self.at += 1;
        let exponent = self.deeper(Self::signed)?;
        if base == 0.0 && exponent < 0.0 {
            return Err(CalcError::DivisionByZero);
        }
        if base == 0.0 && exponent == 0.0 {
            return Err(CalcError::Undefined);
        }
        checked(base.powf(exponent), base == 0.0)
    }

    fn atom(&mut self) -> Result<f64, CalcError> {
        match self.peek() {
            Some('(') => {
                self.at += 1;
                let value = self.deeper(Self::sum)?;
                if self.peek() != Some(')') {
                    return Err(self.unexpected());
                }
                self.at += 1;
                Ok(value)
            }
            Some('0'..='9' | '.' | ',') => self.number(),
            _ => Err(self.unexpected()),
        }
    }

    /// El punto y la coma separan decimales. No hay separador de miles.
    fn number(&mut self) -> Result<f64, CalcError> {
        let (mut text, mut decimal) = (String::new(), false);
        while let Some(&c) = self.text.get(self.at) {
            match c {
                '0'..='9' => text.push(c),
                '.' | ',' if !decimal => {
                    decimal = true;
                    text.push('.');
                }
                '.' | ',' => return Err(CalcError::Unexpected(self.at + 1)),
                _ => break,
            }
            self.at += 1;
        }
        let digit = text.bytes().any(|b| b.is_ascii_digit());
        let value: f64 = text
            .parse()
            .ok()
            .filter(|_| digit)
            .ok_or(CalcError::Unexpected(self.at))?;
        let zero = !text.bytes().any(|b| matches!(b, b'1'..=b'9'));
        checked(value, zero)
    }
}

pub fn calculate(text: &str) -> Result<f64, CalcError> {
    // Se mide antes de copiar nada.
    if text.chars().nth(MAX_LENGTH).is_some() {
        return Err(CalcError::TooLong);
    }
    let text: Vec<char> = text.chars().collect();
    let mut reader = Reader {
        text: &text,
        at: 0,
        depth: 0,
    };
    if reader.peek().is_none() {
        return Err(CalcError::Empty);
    }
    let value = reader.sum()?;
    match reader.peek() {
        None => Ok(value),
        Some(_) => Err(reader.unexpected()),
    }
}

/// Escribe un número con coma decimal, sin notación científica ni ceros de más.
/// `digits` son las cifras significativas. Los enteros se muestran completos.
pub fn display(value: f64, digits: usize) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if value.fract() == 0.0 && value.abs() <= MAX_VALUE {
        return format!("{value:.0}");
    }
    let digits = digits.clamp(1, 17);
    // La notación científica redondea a las cifras pedidas y dice dónde va la coma.
    let scientific = format!("{value:.*e}", digits - 1);
    let exponent: i32 = scientific
        .split_once('e')
        .and_then(|(_, exponent)| exponent.parse().ok())
        .unwrap_or(0);
    let shown = i32::try_from(digits).unwrap_or(17) - 1 - exponent;
    let text = format!("{value:.*}", usize::try_from(shown).unwrap_or(0));
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    text.replace('.', ",")
}

/// Si [`display`] tuvo que recortar cifras con ese máximo.
pub fn is_rounded(value: f64, digits: usize) -> bool {
    if value.fract() == 0.0 {
        return false;
    }
    let shown = display(value, digits);
    let digit = |c: &char| c.is_ascii_digit();
    let used = shown
        .chars()
        .filter(digit)
        .skip_while(|c| *c == '0')
        .count();
    // Con cifras de sobra, la diferencia es ruido del cálculo, como en 0,1 + 0,2.
    used >= digits && shown.replace(',', ".").parse() != Ok(value)
}
