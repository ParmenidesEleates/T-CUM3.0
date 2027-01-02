# Almacenamiento y copias

Disponible desde la versión 0.6.0.

El bot guarda los datos de cada servidor en su [carpeta local](bienvenida.md#dónde-se-guardan-los-ajustes). `ID` es el identificador del servidor de Discord.

| Archivo | Contenido | Protección |
| --- | --- | --- |
| `ajustes-ID.json` | Canales, roles, textos, módulos en pausa, agenda, límites del antispam y reglas de AutoMod del bot | **Sin cifrar** |
| `cumples-ID.bin` | [Cumpleaños](cumpleanos.md) | Cifrado con la clave de datos |
| `soporte-ID.bin` | [Casos de soporte, áreas y respuestas preparadas](soporte.md) | Cifrado con la clave de datos |
| `historial-ID.bin` | [Historial de moderación](historial.md) | Cifrado con la clave de datos |
| `revisiones-ID.bin` | Denuncias y apelaciones | Cifrado con la clave de datos |
| `contencion-ID.bin` | Restricciones, alertas e inventarios | Cifrado. **No se copia**. Antes de migrar, [levantá las restricciones](contencion.md) o trasladá el archivo vigente con el bot detenido. |
| `ingreso-ID.bin` | [Verificación, paneles y roles temporales](roles.md) | Cifrado. **No se copia**. Antes de migrar, resolvé los roles temporales o trasladá el archivo vigente con el bot detenido. |
| `comunidad-ID.bin` | [Directorio, invitaciones y ausencias](comunidad.md) | Cifrado. **No se copia**. Tiene códigos de invitación vigentes y ausencias con plazo. Para conservar el directorio, trasladá el archivo vigente con el bot detenido. |
| `atencion-ID.bin` | [Formularios, respuestas y preguntas frecuentes](formularios.md) | Cifrado. **No se copia**. Una copia vieja traería respuestas ya borradas. Para conservarlo, trasladá el archivo vigente con el bot detenido. |
| `soporte-ID.lugar` | Número al azar que identifica la carpeta donde se usan los casos | Sin cifrar y sin datos personales. **No se copia** |
| `sanciones-ID.bin` | Tareas de moderación | Cifrado con la clave de datos. **No se copia** |
| `accesos-ID.bin` | [Accesos concedidos](accesos.md) | Cifrado con la clave de datos. **No se copia** |

Las copias se hacen sin conexión y sin token. Incluyen los archivos que existan de los cinco primeros y un `manifiesto.json` con sus tamaños y sumas SHA-256. No incluyen la contención, la verificación, los paneles de `/roles`, el directorio, las invitaciones, las ausencias, los formularios, las preguntas frecuentes, las tareas de moderación, los accesos concedidos, la clave de datos, el token, los archivos temporales ni los datos de otros servidores.

## Antes de empezar

1. **Detené el bot** con Ctrl+C o detené el servicio, y esperá a que termine. Ningún comando comprueba si sigue activo, tampoco la verificación.
2. Usá carpetas locales de confianza en las que ningún otro programa o persona escriba durante la operación.
3. Comprobá de qué instalación salió cada archivo y que el ID de su nombre sea el de tu servidor. Repetilo antes de recuperar una copia.
4. Elegí un destino que todavía no exista y esté fuera de la carpeta de origen. Es obligatorio, y la carpeta que lo contiene sí debe existir. Por privacidad, te recomendamos que también esté fuera del proyecto.
5. Si hay cumpleaños, casos de soporte, historial o revisiones, prepará la clave de datos original. Hace falta para crear, verificar y recuperar.

> [!IMPORTANT]
> Los ajustes y los cumpleaños cambian de formato solo cuando se usa algo nuevo: una imagen, el botón de guía o `{cantidad}` en un mensaje, o las preferencias de `/cumple visibilidad` y `/cumple saludo`. Desde ese momento la versión 0.12.0 rechaza ese archivo sin modificarlo. Para volver atrás, usá una copia anterior o quitá antes esas opciones.

> [!NOTE]
> Los ajustes de la versión 0.5.0 o anteriores no indican a qué servidor pertenecen. Hasta el primer guardado con la versión nueva, [solo el nombre del archivo los asocia](modulos.md#qué-guarda-el-bot). Si alguien lo renombró con otro ID antes de la copia, la creación y la verificación no pueden detectarlo. Copiar o recuperar no agrega ese dato.

## En Windows

Necesitás Windows PowerShell 5.1 y el bot compilado en `target\release`. Abrí PowerShell en la carpeta del proyecto y reemplazá el ID y las rutas del ejemplo.

```powershell
# Crear una copia
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\respaldo.ps1 crear -Servidor 123456789012345678 -Origen .local -Destino "D:\Copias\bot 2026-12-30" -ClaveXml .local\datos.credential.xml

# Verificarla, sin modificar nada
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\respaldo.ps1 verificar -Servidor 123456789012345678 -Origen "D:\Copias\bot 2026-12-30" -ClaveXml .local\datos.credential.xml

# Recuperarla en una carpeta nueva
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\respaldo.ps1 restaurar -Servidor 123456789012345678 -Origen "D:\Copias\bot 2026-12-30" -Destino "D:\Copias\recuperado" -ClaveXml .local\datos.credential.xml
```

Si solo hay ajustes, omití `-ClaveXml`. Escribí las rutas entre comillas si tienen espacios, sin una barra invertida al final.

`-ClaveXml` recibe el archivo que creó `iniciar.cmd`. El script no crea ni modifica claves y tampoco usa la que tengas en `BOT_DATA_KEY`. Abre la clave en memoria y se la entrega solo al proceso del bot, que no recibe las demás variables de tu sesión.

## Uso directo

En Linux y otros sistemas usá el ejecutable. La integración continua crea, verifica y recupera ajustes ficticios con el ejecutable estático en x86_64 y ARM64. Los archivos cifrados se prueban solo en x86_64. **La recuperación de un servicio de systemd no está probada.** Ensayá en una carpeta aparte y conservá los originales.

Los argumentos van en este orden.

```text
bot-discord backup create <ID> <origen> <destino-nuevo>
bot-discord backup verify <ID> <copia>
bot-discord backup restore <ID> <copia> <destino-nuevo>
```

Si hay archivos cifrados, el ejecutable lee la clave de `BOT_DATA_KEY` o de un archivo `data_key` dentro de `$CREDENTIALS_DIRECTORY`. No la escribas como argumento ni la dejes en el historial de la terminal.

El comando termina con el código 0 si la operación se completó y con otro código si falló. El script de Windows conserva ese código.

## Volver a usar los datos

`restaurar` deja los archivos en una carpeta nueva. **No reemplaza los datos de la instalación ni inicia el bot.** El paso final es manual.

> [!WARNING]
> Una copia antigua puede traer de vuelta avisos cancelados, cumpleaños borrados, casos eliminados y datos de personas que ya salieron del servidor. Al iniciar, el bot puede publicar los avisos y saludos pendientes. Revisá la fecha de la copia y los pedidos de borrado posteriores antes de usarla.

1. Detené el bot.
2. Mové los archivos actuales de ese servidor, `ajustes-ID.json`, `cumples-ID.bin`, `soporte-ID.bin`, `historial-ID.bin` y `revisiones-ID.bin`, a otra carpeta protegida. No los borres hasta terminar.
3. Copiá los archivos recuperados a la carpeta de datos. No cambies las credenciales que haya en ella.
4. Comprobá que la instalación use la misma clave de datos que la copia. Otra clave no abre los archivos cifrados.
5. Iniciá el bot y revisá los ajustes con los comandos de administración. Si algo falla, detenelo y devolvé los archivos anteriores a su lugar.
6. Las tareas de moderación se excluyen para que restaurar una copia vieja no reactive una sanción cancelada. Antes de migrar, revisá `/moderacion pendientes` y conservá la instalación original detenida. En un equipo nuevo, conciliá los baneos en Discord. Sin la cola activa, los temporales pueden seguir vigentes hasta que los retires manualmente.
7. Revisá `/acceso listar`. Si recuperaste los datos en otra carpeta, volvé a conceder los accesos que sigan haciendo falta.
8. Revisá `/soporte colas`. En una carpeta nueva, las áreas vuelven sin roles, los casos sin responsable y los avisos privados apagados. Así, una copia vieja no devuelve accesos que ya quitaste ni repite avisos. Volvé a agregar los roles que correspondan.

Si los casos se recuperan en la misma carpeta, conservan todo lo que tenía la copia. Comparalo con lo que cambió desde entonces.

En un servicio de Linux, los archivos deben conservar el propietario y los permisos de los que reemplazan.

## Guardar la clave por separado

La copia no contiene la clave. Sin ella, los cumpleaños, los casos de soporte, el historial y las revisiones no se pueden recuperar.

- En Windows, `datos.credential.xml` solo se puede abrir con el mismo usuario en el mismo equipo. Copiar ese archivo a otra computadora no alcanza para recuperar los datos.
- En Linux, la credencial cifrada por systemd puede depender del equipo original. No cuentes con abrirla en otro.

Para poder recuperar los datos en otro equipo, necesitás conservar los 64 dígitos de la clave en un gestor de contraseñas o un medio cifrado, lejos de la copia. El bot no ofrece un comando para mostrarlos.

## Privacidad y límites

- Tratá la copia como datos personales. Los ajustes y los avisos de la agenda se pueden leer sin la clave. Guardala en una carpeta privada o en un disco cifrado.
- Los borrados que hace el bot no llegan a las copias. Eliminá las que ya no necesites y considerá los 30 días de conservación de los [casos de soporte](soporte.md#límites-y-conservación).
- El manifiesto detecta daños accidentales. No demuestra quién hizo la copia ni impide que alguien la modifique junto con el manifiesto.
- La verificación rechaza una copia con archivos agregados, faltantes o modificados. No guardes notas dentro de esa carpeta.
- Cada archivo puede ocupar hasta 64 MiB. Los enlaces simbólicos no se aceptan como archivos de datos.
- Si la operación se interrumpe, puede quedar una carpeta terminada en `.parcial` junto al destino, con archivos incompletos. No la uses como copia. Revisala y borrala antes de reintentar, o elegí otro destino.
- Un corte de energía puede afectar incluso una operación recién terminada. No hay garantía de que todo haya llegado al disco. Después de un corte, verificá la copia. Si estabas recuperando datos, repetí la recuperación en otra carpeta nueva. Conservá los originales hasta comprobar el resultado.
- Las copias no se programan ni se envían a otro lugar. Conservá al menos una en otro disco y verificala cada tanto.
