// SPDX-License-Identifier: AGPL-3.0-only
//! Texto, imagen, botón y canal de la bienvenida y la despedida, y su vista previa. La activación
//! sigue en `configure`.
use serenity::all::{
    ChannelId, ChannelType, CommandInteraction, CommandOptionType, CreateActionRow,
    CreateCommandOption, CreateEmbed, GuildId, Http,
};
use url::Url;

use crate::{
    args::{Args, INVALID},
    configure::{self, FAREWELL, MAX_TEXT, Server, WELCOME},
    directory,
    members::{render, with_count},
    settings::{Notice, Settings, Store},
    visibility::units,
};

#[cfg(test)]
mod tests;

/// Personas que hay en el servidor.
pub const COUNT: &str = "{cantidad}";
const MARKERS: [&str; 3] = ["persona", "servidor", "cantidad"];
/// Largo de una dirección. Entra en un renglón de cualquier respuesta.
const MAX_ADDRESS: usize = 300;
const CHANNELS: [ChannelType; 2] = [ChannelType::Text, ChannelType::News];
/// Datos ficticios de la vista previa.
const SAMPLE_COUNT: u64 = 128;
const SAMPLE_SERVER: &str = "Servidor de ejemplo";

const BAD_ADDRESS: &str = "No cambié nada. Usá una dirección completa que empiece con https://, sin usuario ni contraseña y de hasta 300 caracteres.";
const INACTIVE: &str = "No cambié nada. Esta función está desactivada. Primero usá `activar`.";
pub const NO_EMBED: &str = "No cambié nada. En ese canal me hace falta **Insertar enlaces** para que se vea la imagen. También **Ver canal** y **Enviar mensajes**.";
const NO_GUIDE: &str = "No cambié nada. El directorio no está disponible en esta instalación, así que el botón no mostraría nada.";

/// Dirección que se puede publicar. El bot nunca la abre.
pub fn web_address(text: &str) -> Result<String, &'static str> {
    let url = Url::parse(text.trim()).map_err(|_| BAD_ADDRESS)?;
    let plain = url.username().is_empty() && url.password().is_none();
    let secure = url.scheme() == "https" && url.has_host();
    let address = url.to_string();
    (plain && secure && units(&address) <= MAX_ADDRESS)
        .then_some(address)
        .ok_or(BAD_ADDRESS)
}

/// Subcomandos que se suman a los de `configure`.
pub fn options(command: &str) -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Channel, String, SubCommand};
    let sub = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let mut options = vec![
        sub(
            "probar",
            "Mirá en privado cómo queda, con datos de ejemplo.",
        ),
        sub("plantilla", "Consultá o cambiá el texto del mensaje.")
            .add_sub_option(
                CreateCommandOption::new(
                    String,
                    "texto",
                    "Podés usar {persona}, {servidor}, {cantidad} y \\n para saltar de línea.",
                )
                .max_length(MAX_TEXT),
            )
            .add_sub_option(CreateCommandOption::new(
                Boolean,
                "original",
                "Elegí verdadero para volver al texto original.",
            )),
    ];
    if command == "bienvenida" {
        options.extend([
            sub("imagen", "Agregá o quitá una imagen.")
                .add_sub_option(
                    CreateCommandOption::new(
                        String,
                        "url",
                        "Dirección de la imagen. Tiene que empezar con https.",
                    )
                    .max_length(300),
                )
                .add_sub_option(CreateCommandOption::new(
                    Boolean,
                    "quitar",
                    "Elegí verdadero para dejar de mostrarla.",
                )),
            sub(
                "guia",
                "Agregá o quitá un botón que abre el directorio en privado.",
            )
            .add_sub_option(
                CreateCommandOption::new(
                    Boolean,
                    "activar",
                    "Verdadero para mostrar el botón, falso para quitarlo.",
                )
                .required(true),
            ),
            sub("canal", "Cambiá dónde se publica y conservá lo demás.").add_sub_option(
                CreateCommandOption::new(Channel, "canal", "Dónde publicar el mensaje.")
                    .channel_types(CHANNELS.to_vec())
                    .required(true),
            ),
        ]);
    }
    options
}

