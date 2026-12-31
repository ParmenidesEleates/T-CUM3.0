// SPDX-License-Identifier: AGPL-3.0-only
//! Oleadas de ingresos. Cuenta tiempos, no personas: no recibe identidades y nunca sanciona.
//! Usa la hora que informa la plataforma, así que el reloj local no la afecta.
use std::collections::VecDeque;

#[cfg(test)]
mod tests;

/// Una cuenta creada hace menos tiempo se considera nueva.
pub const YOUNG: i64 = 7 * 86_400_000;
/// Pausa mínima entre dos avisos.
pub const QUIET: i64 = 10 * 60_000;
/// Otra oleada dentro de este plazo se considera repetida.
pub const RELAPSE: i64 = 60 * 60_000;
const HOUR: i64 = 60 * 60_000;
/// Límite de memoria, por encima de cualquier umbral admitido.
const MAX_RECENT: usize = 2000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rules {
    pub enabled: bool,
    /// Ingresos que disparan el aviso.
    pub joins: u16,
    /// Ventana en segundos.
    pub seconds: u16,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: false,
            joins: 10,
            seconds: 60,
        }
    }
}

impl Rules {
    pub fn valid(self) -> bool {
        (3..=500).contains(&self.joins) && (10..=600).contains(&self.seconds)
    }
}

/// Qué tan claro es el indicio. Ninguno prueba un ataque.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Grade {
    /// Muchos ingresos juntos. También ocurre con un evento o una publicación.
    Possible,
    /// Además, la mitad o más son cuentas nuevas.
    Probable,
    /// Volvió a pasar en menos de una hora.
    Repeated,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Signal {
    pub joins: u32,
    pub young: u32,
    pub grade: Grade,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    /// Dentro de la ventana.
    pub joins: u32,
    pub young: u32,
    /// Durante la última hora y las 24 anteriores a ella.
    pub hour: u32,
    pub day: u32,
    /// Ingresos sin hora, que no se pueden ubicar.
    pub undated: u32,
}

/// Tiempos en milisegundos.
#[derive(Default)]
pub struct Detector {
    recent: VecDeque<(i64, bool)>,
    hours: [(i64, u32); 25],
    alerted: Option<i64>,
    undated: u32,
}

impl Detector {
    /// `created` es la creación de la cuenta. Un aviso repetido no se cuenta dos veces.
    pub fn observe(
        &mut self,
        joined: Option<i64>,
        created: Option<i64>,
        rules: Rules,
    ) -> Option<Signal> {
        let Some(joined) = joined.filter(|joined| *joined > 0) else {
            self.undated = self.undated.saturating_add(1);
            return None;
        };
        let young = created.is_some_and(|created| joined.saturating_sub(created) < YOUNG);
        if self.recent.contains(&(joined, young)) {
            return None;
        }
        let place = self.recent.partition_point(|(at, _)| *at <= joined);
        self.recent.insert(place, (joined, young));
        if self.recent.len() > MAX_RECENT {
            self.recent.pop_front();
        }
        self.count_hour(joined);
        let newest = self.recent.back()?.0;
        // Conserva una hora, para reconocer los avisos que se repiten al reconectar.
        while self
            .recent
            .front()
            .is_some_and(|(at, _)| newest - at >= HOUR)
        {
            self.recent.pop_front();
        }
        // Un ingreso atrasado se cuenta, pero no dispara un aviso.
        if !rules.enabled || joined < newest {
            return None;
        }
        let (joins, young) = self.window(newest, rules);
        if joins < u32::from(rules.joins) {
            return None;
        }
        let since = self.alerted.map(|at| newest - at);
        if since.is_some_and(|since| since < QUIET) {
            return None;
        }
        let grade = match since {
            Some(since) if since < RELAPSE => Grade::Repeated,
            _ if young * 2 >= joins => Grade::Probable,
            _ => Grade::Possible,
        };
        self.alerted = Some(newest);
        Some(Signal {
            joins,
            young,
            grade,
        })
    }

    fn count_hour(&mut self, joined: i64) {
        let hour = joined / HOUR;
        let slot = &mut self.hours[(hour % 25) as usize];
        if slot.0 < hour {
            *slot = (hour, 0);
        }
        if slot.0 == hour {
            slot.1 = slot.1.saturating_add(1);
        }
    }

    fn window(&self, now: i64, rules: Rules) -> (u32, u32) {
        let span = i64::from(rules.seconds) * 1000;
        let inside = self
            .recent
            .iter()
            .rev()
            .take_while(|(at, _)| now - at < span);
        inside.fold((0, 0), |(joins, young), (_, new)| {
            (joins + 1, young + u32::from(*new))
        })
    }

    /// Recuentos hasta `now`.
    pub fn counts(&self, now: i64, rules: Rules) -> Counts {
        let (joins, young) = self.window(now, rules);
        let hour = now / HOUR;
        let recent = self.recent.iter().filter(|(at, _)| now - at < HOUR);
        let day = self
            .hours
            .iter()
            .filter(|(at, count)| *count > 0 && (hour - 24..hour).contains(at));
        Counts {
            joins,
            young,
            hour: recent.count() as u32,
            day: day.map(|(_, count)| count).sum(),
            undated: self.undated,
        }
    }
}
