// SPDX-License-Identifier: AGPL-3.0-only
//! `/formulario`: postulaciones y solicitudes. Quien responde ve antes qué rol lo va a leer, y las
//! respuestas solo las lee quien tiene ese rol en el momento de pedirlas.
use bot_application::{
    FormAction,
    forms::{
        Error, Field, Form, Forms, MAX_ABOUT, MAX_ANSWER, MAX_DAYS, MAX_FIELDS, MAX_FORMS,
        MAX_NAME, MAX_REPLIES, Stage,
    },
};
use ring::rand::{SecureRandom, SystemRandom};
use serenity::all::{
    ActionRowComponent, ButtonStyle, CommandInteraction, CommandOptionType, ComponentInteraction,
    ComponentInteractionDataKind, CreateActionRow, CreateAllowedMentions, CreateButton,
    CreateCommandOption, CreateEmbed, CreateInputText, CreateInteractionResponse, CreateMessage,
    CreateModal, GuildId, Http, InputTextStyle, ModalInteraction, Nonce,
};

use crate::{
    args::{Args, INVALID},
    attendance,
    attention_store::AttentionStore,
    channels::limited,
    info::escape,
    moderation::refused,
    notices::Shown,
    report,
    tickets::quote,
    visibility::View,
};

#[cfg(test)]
mod tests;

const PREFIX: &str = "fo";
const ANSWERS: [&str; MAX_FIELDS] = [
    "respuesta1",
    "respuesta2",
    "respuesta3",
    "respuesta4",
    "respuesta5",
];
/// Un texto más largo se escribe en varios renglones.
const SHORT: u16 = 100;
/// Igual para un formulario inexistente y para uno que la persona no puede leer.
const UNREADABLE: &str = "No hay un formulario con ese nombre que puedas leer. Las respuestas solo las ve quien tiene el rol que las recibe.";
const CHANGED: &str = "Ese formulario cambió desde que lo viste, así que no guardé nada. Volvé a mirarlo con `/formulario enviar` o esperá a que lo publiquen de nuevo.";

pub fn options() -> Vec<CreateCommandOption> {
    use CommandOptionType::{Boolean, Integer, Role, String as Text, SubCommand};
    let action = |name: &str, text: &str| CreateCommandOption::new(SubCommand, name, text);
    let name = |option: &str, text: &str| {
        CreateCommandOption::new(Text, option, text).max_length(MAX_NAME as u16)
    };
    let form = || name("formulario", "Nombre del formulario.").required(true);
    let number = |option: &str, text: &str, max: u64| {
        CreateCommandOption::new(Integer, option, text)
            .min_int_value(1)
            .max_int_value(max)
    };
    let flag = |option: &str, text: &str| CreateCommandOption::new(Boolean, option, text);
    let mut send = action(
        "enviar",
        "Mirá un formulario, respondelo o retirá tu respuesta.",
    )
    .add_sub_option(name(
        "formulario",
        "Nombre. Si no escribís, te muestro los abiertos.",
    ))
    .add_sub_option(
        CreateCommandOption::new(
            Text,
            "revision",
            "Código que aparece al mirar el formulario. Hace falta para responder.",
        )
        .max_length(31),
    );
    for option in ANSWERS {
        let answer = CreateCommandOption::new(Text, option, "Lo que respondés a ese campo.");
        send = send.add_sub_option(answer.max_length(MAX_ANSWER));
    }
    vec![
        action(
            "crear",
            "Gestión: empezá un formulario y elegí quién lo lee.",
        )
        .add_sub_option(name("nombre", "Nombre, que también es el título.").required(true))
        .add_sub_option(
            CreateCommandOption::new(Text, "descripcion", "Para qué es y qué pasa después.")
                .max_length(MAX_ABOUT as u16)
                .required(true),
        )
        .add_sub_option(
            CreateCommandOption::new(
                Role,
                "rol",
                "Único rol que lee las respuestas. Después no se puede cambiar.",
            )
            .required(true),
        )
        .add_sub_option(
            number(
                "dias",
                "Días que se guarda cada respuesta.",
                MAX_DAYS as u64,
            )
            .required(true),
        ),
        action("campo", "Gestión: agregá, cambiá o quitá un campo.")
            .add_sub_option(form())
            .add_sub_option(
                name("nombre", "Qué preguntás. No pidas contraseñas ni tokens.").required(true),
            )
            .add_sub_option(number(
                "largo",
                "Máximo de la respuesta. Si no elegís, 200.",
                u64::from(MAX_ANSWER),
            ))
            .add_sub_option(flag("obligatorio", "Si no elegís, sí."))
            .add_sub_option(flag("quitar", "True para quitar ese campo.")),
        action(
            "publicar",
            "Gestión: abrí el formulario y poné el botón en este canal.",
        )
        .add_sub_option(form()),
        send.add_sub_option(flag(
            "quitar",
            "True para borrar la respuesta que enviaste.",
        )),
        action("respuestas", "Leé las respuestas que recibe tu rol.")
            .add_sub_option(name(
                "formulario",
                "Nombre. Si no escribís, te muestro los que podés leer.",
            ))
            .add_sub_option(number("pagina", "Número de respuesta.", MAX_REPLIES as u64)),
        action("cerrar", "Gestión: dejá de recibir respuestas.").add_sub_option(form()),
        action(
            "borrar",
            "Gestión: borrá el formulario con todas sus respuestas.",
        )
        .add_sub_option(form())
        .add_sub_option(
            flag(
                "confirmar",
                "Elegí True para borrarlo. No se puede deshacer.",
            )
            .required(true),
        ),
    ]
}

