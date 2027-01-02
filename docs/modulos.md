# Módulos y actividad del servidor

Estos comandos están disponibles en el Gateway desde la versión 0.5.0. Para cambiar la configuración necesitás **Gestionar servidor**. La ayuda de cada miembro depende de las funciones disponibles y sus permisos. Los comandos registrados en Discord pueden seguir apareciendo en el menú aunque estén en pausa.

## Pausar una función

1. Abrí `/modulos ver` y revisá qué está activo.
2. Usá `/modulos desactivar` y elegí un módulo. Por ejemplo, elegí **Roles automáticos y paneles** para detener el reparto de roles.
3. Comprobá el estado con `/modulos ver` y consultá `/ayuda` con una cuenta que tuviera acceso a esa función.
4. Para reanudar, usá `/modulos activar` y elegí el mismo módulo.

Al pausar **Moderación**, el bot deja de procesar los vencimientos de baneos temporales. Revisá `/moderacion pendientes`. Cuando reanudes, el bot comprobará los vencimientos atrasados.

Desde la versión 0.9.0 también podés usar estas acciones.

- `/modulos simular` muestra qué comandos se detendrían al pausar un módulo, sin pausarlo.
- `/modulos dependencias` enumera lo que necesita cada módulo para funcionar.
- `/modulos restablecer` vuelve a activar todos los módulos. Pide confirmación y conserva los demás ajustes.

Para preparar la bienvenida, la despedida y el rol automático juntos, usá [un borrador](configurar.md). Para que alguien organice encuestas, sorteos o recordatorios sin gestionar el servidor, concedele un [acceso](accesos.md).

