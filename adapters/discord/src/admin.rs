// SPDX-License-Identifier: AGPL-3.0-only
//! Traducción de la administración de módulos y del informe agregado de actividad.
use bot_application::{
    activity::{COMMAND_THRESHOLD, COMMAND_WINDOW, Counts, JOIN_THRESHOLD, JOIN_WINDOW},
    modules::{Module, Modules},
};
use serenity::all::{
    CommandDataOptionValue, CommandInteraction, CommandOptionType, CreateCommandOption,
};

use crate::{
    settings::{Settings, Store},
    translate,
};

// Las claves se guardan en disco. Las etiquetas del menú se pueden traducir.
pub fn describe(module: Module) -> (&'static str, &'static str) {
    match module {
        Module::Moderation => ("moderacion", "Moderación"),
        Module::Notices => ("avisos", "Bienvenida y despedida"),
        Module::Roles => ("roles", "Roles automáticos y paneles"),
        Module::Polls => ("encuestas", "Encuestas"),
        Module::Utilities => ("utilidades", "Dados, moneda, elección y utilidades"),
        Module::Draws => ("sorteos", "Sorteos y equipos"),
        Module::Reminders => ("recordatorios", "Recordatorios del canal"),
    }
}

fn resolve(key: &str) -> Option<Module> {
    Module::ALL.into_iter().find(|m| describe(*m).0 == key)
}