/// Responder y leer lo que recibe un rol no exigen gestionar el servidor.
pub fn action(command: &CommandInteraction) -> FormAction {
    match command.data.options.as_slice() {
        [] => FormAction::Use,
        [action] if matches!(action.name.as_str(), "enviar" | "respuestas") => FormAction::Use,
        _ => FormAction::Manage,
    }
}

fn explain(error: Error) -> String {
    match error {
        Error::NotFound => "No hay un formulario con ese nombre, o ya se borró. No cambié nada.".into(),
        Error::Taken => "Ya hay un formulario con ese nombre. Elegí otro o borrá el anterior.".into(),
        Error::Full => format!(
            "Llegaste al máximo: {MAX_FORMS} formularios, {MAX_FIELDS} campos y {MAX_REPLIES} respuestas por formulario. No guardé nada."
        ),
        Error::InvalidName => format!("Elegí un nombre visible de hasta {MAX_NAME} unidades UTF-16."),
        Error::InvalidAbout => format!("Escribí una descripción de hasta {MAX_ABOUT} unidades UTF-16."),
        Error::InvalidTerm => format!("Elegí un plazo de 1 a {MAX_DAYS} días."),
        Error::InvalidLength => format!("Elegí un largo de 1 a {MAX_ANSWER}."),
        Error::Secret => "No agrego campos que pidan contraseñas, claves, tokens o códigos de acceso. Nadie debería escribirlos acá.".into(),
        Error::NoFields => "Agregá al menos un campo con `/formulario campo` antes de publicarlo.".into(),
        Error::HasReplies => "Ya tiene respuestas, y cambiar las preguntas les cambiaría el sentido. Creá otro formulario.".into(),
        Error::Draft => "Ese formulario todavía no está publicado. No guardé nada.".into(),
        Error::Closed => "Ese formulario está cerrado y no recibe respuestas. No cambié nada.".into(),
        Error::Stale => CHANGED.into(),
        Error::Missing(index) => format!("Falta responder el campo {}. No guardé nada.", index + 1),
        Error::TooLong(index) => format!(
            "La respuesta del campo {} es muy larga. Muchos emojis ocupan dos o más lugares. No guardé nada.",
            index + 1
        ),
        Error::Clock | Error::Corrupt => INVALID.into(),
    }
}

