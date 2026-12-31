// SPDX-License-Identifier: AGPL-3.0-only
//! Textos de `/diagnostico servidor`, `latencia` y `almacenamiento`. Sin rutas, claves ni
//! datos de personas.
use std::time::Duration;

use bot_application::{access::MAX_GRANTS, schedule::MAX_PENDING};
use serenity::all::{CommandInteraction, GuildId, Http, Timestamp};
use tokio::time::{Instant, timeout};

use crate::{
    diagnostic_checks::{Instance, ServerFinding},
    diagnostics::{join, mention, names},
    report,
};

#[cfg(test)]
mod tests;

const LIMIT: Duration = Duration::from_secs(5);
/// Por encima de esto, las respuestas se notan lentas.
const SLOW: u128 = 1000;

pub fn server(finding: &ServerFinding) -> String {
    let Some(bot) = &finding.bot else {
        return "**No pude consultar los permisos del bot.** Sin verificar no significa denegado. Probá de nuevo.".into();
    };
    let mut text = if bot.granted.administrator() {
        "**El bot tiene Administrador y no lo necesita.** Podés quitárselo y darle solo los permisos que use.".to_owned()
    } else if bot.lacking.is_empty() {
        "**El bot tiene todos los permisos que usan sus funciones.**".into()
    } else {
        let mut text = String::from("**Al rol del bot le faltan permisos**");
        for (permission, features) in &bot.lacking {
            let features: Vec<_> = features.iter().copied().map(mention).collect();
            text.push_str(&format!(
                "\n- {} · afecta a {}",
                join(&names(*permission)),
                join(&features)
            ));
        }
        text.push_str("\nSolo hace falta si usás esas funciones.");
        text
    };
    let (below, total) = (bot.below, finding.roles);
    text.push_str(&format!(
        "\nJerarquía: el rol del bot está por encima de {below} de {total} roles. Solo puede repartir esos."
    ));
    text.push_str("\nUn canal puede cambiar estos permisos. Revisalo con `/diagnostico canal`.");
    text
}

/// `waited` es lo que tardó el pedido en llegar, según el reloj del equipo.
pub async fn latency(http: &Http, guild: GuildId, waited: i64) -> String {
    let started = Instant::now();
    let answer = timeout(LIMIT, http.get_guild(guild)).await;
    let elapsed = started.elapsed().as_millis();
    let api = match answer {
        Ok(Ok(_)) => Some(elapsed),
        Ok(Err(error)) => {
            report("medir la latencia", error);
            None
        }
        Err(_) => None,
    };
    describe_latency(api, waited)
}

/// Milisegundos entre la creación del pedido y su llegada.
pub fn waited(command: &CommandInteraction, received: i64) -> i64 {
    received - millis(command.id.created_at())
}

/// Milisegundos Unix. Fuera de rango, un valor que se informa como hora incorrecta.
pub fn millis(time: Timestamp) -> i64 {
    i64::try_from(time.unix_timestamp_nanos() / 1_000_000).unwrap_or(0)
}

fn describe_latency(api: Option<u128>, waited: i64) -> String {
    let title = match api {
        None => "**Discord no respondió a la consulta.** Probá de nuevo en un momento.",
        Some(elapsed) if elapsed > SLOW => "**La conexión con Discord está lenta.**",
        Some(_) => "**La conexión con Discord responde bien.**",
    };
    let mut text = title.to_owned();
    if let Some(elapsed) = api {
        text.push_str(&format!("\nIda y vuelta de una consulta: {elapsed} ms"));
    }
    // Una diferencia así no puede ser demora. Discord habría anulado el pedido.
    if (0..=3000).contains(&waited) {
        text.push_str(&format!("\nLlegada de tu comando: {waited} ms"));
    } else {
        text.push_str(
            "\nLlegada de tu comando: sin datos. La hora del equipo del bot parece incorrecta. Corregila para que los avisos salgan a tiempo.",
        );
    }
    text.push_str("\nEs una sola medición. Puede variar en la siguiente.");
    text
}

pub async fn storage(instance: &Instance<'_>) -> String {
    let settings = instance.store.get().await;
    let state = |ready: bool| if ready { "disponible" } else { "no disponible" };
    let saves = instance.store.can_save();
    let ready = saves
        && instance.birthdays
        && instance.cases
        && instance.history
        && instance.grants.is_some();
    let title = if ready {
        "**El almacenamiento está disponible.**"
    } else {
        "**Falta una parte del almacenamiento.**"
    };
    let grants = match instance.grants {
        Some(count) => format!("disponible, {count} de {MAX_GRANTS}"),
        None => state(false).into(),
    };
    let mut text = format!(
        "{title}\nAjustes y agenda: {}\nAvisos pendientes: {} de {MAX_PENDING}\nCumpleaños: {}\nSoporte: {}\nHistorial de moderación: {}\nAccesos concedidos: {grants}",
        state(saves),
        settings.reminders.entries().len(),
        state(instance.birthdays),
        state(instance.cases),
        state(instance.history),
    );
    if !saves {
        text.push_str(&format!("\n{}", crate::settings::UNSAVED));
    } else if !ready {
        text.push_str("\nPara lo que falta hace falta la clave de datos con la que se creó. La ventana o el registro del bot indica el motivo.");
    }
    text.push_str(
        "\n**Sin verificar**\n- el espacio libre y si se puede escribir ahora. No hice una prueba para no tocar tus archivos.",
    );
    text
}
