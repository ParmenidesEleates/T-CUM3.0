# T-CUM3.0

<img src="assets/logo.png" width="108" align="right" alt="Mancha de leche blanca sobre fondo negro">

**Bot de Discord autohospedado, escrito en Rust.** T-CUM3.0 es la primera integración del proyecto CUMpleañito_bot. Se ejecuta en tu equipo, responde en español y cifra los datos de quienes eligen recibir saludos de cumpleaños. Funciona en un servidor por proceso y también se puede probar desde la consola sin cuenta ni token.

[Descargar la versión para Windows o sus fuentes](https://github.com/ParmenidesEleates/T-CUM3.0/releases/tag/v0.14.0) · [Privacidad](PRIVACY.md) · [Términos](TERMS.md) · [Seguridad](SECURITY.md) · [Contribuir](CONTRIBUTING.md)

## Comandos

La tabla muestra los 57 comandos, con 232 acciones en total. Si actualizás desde una versión anterior, volvé a abrir `iniciar.cmd` en Windows o el instalador en Linux para registrar los nuevos.

El [antispam y las advertencias](docs/moderacion.md#antispam-y-advertencias) requieren el Gateway en modo servidor y usan memoria temporal. El antispam empieza apagado y requiere confirmación por canal para borrar mensajes.

| Comando | Acceso en modo servidor | Resultado |
| --- | --- | --- |
| `/ayuda [pagina]` | Miembros con acceso a comandos | Lista privada por páginas según tus permisos y las funciones disponibles |
| `/fecha` | Miembros con acceso a comandos | Convierte un [horario de evento](docs/horarios.md) a la hora local de quien lo lee |
| `/cuenta-atras` | Miembros con acceso a comandos | Calcula cuánto falta para un evento o cuánto tiempo pasó |
| `/ping` | Miembros con acceso a comandos | Confirma que el bot responde |
| `/estado` | Gestión del servidor o administración | Tiempo activo, solicitudes aceptadas y denegadas, sesiones y reanudaciones |
| `/diagnostico` | Gestionar servidor | Explica por qué falla una función, qué permiso falta y qué no se pudo comprobar. Ver [diagnóstico](docs/diagnostico.md) |
| `/acceso` | Miembros con acceso a comandos | Muestra en privado qué funciones podés usar. La administración también puede [conceder funciones](docs/accesos.md) a un rol o a una persona |
| `/privacidad` | Miembros con acceso a comandos | Consultá tus datos y las opciones de exportación y borrado |
| `/info` | Miembros con acceso a comandos | Muestra datos del servidor, una cuenta, un rol, un canal, un emoji o el bot |
| `/configurar` | Gestionar servidor | Prepara varios ajustes juntos para revisarlos antes de aplicarlos. Ver [configuración](docs/configurar.md) |
| `/registro` | Gestionar servidor | Activa o pausa el historial de sanciones y define su plazo. Empieza apagado. Ver [historial](docs/historial.md) |
| `/caso` | Aislar temporalmente a miembros | Busca, completa o corrige los casos de moderación guardados |
| `/denuncia` | Miembros, revisión reservada a moderación | Presentá y seguí una denuncia privada |
| `/apelacion` | Persona afectada y equipo de moderación | Pedí que otra persona revise una sanción |
| `/moderacion` | Banear miembros | Gestioná los baneos temporales y revisá tareas pendientes |
| `/modulos` | Gestionar servidor | Consulta, activa, pausa o simula la pausa de funciones sin perder su configuración |
| `/canal` | Gestionar canales | Aplica modo lento, restringe la escritura o recupera el estado anterior. [Guía](docs/contencion.md) |
| `/antiraid` | Gestionar servidor | Detecta oleadas y permite contenerlas con confirmación. [Guía](docs/contencion.md) |
| `/integridad` | Administrador | Compara roles, permisos, canales y webhooks. [Guía](docs/contencion.md) |
| `/proteccion` | Gestionar servidor | Muestra ráfagas de comandos e ingresos sin aplicar sanciones |
| `/antispam` | Gestionar servidor y gestionar mensajes | Observa ráfagas en el canal, permite activar una protección temporal y [ajustar sus límites](docs/reglas.md#ajustar-el-antispam) |
| `/automod` | Gestionar servidor | Crea, prueba y activa reglas nativas de Discord, sin tocar las ajenas. [Guía](docs/reglas.md#reglas-de-automod) |
| `/advertencias` | Aislar temporalmente a miembros | Registra, consulta o retira advertencias temporales |
| `/mis-avisos` | Miembros con acceso a comandos | Muestra tus propias advertencias en privado |
| `/encuesta` | Gestionar servidor | Publica una encuesta en el canal actual |
| `/sorteo` | Gestionar servidor | Elige ganadores distintos de una lista y los anuncia en el canal |
| `/equipos` | Miembros con acceso a comandos | Reparte una lista en equipos equilibrados y te muestra el resultado en privado |
| `/recordatorio` | Gestionar servidor | Programa un aviso en el canal actual |
| `/agenda` | Gestionar servidor | Consulta o cancela avisos pendientes del canal, incluso en pausa |
| `/ticket` | Miembros con acceso a comandos | Pedí ayuda en privado, seguí tu caso, elegí avisos y descargá la conversación. [Guía](docs/soporte.md) |
| `/soporte` | Gestionar servidor y [quienes atienden](docs/soporte.md#quién-ve-cada-caso) | Atiende los casos, los reparte por áreas y muestra cantidades sin nombrar a nadie |
| `/formulario` | Miembros. Crearlo exige Gestionar servidor | Recibe respuestas privadas que lee solo el rol elegido. [Guía](docs/formularios.md) |
| `/faq` | Miembros. Publicar exige Gestionar servidor | Busca preguntas frecuentes y recibe sugerencias. [Guía](docs/formularios.md#preguntas-frecuentes) |
| `/dado`, `/moneda`, `/elegir` | Miembros con acceso a comandos | Tira dados o una moneda, o elige entre varias opciones |
| `/silenciar`, `/desilenciar` | Aislar temporalmente a miembros | Impide que una persona escriba o hable durante el tiempo elegido, o lo revierte |
| `/expulsar` | Expulsar miembros | Saca a una persona del servidor |
| `/banear`, `/desbanear` | Banear miembros | Impide que una persona vuelva a entrar, o lo revierte |
| `/limpiar` | Gestionar mensajes | Borra hasta 100 mensajes recientes del canal |
| `/purga` | Gestionar mensajes | Busca mensajes con filtros, muestra qué borraría y borra solo ese conjunto. [Guía](docs/reglas.md) |
| `/bienvenida`, `/despedida`, `/ajustes` | Gestionar servidor | Publica un mensaje cuando alguien entra o sale, permite probarlo en privado y muestra la configuración. [Guía](docs/bienvenida.md) |
| `/directorio` | Miembros. Cargarlo exige Gestionar servidor | Muestra reglas, canales que podés ver, roles del equipo, recursos y orientación. [Guía](docs/comunidad.md) |
| `/invitaciones` | Gestionar servidor | Crea y caduca invitaciones del bot y cuenta ingresos sin anotar a nadie. [Guía](docs/comunidad.md#invitaciones) |
| `/ausente` | Miembros con acceso a comandos | Avisa que no vas a estar y permite consultar a otra persona. [Guía](docs/comunidad.md#ausencias) |
| `/utilidad` | Miembros con acceso a comandos | Resuelve cuentas, medidas, horarios, colores y enlaces en privado. [Guía](docs/utilidades.md) |
| `/rol-automatico`, `/panel-roles` | Gestionar roles | Da un rol a cada persona nueva y ofrece roles con botones |
| `/verificacion` | Cada persona. Revisar y configurar exige más permisos | Entrega un rol al aceptar las reglas, con revisión humana opcional. [Guía](docs/roles.md) |
| `/roles` | Gestionar roles | Publica paneles con reglas entre roles y entrega roles con vencimiento o en lote. [Guía](docs/roles.md) |
| `/cumple` | Miembros con acceso a comandos | Guarda tu día y mes de cumpleaños. El calendario muestra solo a quienes lo aceptan. [Guía](docs/cumpleanos.md) |
| `/cumple-avisos` | Gestionar servidor | Elige dónde y cuándo saludar a quienes cumplen años |
| `/fuente` | Miembros con acceso a comandos | Código de la versión, licencia, privacidad, términos y contacto |

Las confirmaciones son privadas. Las encuestas, los ganadores, los recordatorios, los paneles y los saludos se publican en sus canales. La [guía de módulos](docs/modulos.md) explica cómo pausar funciones, [hacer un sorteo](docs/modulos.md#sorteos-y-equipos), [programar avisos](docs/modulos.md#recordatorios-del-canal) y leer los recuentos de actividad.

El Gateway en modo servidor recibe eventos de mensajes. El antispam compara tiempos e identificadores en los canales vigilados. El comando `/limpiar` consulta la lista de mensajes recientes. Ninguno analiza el texto. Los filtros de enlaces y adjuntos de `/purga` miran el contenido solo durante la orden y si Discord lo entrega. La [guía de moderación](docs/moderacion.md) explica los permisos y límites. La [guía de bienvenida y roles](docs/bienvenida.md) indica qué activar en Discord. La [guía de cumpleaños](docs/cumpleanos.md) explica cómo se protegen las fechas. Las solicitudes aceptadas incluyen la consulta actual. Los contadores se reinician al cerrar el proceso.

## Probar sin Discord

Instalá [Rust](https://rustup.rs/) 1.88 o posterior y el enlazador de tu plataforma. Desde la raíz ejecutá la versión de consola.

```sh
cargo run --locked -p bot-local -- ayuda ping fuente
cargo run --locked -p bot-local -- --operador ayuda ping reanudar estado
```

La segunda ejecución simula una reanudación y permite ver los contadores. Sin `--operador`, la consola deniega el diagnóstico.

`cargo run --locked -q -p bot-discord -- catalog` muestra el catálogo de Discord en JSON. Podés revisar nombres, permisos predeterminados y opciones antes de registrar comandos. Funciona sin token y no modifica el servidor.

## Iniciar en Discord

1. Instalá la aplicación en un servidor de prueba siguiendo la [guía de Discord](docs/discord.md). No concedas administrador al bot.
2. Compilá con `cargo build --release --locked -p bot-discord`.
3. En Windows, abrí [iniciar.cmd](iniciar.cmd) para habilitar el uso en el servidor. Para probar solo con la cuenta propietaria o con una compilación de desarrollo, usá [prueba.cmd](prueba.cmd). Usá una sola instancia a la vez.
4. Introducí el ID del servidor y el token en la terminal local. Esperá el mensaje de sesión iniciada y probá `/ping`.

En Linux, después de los pasos 1 y 2, seguí la [guía de instalación como servicio](docs/linux.md). Si otra persona aloja tu copia, el [modo HTTP](docs/http.md) funciona sin darle el token.

`.\iniciar.cmd -MostrarFuente` indica qué ZIP ofrecería el ejecutable instalado. Para copias modificadas o independientes, seguí el [procedimiento manual](docs/discord.md#configuración-en-powershell) con las fuentes de tus cambios. Nunca compartas el token en GitHub ni por chat.

## Arquitectura

Las flechas indican dependencias de compilación. Los dos adaptadores usan el mismo contrato.

```mermaid
flowchart LR
    D["Discord · Serenity"] --> A["Aplicación · autorización"]
    D --> S["Almacenamiento local · archivos"]
    L["Consola local"] --> A
    A --> C["Núcleo Rust"]
```

- El [núcleo](crates/core/src/lib.rs) mide [actividad](crates/core/src/activity.rs) con reloj monotónico y contiene las reglas de [calendario](crates/core/src/calendar.rs), [módulos](crates/core/src/modules.rs) y [participación](crates/core/src/community.rs). No tiene dependencias externas.
- La [aplicación](crates/application/src/lib.rs) evalúa capacidades en cada solicitud y devuelve resultados tipados.
- El [almacenamiento local](crates/storage/src/lib.rs) comparte las lecturas y escrituras de los almacenes. Solo depende de la biblioteca estándar de Rust. El adaptador determina el formato y separa los datos por comunidad.
- El [traductor de Discord](adapters/discord/src/translate.rs) interpreta comandos y permisos efectivos. El [cliente](adapters/discord/src/gateway.rs) gestiona la conexión y los eventos. La [consola](adapters/local/src/main.rs) mantiene su propio estado.

La integración con Backspace queda para próximas versiones. La agenda se guarda con los ajustes. Los cumpleaños, los casos de soporte y los formularios se guardan en archivos cifrados separados. Desde la versión 0.6.0 podés hacer [copias verificables y recuperarlas en una carpeta nueva](docs/almacenamiento.md).

## Colaborar

Usá [Issues](https://github.com/ParmenidesEleates/T-CUM3.0/issues/new/choose) para errores y mejoras, [Discussions](https://github.com/ParmenidesEleates/T-CUM3.0/discussions) para preguntas y la [vía privada de seguridad](SECURITY.md) para vulnerabilidades. Omití identificadores reales y conversaciones de usuarios en los reportes.

La [guía de contribución](CONTRIBUTING.md) detalla las pruebas y el flujo de revisión. [GitHub Actions](https://github.com/ParmenidesEleates/T-CUM3.0/actions) verifica formato, Clippy, pruebas y declaraciones de licencia. Se aplica el [código de conducta](CODE_OF_CONDUCT.md).

## Licencia

El código propio se ofrece bajo [GNU Affero General Public License v3 exclusivamente](LICENSE) (`AGPL-3.0-only`), sin garantía. Las dependencias conservan sus licencias. La [guía de distribución](docs/licencia.md) explica cómo preparar las fuentes de una versión y comprobar que compila sin conexión.