/// Este módulo atiende el pedido.
pub fn handles(command: &CommandInteraction) -> bool {
    matches!(command.data.name.as_str(), "bienvenida" | "despedida")
        && Args::of(command).is_some_and(|(action, _)| {
            matches!(action, "probar" | "plantilla" | "imagen" | "guia" | "canal")
        })
}

enum Order {
    Preview,
    Show,
    Text(String),
    Image(Option<String>),
    Guide(bool),
    Move(ChannelId),
}

/// Explica el primer marcador que no existe. Una llave suelta es texto.
fn check_markers(text: &str) -> Result<(), String> {
    for (at, _) in text.match_indices('{') {
        let rest = &text[at + 1..];
        let Some(end) = rest.find(['{', '}', '\n']) else {
            continue;
        };
        if !rest[end..].starts_with('}') || MARKERS.contains(&&rest[..end]) {
            continue;
        }
        let name: String = rest[..end].chars().take(30).collect();
        return Err(format!(
            "No cambié nada. No conozco `{{{}}}`. Podés usar `{{persona}}`, `{{servidor}}` y `{{cantidad}}`, en minúsculas y sin espacios.",
            name.replace('`', "")
        ));
    }
    Ok(())
}

fn parse(command: &CommandInteraction) -> Result<Order, String> {
    let (action, mut args) = Args::of(command).ok_or(INVALID)?;
    let welcome = command.data.name == "bienvenida";
    let order = match action {
        "probar" => Order::Preview,
        "plantilla" => match (args.text("texto"), args.flag("original")) {
            (None, None | Some(false)) => Order::Show,
            (None, Some(true)) => Order::Text(original(welcome).into()),
            (Some(text), None | Some(false)) => {
                let text = configure::text(text).ok_or(INVALID)?;
                check_markers(&text)?;
                Order::Text(text)
            }
            (Some(_), Some(true)) => {
                return Err(
                    "No cambié nada. Elegí un texto nuevo o el original, no los dos.".into(),
                );
            }
        },
        "imagen" if welcome => match (args.text("url"), args.flag("quitar")) {
            (Some(url), None | Some(false)) => Order::Image(Some(web_address(url)?)),
            (None, Some(true)) => Order::Image(None),
            _ => {
                return Err(
                    "No cambié nada. Indicá una dirección o elegí quitar la imagen.".into(),
                );
            }
        },
        "guia" if welcome => Order::Guide(args.flag("activar").ok_or(INVALID)?),
        "canal" if welcome => {
            let channel = args.channel("canal").ok_or(INVALID)?;
            let kind = command.data.resolved.channels.get(&channel);
            if !kind.is_some_and(|found| CHANNELS.contains(&found.kind)) {
                return Err(INVALID.into());
            }
            Order::Move(channel)
        }
        _ => return Err(INVALID.into()),
    };
    args.finish().ok_or(INVALID)?;
    Ok(order)
}

const fn original(welcome: bool) -> &'static str {
    if welcome { WELCOME } else { FAREWELL }
}

fn notice(settings: &Settings, welcome: bool) -> Option<&Notice> {
    if welcome {
        settings.welcome.as_ref()
    } else {
        settings.farewell.as_ref()
    }
}

/// Respuesta privada. Solo la vista previa lleva imagen o botón.
#[derive(Default)]
pub struct Shown {
    pub text: String,
    pub embed: Option<CreateEmbed>,
    pub button: Option<CreateActionRow>,
}

