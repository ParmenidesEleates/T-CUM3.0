// SPDX-License-Identifier: AGPL-3.0-only
//! `/invitaciones`: crea y caduca las del bot, resume las demás sin tocarlas y, si la
//! administración lo enciende, cuenta por dónde entra la gente sin anotar a nadie.
use std::{collections::BTreeMap, time::Duration};

use bot_application::invites::{MAX_USES, Snapshot, Uses, is_code};
use serenity::all::{
    ChannelId, CommandInteraction, CommandOptionType, CreateCommandOption, CreateInvite,
    ErrorResponse, GuildId, Http, HttpError, Permissions, RichInvite, StatusCode, Timestamp,
    UserId,
};
use tokio::time::sleep;

use crate::{
    args::{Args, INVALID},
    channels::{INCOMPLETE, limited},
    community_store::{CommunityStore, FAILED},
    moderation::{offered, refused, with_choices},
    report,
    visibility::{HIDDEN, KINDS, View, page, paged},
};

#[cfg(test)]
mod tests;

/// Plazos que se ofrecen, en minutos. Discord admite hasta 7 días.
const TERMS: &[(&str, i32)] = &[
    ("30 minutos", 30),
    ("1 hora", 60),
    ("6 horas", 6 * 60),
    ("12 horas", 12 * 60),
    ("1 día", 24 * 60),
    ("3 días", 3 * 24 * 60),
    ("7 días", 7 * 24 * 60),
];
/// Discord puede tardar en sumar el uso después de avisar el ingreso.
const SETTLE: Duration = if cfg!(test) {
    Duration::from_millis(100)
} else {
    Duration::from_secs(2)
};
const UNKNOWN_INVITE: isize = 10006;
const AUDIT: &str = "Pedido con /invitaciones";

const NOT_ALLOWED: &str = "No hice la acción. Ya no tenés el permiso **Gestionar servidor**.";
const ACTOR_LACKS: &str = "No creé la invitación. En ese canal te hace falta **Crear invitación**.";
const BOT_LACKS: &str =
    "No creé la invitación. En ese canal me hacen falta **Ver canal** y **Crear invitación**.";
const BOT_CANNOT_READ: &str =
    "Me hace falta **Gestionar servidor** para consultar las invitaciones.";
const UNKNOWN: &str =
    "No hay una invitación vigente del bot con ese número. Consultá `/invitaciones listar`.";
const FULL: &str = "No creé la invitación. Ya hay 50 vigentes del bot. Caducá alguna antes.";
const UNSEEN: &str = "No puedo contar orígenes. Falta activar **Server Members Intent** en el portal de Discord, en la aplicación del bot, y reiniciarlo.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, Integer, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let page =
        || CreateCommandOption::new(Integer, "pagina", "Página de la lista.").min_int_value(1);
    vec![
        sub(
            "crear",
            "Creá una invitación con vencimiento y usos limitados.",
        )
        .add_sub_option(
            CreateCommandOption::new(Channel, "canal", "Canal al que lleva.")
                .channel_types(KINDS.to_vec())
                .required(true),
        )
        .add_sub_option(with_choices(
            CreateCommandOption::new(Integer, "vence", "Cuánto dura.").required(true),
            TERMS,
        ))
        .add_sub_option(
            CreateCommandOption::new(Integer, "usos", "Cuántas personas pueden usarla.")
                .min_int_value(1)
                .max_int_value(MAX_USES.into())
                .required(true),
        ),
        sub(
            "listar",
            "Consultá las invitaciones vigentes que creó el bot.",
        )
        .add_sub_option(page()),
        sub("caducar", "Anulá una invitación del bot.")
            .add_sub_option(
                CreateCommandOption::new(Integer, "numero", "Número que muestra la lista.")
                    .min_int_value(1)
                    .required(true),
            )
            .add_sub_option(CreateCommandOption::new(
                Boolean,
                "confirmar",
                "Elegí verdadero para anularla. No se puede deshacer.",
            )),
        sub("resumen", "Consultá totales de invitaciones y de ingresos.").add_sub_option(page()),
        sub(
            "origen",
            "Consultá, encendé o apagá el recuento de ingresos.",
        )
        .add_sub_option(CreateCommandOption::new(
            Boolean,
            "activar",
            "Verdadero para empezar a contar. Falso borra los totales.",
        )),
    ]
}

enum Order {
    Create {
        channel: ChannelId,
        minutes: i64,
        uses: u8,
    },
    List(usize),
    Expire(u32, bool),
    Summary(usize),
    Track(Option<bool>),
}

