// SPDX-License-Identifier: AGPL-3.0-only
use std::process::Command;

mod common;

#[test]
fn offline_catalog_matches_the_documented_commands_without_secrets() {
    let output = Command::new(env!("CARGO_BIN_EXE_bot-discord"))
        .env_clear()
        .env("DISCORD_TOKEN", "token-ficticio")
        .env("DISCORD_PUBLIC_KEY", "clave-ficticia")
        .arg("catalog")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("token-ficticio") && !text.contains("clave-ficticia"));
    let catalog: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    let mut names: Vec<_> = catalog
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert!(!names.is_empty());
    assert!(names.windows(2).all(|pair| pair[0] != pair[1]));

    let mut documented: Vec<_> = include_str!("../../../README.md")
        .lines()
        .filter_map(|line| line.strip_prefix("| `/"))
        .flat_map(|row| row.split('|').next().unwrap().split("`/"))
        // La tabla puede mostrar opciones después del nombre.
        .map(|command| command.split(['`', ' ']).next().unwrap())
        .collect();
    documented.sort_unstable();
    assert_eq!(names, documented);
    assert_eq!(names.len(), 57);
    let actions: usize = catalog
        .iter()
        .map(|entry| {
            let options = entry["options"].as_array();
            let actions = options.map_or(0, |all| all.iter().filter(|o| o["type"] == 1).count());
            actions.max(1)
        })
        .sum();
    assert_eq!(actions, 232);
    for (command, actions, permission) in [
        (
            "ticket",
            "abrir listar ver responder cerrar borrar avisos categoria reabrir valorar descargar",
            None,
        ),
        (
            "soporte",
            "activar desactivar pendientes ver responder cerrar colas tomar asignar transferir prioridad etiqueta plantilla escalar estadisticas",
            Some("32"),
        ),
        (
            "formulario",
            "crear campo publicar enviar respuestas cerrar borrar",
            None,
        ),
        ("faq", "crear editar buscar sugerir retirar", None),
        (
            "registro",
            "activar destino tipos excluir consultar retencion pausar",
            Some("32"),
        ),
        (
            "caso",
            "buscar ver motivo nota relacionar resolver rectificar",
            Some("1099511627776"),
        ),
        (
            "denuncia",
            "crear estado ampliar retirar revisar resolver",
            None,
        ),
        (
            "apelacion",
            "abrir ver responder asignar decidir cerrar",
            None,
        ),
        (
            "moderacion",
            "ban-temporal programar cancelar pendientes revisar historial",
            Some("4"),
        ),
        (
            "canal",
            "lento bloquear desbloquear cerrar reabrir revisar",
            Some("16"),
        ),
        (
            "antiraid",
            "observar umbrales alertas estado contener levantar",
            Some("32"),
        ),
        (
            "integridad",
            "inventario vigilar cambios alertas incidente comparar",
            Some("8"),
        ),
        (
            "verificacion",
            "panel reglas aceptar revisar aprobar rechazar estado",
            None,
        ),
        (
            "roles",
            "panel menu editar eliminar exclusivos requisitos maximo temporal renovar vencer lote",
            Some("268435456"),
        ),
        (
            "bienvenida",
            "activar desactivar probar plantilla imagen guia canal",
            Some("32"),
        ),
        (
            "despedida",
            "activar desactivar probar plantilla",
            Some("32"),
        ),
        (
            "cumple",
            "guardar ver borrar proximos calendario visibilidad saludo",
            None,
        ),
        ("directorio", "reglas canales equipo recursos idioma", None),
        (
            "invitaciones",
            "crear listar caducar resumen origen",
            Some("32"),
        ),
        ("ausente", "activar volver estado", None),
        (
            "utilidad",
            "calcular convertir zona hora azar color enlace",
            None,
        ),
        (
            "purga",
            "prever bots enlaces adjuntos autor intervalo ejecutar",
            Some("8192"),
        ),
        (
            "antispam",
            "observar estado proteger desactivar configurar excluir simular metricas restablecer",
            Some("8224"),
        ),
        (
            "automod",
            "listar regla probar excepcion activar desactivar sincronizar",
            Some("32"),
        ),
    ] {
        let spec = catalog
            .iter()
            .find(|entry| entry["name"] == command)
            .unwrap();
        assert_eq!(
            spec["default_member_permissions"].as_str(),
            permission,
            "{command}"
        );
        let options = spec["options"].as_array().unwrap();
        assert_eq!(options.len(), actions.split_whitespace().count());
        for action in actions.split_whitespace() {
            let sub = options.iter().find(|o| o["name"] == action).unwrap();
            assert_eq!(sub["type"], 1);
            let mut optional = false;
            let mut seen = std::collections::HashSet::new();
            for field in sub["options"].as_array().into_iter().flatten() {
                assert!(seen.insert(field["name"].as_str().unwrap()));
                assert!(!optional || field["required"] != true, "{command} {action}");
                optional |= field["required"] != true;
            }
        }
    }
    let reminder = catalog
        .iter()
        .find(|entry| entry["name"] == "recordatorio")
        .unwrap();
    assert_eq!(reminder["default_member_permissions"], "32");
    assert_eq!(reminder["options"][0]["name"], "minutos");
    assert_eq!(reminder["options"][1]["name"], "texto");
}