| Módulo | Qué queda en pausa | Qué se conserva |
| --- | --- | --- |
| Moderación | Sanciones, limpieza, [purgas, activación de reglas](reglas.md), [antispam y gestión de advertencias](moderacion.md#antispam-y-advertencias) | Las sanciones previas siguen vigentes. Cada miembro puede consultar sus propias advertencias. Se suspenden los desbaneos automáticos y las nuevas restricciones de [contención](contencion.md). La restauración de canales y los avisos siguen activos. Las [reglas de AutoMod activas](reglas.md#pausa-y-cierre) siguen funcionando en Discord |
| Bienvenida y despedida | Mensajes de ingreso y salida, y su configuración | Canales, textos, imagen y botón elegidos |
| Roles automáticos y paneles | Asignación automática, publicación de paneles, botones de paneles existentes, [roles temporales nuevos, cambios en lote y aceptación de la verificación](roles.md) | Roles ya entregados, paneles publicados y configuración. Siguen los vencimientos, las consultas y el rechazo de pedidos |
| Encuestas | Publicación de encuestas nuevas con el bot | Encuestas que ya se publicaron en Discord |
| Dados, moneda, elección y utilidades | `/dado`, `/moneda`, `/elegir` y [`/utilidad`](utilidades.md) | El bot no guarda un historial de resultados |
| Sorteos y equipos | Los sorteos nuevos y el reparto de equipos | Los anuncios de ganadores que ya están en el canal |
| Recordatorios del canal | La creación y el envío de avisos | La consulta y cancelación de pendientes. Los avisos vencen una hora después del horario elegido |

Los módulos empiezan activos al actualizar desde la versión 0.4.0. Cada acción sigue necesitando sus permisos y, según el caso, configuración previa. Pausar un módulo afecta a los pedidos siguientes. No revierte una acción ya enviada. Si pausás la moderación y necesitás levantar una sanción, podés usar las herramientas propias de Discord.

El [directorio, las invitaciones y las ausencias](comunidad.md) no dependen de un módulo. Así se puede caducar una invitación en cualquier momento.

El [soporte](soporte.md) tiene su propia pausa con `/soporte desactivar`, que también detiene los avisos privados. Los [formularios y las preguntas frecuentes](formularios.md) no dependen de un módulo, para que cada persona pueda retirar lo que escribió. Un formulario deja de recibir respuestas con `/formulario cerrar`.

Los [cumpleaños](cumpleanos.md) se administran por separado con `/cumple-avisos`. Desactivar los saludos conserva las fechas y permite consultar o borrar la propia mientras el almacén cifrado esté disponible.

## Encuestas y utilidades

Con **Gestionar servidor** podés publicar una encuesta en el canal donde ejecutás el comando. El bot necesita permiso para enviar mensajes y crear encuestas en ese canal. La confirmación es privada y la encuesta queda a la vista del canal.

Por ejemplo, usá `/encuesta` con la pregunta `¿Cuándo jugamos?`, las opciones `Viernes | Sábado | Domingo` y la duración `48`. Si activás `varias`, cada persona puede votar más de una opción. Por defecto se elige una sola y la votación dura 24 horas. Se admiten de 1 a 768 horas, una pregunta de hasta 300 caracteres y entre 2 y 10 opciones de hasta 55 caracteres cada una.

Cualquier miembro puede usar estas tres utilidades si están activas. Solo quien ejecuta el comando ve el resultado.

| Comando | Ejemplo | Límites |
| --- | --- | --- |
| `/dado` | Con `caras` en 20 y `cantidad` en 3, muestra las tres tiradas y la suma | Entre 1 y 20 dados de 2 a 1000 caras. Sin opciones, tira un dado de 6 caras |
| `/moneda` | Devuelve cara o cruz | Sin opciones |
| `/elegir` | Con `opciones` en `Pizza \| Empanadas`, elige una de las dos | De 2 a 20 opciones de hasta 100 caracteres cada una |

En `/encuesta` y `/elegir`, separá las opciones con `|`. La lista completa admite hasta 1000 caracteres. Evitá opciones vacías o repetidas. El bot agrupa espacios consecutivos e ignora las diferencias de mayúsculas al buscar duplicados.

## Sorteos y equipos

Usá una lista de nombres o alias separados por `|`. El bot no consulta la lista de miembros ni lee mensajes para armarla. Revisala antes de enviarla. Dos alias de una misma persona cuentan como dos participantes y nombres que se ven parecidos pueden tener caracteres distintos.

- Para sortear dos lugares, usá `/sorteo participantes:Ana | Beto | Caro ganadores:2`. Requiere **Gestionar servidor**. Se admiten de 1 a 10 ganadores. Si omitís la cantidad, se elige uno. El bot publica solo la cantidad de participantes y los nombres ganadores en el canal actual, sin notificar a las personas mencionadas. Esto también ocurre si la cuenta propietaria prueba el comando en modo privado.
- Para formar dos grupos, usá `/equipos participantes:Ana | Beto | Caro | Dani | Eva cantidad:2`. Cualquier miembro puede pedir de 2 a 10 equipos. Cada nombre aparece una sola vez. En este ejemplo, un equipo tendrá tres personas y el otro dos. Solo vos ves el resultado.

La lista admite de 2 a 30 nombres. El máximo es de 400 unidades UTF-16 en total y 40 por nombre. Muchos emojis ocupan dos o más. Los nombres no pueden estar vacíos, repetirse cambiando solo las mayúsculas ni contener saltos de línea o acentos graves. También se rechazan ciertos caracteres invisibles y de dirección de texto. La cantidad de equipos o ganadores no puede superar la de participantes.

El bot elige al azar sin repetir nombres y no guarda la lista ni un historial de resultados. Si no recibís la confirmación de un sorteo, revisá el canal antes de volver a pedirlo. Un comando nuevo genera otro sorteo.

## Recordatorios del canal

Se necesita **Gestionar servidor**, una instalación del Gateway en modo público con almacenamiento y un canal donde el bot pueda escribir. La agenda es independiente de los saludos de cumpleaños.

El modo de prueba privada no ofrece los comandos de agenda ni entrega recordatorios. Al arrancar valida todo el archivo de ajustes, incluida la agenda, si se configuró una carpeta de datos. Si el archivo está dañado, el bot se detiene y conserva el original. Usá otra carpeta para la prueba privada.

1. En el canal de destino, usá `/recordatorio minutos:45 texto:Arranca la partida`. El bot confirma en privado el horario y el identificador del aviso. Al llegar la hora, el texto será visible en ese canal, sin enviar notificaciones por menciones.
2. Con `/agenda ver` consultá los próximos avisos del canal en privado, hasta cinco por página. Para avanzar usá `/agenda ver pagina:2`. La vista puede acortar el texto, pero conserva el identificador completo.
3. Para cancelar, volvé al mismo canal, elegí `/agenda cancelar` y pegá el identificador en `id`. Otra persona con el mismo permiso en ese canal también puede cancelarlo. El comando no permite consultar ni cancelar avisos de otros canales.

Podés elegir de 1 a 43 200 minutos (30 días) y hasta 400 unidades UTF-16 de texto. El límite de 50 pendientes es compartido por todos los canales de la comunidad. Usá texto apto para compartir. La agenda se guarda sin cifrar junto a los ajustes.

Al conectarse y aproximadamente cada 15 segundos, el bot comprueba los vencimientos. Si el módulo está en pausa, todavía podés consultar y cancelar. Al reactivarlo o reiniciar el bot, los avisos con hasta una hora de atraso se pueden publicar. Los más antiguos se descartan, incluso durante la pausa.

Para evitar duplicados, el bot retira cada aviso del archivo antes de enviarlo. Si falla la escritura, el aviso queda pendiente y se vuelve a intentar dentro del plazo. Si el proceso se interrumpe después de retirarlo, Discord rechaza el envío o se agotan los 30 segundos de espera, el aviso puede perderse. Una cancelación tampoco puede detener un envío que ya comenzó.

Durante el cierre ordenado, el bot deja de retirar avisos y espera hasta tres segundos a que terminen los envíos en curso. Si la consola avisa que se agotó ese plazo, revisá el canal antes de repetir un aviso o saludo. Los que todavía estaban en la agenda siguen sujetos al margen de una hora.

## Qué guarda el bot

El archivo local `ajustes-ID.json` contiene los ajustes de esa comunidad. El campo `disabled_modules` contiene los nombres internos de los módulos pausados. El campo `reminders` contiene los avisos pendientes. El campo `antispam` contiene límites y exclusiones, y `automod`, las reglas de Discord que creó el bot con sus palabras. Sin una carpeta de datos configurada podés consultar el estado de los módulos, pero no guardar cambios ni usar la agenda. Si el bot informa un error de escritura, revisá el espacio libre y los permisos de la carpeta antes de volver a intentarlo.

Desde la versión 0.6.0, el primer guardado correcto agrega `version` (formato 1) y `guild` (ID del servidor). Abrir un archivo anterior conserva sus bytes. En esos archivos solo el nombre identifica al servidor, así que comprobá su origen antes de usarlos. Si el bot detecta otra comunidad, un formato incompatible o campos desconocidos, se detiene sin reescribir los ajustes. Conservá el original mientras revisás el problema.

La versión 0.12.0 usa el formato 2 cuando hay límites, exclusiones o reglas guardadas. Sin ellos mantiene el formato 1. Las versiones anteriores rechazan el formato 2 sin modificar el archivo. Para volver a la 0.11.0 usá una copia de los ajustes hecha antes del cambio. Desde la 0.13.0, el formato 3 aparece al guardar una imagen, el botón de guía o `{cantidad}` en una bienvenida o despedida, y la 0.12.0 lo rechaza del mismo modo.

Antes de mover la instalación, detené el proceso y prepará una [copia verificada](almacenamiento.md) de los ajustes, las fechas y los casos de soporte. Conservá la clave de datos por separado. Si volvés a 0.5.0 y guardás ajustes creados con la 0.6.0, el archivo pierde los campos `version` y `guild`. La versión 0.4.0 además desconoce la agenda y los módulos pausados. Conservá la copia original aparte y revisá los permisos antes de dar acceso a miembros. Al restaurar una agenda, revisá los avisos que ya se enviaron para evitar duplicados.

## Interpretar la actividad

`/proteccion` requiere **Gestionar servidor** y muestra dos recuentos agregados en memoria. Cada segundo nuevo desplaza la ventana de observación. El bot conserva los recuentos si debe reconectarse sin eventos de miembros. Al reiniciar el proceso, vuelven a cero.

| Señal | Ventana | Cuándo indica una ráfaga |
| --- | --- | --- |
| Comandos del servidor | 10 segundos | 30 o más |
| Ingresos de personas | 60 segundos | 10 o más |

Se cuentan los comandos reconocidos del servidor, incluidos los denegados por permisos, los de módulos en pausa y la propia consulta a `/proteccion`. Los botones quedan fuera del recuento. Los ingresos excluyen a los bots y a otras comunidades.

Una ráfaga puede ser normal durante un evento. El informe de `/proteccion` no aplica sanciones ni identifica a las personas que participaron. La [protección de mensajes](moderacion.md#antispam-y-advertencias) se gestiona por separado con `/antispam` en cada canal.

Cuando la instancia no recibe eventos de ingreso, el informe indica que faltan datos. Para recibirlos en modo servidor, consultá la [configuración de eventos de miembros](bienvenida.md#preparar-el-bot). El modo HTTP sin token carece de estos comandos del Gateway.
