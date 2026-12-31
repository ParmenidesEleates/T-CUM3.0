// SPDX-License-Identifier: AGPL-3.0-only
use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bot-local"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn local_operator_can_simulate_recovery_and_inspect_counts() {
    let output = run(&["--operador", "ping", "reanudar", "estado"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Pong"));
    assert!(text.contains("aceptadas 2 | denegadas 0 | sesiones 1 | reanudaciones 1"));
}

#[test]
fn unprivileged_user_can_read_the_license_but_not_diagnostics() {
    let output = run(&["estado", "fuente"]);
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("sesiones"));
    assert!(text.contains("AGPL-3.0-only"));
}

#[test]
fn help_lists_only_the_console_actions_that_the_caller_can_use() {
    for (args, diagnostics) in [
        (&["ayuda"][..], false),
        (&["--operador", "ayuda"][..], true),
    ] {
        let output = run(args);
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        for action in [
            "ayuda",
            "ping",
            "fuente",
            "fecha",
            "cuenta-atras",
            "reanudar",
        ] {
            assert!(text.contains(&format!("\n  {action}: ")), "{text}");
        }
        assert_eq!(text.contains("\n  estado: "), diagnostics, "{text}");
        assert!(text.contains("AGPL-3.0-only"));
        for foreign in ["/", "banear", "cumple", "Discord"] {
            assert!(!text.contains(foreign), "{text}");
        }
    }
}

#[test]
fn help_counts_once() {
    let output = run(&["--operador", "ayuda", "estado"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("aceptadas 2 | denegadas 0"), "{text}");
}

#[test]
fn usage_names_every_action() {
    let output = run(&[]);
    assert_eq!(output.status.code(), Some(2));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(
        text.contains("<ayuda|ping|estado|fuente|fecha|cuenta-atras|reanudar>"),
        "{text}"
    );
}

#[test]
fn event_commands_consume_only_their_three_arguments() {
    let output = run(&[
        "--operador",
        "fecha",
        "1970-01-01",
        "05:30",
        "+05:30",
        "cuenta-atras",
        "1970-01-01",
        "00:00",
        "Z",
        "estado",
    ]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.starts_with("Segundos Unix: 0\nPasaron "), "{text}");
    assert!(text.contains("aceptadas 3 | denegadas 0"), "{text}");
    for args in [
        &["fecha", "2027-02-29", "12:00", "Z"][..],
        &["cuenta-atras", "2028-02-29", "12:00"],
        &["fecha", "2028-02-29", "24:00", "Z"],
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn unsupported_syntax_is_rejected() {
    assert_eq!(run(&["/ping"]).status.code(), Some(2));
}
