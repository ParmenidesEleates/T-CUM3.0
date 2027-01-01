# Puesta en marcha en Discord

El adaptador usa [Serenity](https://docs.rs/serenity/0.12.5/serenity/) y una conexión saliente al [Gateway](https://docs.discord.com/developers/events/gateway). No necesita un servidor web entrante. Para alojar el bot en un equipo ajeno sin entregarle el token, consultá el [modo HTTP](http.md). El equipo debe permanecer encendido y conectado para operar.

## Actualizar a la 0.13.0

En Windows, con el bot detenido y la configuración anterior conservada, abrí `iniciar.cmd` sin opciones. Ese arranque registra los 55 comandos del servidor. Dejá abierta la consola. Verificá `/ping`, `/ayuda` y `/roles exclusivos`. La verificación, el directorio y el origen de las invitaciones empiezan sin configurar: seguí las guías de [roles](roles.md) y [comunidad](comunidad.md). Para administrar reglas de AutoMod, dale al rol del bot **Gestionar servidor** y seguí la [guía de reglas](reglas.md). Consultá los [permisos de contención](contencion.md) antes de restringir canales. Una instalación con clave de datos admite que la administración active el [historial](historial.md) después de informar al servidor. Si la clave falta y ya hay datos cifrados, recuperá la original.

## Preparación

1. Creá una aplicación de pruebas en el [portal de Discord](https://discord.com/developers/applications) e instalala en el servidor elegido con los alcances `bot` y `applications.commands`. No le concedas administrador. Activá **Server Members Intent** para recibir ingresos y salidas, incluidos los que permiten [dar roles](bienvenida.md) y retirar advertencias, cumpleaños y casos de quienes se van. Dejá desactivados los demás intents privilegiados. El [antispam](moderacion.md#antispam-y-advertencias) usa eventos de mensajes en modo servidor sin pedir **Message Content Intent**. Activarlo es opcional y solo sirve para los filtros de [enlaces y adjuntos](reglas.md#enlaces-y-adjuntos) de `/purga`. No configures una URL de recepción de interacciones.
2. Copiá el ID del servidor usando el modo desarrollador de Discord. Guardá el token del bot de forma privada. No lo envíes al chat, al repositorio ni al historial de comandos.
3. Para habilitar el uso por otras personas, prepará y revisá la [oferta de fuentes](licencia.md). Usá una URL HTTPS pública estable de la versión exacta, sin credenciales, parámetros ni fragmentos. Para probar en privado dejá la URL vacía.
4. Compilá el ejecutable antes de cargar el token.

```powershell
cargo build --release --locked -p bot-discord
```

## Descripción y enlaces para Discord

En **General Information** del [portal de Discord](https://discord.com/developers/applications) completá los campos de la aplicación oficial.

| Campo | Valor |
| --- | --- |
| Description | T-CUM3.0 es un bot libre para Discord. Comprobá si está activo con /ping y consultá su código, privacidad y términos con /fuente. La administración puede usar /estado para revisar el funcionamiento del bot. |
| Privacy Policy URL | https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/PRIVACY.md |
| Terms of Service URL | https://github.com/ParmenidesEleates/T-CUM3.0/blob/main/TERMS.md |

Si operás una instalación propia, verificá la información publicada y que la administración pueda recibir mensajes privados. Adaptá esos enlaces en el portal y en el [traductor](../adapters/discord/src/translate.rs) si cambian las condiciones o el tratamiento de datos.

## Modo servidor en Windows

Usá el lanzador de la misma publicación que compilaste. Antes de habilitar otra versión, detené la instancia anterior con Ctrl+C y abrí [iniciar.cmd](../iniciar.cmd) sin opciones. El inicio manual registra los comandos y arranca el proceso. El inicio automático conserva el registro anterior. No hace falta una nueva invitación si ya está instalado. Para moderar, dale al rol del bot los [permisos necesarios](moderacion.md#preparar-el-bot). Para recibir gente y repartir roles, seguí la [guía de bienvenida](bienvenida.md#preparar-el-bot). El equipo debe seguir encendido.

`.\iniciar.cmd -MostrarFuente` muestra qué enlace usaría el lanzador sin leer credenciales, registrar comandos ni conectarse. Comprobá la descarga por separado. El lanzador consulta `bot-discord.exe --version`. Las compilaciones de desarrollo se prueban con [prueba.cmd](../prueba.cmd) o mediante el procedimiento manual con un enlace propio.

Los ejecutables 0.3.0 y 0.4.0 carecen de esa consulta. Cuando conviven con el lanzador nuevo, este busca la versión en `target/release/fuentes/<SHA-256>.version`. El registro es local y solo sirve para ese ejecutable. Si falta, usá el lanzador de la publicación original o, **solo si verificaste de qué publicación procede el binario**, registrá la versión correspondiente. Por ejemplo, para un ejecutable compilado desde el [ZIP oficial 0.4.0](https://github.com/ParmenidesEleates/T-CUM3.0/releases/download/v0.4.0/T-CUM3.0-0.4.0-sources.zip) sin modificaciones, ejecutá en PowerShell desde la raíz del proyecto.

```powershell
$hash = (Get-FileHash -LiteralPath .\target\release\bot-discord.exe -Algorithm SHA256).Hash
$dir = New-Item -ItemType Directory -Force -Path .\target\release\fuentes
New-Item -ItemType File -Path (Join-Path $dir.FullName "$hash.version") -Value '0.4.0'
.\iniciar.cmd -MostrarFuente
```

[iniciar.cmd](../iniciar.cmd) omite la política de ejecución de scripts de PowerShell solo para ese proceso y no cambia la configuración de Windows. Si una directiva de tu organización bloquea los scripts, sigue vigente.

Ingresá el ID del servidor y pegá el token en la entrada oculta. Si elegís recordar la configuración, el lanzador guarda el ID y el token en `.local/discord.credential.xml` después del registro. [Windows cifra la contraseña de la credencial](https://learn.microsoft.com/en-us/powershell/module/Microsoft.PowerShell.Utility/export-clixml?view=powershell-5.1) para tu usuario y equipo. El ID permanece legible y los procesos de tu cuenta pueden acceder a la credencial. La primera vez también crea la clave de datos en `.local/datos.credential.xml`. Esa clave cifra los [cumpleaños](cumpleanos.md) y permite derivar la clave independiente de [soporte](soporte.md). No compartas estos archivos. Git y el paquete de fuentes los excluyen.

- Para validar el formato sin registrar comandos ni conectarte, ejecutá `.\iniciar.cmd -SoloComprobar`.
- Para cambiar los datos, ejecutá `.\iniciar.cmd -Reconfigurar`. Elegí guardar para reemplazar la copia anterior. Si preferís que no quede ninguna, borrá el archivo de credenciales local.
- Para que el bot arranque al iniciar sesión en Windows, guardá la credencial y ejecutá `.\iniciar.cmd -ActivarInicio`. Se abre minimizado y, si falla o todavía no hay red, reintenta con esperas de 5 segundos a 5 minutos. Para quitarlo, ejecutá `.\iniciar.cmd -DesactivarInicio`. El arranque automático no actualiza el registro de comandos.
- Para una versión modificada, seguí el procedimiento manual y ofrecé las fuentes de tus cambios en tu propio enlace.

## Prueba privada en Windows

Con el bot ya instalado y compilado, ejecutá [prueba.cmd](../prueba.cmd). Ingresá el ID del servidor y el token oculto. El lanzador ignora cualquier URL heredada, registra los comandos del servidor y arranca en modo privado. Los comandos pueden ser visibles para otros miembros, pero solo se procesan los de la cuenta propietaria de la aplicación o del equipo. Si no puede identificarla, el bot no arranca. El comando de estado conserva su requisito de permisos. Para salir, usá Ctrl+C.

### Resultado de la primera prueba en Discord

El 29 de diciembre de 2026 la cuenta propietaria ejecutó los tres comandos en modo privado. Discord mostró las tres respuestas solo al invocante.

1. `/ping` devolvió «Pong».
2. `/estado` informó 70 segundos de actividad, dos solicitudes aceptadas, cero denegadas, una sesión y cero reanudaciones. El contador incluye la consulta de estado.
3. `/fuente` indicó dónde consultar el código y la licencia locales.

La [prueba automatizada](../adapters/discord/src/translate/tests.rs) repite la secuencia con interacciones simuladas y agrega una segunda consulta de estado. Sin otras solicitudes, el contador llega a cuatro. Las llamadas que el filtro privado descarta antes de llegar a la aplicación no incrementan el contador de denegadas.

Queda por probar en Discord el comportamiento con otra cuenta, la reconexión y la descarga de fuentes en modo público.

## Configuración en PowerShell

El programa lee las variables del entorno del proceso. El siguiente ejemplo pide el token con entrada oculta y comprueba el formato de las variables sin conectarse.

```powershell
$env:DISCORD_GUILD_ID = Read-Host 'ID del servidor de pruebas'
$env:BOT_SOURCE_URL = Read-Host 'URL HTTPS pública de las fuentes'
$secreto = Read-Host 'Token del bot' -AsSecureString
$env:DISCORD_TOKEN = [System.Net.NetworkCredential]::new('', $secreto).Password
$secreto.Dispose()
.\target\release\bot-discord.exe check
```

El modo `check` del Gateway avisa cuando falta la clave de datos de cumpleaños y soporte y rechaza una clave con formato inválido. Comprueba el formato sin intentar abrir los archivos cifrados. Si definiste `DISCORD_PUBLIC_KEY`, el ejecutable interpreta `check` como una comprobación del modo HTTP. El lanzador de Windows aísla el Gateway de esa variable. A partir de la versión 0.5.0 podés elegir explícitamente `check gateway` o `check http` en la misma terminal. El modo HTTP rechaza un token presente.

El modo `check` no valida la identidad, la disponibilidad del enlace ni el acceso al servidor. Verificá la descarga por separado. Durante esta sesión, otros procesos iniciados desde la misma terminal pueden heredar el token.

## Registro e inicio

Desde la versión 0.5.0, `bot-discord catalog` muestra el JSON que esta compilación usaría para registrar los comandos. Funciona sin credenciales ni conexión a Discord. El listado incluye los módulos en pausa y muestra los permisos predeterminados. Para consultar lo que está habilitado para tu cuenta en el servidor, usá `/ayuda`.

Ejecutá `register` en la primera instalación o cuando cambie el catálogo. Cada [registro por servidor](https://docs.discord.com/developers/interactions/application-commands#create-guild-application-command) puede actualizar un comando homónimo de esta aplicación. Conserva los demás. Si falla a mitad del registro, revisá los permisos y repetí la operación.

```powershell
.\target\release\bot-discord.exe register
.\target\release\bot-discord.exe run
```

En modo privado, probá desde la cuenta propietaria. En modo público, probá `/ping` y `/fuente` con una cuenta común y `/estado` con una cuenta que gestione el servidor. Compará `/ayuda` con ambas cuentas. Solo la segunda debería ver `/estado` en la lista. Confirmá que las respuestas solo aparezcan para el invocante. El adaptador usa los [permisos efectivos del miembro](https://docs.discord.com/developers/resources/guild#guild-member-object). Ante permisos ausentes, la aplicación deniega el acceso al diagnóstico. Rechaza mensajes privados, comandos globales y servidores ajenos.

Para detener el proceso usá Ctrl+C. Al terminar, cerrá la terminal o eliminá la variable con `Remove-Item Env:DISCORD_TOKEN`.