fn parse(command: &CommandInteraction) -> Option<Order> {
    let (action, mut args) = Args::of(command)?;
    let order = match action {
        "crear" => Order::Create {
            channel: args.channel("canal")?,
            minutes: args.number("vence").filter(|term| offered(TERMS, *term))?,
            uses: u8::try_from(args.number("usos")?)
                .ok()
                .filter(|uses| (1..=MAX_USES).contains(uses))?,
        },
        "listar" => Order::List(page(&mut args)?),
        "caducar" => Order::Expire(
            u32::try_from(args.number("numero")?).ok()?,
            args.flag("confirmar").unwrap_or(false),
        ),
        "resumen" => Order::Summary(page(&mut args)?),
        "origen" => Order::Track(args.flag("activar")),
        _ => return None,
    };
    args.finish()?;
    Some(order)
}

/// La invitación ya no existe.
fn is_gone(error: &serenity::Error) -> bool {
    matches!(error, serenity::Error::Http(HttpError::UnsuccessfulRequest(ErrorResponse {
        status_code, error, ..
    })) if *status_code == StatusCode::NOT_FOUND && error.code == UNKNOWN_INVITE)
}

/// Anula una invitación. `true` si ya no existía.
async fn revoke(http: &Http, code: &str) -> serenity::Result<bool> {
    match limited(http.delete_invite(code, Some(AUDIT))).await {
        // Discord la anuló, aunque la respuesta no se entienda.
        Ok(_) | Err(serenity::Error::Json(_)) => Ok(false),
        Err(error) if is_gone(&error) => Ok(true),
        Err(error) => Err(error),
    }
}

async fn all(http: &Http, guild: GuildId) -> Option<Vec<RichInvite>> {
    limited(http.get_guild_invites(guild))
        .await
        .map_err(|error| report("consultar las invitaciones", error))
        .ok()
}

async fn snapshot(http: &Http, guild: GuildId) -> Option<Snapshot> {
    let uses = |invite: RichInvite| {
        let uses = Uses {
            now: invite.uses,
            max: invite.max_uses.into(),
        };
        (invite.code.to_string(), uses)
    };
    let list = all(http, guild).await?;
    Some(list.into_iter().map(uses).collect())
}

/// Al conectar y al encender el recuento. Lo anterior a un corte no sirve para comparar.
pub async fn baseline(http: &Http, guild: GuildId, store: &CommunityStore) {
    store.tracker().reset();
    if store.read(|book| book.invites.counts()).await.is_none() {
        return;
    }
    let survey = store.tracker().survey();
    if let Some(list) = snapshot(http, guild).await {
        store.tracker().surveyed(survey, list);
    }
}

/// Alguien entró. Solo suma un total. El ingreso se anota antes de la primera espera.
pub fn arrived<'a>(
    http: &'a Http,
    guild: GuildId,
    store: &'a CommunityStore,
) -> impl Future<Output = ()> + Send + 'a {
    let joining = store.joining();
    async move {
        let Some(counts) = store.read(|book| book.invites.counts()).await else {
            return;
        };
        sleep(SETTLE).await;
        let origin = joining.settle(snapshot(http, guild).await);
        // Mientras tanto se pudo apagar o empezar otra cuenta.
        let counted = store.force(|book| {
            let same = book
                .invites
                .counts()
                .is_some_and(|c| c.since == counts.since);
            same && book.invites.count(&origin)
        });
        if let Err(error) = counted.await {
            eprintln!("{error}");
        }
    }
}

pub struct Desk<'a> {
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a CommunityStore,
    /// Discord avisa quién entra.
    pub sees_joins: bool,
    pub now: i64,
}

