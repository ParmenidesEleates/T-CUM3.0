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
fn unsupported_syntax_is_rejected() {
    assert_eq!(run(&["/ping"]).status.code(), Some(2));
}