#[test]
fn private_check_refuses_corrupt_shared_settings_without_modifying_them() {
    let folder = common::TestDir::new("check");
    let file = folder.join("ajustes-42.json");
    let invalid = br#"{"reminders":[{"id":"1","channel":"7","due":100,"text":"dato-privado"},{"id":"1","channel":"7","due":200,"text":"otro"}]}"#;
    std::fs::write(&file, invalid).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_bot-discord"))
        .env_clear()
        .env("DISCORD_GUILD_ID", "42")
        .env("DISCORD_TOKEN", "prueba")
        .env("BOT_DATA_DIR", &*folder)
        .args(["check", "gateway"])
        .output()
        .unwrap();
    let after = std::fs::read(&file).unwrap();
    assert_eq!(after, invalid);
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("ajustes"));
    for bytes in [output.stdout, output.stderr] {
        assert!(!String::from_utf8_lossy(&bytes).contains("dato-privado"));
    }
}

#[test]
fn offline_check_distinguishes_missing_and_malformed_birthday_keys() {
    for (key, expected) in [("", 0), ("valor-ficticio", 2), (&"12".repeat(32), 0)] {
        let output = Command::new(env!("CARGO_BIN_EXE_bot-discord"))
            .env_clear()
            .env("DISCORD_GUILD_ID", "42")
            .env("DISCORD_TOKEN", "prueba")
            .env("BOT_DATA_KEY", key)
            .arg("check")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(expected));
        if expected == 0 {
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(text.contains("cumpleaños") && text.contains("soporte"));
            assert_eq!(text.contains("deshabilitados"), key.is_empty());
        }
        if expected == 2 {
            assert!(String::from_utf8_lossy(&output.stderr).contains("no es válida"));
            assert!(
                !String::from_utf8_lossy(&output.stdout)
                    .contains("Formato de configuración válido")
            );
        }
        for bytes in [&output.stderr, &output.stdout] {
            if !key.is_empty() {
                assert!(!String::from_utf8_lossy(bytes).contains(key));
            }
        }
    }
}

#[test]
fn explicit_check_does_not_infer_the_transport_from_inherited_variables() {
    for (args, expected, diagnostic) in [
        (
            vec!["check", "gateway"],
            0,
            "Formato de configuración válido",
        ),
        (vec!["check", "http"], 2, "no usa el token"),
        (vec!["check"], 2, "no usa el token"),
        (vec!["check", "otro"], 2, "Uso:"),
        (vec!["check", "gateway", "http"], 2, "Uso:"),
        (vec!["run", "gateway"], 2, "Uso:"),
        (vec!["catalog", "register"], 2, "Uso:"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_bot-discord"))
            .env_clear()
            .env("DISCORD_GUILD_ID", "42")
            .env("DISCORD_TOKEN", "token-ficticio")
            .env("DISCORD_PUBLIC_KEY", "clave-heredada")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(expected), "{args:?}");
        let result = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        assert!(result.contains(diagnostic), "{args:?}");
        assert!(!result.contains("token-ficticio") && !result.contains("clave-heredada"));
    }
}

#[test]
fn version_is_available_without_configuration() {
    let output = Command::new(env!("CARGO_BIN_EXE_bot-discord"))
        .env_clear()
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        output.stdout,
        concat!(env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    assert!(output.stderr.is_empty());
}