impl Desk<'_> {
    /// Los permisos pudieron cambiar desde que se envió el comando.
    async fn view(&self) -> Result<View, &'static str> {
        let view = View::new(self.http, self.guild, self.command).await;
        let view = view.ok_or(INCOMPLETE)?;
        if view.manages() {
            Ok(view)
        } else {
            Err(NOT_ALLOWED)
        }
    }

    async fn create(
        &self,
        channel: ChannelId,
        minutes: i64,
        uses: u8,
    ) -> Result<String, &'static str> {
        let _turn = self.store.desk.lock().await;
        let view = self.view().await?;
        let place = view.channel(channel.get()).ok_or(HIDDEN)?;
        if !KINDS.contains(&place.kind) {
            return Err(INVALID);
        }
        if !view.actor_in(place).create_instant_invite() {
            return Err(ACTOR_LACKS);
        }
        let needed = Permissions::VIEW_CHANNEL | Permissions::CREATE_INSTANT_INVITE;
        if !view.bot_in(place).contains(needed) {
            return Err(BOT_LACKS);
        }
        if !self
            .store
            .read(|book| book.invites.has_room(self.now))
            .await
        {
            return Err(FULL);
        }
        let age = minutes * 60;
        let order = CreateInvite::new()
            .max_age(u32::try_from(age).map_err(|_| INVALID)?)
            .max_uses(uses)
            .unique(true)
            .audit_log_reason(AUDIT);
        let invite = match limited(channel.create_invite(self.http, order)).await {
            Ok(invite) => invite,
            Err(error) => {
                let refused = refused(&error);
                report("crear una invitación", error);
                return Err(if refused {
                    "Discord no permitió crear la invitación. Revisá mis permisos en ese canal."
                } else {
                    "No pude confirmar si la invitación se creó. No lo repetí. Revisá **Ajustes del servidor → Invitaciones** antes de probar de nuevo."
                });
            }
        };
        let at = Timestamp::now().unix_timestamp();
        let code = invite.code.to_string();
        let saved = self
            .store
            .change(|book| book.invites.add(code.clone(), channel.get(), at, age, uses))
            .await;
        let (id, reason) = match saved {
            Ok(Ok(id)) => (Some(id), ""),
            Ok(Err(_)) => (None, "No pude anotar la invitación."),
            Err(_) => (None, FAILED),
        };
        let Some(id) = id else {
            eprintln!("{reason}");
            let undone = is_code(&code)
                && match revoke(self.http, &code).await {
                    Ok(_) => true,
                    Err(error) => {
                        report("anular una invitación", error);
                        false
                    }
                };
            return Err(if undone {
                "No pude guardar la invitación en el equipo del bot, así que la anulé. No quedó ninguna."
            } else {
                "No pude guardar la invitación ni confirmar que la anulé. Revisá **Ajustes del servidor → Invitaciones** y borrala ahí."
            });
        };
        Ok(format!(
            "Listo. Creé la invitación `{id}` para <#{channel}>:\nhttps://discord.gg/{code}\nVence <t:{}:R> y admite {uses} {}. Quien tenga el enlace puede entrar.",
            at + age,
            if uses == 1 { "uso" } else { "usos" }
        ))
    }

    async fn list(&self, page: usize) -> Result<String, &'static str> {
        let view = self.view().await?;
        let lines: Vec<_> = self
            .store
            .read(|book| {
                let entries = book.invites.entries().iter();
                let shown = entries.filter(|i| self.now < i.expires && view.sees(i.channel));
                shown
                    .map(|invite| {
                        format!(
                            "`{}` · <#{}> · https://discord.gg/{} · hasta {} usos · vence <t:{}:R>",
                            invite.id, invite.channel, invite.code, invite.max_uses, invite.expires
                        )
                    })
                    .collect()
            })
            .await;
        if lines.is_empty() {
            return Ok("No hay invitaciones vigentes del bot para mostrarte.".into());
        }
        let title =
            "**Invitaciones del bot**\nNo compartas esta lista: cada enlace permite entrar.";
        Ok(paged(title, &lines, page, "/invitaciones listar"))
    }

    async fn expire(&self, id: u32, confirmed: bool) -> Result<String, &'static str> {
        let _turn = self.store.desk.lock().await;
        let view = self.view().await?;
        let invite = self.store.read(|book| book.invites.find(id).cloned()).await;
        // Un canal que no ve, igual que un número que no existe.
        let invite = invite.filter(|invite| self.now < invite.expires);
        let found = invite.and_then(|invite| Some((view.channel(invite.channel)?, invite)));
        let (channel, invite) = found.ok_or(UNKNOWN)?;
        if !confirmed {
            return Ok(format!(
                "No anulé nada. La invitación `{id}` lleva a <#{}> y vence <t:{}:R>. Para anularla, repetí el comando con `confirmar` en verdadero.",
                invite.channel, invite.expires
            ));
        }
        if !view.bot_manages() && !view.bot_in(channel).manage_channels() {
            return Err(
                "No anulé nada. Me hace falta **Gestionar servidor**, o **Gestionar canales** en ese canal.",
            );
        }
        let gone = match revoke(self.http, &invite.code).await {
            Ok(gone) => gone,
            Err(error) => {
                let refused = refused(&error);
                report("anular una invitación", error);
                return Err(if refused {
                    "Discord no permitió anular la invitación. Sigue vigente."
                } else {
                    "No pude confirmar si la invitación se anuló. No lo repetí. Probá de nuevo en un rato o revisá **Ajustes del servidor → Invitaciones**."
                });
            }
        };
        let text = if gone {
            "Esa invitación ya no existía en Discord. La quité de la lista."
        } else {
            "Listo. Anulé la invitación. Ese enlace ya no sirve."
        };
        // Discord ya la anuló. La lista se corrige aunque el disco falle.
        let forgotten = self.store.force(|book| book.invites.remove(id)).await;
        Ok(match forgotten {
            Ok(()) => text.into(),
            Err(error) => format!("{text} {error}"),
        })
    }

    async fn summary(&self, page: usize) -> Result<String, &'static str> {
        let view = self.view().await?;
        if !view.bot_manages() {
            return Err(BOT_CANNOT_READ);
        }
        let list = all(self.http, self.guild).await;
        let list = list.ok_or("No pude consultar las invitaciones. Probá de nuevo en un rato.")?;
        let own = UserId::new(self.command.application_id.get());
        let (entries, counts) = self
            .store
            .read(|book| (book.invites.entries().to_vec(), book.invites.counts()))
            .await;
        // Por canal: registradas, del bot sin registrar y ajenas, con los usos de estas últimas.
        let mut totals: BTreeMap<u64, (u32, u32, u32, u64)> = BTreeMap::new();
        for invite in list.iter().filter(|i| view.sees(i.channel.id.get())) {
            let total = totals.entry(invite.channel.id.get()).or_default();
            if entries.iter().any(|own| own.code == invite.code.as_str()) {
                total.0 += 1;
            } else if invite.inviter.as_ref().is_some_and(|user| user.id == own) {
                total.1 += 1;
            } else {
                total.2 += 1;
                total.3 = total.3.saturating_add(invite.uses);
            }
        }
        let mut lines: Vec<_> = totals
            .iter()
            .map(|(channel, (bot, loose, others, uses))| {
                let mut line = format!("<#{channel}> · del bot: {bot}");
                if *loose > 0 {
                    line.push_str(&format!(" · del bot sin registrar: {loose}"));
                }
                line + &format!(" · de otras cuentas: {others}, con {uses} usos")
            })
            .collect();
        if lines.is_empty() {
            lines.push("No hay invitaciones vigentes en los canales que ves.".into());
        }
        match counts {
            None => lines.push("El recuento de ingresos está apagado.".into()),
            Some(counts) => {
                lines.push(format!("**Ingresos desde** <t:{}:f>", counts.since));
                let own = entries
                    .iter()
                    .filter(|i| i.joins > 0 && view.sees(i.channel));
                lines.extend(own.map(|i| format!("Invitación `{}`: {}", i.id, i.joins)));
                lines.push(format!(
                    "En todo el servidor:\nCon otras invitaciones: {}\nSin origen conocido: {}",
                    counts.others, counts.unknown
                ));
            }
        }
        let title = "**Resumen de invitaciones**\nSolo canales que podés ver. Las de otras cuentas no se pueden borrar desde acá.";
        Ok(paged(title, &lines, page, "/invitaciones resumen"))
    }

    async fn track(&self, wanted: Option<bool>) -> Result<String, &'static str> {
        let current = self.store.read(|book| book.invites.counts()).await;
        let Some(on) = wanted else {
            return Ok(match current {
                None => "El recuento de ingresos está apagado. Al encenderlo guardo solo totales, nunca quién usó cada invitación.".into(),
                Some(counts) => format!(
                    "El recuento de ingresos está encendido desde <t:{}:f>. Consultá los totales con `/invitaciones resumen`.{}",
                    counts.since,
                    if self.sees_joins { "" } else { "\n⚠️ Ahora no cuenta. Falta activar **Server Members Intent**." }
                ),
            });
        };
        let _turn = self.store.desk.lock().await;
        let view = self.view().await?;
        if on {
            if !self.sees_joins {
                return Err(UNSEEN);
            }
            if !view.bot_manages() {
                return Err(BOT_CANNOT_READ);
            }
        }
        let since = on.then_some(self.now);
        self.store.change(|book| book.invites.track(since)).await?;
        if !on {
            self.store.tracker().reset();
            return Ok("Listo. Apagué el recuento y borré los totales.".into());
        }
        // Encenderlo de nuevo no descarta la comparación en curso.
        if current.is_none() {
            baseline(self.http, self.guild, self.store).await;
        }
        Ok("Listo. Cuento los ingresos por invitación. Guardo solo totales, nunca quién usó cada una. Si dos personas entran a la vez o falta un dato, anoto un origen desconocido.".into())
    }

    pub async fn run(&self) -> String {
        let result = match parse(self.command) {
            None => Err(INVALID),
            Some(Order::Create {
                channel,
                minutes,
                uses,
            }) => self.create(channel, minutes, uses).await,
            Some(Order::List(page)) => self.list(page).await,
            Some(Order::Expire(id, confirmed)) => self.expire(id, confirmed).await,
            Some(Order::Summary(page)) => self.summary(page).await,
            Some(Order::Track(wanted)) => self.track(wanted).await,
        };
        result.unwrap_or_else(Into::into)
    }
}
