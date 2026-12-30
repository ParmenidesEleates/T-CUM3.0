# Política de privacidad de T-CUM3.0

Vigente desde el 29 de diciembre de 2026 · [Términos de servicio](TERMS.md)

La administración del servidor de Discord donde usás T-CUM3.0 gestiona su propia instalación. Esta política describe la versión del [proyecto](https://github.com/ParmenidesEleates/T-CUM3.0) que ofrece los comandos `/ping`, `/estado`, `/fuente`, los de [moderación](docs/moderacion.md), los de [bienvenida y roles](docs/bienvenida.md) y los de [cumpleaños](docs/cumpleanos.md). Si usás una copia modificada, consultá la política de quien la opera.

## Qué datos recibe el bot

Cuando ejecutás un comando o presionás un botón del bot, [Discord envía una interacción](https://docs.discord.com/developers/interactions/receiving-and-responding#interaction-object) al equipo que aloja el bot.

| Datos | Uso |
| --- | --- |
| Identificadores de cuenta, servidor y canal, datos de perfil, roles y permisos que incluye Discord | Comprobar el servidor y el acceso. En modo privado, el bot compara tu identificador con el de la cuenta propietaria. |
| Comando, identificador de la interacción y credencial temporal de respuesta | Procesar el pedido y enviar a Discord una respuesta visible solo para vos. |
| Persona elegida en un comando de moderación, sus roles y el motivo | Comprobar la jerarquía de roles y pedir la acción a Discord. |
| Lista de hasta 100 mensajes recientes del canal al usar `/limpiar` | Elegir qué mensajes borrar según su fecha, su autor y si están fijados. El bot no usa el contenido. |
| Avisos de Discord cuando alguien entra, sale o cambia su perfil en el servidor, con sus datos de perfil y roles | Publicar la bienvenida o la despedida y dar el rol automático, si la administración los activó. Los demás avisos se descartan. |
| Rol elegido en un panel y tus roles actuales | Darte el rol o quitártelo. |
| Tu día y mes de cumpleaños, si usás `/cumple guardar` | Publicar ese día un saludo que te menciona y que ve todo el canal. El bot no pide el año. |
| Tiempo de actividad y totales de solicitudes aceptadas y denegadas, sesiones y reanudaciones | Mostrar diagnósticos agregados a quienes pueden gestionar el servidor. |

Fuera de `/limpiar`, el bot no consulta las conversaciones de los canales. No guarda un historial de comandos por persona. No vende datos ni los utiliza para publicidad o entrenamiento de IA.

## Conservación y acceso

El bot procesa cada interacción en memoria mientras la atiende. Mantiene los contadores y, en modo privado, el identificador de la cuenta propietaria hasta que se cierra el proceso. Si el servidor pide aceptar reglas, recuerda en memoria el identificador de cada persona nueva hasta que las acepta, sale o se cierra el proceso. La consola muestra el estado de la conexión y errores generales. Salvo los ajustes que define la administración y los cumpleaños, la aplicación no escribe en disco el contenido de las interacciones.

La administración controla el equipo y la configuración local. Si opta por recordarlos, el lanzador de Windows guarda el ID del servidor y el token cifrado del bot en un archivo local hasta que la administración lo elimine o reemplace. En Linux, el instalador guarda el ID y el token cifrado con una clave del equipo hasta que se desinstala el bot. La [guía de instalación](docs/discord.md) explica cómo borrarlo. Nunca tenés que enviar tu contraseña ni un token personal para usar el bot.

El bot guarda en un archivo local los canales, roles y textos que configura la administración. Los mensajes de bienvenida mencionan a la persona y los de despedida muestran su nombre de usuario. Ambos quedan en el canal hasta que alguien los borre.

El bot guarda tu identificador de cuenta con tu día y mes de cumpleaños solo si los cargás. El archivo está cifrado en el equipo que aloja el bot. Quien controla ese equipo puede llegar a leerlo, porque el bot lo descifra para saludar. Los comandos no le muestran tu fecha a nadie más. Podés consultarla con `/cumple ver` y eliminarla en el momento con `/cumple borrar`. También se borra cuando salís del servidor. Si en ese momento el bot está desconectado o no recibe los avisos de salida, se borra el día de tu cumpleaños, a más tardar un año después. Los saludos ya publicados quedan en el canal.

Al moderar, Discord guarda en el registro de auditoría del servidor la acción, la persona afectada, quién la pidió y el motivo. El bot no conserva una copia. También registra los roles que entrega el bot. El modo HTTP no permite moderar ni usar la bienvenida, los roles y los cumpleaños.

En el modo HTTP, el equipo que aloja el bot no recibe el token, pero recibe los mismos datos de cada interacción mientras la atiende. Para rechazar pedidos repetidos, el bot recuerda en memoria el identificador de cada interacción durante unos minutos. El proxy o túnel que descifra la conexión también puede ver esos datos. La administración debe informar qué servicio usa.

Discord procesa los comandos, las respuestas y los mensajes de soporte según su [política de privacidad](https://discord.com/privacy). El bot no transmite tus interacciones a GitHub. Si abrís los enlaces al código o a la documentación, GitHub procesa tu visita según su [política de privacidad](https://docs.github.com/es/site-policy/privacy-policies/github-general-privacy-statement).

## Consultas, corrección y eliminación

**Mensaje privado a la administración del servidor de Discord donde se usa el bot.**

Podés solicitar acceso, corrección o eliminación de tus datos y avisar de un incidente. Indicá el comando y la hora aproximada si sirven para identificar el caso. Evitá compartir información sensible o publicar detalles en GitHub. La administración revisará el pedido y te dirá qué datos conserva y qué medidas tomó. Para gestionar datos que solo conserva Discord, usá el [soporte de Discord](https://support.discord.com/hc/es/requests/new).

Los cambios en el tratamiento de datos se reflejarán en esta página con su fecha de vigencia.
