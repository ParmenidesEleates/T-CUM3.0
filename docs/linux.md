# T-CUM3.0 en Linux

El mismo ejecutable estático funciona en Debian, Arch Linux, Fedora, Alpine y sus derivados, en equipos x86_64 y ARM64. Con systemd 250 o posterior podés instalarlo como servicio. Debian 12 ya cumple ese requisito.

Esta guía instala el bot con el token de tu aplicación. Si otra persona administra el equipo, usá el [modo HTTP](http.md), que no lo necesita. Instalalo solo en un equipo de confianza, porque quien administra el equipo puede acceder al token. No lo tengas activo en dos equipos a la vez.

## Compilar

Instalá Rust 1.88 o posterior y un compilador de C. Desde la raíz del proyecto ejecutá:

```sh
cargo build --release --locked -p bot-discord
```

## Instalar como servicio

Prepará el ID del servidor y el token siguiendo la [guía de Discord](discord.md).

```sh
sudo bash deploy/linux/instalar.sh target/release/bot-discord
```

El instalador pide los datos, oculta el token y registra los comandos. El bot arranca con el equipo y se reinicia si falla. Indicá la URL de las fuentes de la versión que instalás. Si la dejás vacía, solo responde a la cuenta propietaria de la aplicación.

[systemd cifra el token](https://systemd.io/CREDENTIALS/) con una clave del equipo y se lo entrega solo al servicio. El archivo cifrado no sirve en otro equipo. Si cambiás el arranque seguro o el módulo TPM, puede que tengas que instalarlo de nuevo.

El servicio corre con un usuario temporal sin privilegios, ve el sistema en modo de solo lectura y no genera volcados de memoria ni usa swap. Los [ajustes del servidor](bienvenida.md#dónde-se-guardan-los-ajustes) quedan en una carpeta privada del servicio.

| Acción | Comando |
| --- | --- |
| Ver el estado | `systemctl status t-cum3` |
| Ver los mensajes | `sudo journalctl -u t-cum3` |
| Detenerlo | `sudo systemctl stop t-cum3` |
| Cambiar el token o actualizar | Volvé a ejecutar el instalador |
| Eliminar el bot, la credencial, los ajustes y los cumpleaños | `sudo bash deploy/linux/instalar.sh --desinstalar` |

## Sin systemd

En Alpine, Void y otros sistemas podés ejecutar el bot desde una terminal. El token queda en la memoria de esa sesión y no se guarda en disco.

```sh
printf 'ID del servidor: '; read -r DISCORD_GUILD_ID
printf 'Token: '; stty -echo; read -r DISCORD_TOKEN; stty echo; echo
export DISCORD_GUILD_ID DISCORD_TOKEN
./target/release/bot-discord register && ./target/release/bot-discord run
unset DISCORD_TOKEN
```

Para guardar la configuración de la [bienvenida y los roles](bienvenida.md), exportá `BOT_DATA_DIR` con la ruta de una carpeta antes de ejecutar `run`. Los [cumpleaños](cumpleanos.md), el [soporte privado](soporte.md), los accesos, el [historial](historial.md), la [contención](contencion.md), la [verificación y los roles](roles.md) el [directorio, las invitaciones y las ausencias](comunidad.md) y los [formularios y las preguntas frecuentes](formularios.md) también necesitan `BOT_DATA_KEY`. Si hay archivos cifrados pero falta la clave original, el instalador del Gateway se detiene antes de modificar el servicio.

Conservá la clave de datos protegida y separada de las copias. La credencial cifrada de systemd puede depender del equipo original. Antes de migrar, comprobá que podés abrir los archivos cifrados en el destino. Las [herramientas de recuperación](almacenamiento.md#uso-directo) no están probadas con el servicio de systemd. Ensayá la restauración en una carpeta aparte y conservá los originales.

Para que arranque con el equipo, configurá el gestor de servicios de tu sistema. El bot acepta el token en `DISCORD_TOKEN` o en un archivo `discord_token` dentro de `$CREDENTIALS_DIRECTORY`.
