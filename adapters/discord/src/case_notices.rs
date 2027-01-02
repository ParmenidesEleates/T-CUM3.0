// SPDX-License-Identifier: AGPL-3.0-only
//! Avisos privados de los casos de soporte. Solo dicen que hay algo nuevo. Si no llegan, la marca
//! queda en el bot: nunca se avisa en un canal.
use bot_application::support::Delivery;
use serenity::all::{
    CreateAllowedMentions, CreateMessage, GuildId, Http, InteractionId, Nonce, UserId,
};

use crate::{
    cases::CaseStore, channels::limited, dispatch::Dispatches, info::escape, member_roles,
    moderation::refused, report,
};

#[cfg(test)]
mod tests;

async fn deliver(
    http: &Http,
    (guild, name): (GuildId, &str),
    store: &CaseStore,
    (person, case): (UserId, InteractionId),
    reservation: u32,
) -> Delivery {
    match member_roles::member(http, guild, person).await {
        Ok(Some(_)) => {}
        // Se fue mientras el bot no estaba conectado.
        Ok(None) => return Delivery::Gone,
        Err(error) => {
            report("comprobar a quién avisar", error);
            return Delivery::Failed;
        }
    }
    // Hasta acá no se mandó nada.
    let channel = match limited(person.create_dm_channel(http)).await {
        Ok(channel) => channel.id,
        Err(error) => {
            report("abrir un mensaje directo", error);
            return Delivery::Failed;
        }
    };
    let text = format!(
        "📬 Hay novedades en tu caso de soporte de **{}**.\nPara verlas, usá `/ticket listar` en ese servidor. Con `/ticket avisos` podés apagar estos mensajes.",
        escape(name)
    );
    let message = CreateMessage::new()
        .content(text)
        .allowed_mentions(CreateAllowedMentions::new())
        // Discord descarta un reintento interno, pero no otro aviso del mismo caso. Admite 25 letras.
        .nonce(Nonce::String(format!("{:x}-{reservation:x}", case.get())))
        .enforce_nonce(true);
    if !store.is_reserved(case, reservation).await {
        return Delivery::Failed;
    }
    // Una vez iniciado el envío, una pausa o una baja ya no puede retirarlo de Discord.
    match limited(channel.send_message(http, message)).await {
        // Discord aceptó el mensaje, aunque la respuesta no se entienda.
        Ok(_) | Err(serenity::Error::Json(_)) => Delivery::Sent,
        Err(error) => {
            let refused = refused(&error);
            report("mandar un aviso de soporte", error);
            if refused {
                Delivery::Failed
            } else {
                Delivery::Unsure
            }
        }
    }
}

/// Manda de a uno los avisos pendientes. Cada uno se guarda como reservado antes de salir.
pub async fn tick(
    http: &Http,
    guild: GuildId,
    store: &CaseStore,
    clock: impl Fn() -> i64,
    dispatches: &Dispatches,
) -> Result<(), &'static str> {
    if !store.has_notices().await {
        return Ok(());
    }
    // Sin conexión no se reserva nada. Los que pasan su plazo quedan marcados.
    let name = match limited(http.get_guild(guild)).await {
        Ok(details) => Some(details.name),
        Err(error) => {
            report("consultar el servidor", error);
            None
        }
    };
    let Some(name) = name else {
        return Ok(());
    };
    while let Some(_permit) = dispatches.begin() {
        let at = clock();
        let Some((person, case, reservation)) = store.claim(at).await? else {
            break;
        };
        let delivery = deliver(http, (guild, &name), store, (person, case), reservation).await;
        store.settle(case, reservation, delivery).await?;
    }
    Ok(())
}
