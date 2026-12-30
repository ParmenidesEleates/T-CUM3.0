# Cómo colaborar con T-CUM3.0

Antes de abrir un issue, revisá si ya existe uno sobre el tema. Para un cambio grande, contá primero qué problema querés resolver. Para reportar una vulnerabilidad, seguí la [guía de seguridad](SECURITY.md).

## Preparar y probar un cambio

1. Creá una rama desde `main` en tu copia del repositorio. Si no tenés acceso de escritura, usá un fork.
2. Instalá Rust 1.88 o posterior con Rustfmt y Clippy, y Python 3.12 para las herramientas auxiliares. Desde la raíz, probá `cargo run --locked -p bot-local -- ping fuente`. La consola funciona sin una cuenta de Discord.
3. Mantené las reglas del negocio en el núcleo, la autorización en la aplicación y los permisos e identificadores de cada servicio en su adaptador. Si corregís un error, agregá una prueba que lo reproduzca con datos ficticios.
4. Ejecutá los controles correspondientes al cambio.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
python -B -m unittest discover -s tools -v
python -B tools/check_licenses.py
```

## Enviar a revisión

Abrí un pull request hacia `main`. Explicá el cambio, qué probaste y qué queda pendiente. Vinculá el issue si existe. Para cambios de permisos, indicá cómo se comporta el bot cuando faltan.

Revisá el diff y los commits para excluir secretos, registros privados y datos de personas o servidores. Seguí el [código de conducta](CODE_OF_CONDUCT.md) en las conversaciones y revisiones.

Entregá únicamente aportes que puedas distribuir bajo [AGPL-3.0-only](LICENSE). Si agregás dependencias o material de terceros, indicá su origen y licencia, conservá los avisos y revisá la [guía de distribución](docs/licencia.md). Actualizá `Cargo.lock` cuando corresponda.
