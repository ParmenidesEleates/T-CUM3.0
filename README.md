# T-CUM3.0

<img src="assets/logo.png" width="108" align="right" alt="Mancha de leche blanca sobre fondo negro">

**Bot de Discord autohospedado, escrito en Rust.** T-CUM3.0 es la primera integración del proyecto CUMpleañito_bot. Se ejecuta en tu equipo, responde en español y el único dato que guarda de los miembros es el cumpleaños de quien quiera cargarlo, cifrado. La versión 0.4.0 funciona en un servidor por proceso y también se puede probar desde la consola sin cuenta ni token.

[Descargar las fuentes](https://github.com/ParmenidesEleates/T-CUM3.0/releases/tag/v0.4.0) · [Privacidad](PRIVACY.md) · [Términos](TERMS.md) · [Seguridad](SECURITY.md) · [Contribuir](CONTRIBUTING.md)

## Comandos

| Comando | Acceso en modo servidor | Resultado |
| --- | --- | --- |
| `/ping` | Miembros con acceso a comandos | Confirma que el bot responde |
| `/estado` | Gestión del servidor o administración | Tiempo activo, solicitudes aceptadas y denegadas, sesiones y reanudaciones |
| `/silenciar`, `/desilenciar` | Aislar temporalmente a miembros | Impide que una persona escriba o hable durante el tiempo elegido, o lo revierte |
| `/expulsar` | Expulsar miembros | Saca a una persona del servidor |
| `/banear`, `/desbanear` | Banear miembros | Impide que una persona vuelva a entrar, o lo revierte |
| `/limpiar` | Gestionar mensajes | Borra hasta 100 mensajes recientes del canal |
| `/bienvenida`, `/despedida`, `/ajustes` | Gestionar servidor | Publica un mensaje cuando alguien entra o sale, y muestra la configuración |
| `/rol-automatico`, `/panel-roles` | Gestionar roles | Da un rol a cada persona nueva y ofrece roles con botones |
| `/cumple` | Miembros con acceso a comandos | Guarda, muestra o borra tu día y mes de cumpleaños |
| `/cumple-avisos` | Gestionar servidor | Elige dónde y cuándo saludar a quienes cumplen años |
| `/fuente` | Miembros con acceso a comandos | Código de la versión, licencia, privacidad, términos y contacto |

Solo quien ejecuta el comando ve su respuesta. El bot no lee las conversaciones de los canales, salvo la lista de mensajes recientes que consulta al ejecutar `/limpiar`. La [guía de moderación](docs/moderacion.md) explica los permisos y límites. La [guía de bienvenida y roles](docs/bienvenida.md) indica qué activar en Discord. La [guía de cumpleaños](docs/cumpleanos.md) explica cómo se protegen las fechas. Las solicitudes aceptadas incluyen la consulta actual. Los contadores se reinician al cerrar el proceso.

## Probar sin Discord

Instalá [Rust](https://rustup.rs/) 1.88 o posterior y el enlazador de tu plataforma. Desde la raíz ejecutá la versión de consola.

```sh
cargo run --locked -p bot-local -- ping fuente
cargo run --locked -p bot-local -- --operador ping reanudar estado
```

La segunda ejecución simula una reanudación y permite ver los contadores. Sin `--operador`, la consola deniega el diagnóstico.

## Iniciar en Discord

1. Instalá la aplicación en un servidor de prueba siguiendo la [guía de Discord](docs/discord.md). No concedas administrador al bot.
2. Compilá con `cargo build --release --locked -p bot-discord`.
3. En Windows, abrí [iniciar.cmd](iniciar.cmd) para habilitar el uso en el servidor. Para probar solo con la cuenta propietaria usá [prueba.cmd](prueba.cmd). Usá una sola instancia a la vez.
4. Introducí el ID del servidor y el token en la terminal local. Esperá el mensaje de sesión iniciada y probá `/ping`.

En Linux, después de los pasos 1 y 2, seguí la [guía de instalación como servicio](docs/linux.md). Si otra persona aloja tu copia, el [modo HTTP](docs/http.md) funciona sin darle el token.

El inicio para el servidor apunta a las fuentes oficiales de la versión 0.4.0. Si cambiaste el código o administrás una instalación independiente, revisá [las fuentes y políticas](docs/discord.md) antes de habilitar el bot. Nunca compartas el token en GitHub ni por chat.

## Arquitectura

Las flechas indican dependencias de compilación. Los dos adaptadores usan el mismo contrato.

```mermaid
flowchart LR
    D["Discord · Serenity"] --> A["Aplicación · autorización"]
    L["Consola local"] --> A
    A --> C["Núcleo Rust"]
```

- El [núcleo](crates/core/src/lib.rs) mide actividad con reloj monotónico y contadores atómicos. No tiene dependencias externas.
- La [aplicación](crates/application/src/lib.rs) evalúa capacidades en cada solicitud y devuelve resultados tipados.
- El [traductor de Discord](adapters/discord/src/translate.rs) interpreta comandos y permisos efectivos. El [cliente](adapters/discord/src/gateway.rs) gestiona la conexión y los eventos. La [consola](adapters/local/src/main.rs) mantiene su propio estado.

La integración con Backspace queda para próximas versiones. Los ajustes del servidor y los cumpleaños se guardan en archivos locales. No hay IA local ni base de datos de usuarios.

## Colaborar

Usá [Issues](https://github.com/ParmenidesEleates/T-CUM3.0/issues/new/choose) para errores y mejoras, [Discussions](https://github.com/ParmenidesEleates/T-CUM3.0/discussions) para preguntas y la [vía privada de seguridad](SECURITY.md) para vulnerabilidades. Omití identificadores reales y conversaciones de usuarios en los reportes.

La [guía de contribución](CONTRIBUTING.md) detalla las pruebas y el flujo de revisión. [GitHub Actions](https://github.com/ParmenidesEleates/T-CUM3.0/actions) verifica formato, Clippy, pruebas y declaraciones de licencia. Se aplica el [código de conducta](CODE_OF_CONDUCT.md).

## Licencia

El código propio se ofrece bajo [GNU Affero General Public License v3 exclusivamente](LICENSE) (`AGPL-3.0-only`), sin garantía. Las dependencias conservan sus licencias. La [guía de distribución](docs/licencia.md) explica cómo preparar las fuentes de una versión y comprobar que compila sin conexión.