pub mod codec {
    use super::*;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(modules: &Modules, output: S) -> Result<S::Ok, S::Error> {
        output.collect_seq(
            Module::ALL
                .into_iter()
                .filter(|m| !modules.enabled(*m))
                .map(|m| describe(m).0),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<Modules, D::Error> {
        let mut modules = Modules::default();
        for key in Vec::<String>::deserialize(input)? {
            let module = resolve(&key).ok_or_else(|| D::Error::custom("Módulo desconocido"))?;
            modules.set(module, false);
        }
        Ok(modules)
    }
}

pub fn options() -> Vec<CreateCommandOption> {
    let change = |name, help| {
        let option =
            CreateCommandOption::new(CommandOptionType::String, "modulo", "Función del servidor.")
                .required(true);
        let option = Module::ALL.into_iter().fold(option, |option, module| {
            let (key, label) = describe(module);
            option.add_string_choice(label, key)
        });
        CreateCommandOption::new(CommandOptionType::SubCommand, name, help).add_sub_option(option)
    };
    vec![
        CreateCommandOption::new(
            CommandOptionType::SubCommand,
            "ver",
            "Consultá los módulos de esta comunidad.",
        ),
        change("activar", "Habilitá un módulo."),
        change("desactivar", "Pausá un módulo sin borrar sus ajustes."),
        change("simular", "Consultá qué se detendría al pausar un módulo."),
        CreateCommandOption::new(
            CommandOptionType::SubCommand,
            "dependencias",
            "Consultá qué necesita cada módulo.",
        ),
        CreateCommandOption::new(
            CommandOptionType::SubCommand,
            "restablecer",
            "Volvé a activar todos los módulos.",
        )
        .add_sub_option(
            CreateCommandOption::new(
                CommandOptionType::Boolean,
                "confirmar",
                "Elegí verdadero para activarlos.",
            )
            .required(true),
        ),
    ]
}

enum Action {
    Show,
    Set(Module, bool),
    Simulate(Module),
    Dependencies,
    Reset(bool),
}

fn parse(command: &CommandInteraction) -> Option<Action> {
    if command.data.name != "modulos" {
        return None;
    }
    let [action] = command.data.options.as_slice() else {
        return None;
    };
    let CommandDataOptionValue::SubCommand(args) = &action.value else {
        return None;
    };
    match (action.name.as_str(), args.as_slice()) {
        ("ver", []) => Some(Action::Show),
        ("dependencias", []) => Some(Action::Dependencies),
        ("restablecer", [option]) if option.name == "confirmar" => match option.value {
            CommandDataOptionValue::Boolean(confirmed) => Some(Action::Reset(confirmed)),
            _ => None,
        },
        ("activar" | "desactivar" | "simular", [option]) if option.name == "modulo" => {
            let CommandDataOptionValue::String(key) = &option.value else {
                return None;
            };
            let module = resolve(key)?;
            Some(match action.name.as_str() {
                "simular" => Action::Simulate(module),
                name => Action::Set(module, name == "activar"),
            })
        }
        _ => None,
    }
}

fn overview(modules: Modules, can_save: bool) -> String {
    let mut output = String::from("**Módulos de esta comunidad**");
    for module in Module::ALL {
        let state = if modules.enabled(module) {
            "activo"
        } else {
            "en pausa"
        };
        output.push_str(&format!("\n{} · {state}", describe(module).1));
    }
    output.push_str("\nLos permisos y requisitos de cada función siguen vigentes. Los saludos se gestionan con `/cumple-avisos`.");
    if !can_save {
        output.push('\n');
        output.push_str(crate::settings::UNSAVED);
    }
    output
}

/// Lo que hace falta para que un módulo funcione, además de estar activo.
fn requirement(module: Module) -> &'static str {
    match module {
        Module::Moderation => {
            "permisos del bot para cada sanción y un rol superior al de la persona"
        }
        Module::Notices => "**Server Members Intent**, carpeta de datos y permiso para escribir",
        Module::Roles => {
            "**Gestionar roles** y un rol superior. El automático también usa **Server Members Intent** y la carpeta de datos"
        }
        Module::Polls => "permisos para escribir y crear encuestas en el canal",
        Module::Utilities => "nada más",
        Module::Draws => "permiso para escribir, solo en los sorteos",
        Module::Reminders => "carpeta de datos y permiso para escribir",
    }
}

fn dependencies() -> String {
    let mut text = String::from("**Qué necesita cada módulo**");
    for module in Module::ALL {
        text.push_str(&format!(
            "\n{} · {}",
            describe(module).1,
            requirement(module)
        ));
    }
    text + "\nNingún módulo depende de otro. Comprobá el estado con `/diagnostico modulos`."
}

/// Lo que cambiaría al pausar, sin cambiar nada.
fn simulate(module: Module, settings: &Settings) -> String {
    let name = describe(module).1;
    if !settings.modules.enabled(module) {
        return format!("**{name}** ya está en pausa. No cambié nada.");
    }
    let commands: Vec<_> = translate::commands_of(module)
        .map(|command| format!("`/{command}`"))
        .collect();
    let effect = match module {
        Module::Moderation => {
            "El antispam deja de actuar. Las sanciones y advertencias vigentes siguen. Los baneos temporales pueden prolongarse hasta reactivar el módulo. Los canales se siguen restaurando. Las reglas de AutoMod activas siguen funcionando en Discord.".into()
        }
        Module::Notices => "Nadie recibe bienvenida ni despedida.".into(),
        Module::Roles => {
            "No se entregan roles y los botones ya publicados dejan de responder. Tampoco se acepta la verificación. Los roles temporales siguen venciendo.".into()
        }
        Module::Polls => "Las encuestas publicadas siguen abiertas.".into(),
        Module::Utilities | Module::Draws => "No hay nada pendiente que se pierda.".into(),
        Module::Reminders => format!(
            "Hay {} avisos pendientes. Los que venzan durante la pausa se pierden si pasa más de una hora. `/agenda` sigue disponible.",
            settings.reminders.entries().len()
        ),
    };
    format!(
        "**Si pausás {name}**\nDejan de funcionar: {}\n{effect}\nLos ajustes se conservan. No cambié nada.",
        commands.join(", ")
    )
}

pub async fn run(command: &CommandInteraction, store: &Store) -> String {
    match parse(command) {
        Some(Action::Dependencies) => dependencies(),
        Some(Action::Simulate(module)) => simulate(module, &store.get().await),
        Some(Action::Reset(false)) => {
            "No cambié nada. Para confirmar, elegí verdadero en `confirmar`.".into()
        }
        Some(Action::Reset(true)) => {
            match store.change(|s| s.modules = Modules::ALL_ENABLED).await {
                Ok(()) => {
                    "Listo. Todos los módulos están activos. Los demás ajustes no cambiaron.".into()
                }
                Err(error) => error.into(),
            }
        }
        Some(Action::Show) => overview(store.status().modules, store.can_save()),
        Some(Action::Set(module, enabled)) => {
            match store.change(|s| s.modules.set(module, enabled)).await {
                Ok(()) => {
                    let state = if enabled { "activo" } else { "en pausa" };
                    let mut text = format!(
                        "{} · {state}. Se conservaron los ajustes.",
                        describe(module).1
                    );
                    if !enabled && module == Module::Moderation {
                        text.push_str(" Los baneos temporales pueden prolongarse hasta reactivar el módulo. Revisá `/moderacion pendientes`. ");
                        text.push_str(crate::automod::STILL_ACTIVE);
                    }
                    text
                }
                Err(error) => error.into(),
            }
        }
        None => "Revisá los datos del comando.".into(),
    }
}

pub fn report(counts: Counts, sees_joins: bool) -> String {
    let signal = |burst| {
        if burst {
            "ráfaga detectada"
        } else {
            "sin ráfaga"
        }
    };
    let joins = if sees_joins {
        format!(
            "{} en {JOIN_WINDOW} s · umbral {JOIN_THRESHOLD} · {}",
            counts.joins,
            signal(counts.join_burst())
        )
    } else {
        "sin datos de ingresos en esta instancia".into()
    };
    format!(
        "**Observación de comandos e ingresos**\nComandos · {} en {COMMAND_WINDOW} s · umbral {COMMAND_THRESHOLD} · {}\nIngresos · {joins}\nEstos recuentos son temporales y no generan sanciones. El filtro de mensajes se configura por separado en cada canal.",
        counts.commands,
        signal(counts.command_burst())
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{TestDir, command};
    use serde_json::{Value, json};
    use serenity::all::GuildId;
    use std::fs;

    fn request(action: &str, arguments: Value) -> CommandInteraction {
        command(
            "modulos",
            json!([{"type":1,"name":action,"options":arguments}]),
            json!({}),
        )
    }

    fn module(key: &str) -> Value {
        json!({"type":3,"name":"modulo","value":key})
    }

    #[test]
    fn observer_distinguishes_no_events_from_no_access() {
        let counts = Counts {
            commands: COMMAND_THRESHOLD,
            joins: JOIN_THRESHOLD,
        };
        let both = report(counts, true);
        assert_eq!(both.matches("ráfaga detectada").count(), 2);
        let hidden = report(counts, false);
        assert_eq!(hidden.matches("ráfaga detectada").count(), 1);
        assert!(hidden.contains("sin datos de ingresos"));
        assert_eq!(
            report(Counts::default(), true)
                .matches("sin ráfaga")
                .count(),
            2
        );
    }

    #[test]
    fn menu_choices_round_trip_without_depending_on_their_position() {
        let menu = json!(options());
        for (index, enabled) in [(1, true), (2, false)] {
            let choices = menu[index]["options"][0]["choices"].as_array().unwrap();
            let action = menu[index]["name"].as_str().unwrap();
            assert_eq!(choices.len(), Module::ALL.len());
            for m in Module::ALL {
                let key = describe(m).0;
                assert_eq!(choices.iter().filter(|c| c["value"] == key).count(), 1);
                let cmd = request(action, json!([module(key)]));
                assert!(
                    matches!(parse(&cmd), Some(Action::Set(found, on)) if found == m && on == enabled)
                );
            }
        }
    }

    #[tokio::test]
    async fn old_settings_survive_toggles_and_reopening() {
        let dir = TestDir::new("modulos");
        let file = dir.join("ajustes-42.json");
        fs::write(&file, r#"{"auto_role":"77"}"#).unwrap();
        let open = |guild| Store::at(Some(&dir), GuildId::new(guild)).unwrap();
        let store = open(42);
        assert_eq!(store.get().await.modules, Modules::ALL_ENABLED);
        for m in Module::ALL {
            let option = module(describe(m).0);
            let off = request("desactivar", json!([option]));
            let response = run(&off, &store).await;
            assert!(response.contains("en pausa"));
            assert_eq!(
                response.contains("baneos temporales"),
                m == Module::Moderation
            );
            assert!(!open(42).get().await.modules.enabled(m));
            assert!(open(43).get().await.modules.enabled(m));
            let on = request("activar", json!([option]));
            assert!(run(&on, &store).await.contains("activo"));
            assert!(open(42).get().await.modules.enabled(m));
        }
        assert_eq!(open(42).get().await.auto_role.unwrap().get(), 77);
        fs::write(&file, r#"{"disabled_modules":["desconocido"]}"#).unwrap();
        assert!(Store::at(Some(&dir), GuildId::new(42)).is_err());
        assert!(fs::read_to_string(file).unwrap().contains("desconocido"));
    }

    #[tokio::test]
    async fn invalid_or_unwritable_changes_have_no_effect() {
        let dir = TestDir::new("modulos-errores");
        let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        let role = module("roles");
        let mut other = request("desactivar", json!([role]));
        other.data.name = "bienvenida".into();
        for action in [
            other,
            request("activar", json!([])),
            request("desactivar", json!([module("ajustes")])),
            request("desactivar", json!([role, role])),
            request("ver", json!([role])),
            request("otra", json!([role])),
        ] {
            assert!(run(&action, &store).await.starts_with("Revisá"));
        }
        assert!(!dir.join("ajustes-42.json").exists());
        fs::create_dir(dir.join("ajustes-42.tmp")).unwrap();
        let answer = run(&request("desactivar", json!([role])), &store).await;
        assert!(answer.contains("No pude guardar"));
        assert_eq!(store.get().await.modules, Modules::ALL_ENABLED);
        assert_eq!(store.status().modules, Modules::ALL_ENABLED);
        let shown = run(&request("ver", json!([])), &store).await;
        assert!(shown.contains("Roles automáticos y paneles · activo"));
    }

    #[tokio::test]
    async fn simulating_changes_nothing_and_names_what_would_stop() {
        let dir = TestDir::new("modulos-simular");
        let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        for m in Module::ALL {
            let text = run(&request("simular", json!([module(describe(m).0)])), &store).await;
            assert!(text.contains(describe(m).1), "{text}");
            assert!(text.contains("`/"), "{text}");
        }
        let roles = run(&request("simular", json!([module("roles")])), &store).await;
        assert!(roles.contains("`/panel-roles`") && !roles.contains("`/banear`"));
        let needs = run(&request("dependencias", json!([])), &store).await;
        assert_eq!(needs.matches(" · ").count(), Module::ALL.len(), "{needs}");
        assert!(needs.encode_utf16().count() < 1500);
        assert!(!dir.join("ajustes-42.json").exists());
    }

    #[tokio::test]
    async fn resetting_needs_confirmation_and_keeps_the_other_settings() {
        let dir = TestDir::new("modulos-restablecer");
        let store = Store::at(Some(&dir), GuildId::new(42)).unwrap();
        let change = store.change(|settings| {
            settings.auto_role = Some(77.into());
            for m in Module::ALL {
                settings.modules.set(m, false);
            }
        });
        change.await.unwrap();
        let confirm = |value: Value| json!([{"type": 5, "name": "confirmar", "value": value}]);
        for options in [json!([]), confirm(json!(false))] {
            run(&request("restablecer", options), &store).await;
            assert!(!store.status().modules.enabled(Module::Roles));
        }
        let text = run(&request("restablecer", confirm(json!(true))), &store).await;
        assert!(text.starts_with("Listo."), "{text}");
        let settings = store.get().await;
        assert_eq!(settings.modules, Modules::ALL_ENABLED);
        assert_eq!(settings.auto_role.unwrap().get(), 77);
    }
}
