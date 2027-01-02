# Política de privacidad de T-CUM3.0

Versión 0.14.0 · [Términos de servicio](TERMS.md) · [Política de la versión 0.13.0](https://github.com/ParmenidesEleates/T-CUM3.0/blob/v0.13.0/PRIVACY.md)

La administración del servidor de Discord donde usás T-CUM3.0 gestiona su propia instalación. Esta política describe la versión 0.14.0 del [proyecto](https://github.com/ParmenidesEleates/T-CUM3.0) y sus [módulos](docs/modulos.md). Si usás una copia modificada, consultá la política de quien la opera.

## Qué datos recibe el bot

Cuando ejecutás un comando o presionás un botón del bot, [Discord envía una interacción](https://docs.discord.com/developers/interactions/receiving-and-responding#interaction-object) al equipo que aloja el bot.

| Datos | Uso |
| --- | --- |
| Identificadores de cuenta, servidor y canal, datos de perfil, roles y permisos que incluye Discord | Comprobar el servidor y el acceso y mostrarte los comandos disponibles en `/ayuda`. En modo privado, el bot compara tu identificador con el de la cuenta propietaria. |
| Comando, identificador de la interacción y credencial temporal de respuesta | Procesar el pedido y enviar a Discord una respuesta visible solo para vos. |
| Página de ayuda o fecha, hora y desplazamiento UTC que indicás en las consultas de horarios | Preparar la respuesta privada. El bot no guarda esos parámetros ni programa avisos. |
| Persona elegida en un comando de moderación, sus roles y el motivo | Comprobar la jerarquía de roles y pedir la acción a Discord. |
| Lista de hasta 100 mensajes recientes del canal al usar `/limpiar` | Elegir qué mensajes borrar según su fecha, su autor y si están fijados. El bot no usa el contenido. |
| Lista de hasta 500 mensajes recientes del canal al usar `/purga` | Mostrar qué se borraría según el autor, la fecha y si son de bots. Los filtros de enlaces y adjuntos miran el contenido en memoria durante la orden y solo si la administración activó ese acceso en Discord. No se guarda ni se registra. |
| Hora y autor de hasta 500 mensajes recientes del canal al usar `/antispam simular` | Contar cuántos superarían un límite. La respuesta no nombra a nadie y el bot no conserva la lista. |
| Frase escrita en `/automod probar` | Compararla con las reglas del bot y responder en privado. No se publica ni se guarda. |
| Avisos de Discord cuando alguien entra, sale o cambia su perfil en el servidor, con sus datos de perfil y roles | Publicar la bienvenida o la despedida y dar el rol automático, si la administración los activó. Al recibir una salida se retiran los datos de cumpleaños, ausencias, soporte, formularios, sugerencias, accesos delegados, verificación, roles temporales, borradores, advertencias y seguimiento de ráfagas de esa persona. |
| Función, canal y rol elegidos en `/diagnostico`, tus roles y los del bot, y los permisos del servidor y del canal | Explicar por qué falla una función. El bot consulta estos datos en el momento, responde en privado y no los guarda. |
| Cuenta, rol o canal elegido en `/info` | Mostrar en privado datos que Discord envía con el pedido o que el bot consulta en el momento. No los guarda. |
| Rol o persona, función, canal y vencimiento elegidos en `/acceso` | Permitir que alguien use una función sin gestionar el servidor. |
| Rol elegido en un panel y tus roles actuales | Darte el rol o quitártelo. |
| Tu aceptación de las reglas de la comunidad, tus roles y si Discord todavía espera que aceptes las suyas | Darte el acceso o dejar un pedido para el equipo. |
| Lista de miembros con sus roles al usar `/roles lote` | Saber a quiénes alcanza el cambio. La vista previa se conserva en memoria durante dos minutos como máximo para confirmarla. |
| Tu día y mes de cumpleaños, si usás `/cumple guardar` | Publicar ese día un saludo que te menciona y que ve todo el canal. El bot no pide el año. |
| Si querés el saludo y si aceptás aparecer en el calendario | Respetar cada decisión por separado. El calendario empieza apagado. Si lo aceptás, cualquiera del servidor puede ver tu nombre, tu día y tu mes. |
| Plazo y motivo opcional de tu ausencia, si usás `/ausente activar` | Mostrarlos a cualquiera del servidor que consulte por vos. |
| Permisos tuyos y de los canales al usar `/directorio`, `/invitaciones` o `/utilidad enlace` | Mostrarte solo lo que Discord te deja ver. El bot los consulta en el momento y no los guarda. |
| Invitaciones del servidor y sus usos, si la administración consulta el resumen o enciende el recuento de ingresos | Mostrar totales y sumar cada ingreso a una invitación. El bot no anota quién usó cada una. |
| Cuentas, medidas, horarios, colores y enlaces de `/utilidad` | Preparar la respuesta privada. El bot no los guarda. |
| Tiempo de actividad y totales de solicitudes aceptadas y denegadas, sesiones y reanudaciones | Mostrar diagnósticos agregados a quienes pueden gestionar el servidor. |
| Cantidad de comandos e ingresos por segundo | Indicar en `/proteccion` si hubo una ráfaga reciente. Estos contadores en memoria no incluyen nombres, identificadores ni contenido de los mensajes. |
| Pregunta y opciones que proporciona quien crea una encuesta | Publicar la encuesta en el canal actual. Discord gestiona los votos. El bot no crea una base local de votantes. |
| Opciones de `/elegir` y parámetros de los dados | Dar una respuesta privada, sin conservar los resultados en disco. |
| Nombres o alias que alguien escribe en `/sorteo` o `/equipos` | Elegir ganadores o armar grupos. El sorteo publica los nombres ganadores y el total de participantes en el canal. El reparto de equipos se muestra solo a quien lo pidió. El bot no guarda listas ni resultados en disco. |
| Texto, canal, identificador de la interacción y horario de un recordatorio | Guardar un aviso pendiente, consultarlo, cancelarlo o publicarlo en el canal elegido. |
| Identificador del titular, números de caso y de mensajes, textos, horarios, estado y si respondió el titular o el equipo de soporte | Atender consultas en privado y evitar respuestas duplicadas. |
| Área, prioridad, etiqueta, responsable y cambios de un caso de soporte, con la cuenta del equipo que los hizo y la hora | Repartir la atención y que una sola persona se haga cargo. El equipo guarda la prioridad y la etiqueta. Quien abrió el caso no ve esos datos ni quién lo atiende. Si ya no podés atender un caso ajeno, tu exportación conserva tus movimientos sin el número de caso ni su estado. |
| Si pediste avisos de un caso y la valoración que diste, si la diste | Mandarte un mensaje directo sin el tema ni el texto y mostrar solo la cantidad de valoraciones cuando haya cinco o más. |
| Tus respuestas a un [formulario](docs/formularios.md) y tu cuenta | Mostrárselas a quienes tengan el rol que figura antes de enviar. |
| Preguntas que sugerís para las preguntas frecuentes y tu cuenta | Que el equipo decida si las publica. Al publicarlas, el bot no conserva quién las propuso. |

En modo servidor, el Gateway recibe eventos de mensajes incluso cuando el antispam está apagado. El filtro descarta los eventos de canales sin vigilancia. No solicita acceso al contenido de los mensajes al conectarse. Fuera de los filtros de `/purga` que se describen arriba, no analiza textos. Tampoco construye un historial de conversaciones. El bot no vende datos ni los utiliza para publicidad o entrenamiento de IA.

## Conservación y acceso

**Antispam.** En los canales vigilados, el bot compara identificadores de cuenta y de mensaje y horarios de envío y recepción para detectar ráfagas en diez segundos, o en el plazo que elija la administración, de 5 a 60 segundos. Guarda esos datos de hasta el doble de los mensajes admitidos por persona en cada canal: 16 con el límite inicial y 40 como máximo. Una limpieza que se ejecuta cada minuto olvida tu cuenta cuando pasó ese plazo desde tu último mensaje medido. También la olvida al recibir el aviso de tu salida.

Para no contar dos veces un mensaje, el bot guarda durante 60 segundos su número y el momento en que lo recibió, sin anotar quién lo escribió. Discord sí podría relacionar ese número con su autor. Los números se retiran en la limpieza siguiente, normalmente antes de que pasen dos minutos, y hay un máximo de 4096 por canal. Salir del servidor no adelanta ese borrado. Después queda un solo número de mensaje como referencia por canal, hasta que el bot deja de vigilarlo o se reinicia.

Mientras vigila un canal, el bot también conserva los recuentos y los identificadores de las órdenes que lo configuraron. Durante la protección puede consultar roles y permisos y pedirle a Discord que borre el mensaje que supera el límite. Los informes del canal muestran cifras agregadas.

Desactivar el filtro elimina el seguimiento de personas, los números de mensajes y los recuentos del canal. Para impedir que una orden repetida reactive el filtro o que se renueven sus límites, el bot conserva el identificador del canal, el de la última orden y los horarios de hasta 40 consultas de permisos y 20 intentos de borrado recientes. El registro vence al minuto y se retira en la siguiente limpieza, normalmente antes de que pasen dos minutos. Puede quedar el número de orden más alto, sin asociarlo al canal, hasta que se reinicie el proceso.

**Purgas.** La vista previa relaciona en memoria tu cuenta y el canal con los identificadores de los mensajes elegidos y, si filtraste por persona, el de esa cuenta. Solo se puede confirmar durante dos minutos. Se retira al usarla, al recibir el aviso de tu salida o en la limpieza que se ejecuta cada minuto.

**Reglas de AutoMod.** La administración puede pedirle al bot que cree [reglas nativas de Discord](docs/reglas.md#reglas-de-automod). Discord revisa los mensajes y, cuando uno coincide, publica su texto y su autor en un canal del equipo. Quienes ven ese canal pueden leer el aviso, que queda ahí hasta que alguien lo borre. El bot no recibe esos eventos ni guarda los mensajes. Del aviso publicado en el canal solo se entera de que hay un mensaje, sin su contenido. Conserva las reglas que creó, con sus palabras y los canales y roles exentos. Las reglas activas siguen funcionando aunque el bot esté en pausa o apagado. Una consulta de diferencias se asocia a la cuenta que la pidió durante dos minutos.

**Advertencias.** El bot relaciona el identificador de la cuenta con un número de advertencia, un motivo predefinido y el momento del registro. Podés consultar las tuyas con `/mis-avisos`. El personal autorizado con jerarquía suficiente puede consultarlas y retirarlas. Vencen a las 24 horas. También se quitan al detectar tu salida o al reiniciar. Si el bot no recibe el aviso de salida, pueden seguir vigentes hasta que compruebe tu ausencia o venzan.

Para evitar repeticiones, el bot recuerda durante una hora hasta 4096 pedidos autorizados de agregar una advertencia. Incluye los rechazados por el límite de cinco advertencias por persona o de 1000 por instancia. Si ya recuerda 4096 pedidos, rechaza los nuevos sin registrarlos hasta que se libere espacio.

Este registro guarda solo el identificador y la hora del pedido. No incluye a la persona afectada ni a quien lo hizo. Retirar la advertencia o salir del servidor no acorta ese plazo.

El estado del [antispam y las advertencias](docs/moderacion.md#antispam-y-advertencias) se mantiene en memoria y no se incluye en las copias locales. Una reconexión del Gateway conserva ese estado.

**Accesos concedidos.** La administración puede [conceder una función](docs/accesos.md) a un rol o a una persona. El bot guarda en un archivo cifrado el identificador del rol o de la persona, la función, el canal y el vencimiento. No guarda quién lo concedió. Los accesos de una persona vencen en 90 días como máximo y se borran al vencer, al quitarlos o al recibir el aviso de su salida. Si falla el disco, el acceso deja de valer enseguida y el bot vuelve a intentar el borrado. Si el proceso termina antes de guardarlo, el acceso puede reaparecer al reiniciar, hasta su vencimiento o hasta que la administración lo quite. Este archivo no se incluye en las copias que crea el bot.

**Denuncias y apelaciones.** El bot guarda identificadores, categorías, fechas, referencias a mensajes y las intervenciones necesarias para revisar la solicitud. No copia el contenido de los mensajes señalados. Pueden consultar los datos que les correspondan el titular y quienes revisan los pedidos. La persona denunciada no recibe la identidad del denunciante. Quien administra el equipo puede acceder a los datos. Una solicitud abierta vence a los 60 días. Una finalizada se conserva 30 días desde el cierre y una denuncia retirada se elimina al cabo de un día. Se guardan cifradas por comunidad y entran en las copias.

**Sanciones temporales.** Las tareas registran identificadores de la operación, del canal, de la persona afectada y del responsable, fechas, una marca de verificación y el estado. Están cifradas en el equipo del bot. Se conservan mientras estén pendientes, incluso si requieren revisión manual. Al cerrarse se aplica el plazo del historial. Las administra el equipo con permiso para banear.

Las revisiones y la cola de tareas quedan fuera de la exportación y el borrado de `/privacidad`. Usá `/denuncia` o `/apelacion` para consultar tus solicitudes y contactá a la administración para otras consultas.

**Contención y cambios del servidor.** La observación de oleadas y la vigilancia de cambios empiezan apagadas. Las consultas de ingresos usan recuentos por hora, horas de ingreso y una indicación de si la cuenta tiene menos de siete días. Se procesan en memoria sin guardar identidades de quienes entran. La vista previa de una contención se asocia a la cuenta que la pidió y solo se puede confirmar durante dos minutos.

Al usar estas funciones, el bot guarda en un archivo cifrado por servidor los ajustes y canales de aviso, los identificadores de las tareas y de quienes las administran, los valores anteriores y aplicados y sus plazos. Para el inventario guarda nombres e identificadores de canales y roles, permisos de roles, cantidad de reglas individuales, roles de bots e identificadores de webhooks accesibles. No guarda tokens de webhooks ni mensajes. Los avisos quedan en el canal que eligió la administración.

Las tareas y los incidentes abiertos se conservan hasta su resolución. Los terminados y los cambios registrados se retiran a los 30 días o antes si se alcanza el límite de espacio. Los ajustes y la referencia del inventario permanecen hasta que se reemplazan o la administración retira el archivo. La pausa de invitaciones se elimina al terminar. Estos datos operativos quedan fuera de `/privacidad` y de las copias. Para consultarlos o pedir su eliminación, contactá a la administración. Consultá la [guía de contención](docs/contencion.md) antes de retirar el archivo.

**Verificación y roles.** La [verificación](docs/roles.md) empieza apagada. Si aceptás las reglas y el equipo tiene que revisarlo, el bot guarda el identificador de tu cuenta, el número del pedido y la fecha. El pedido vence a los 14 días. Si lo rechazan, guarda tu identificador y la fecha durante un día para aplicar la espera de 10 minutos. Si Discord no confirma la entrega del rol, conserva una marca durante una hora. Cuando recibís el rol, esos datos se borran. No se piden documentos ni texto libre. Ven los pedidos quienes tengan permiso para aislar temporalmente a miembros.

Por cada rol temporal guarda la cuenta que lo recibe, el rol, quién lo entregó, las fechas y el estado, para poder quitarlo al vencer. Las tareas terminadas se conservan siete días. Los pedidos y las tareas se borran al recibir el aviso de tu salida. Si se pierde ese aviso, se borran al comprobar tu ausencia, al volver a entrar o al vencer. Si falla el disco, el borrado se reintenta. Elegir un rol en un panel no guarda nada sobre vos.

Estos datos están en un archivo cifrado por servidor, junto con las reglas y los paneles. No entra en las copias. Aparecen en `/privacidad`, sin indicar quién entregó cada rol. `/privacidad borrar` quita tu pedido y las tareas terminadas. Conserva los roles temporales vigentes hasta que terminen, porque sin ese dato no se podrían quitar, y un rechazo reciente hasta que pasen los 10 minutos.

**Directorio, invitaciones y ausencias.** El [directorio](docs/comunidad.md) guarda los textos, canales, roles y enlaces que carga la administración. De las invitaciones que crea el bot guarda el código, el canal, las fechas, el máximo de usos y cuántos ingresos se le atribuyeron, sin quién la pidió ni quién entró. Una invitación se olvida 30 días después de vencer. El recuento de ingresos empieza apagado y guarda solo totales. Para compararlos, el bot conserva en memoria la última lista de invitaciones y sus usos. Al apagarlo se borran los totales.

Una ausencia relaciona tu cuenta con la fecha, el plazo y el motivo que escribiste. La puede consultar cualquiera del servidor. Dura 30 días como máximo y se borra al vencer, al usar `/ausente volver` o `/privacidad borrar` y al recibir el aviso de tu salida. Si se pierde ese aviso, se borra al volver a entrar o al vencer. Si falla el disco al salir, el borrado se reintenta. Estos datos están en un archivo cifrado por servidor que no entra en las copias.

**Historial de moderación.** Empieza apagado. Si la administración activa el [historial](docs/historial.md), el bot guarda un caso por cada sanción hecha con sus comandos: la cuenta afectada, quién actuó, la acción, el canal, la fecha, el resultado y un motivo elegido de una lista. El equipo de moderación puede agregar notas y correcciones, que registran a su autor. No guarda mensajes ni el texto libre del motivo.

Pueden leer los casos quienes tengan permiso para aislar temporalmente a miembros y quien controla el equipo del bot. Cada caso se conserva entre 7 y 90 días, según elija la administración, y 30 si no lo cambia. Salir del servidor o usar `/privacidad borrar` no lo elimina antes, para que una sanción se pueda revisar. Con `/privacidad exportar` ves los casos sobre vos, sin las notas ni quién actuó. Para corregir un error, escribile a la administración. El archivo está cifrado y se incluye en las copias.

**Borradores.** `/configurar` relaciona en memoria tu cuenta con los ajustes que preparás, durante 15 minutos o hasta que los aplicás o se reinicia el proceso. Para poder revertir, recuerda los ajustes anteriores durante 24 horas, sin anotar quién los cambió.

El bot procesa cada interacción en memoria mientras la atiende. Para descartar pedidos anteriores a una salida, conserva en memoria la cuenta y la hora de salida hasta la primera limpieza después de 15 minutos. Mantiene los contadores y, en modo privado, el identificador de la cuenta propietaria hasta que se cierra el proceso. Si el servidor pide aceptar reglas, recuerda en memoria el identificador de cada persona nueva hasta que las acepta, sale o se cierra el proceso. La consola muestra el estado de la conexión y errores generales. La aplicación conserva en disco los ajustes, los avisos pendientes, los casos de soporte y los cumpleaños que se detallan a continuación.

La administración controla el equipo y la configuración local. Si opta por recordarlos, el lanzador de Windows guarda el ID del servidor y el token cifrado del bot en un archivo local hasta que la administración lo elimine o reemplace. En Linux, el instalador guarda el ID y el token cifrado con una clave del equipo hasta que se desinstala el bot. La [guía de instalación](docs/discord.md) explica cómo borrarlo. Nunca tenés que enviar tu contraseña ni un token personal para usar el bot.

El bot guarda en un archivo local los canales, roles, textos, módulos en pausa, límites del antispam y reglas de AutoMod que configura la administración, junto con el identificador del servidor. Los mensajes de bienvenida mencionan a la persona y los de despedida muestran su nombre de usuario. Esos mensajes, las encuestas, los resultados de sorteos y los recordatorios publicados pueden seguir visibles en el canal aunque se pause el módulo.

La agenda se guarda sin cifrar en el archivo de ajustes. Quienes tienen acceso al archivo pueden leer los avisos. En Discord, quienes pueden gestionar el servidor y usar los comandos en el canal pueden consultar y cancelar los pendientes de ese canal. El bot borra el aviso al cancelar o antes de intentar publicarlo. Si pasó más de una hora desde el horario previsto, lo elimina en la próxima revisión, incluso si el módulo está en pausa. Si el bot está apagado o falla el disco, el borrado puede demorarse hasta que el bot vuelva a funcionar y pueda guardar los cambios. Evitá incluir información sensible.

Si abrís un [caso de soporte](docs/soporte.md), vos, quienes tengan permiso para gestionar el servidor y las personas o roles que la administración autorice pueden consultar su contenido. Quien recibe esa autorización también puede leer los casos anteriores que sigan vigentes. También puede acceder quien controla el equipo que aloja el bot. El archivo local se guarda cifrado por comunidad. Podés cerrar el caso o borrarlo con `/ticket borrar` incluso durante una pausa. Cerrar conserva el historial hasta que lo borres o se cumplan 30 días desde la apertura. Los casos vencidos dejan de mostrarse y se retiran durante la limpieza.

Si la comunidad separó el soporte en [áreas](docs/soporte.md#quién-ve-cada-caso), cada caso lo leen quienes gestionan el servidor y los roles de su área. Si cambia de área, las personas nuevas leen también los mensajes anteriores. El equipo puede ver los cambios del caso y quién los hizo, que vencen con él. Si alguien del equipo sale del servidor o borra sus datos, su cuenta se quita de esos registros. Las estadísticas no separan por persona y ocultan los grupos de menos de cinco casos.

Los avisos privados empiezan apagados en cada caso. Discord guarda el mensaje directo que te manda el bot. Si pedís `/ticket descargar`, Discord aloja el archivo y te lo muestra solo a vos. El bot no lo escribe en su disco.

Las respuestas a un formulario las leen solo quienes tengan, en ese momento, el rol elegido. También puede acceder quien controla el equipo que aloja el bot. Se borran al cumplirse el plazo que se muestra antes de enviar, de 1 a 90 días, y cuando la retirás, se borra el formulario o salís del servidor. Las sugerencias sin publicar se borran a los 30 días. Todo queda en un archivo cifrado que no entra en las copias.

El bot también intenta borrar los casos cuando recibe el aviso de salida del titular. Si está desconectado o no tiene acceso a los eventos de miembros, puede perderse ese aviso. Si falla el disco y el proceso termina antes de guardar una baja, el caso puede reaparecer al reiniciar. Si el bot no funciona en modo servidor o falta la clave, la limpieza queda pendiente. Podés pedir el borrado a la administración, que también gestiona las copias de seguridad.

Si cargás tu cumpleaños, el bot guarda tu identificador de cuenta, el día y el mes. Para evitar saludos repetidos, también guarda la fecha del último saludo que preparó para vos. Esa marca puede existir aunque el mensaje no haya llegado. Se reemplaza al preparar otro saludo. Los datos quedan juntos en un archivo cifrado en el equipo que aloja el bot. Quien controla ese equipo puede llegar a leerlos, porque el bot los descifra para saludar.

Junto con la fecha se guarda si rechazaste el saludo y si aceptaste el calendario. Podés cambiar cada decisión con `/cumple saludo` y `/cumple visibilidad`. Podés consultar tu fecha con `/cumple ver`. Con `/cumple borrar` eliminás tu registro completo, incluso si los saludos están desactivados. También se elimina cuando el bot recibe el aviso de que saliste del servidor. Si no recibe el aviso, intenta comprobar tu membresía antes de saludarte y elimina el registro cuando Discord confirma tu salida. Si los saludos están desactivados, el bot está desconectado o la comprobación falla, el registro puede conservarse hasta que se confirme la salida o se solicite su eliminación a la administración. Los saludos ya publicados quedan en el canal.

Si falla el disco al confirmar una salida, el bot deja de usar la fecha en memoria y vuelve a intentar borrarla del archivo. Si el proceso termina antes de guardarlo, la fecha puede volver a cargarse al reiniciar. Con `/cumple borrar` esperá la confirmación del bot. Si la operación falla, volvé a intentarlo o pedí ayuda a la administración.

Al moderar, Discord guarda en el registro de auditoría del servidor la acción, la persona afectada, quién la pidió y el motivo. El bot no conserva una copia de ese texto. Discord también registra los roles que entrega el bot. El modo HTTP no permite moderar ni usar la bienvenida, los roles, los cumpleaños, el soporte privado o los [comandos de módulos y participación](docs/modulos.md).

En el modo HTTP, el equipo que aloja el bot no recibe el token, pero recibe los mismos datos de cada interacción mientras la atiende. Para rechazar pedidos repetidos, el bot recuerda en memoria el identificador de cada interacción durante unos minutos. El proxy o túnel que descifra la conexión también puede ver esos datos. La administración debe informar qué servicio usa.

Discord procesa los comandos, las respuestas y los mensajes de soporte según su [política de privacidad](https://discord.com/privacy). El bot no transmite tus interacciones a GitHub. Si abrís los enlaces al código o a la documentación, GitHub procesa tu visita según su [política de privacidad](https://docs.github.com/es/site-policy/privacy-policies/github-general-privacy-statement).

La administración puede hacer [copias](docs/almacenamiento.md) de los ajustes, la agenda, los cumpleaños, los casos de soporte, el historial de moderación y las revisiones. Los cuatro últimos siguen cifrados en la copia. La copia excluye los formularios, las preguntas frecuentes, el directorio, las invitaciones, las ausencias, la contención, la cola de sanciones, la verificación y los roles temporales para evitar que se repitan operaciones. Los ajustes y la agenda se pueden leer sin la clave. El bot no envía las copias a otro lugar ni las borra. Un dato que borraste puede seguir en una copia anterior y volver a usarse si la administración la recupera. Podés pedirle que también lo elimine de ahí.

## Consultas, corrección y eliminación

**Mensaje privado a la administración del servidor de Discord donde se usa el bot.**

Con `/privacidad resumen` consultás qué guarda el bot sobre vos. `/privacidad exportar` te entrega un archivo con tu cumpleaños, tu ausencia, tus casos de soporte, los cambios que hiciste en casos que atendiste, tus respuestas a formularios, tus sugerencias, tus accesos delegados, tus advertencias vigentes, los casos de moderación sobre vos, tu verificación y tus roles temporales. Discord aloja ese archivo y lo muestra solo para vos, pero quien reciba el archivo o su enlace puede leerlo. `/privacidad borrar` elimina el cumpleaños, la ausencia, los casos, las respuestas a formularios, las sugerencias, los accesos delegados, el pedido de verificación y los roles temporales terminados, y te indica si alguna parte falló. Las advertencias vencen solas. Las copias que hizo la administración no cambian.

A la administración también podés pedirle acceso, corrección o eliminación de tus datos y avisar de un incidente. Indicá el comando y la hora aproximada si sirven para identificar el caso. Evitá compartir información sensible o publicar detalles en GitHub. La administración revisará el pedido y te dirá qué datos conserva y qué medidas tomó. Para gestionar datos que solo conserva Discord, usá el [soporte de Discord](https://support.discord.com/hc/es/requests/new).

Los cambios en el tratamiento de datos se reflejarán en esta página con su fecha de vigencia.