fn readers(form: &Form) -> String {
    format!(
        "🔒 Lo que respondas lo lee solo quien tenga el rol <@&{}>. También puede acceder quien controla el equipo del bot. Se borra a los {} días.",
        form.role, form.days
    )
}

fn field_line(index: usize, field: &Field) -> String {
    format!(
        "{}. {} · {} · hasta {}",
        index + 1,
        escape(&field.name),
        if field.required {
            "obligatorio"
        } else {
            "opcional"
        },
        field.max
    )
}

/// Definición de un formulario, sin sus respuestas.
fn sheet(form: &Form) -> CreateEmbed {
    let mut text = quote(&form.about);
    for (index, field) in form.fields.iter().enumerate() {
        text.push_str(&format!("\n{}", field_line(index, field)));
    }
    CreateEmbed::new()
        .title(escape(&form.name))
        .description(text)
}

fn state(stage: Stage) -> &'static str {
    match stage {
        Stage::Draft => "sin publicar",
        Stage::Open => "abierto",
        Stage::Closed => "cerrado",
    }
}

fn names<'a>(forms: impl Iterator<Item = &'a Form>) -> String {
    let names: Vec<_> = forms
        .map(|form| format!("- {}", escape(&form.name)))
        .collect();
    names.join("\n")
}

fn button(form: &Form) -> CreateActionRow {
    CreateActionRow::Buttons(vec![
        CreateButton::new(format!("{PREFIX}:{}:{}", form.id, form.version))
            .label("Responder")
            .style(ButtonStyle::Primary),
    ])
}

fn seen(id: &str) -> Option<(u64, u32)> {
    let mut parts = id.split(':');
    let (prefix, id, version) = (parts.next()?, parts.next()?, parts.next()?);
    if prefix != PREFIX || parts.next().is_some() {
        return None;
    }
    Some((id.parse().ok()?, version.parse().ok()?))
}

/// Formulario y versión que nombra el botón.
pub fn pressed(button: &ComponentInteraction) -> Option<(u64, u32)> {
    matches!(button.data.kind, ComponentInteractionDataKind::Button)
        .then(|| seen(&button.data.custom_id))?
}

/// Ventana para responder. Hay que mandarla enseguida, sin consultas a Discord.
pub fn window(
    store: &AttentionStore,
    (id, version): (u64, u32),
) -> Result<CreateInteractionResponse, String> {
    let found = store.definition(id);
    let form = found.ok_or_else(|| explain(Error::NotFound))?;
    match form.stage {
        Stage::Closed => return Err(explain(Error::Closed)),
        _ if form.version != version => return Err(CHANGED.into()),
        Stage::Draft => return Err(explain(Error::Draft)),
        Stage::Open => {}
    }
    let input = |(index, field): (usize, &Field)| {
        let style = if field.max > SHORT {
            InputTextStyle::Paragraph
        } else {
            InputTextStyle::Short
        };
        let input = CreateInputText::new(style, &field.name, index.to_string())
            .max_length(field.max)
            .required(field.required);
        CreateActionRow::InputText(input)
    };
    let modal = CreateModal::new(format!("{PREFIX}:{id}:{version}"), &form.name)
        .components(form.fields.iter().enumerate().map(input).collect());
    Ok(CreateInteractionResponse::Modal(modal))
}

/// Lo que llega de una ventana. `None` si no es de un formulario o está incompleto.
pub fn submitted(modal: &ModalInteraction) -> Option<((u64, u32), Vec<String>)> {
    let seen = seen(&modal.data.custom_id)?;
    let mut answers = Vec::new();
    for (index, row) in modal.data.components.iter().enumerate() {
        let [ActionRowComponent::InputText(input)] = row.components.as_slice() else {
            return None;
        };
        if input.custom_id != index.to_string() {
            return None;
        }
        answers.push(input.value.clone().unwrap_or_default());
    }
    Some((seen, answers))
}