impl From<String> for Shown {
    fn from(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

pub fn embed(notice: &Notice) -> Option<CreateEmbed> {
    let url = notice.image.as_deref()?;
    Some(CreateEmbed::new().image(url))
}

/// No usa la red, no publica y no nombra a nadie real.
fn preview(saved: Option<&Notice>, welcome: bool) -> Shown {
    let initial;
    let (notice, state) = match saved {
        Some(notice) => (notice, String::new()),
        None => {
            initial = Notice::new(ChannelId::new(1), original(welcome).into());
            (
                &initial,
                "\nEsta función está desactivada. Te muestro el texto original.".into(),
            )
        }
    };
    let person = if welcome {
        "@Persona de ejemplo"
    } else {
        "**Persona de ejemplo**"
    };
    let text = with_count(notice, Some(SAMPLE_COUNT));
    let text = render(&text, person, SAMPLE_SERVER);
    Shown {
        text: format!("**Vista previa con datos de ejemplo. No publiqué nada.**{state}\n{text}"),
        embed: embed(notice),
        button: notice.guide.then(directory::button),
    }
}

/// `guide` indica que el directorio está disponible. `warning` explica por qué no actuaría.
pub async fn run(
    http: &Http,
    command: &CommandInteraction,
    guild: GuildId,
    store: &Store,
    guide: bool,
    warning: &str,
) -> serenity::Result<Shown> {
    let order = match parse(command) {
        Ok(order) => order,
        Err(reason) => return Ok(reason.into()),
    };
    let welcome = command.data.name == "bienvenida";
    let settings = store.get().await;
    let saved = notice(&settings, welcome);
    if matches!(order, Order::Preview) {
        return Ok(preview(saved, welcome));
    }
    let Some(saved) = saved else {
        return Ok(match order {
            Order::Show => format!(
                "Esta función está desactivada. El texto original es:\n{}",
                original(welcome)
            ),
            _ => INACTIVE.into(),
        }
        .into());
    };
    // El permiso se comprueba en el canal donde va a quedar y con lo que va a mostrar.
    let place = match &order {
        Order::Move(channel) => Some((*channel, saved.image.is_some())),
        Order::Image(Some(_)) => Some((saved.channel, true)),
        _ => None,
    };
    if let Some((channel, embeds)) = place {
        let server = Server::load(http, guild, command).await?;
        if !server.can_post(http, channel, embeds).await? {
            return Ok(if embeds {
                NO_EMBED.to_owned()
            } else {
                configure::cannot_write(channel)
            }
            .into());
        }
    }
    let answer = match &order {
        Order::Show | Order::Preview => {
            return Ok(format!(
                "**Texto actual**\n{}\nPara cambiarlo usá `texto`. Con `original` volvés al del principio.",
                saved.text
            )
            .into());
        }
        Order::Guide(true) if !guide => return Ok(NO_GUIDE.to_owned().into()),
        Order::Text(_) => "Listo. Cambié el texto.".to_owned(),
        Order::Image(Some(_)) => {
            "Listo. El mensaje va a llevar esa imagen. La muestra Discord y el bot no la descarga."
                .into()
        }
        Order::Image(None) => "Listo. El mensaje ya no lleva imagen.".into(),
        Order::Guide(true) => {
            "Listo. El mensaje va a tener un botón que abre el directorio en privado. Cargalo con `/directorio`.".into()
        }
        Order::Guide(false) => {
            "Listo. Los mensajes nuevos ya no llevan el botón. Los publicados lo conservan.".into()
        }
        Order::Move(channel) => format!("Listo. Voy a publicar en <#{channel}>."),
    };
    // Otra persona pudo cambiar o desactivar la función durante las consultas.
    let (mut active, before) = (false, saved.clone());
    let depends = place.is_some();
    let changed = store.change(|settings| {
        let slot = if welcome {
            &mut settings.welcome
        } else {
            &mut settings.farewell
        };
        // Lo comprobado vale para el canal y la imagen que se consultaron.
        let current = slot.as_ref().is_some_and(|now| {
            !depends || (now.channel == before.channel && now.image == before.image)
        });
        if !current {
            return;
        }
        active = true;
        *slot = slot.take().map(|mut notice| {
            match order {
                Order::Text(text) => notice = notice.with_text(text),
                Order::Image(image) => notice.image = image,
                Order::Guide(guide) => notice.guide = guide,
                Order::Move(channel) => notice.channel = channel,
                Order::Show | Order::Preview => {}
            }
            notice
        });
    });
    Ok(match changed.await {
        Err(error) => error.into(),
        Ok(()) if !active => {
            "No cambié nada. Otra persona modificó esta función recién. Consultá `/ajustes`.".into()
        }
        Ok(()) => format!(
            "{answer} Miralo con `/{} probar`.{warning}",
            command.data.name
        ),
    }
    .into())
}