/// Guarda la respuesta de una persona. Otra suya queda reemplazada.
pub async fn submit(
    store: &AttentionStore,
    seen: (u64, u32),
    person: u64,
    answers: Vec<String>,
    now: i64,
    (departures, event): (&attendance::Departures, serenity::all::InteractionId),
) -> String {
    let saved = store.change(|book| {
        if !departures.allows(person.into(), event) {
            return Err(Error::Stale);
        }
        book.forms.submit(seen, person, &answers, now)
    });
    match saved.await {
        Err(error) => error.into(),
        Ok(Err(error)) => explain(error),
        Ok(Ok(replaced)) => format!(
            "{} Podés reemplazarla respondiendo otra vez, o retirarla con `/formulario enviar` y `quitar`.",
            if replaced {
                "Reemplacé tu respuesta anterior."
            } else {
                "Guardé tu respuesta."
            }
        ),
    }
}

/// Todo lo que necesita una orden.
pub struct Desk<'a> {
    pub departures: &'a attendance::Departures,
    pub http: &'a Http,
    pub command: &'a CommandInteraction,
    pub guild: GuildId,
    pub store: &'a AttentionStore,
    pub now: i64,
}

impl Desk<'_> {
    pub async fn run(&self) -> Shown {
        if action(self.command) == FormAction::Manage
            && let Err(text) =
                attendance::manages(self.http, self.guild, self.command.user.id).await
        {
            return text.to_owned().into();
        }
        let Some((action, args)) = Args::of(self.command) else {
            return INVALID.to_owned().into();
        };
        let done = match action {
            "crear" => self.create(args).await,
            "campo" => self.field(args).await,
            "publicar" => self.publish(args).await.map(Into::into),
            "enviar" => self.send(args).await,
            "respuestas" => self.replies(args).await,
            "cerrar" => self.close(args).map(Into::into),
            "borrar" => self.delete(args).map(Into::into),
            _ => None,
        };
        done.unwrap_or_else(|| INVALID.to_owned().into())
    }

    fn edit<T>(&self, edit: impl FnOnce(&mut Forms) -> Result<T, Error>) -> Result<T, String> {
        match self.store.change_now(|book| {
            if !self
                .departures
                .allows(self.command.user.id, self.command.id)
            {
                return Err(Error::Stale);
            }
            edit(&mut book.forms)
        }) {
            Ok(result) => result.map_err(explain),
            Err(error) => Err(error.into()),
        }
    }

    /// Cómo quedó, después de un cambio.
    async fn sheet_of(&self, name: &str, text: &str) -> Shown {
        let form = self.store.read(|book| book.forms.named(name).cloned());
        match form.await {
            Some(form) => Shown {
                text: format!("{text}\n{}", readers(&form)),
                embed: Some(sheet(&form)),
                button: None,
            },
            None => text.to_owned().into(),
        }
    }

    async fn create(&self, mut args: Args<'_>) -> Option<Shown> {
        let (name, about) = (args.text("nombre")?, args.text("descripcion")?);
        let (role, days) = (args.role("rol")?, args.number("dias")?);
        args.finish()?;
        if role.get() == self.guild.get() {
            return Some("Elegí un rol con menos personas. Con `@everyone`, cualquiera leería las respuestas.".to_owned().into());
        }
        let mut bytes = [0; 8];
        if SystemRandom::new().fill(&mut bytes).is_err() {
            return Some(crate::community::NO_RANDOM.to_owned().into());
        }
        let id = u64::from_le_bytes(bytes);
        let edit = self.edit(|forms| forms.create(id, name, about, role.get(), days));
        Some(match edit {
            Ok(()) => {
                self.sheet_of(name, "Creé el formulario. Agregale campos con `/formulario campo` y después publicalo.")
                    .await
            }
            Err(text) => text.into(),
        })
    }

    async fn field(&self, mut args: Args<'_>) -> Option<Shown> {
        let (form, name) = (args.text("formulario")?, args.text("nombre")?);
        let (max, required) = (args.number("largo"), args.flag("obligatorio"));
        let drop = args.flag("quitar").unwrap_or(false);
        args.finish()?;
        if drop && (max.is_some() || required.is_some()) {
            return None;
        }
        let field = Field {
            name: name.into(),
            max: u16::try_from(max.unwrap_or(200)).ok()?,
            required: required.unwrap_or(true),
        };
        let now = self.now;
        let edited = self.edit(|forms| {
            if drop {
                forms.drop_field(form, name, now)
            } else {
                forms.set_field(form, field, now)
            }
        });
        Some(match edited {
            Ok(()) => {
                self.sheet_of(form, "Listo. Para abrirlo usá `/formulario publicar`. Los botones de una versión anterior dejaron de servir.")
                    .await
            }
            Err(text) => text.into(),
        })
    }

    async fn publication_error(&self) -> Option<String> {
        let Some(view) = View::publication(self.http, self.guild, self.command).await else {
            return Some(attendance::UNCHECKED.into());
        };
        if !view.manages() {
            return Some("Ya no tenés **Gestionar servidor**. No abrí el formulario.".into());
        }
        let channel = self.command.channel_id;
        let Some(place) = view.channel(channel.get()) else {
            return Some(
                "Publicalo en un canal de texto que puedas ver. No abrí el formulario.".into(),
            );
        };
        // El bot no publica en nombre de quien no podría hacerlo.
        if !view.actor_in(place).send_messages() {
            return Some(
                "No tenés permiso para escribir en este canal. No abrí el formulario.".into(),
            );
        }
        let bot = view.bot_in(place);
        if !(bot.view_channel() && bot.send_messages()) {
            return Some("No puedo escribir en este canal. Dame permiso para verlo y enviar mensajes. No abrí el formulario.".into());
        }
        None
    }

    async fn publish(&self, mut args: Args<'_>) -> Option<String> {
        let name = args.text("formulario")?;
        args.finish()?;
        if let Some(error) = self.publication_error().await {
            return Some(error);
        }
        let channel = self.command.channel_id;
        let form = match self.edit(|forms| forms.publish(name)) {
            Ok(form) => form,
            Err(text) => return Some(text),
        };
        if self.publication_error().await.is_some()
            || !self
                .departures
                .allows(self.command.user.id, self.command.id)
        {
            return Some("El formulario quedó abierto, pero no pude confirmar los permisos después de guardarlo. No publiqué el botón.".into());
        }
        if !self
            .store
            .definition(form.id)
            .is_some_and(|f| f.version == form.version && f.stage == Stage::Open)
        {
            return Some(CHANGED.into());
        }
        let message = CreateMessage::new()
            .content(format!(
                "📋 **{}**\n{}\n{}\nSi no podés usar el botón, respondé con `/formulario enviar`.",
                escape(&form.name),
                quote(&form.about),
                readers(&form)
            ))
            .components(vec![button(&form)])
            .allowed_mentions(CreateAllowedMentions::new())
            .nonce(Nonce::String(self.command.id.to_string()))
            .enforce_nonce(true);
        const OPEN: &str =
            "El formulario quedó abierto y se puede responder con `/formulario enviar`";
        Some(
            match limited(channel.send_message(self.http, message)).await {
                Ok(_) | Err(serenity::Error::Json(_)) => format!(
                    "Publiqué el formulario. Las respuestas las lee quien tenga <@&{}>, con `/formulario respuestas`. El bot no avisa cuando llega una.",
                    form.role
                ),
                Err(error) => {
                    let refused = refused(&error);
                    report("publicar un formulario", error);
                    if refused {
                        format!(
                            "{OPEN}, pero Discord no me dejó publicar el botón. Revisá mis permisos y repetí el comando."
                        )
                    } else {
                        format!(
                            "{OPEN}. Discord no confirmó el botón: mirá el canal antes de repetir el comando."
                        )
                    }
                }
            },
        )
    }

    async fn send(&self, mut args: Args<'_>) -> Option<Shown> {
        let (name, version) = (args.text("formulario"), args.text("revision"));
        let answers = ANSWERS.map(|option| args.text(option));
        let drop = args.flag("quitar").unwrap_or(false);
        args.finish()?;
        let written = answers.iter().any(Option::is_some);
        let Some(name) = name else {
            if written || drop || version.is_some() {
                return None;
            }
            let open = self.store.read(|book| {
                let all = book.forms.entries();
                names(all.iter().filter(|form| form.stage == Stage::Open))
            });
            let open = open.await;
            return Some(if open.is_empty() {
                "No hay formularios abiertos.".to_owned().into()
            } else {
                format!("**Formularios abiertos**\n{open}\nElegí uno con `/formulario enviar formulario:` y su nombre.").into()
            });
        };
        let person = self.command.user.id.get();
        let found = self.store.read(|book| {
            let form = book.forms.named(name)?;
            // Uno sin publicar no se anuncia.
            (form.stage != Stage::Draft).then(|| form.clone())
        });
        let Some(form) = found.await else {
            return Some(explain(Error::NotFound).into());
        };
        if drop {
            if written || version.is_some() {
                return None;
            }
            let gone = self.edit(|forms| forms.withdraw(form.id, person));
            return Some(match gone {
                Ok(()) => "Borré tu respuesta. El equipo ya no la puede leer.".to_owned().into(),
                Err(_) => "No borré nada. Si habías enviado una respuesta, probá de nuevo o revisá el nombre del formulario.".to_owned().into(),
            });
        }
        if !written {
            // Para responder hay que nombrar la revisión que se muestra acá, con quién lo lee.
            let own = match form.reply_of(person).filter(|r| self.now < form.expires(r)) {
                Some(reply) => format!(
                    "\nYa respondiste <t:{}:R>. Si enviás otra, la reemplaza.",
                    reply.at
                ),
                None => String::new(),
            };
            let how = match form.stage {
                Stage::Open => format!(
                    "\nPara responder, repetí `/formulario enviar` con `revision:{}:{}` y una `respuesta` por campo, en ese orden.",
                    form.id, form.version
                ),
                _ => "\nEstá cerrado y no recibe respuestas.".into(),
            };
            return Some(Shown {
                text: format!("{}{own}{how}", readers(&form)),
                embed: Some(sheet(&form)),
                button: None,
            });
        }
        let Some(version) = version else {
            return Some("Antes mirá el formulario: repetí el comando solo con su nombre. Te muestro quién lo lee y qué `revision` poner. No guardé nada.".to_owned().into());
        };
        if !attendance::present(self.http, self.guild, self.command.user.id).await {
            return Some(attendance::UNCHECKED.to_owned().into());
        }
        let count = form.fields.len();
        if answers.iter().skip(count).any(Option::is_some) {
            return Some(format!("Ese formulario tiene {count} campos. Revisá cuáles respondiste. No guardé nada.").into());
        }
        let answers = answers.iter().take(count);
        let answers = answers.map(|a| a.unwrap_or_default().to_owned()).collect();
        let Some(seen) = seen(&format!("{PREFIX}:{version}")).filter(|(id, _)| *id == form.id)
        else {
            return Some(CHANGED.to_owned().into());
        };
        Some(
            submit(
                self.store,
                seen,
                person,
                answers,
                self.now,
                (self.departures, self.command.id),
            )
            .await
            .into(),
        )
    }

    async fn replies(&self, mut args: Args<'_>) -> Option<Shown> {
        let (name, page) = (args.text("formulario"), args.number("pagina"));
        args.finish()?;
        let person = self.command.user.id;
        // Los roles de ahora, no los del momento en que se envió el comando.
        let roles = match attendance::current(self.http, self.guild, person).await {
            Ok(Some((member, _))) => member.roles,
            Ok(None) => return Some(UNREADABLE.to_owned().into()),
            Err(()) => return Some(attendance::UNCHECKED.to_owned().into()),
        };
        let now = self.now;
        let forms: Vec<Form> = self
            .store
            .read(|book| {
                let all = book.forms.entries();
                let received = all
                    .iter()
                    .filter(|form| roles.iter().any(|role| role.get() == form.role));
                received.cloned().collect()
            })
            .await;
        let valid = |form: &Form| {
            let replies = form.replies.iter();
            replies.filter(|reply| now < form.expires(reply)).count()
        };
        let Some(name) = name else {
            if page.is_some() {
                return None;
            }
            if forms.is_empty() {
                return Some(
                    "No recibís respuestas de ningún formulario."
                        .to_owned()
                        .into(),
                );
            }
            let lines: Vec<_> = forms
                .iter()
                .map(|form| {
                    let count = valid(form);
                    format!(
                        "- {} · {} · {count} respuestas",
                        escape(&form.name),
                        state(form.stage)
                    )
                })
                .collect();
            return Some(format!("**Formularios que podés leer**\n{}", lines.join("\n")).into());
        };
        let wanted = bot_application::fold::fold(name);
        let mut named = forms.iter();
        let Some(form) = named.find(|f| bot_application::fold::fold(&f.name) == wanted) else {
            return Some(UNREADABLE.to_owned().into());
        };
        let total = valid(form);
        if total == 0 {
            return Some("Ese formulario no tiene respuestas.".to_owned().into());
        }
        let page = usize::try_from(page.unwrap_or(1)).ok()?;
        let mut replies = form
            .replies
            .iter()
            .filter(|reply| now < form.expires(reply));
        let Some(reply) = page.checked_sub(1).and_then(|index| replies.nth(index)) else {
            return Some(format!("Esa página no existe. Hay {total} respuestas.").into());
        };
        let mut embed = CreateEmbed::new().title(escape(&form.name));
        for (field, answer) in form.fields.iter().zip(&reply.answers) {
            let answer = if answer.is_empty() {
                "*Sin responder*".into()
            } else {
                quote(answer)
            };
            embed = embed.field(escape(&field.name), answer, false);
        }
        let next = if page < total {
            format!(" Para seguir, `pagina:{}`.", page + 1)
        } else {
            String::new()
        };
        Some(Shown {
            text: format!(
                "**Respuesta {page} de {total}**\nDe <@{}> · <t:{}:f> · vence <t:{}:R>.{next}",
                reply.person,
                reply.at,
                form.expires(reply)
            ),
            embed: Some(embed),
            button: None,
        })
    }

    fn close(&self, mut args: Args<'_>) -> Option<String> {
        let name = args.text("formulario")?;
        args.finish()?;
        Some(match self.edit(|forms| forms.close(name)) {
            Ok(()) => "Cerré el formulario. No recibe más respuestas y no se puede volver a abrir. Las guardadas se pueden leer hasta que venzan.".into(),
            Err(text) => text,
        })
    }

    fn delete(&self, mut args: Args<'_>) -> Option<String> {
        let (name, sure) = (args.text("formulario")?, args.flag("confirmar")?);
        args.finish()?;
        if !sure {
            return Some("No borré nada. Para confirmar, elegí `True` en `confirmar`.".into());
        }
        Some(match self.edit(|forms| forms.remove(name)) {
            Ok(count) => format!(
                "Borré el formulario y sus {count} respuestas. Si queda un botón publicado, ya no funciona."
            ),
            Err(text) => text,
        })
    }
}
