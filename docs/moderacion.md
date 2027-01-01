# Moderación

Para las acciones de esta tabla, tanto el bot como quien las usa necesitan el permiso correspondiente. Solo quien ejecuta el comando ve la respuesta.

| Comando | Opciones | Permiso de Discord |
| --- | --- | --- |
| `/silenciar` | persona, tiempo de 5 minutos a 28 días, motivo | Aislar temporalmente a miembros |
| `/desilenciar` | persona, motivo | Aislar temporalmente a miembros |
| `/expulsar` | persona, motivo | Expulsar miembros |
| `/banear` | persona o ID, motivo, mensajes recientes a borrar | Banear miembros |
| `/desbanear` | ID, motivo | Banear miembros |
| `/limpiar` | cantidad de 1 a 100, persona, motivo | Gestionar mensajes |
| `/purga` | filtros, intervalo y cantidad, con [vista previa](reglas.md#borrar-solo-lo-que-revisaste) | Gestionar mensajes y Leer el historial de mensajes |

Para guardar un caso de cada sanción, con su motivo y su resultado, activá el [historial](historial.md). Para que Discord bloquee palabras, invitaciones, enlaces o menciones, configurá [reglas de AutoMod](reglas.md#reglas-de-automod).

## Antispam y advertencias

Disponibles desde la versión 0.7.0. Requieren el Gateway en modo servidor. El modo HTTP y la prueba privada no las ofrecen. Las respuestas a los comandos son privadas.

### Observar antes de proteger

Necesitás **Gestionar servidor** y **Gestionar mensajes** en el canal. Empezá en un canal de texto o de anuncios con el bot autorizado para verlo. Los hilos quedan fuera.

1. Ejecutá `/antispam observar`. El bot cuenta las ráfagas sin borrar mensajes. Si ya había protección, vuelve a observación.
2. Consultá `/antispam estado` mientras el canal tiene actividad normal. Más de ocho mensajes de una misma persona en diez segundos pueden ocurrir durante un juego o una conversación legítima.
3. Si decidís intervenir, avisá al canal y ejecutá `/antispam proteger confirmar:True`. El bot necesita **Gestionar mensajes**. Durante 15 minutos intentará borrar únicamente cada mensaje nuevo que exceda el límite. Después vuelve a observación.
4. Desde la versión 0.12.0 podés [simular y cambiar el límite](reglas.md#ajustar-el-antispam) de cada canal y excluir roles o canales.
5. Para terminar la vigilancia y descartar los recuentos usá `/antispam desactivar`. Los mensajes ya borrados no se recuperan.

El filtro usa frecuencia y tiempos, sin analizar el texto. Ignora bots, webhooks y mensajes de sistema. Las cifras pueden incluir personas del equipo de moderación, pero están exentas de borrado junto con el propietario. Si no se pueden comprobar los permisos, se conserva el mensaje. Un borrado sin confirmar podría haber llegado a Discord.

La instancia admite 20 canales y mide hasta 256 personas a la vez por canal. Si se queda sin espacio puede dejar de observar un canal que lleve 24 horas inactivo. El filtro no aplica silenciamientos, expulsiones ni baneos.

Durante la protección, cada canal tiene dos cupos por minuto.

- Hasta 40 consultas de permisos, una por cada mensaje que excede el límite. Las que fallan también cuentan.
- Hasta 20 intentos de borrado. Los que Discord rechaza también cuentan.

Además, el bot hace hasta cuatro comprobaciones simultáneas en toda la instancia. Al alcanzar cualquiera de estos límites, los mensajes se conservan. Desactivar y reactivar el canal no renueva los cupos. Un canal desactivado puede seguir ocupando su lugar hasta un minuto si hubo consultas recientes, aunque no se haya borrado nada.

Los mensajes que llegan tarde no cuentan contra otros enviados antes. Uno con más de un minuto de atraso puede quedar sin medir, pero no se borra por eso. El bot descarta las órdenes repetidas o anteriores a la última aplicada. Si te avisa que descartó la tuya, consultá el estado y repetila si corresponde.

### Consultar y revisar advertencias

Usá `/mis-avisos` para consultar tus advertencias activas, su motivo, su número y cuánto falta para que venzan. No se envían mensajes directos ni avisos públicos. Si ves un error, pasale el número al equipo del servidor por un canal privado.

Quien tenga permiso para aislar temporalmente a miembros y supere el rol de la persona puede usar estas acciones.

| Comando | Resultado |
| --- | --- |
| `/advertencias agregar usuario motivo` | Registra Spam, Acoso, Insultos u Otro. |
| `/advertencias ver usuario` | Muestra hasta cinco advertencias vigentes. |
| `/advertencias retirar usuario id` | Retira el aviso indicado solo si pertenece a esa persona. |

El bot comprueba los roles actuales y el permiso de moderación. No admite advertencias al propietario, a bots ni a uno mismo. Cualquier moderador autorizado puede retirar una advertencia. El bot no guarda quién la emitió.

Cada advertencia vence a las 24 horas. Desde la tercera el bot sugiere una revisión humana. La acumulación no produce sanciones automáticas.

Cada persona puede tener hasta cinco advertencias vigentes, y la instancia hasta 1000. Si un pedido se rechaza por uno de estos límites, ejecutá el comando de nuevo cuando haya lugar.

El bot recuerda durante una hora hasta 4096 pedidos autorizados de agregar advertencias, incluidos los rechazados por los dos límites anteriores. Si el registro se llena, rechaza los nuevos pedidos de alta sin guardarlos. Podés seguir usando `ver`, `retirar` y `/mis-avisos`.

Hay un máximo de 1000 comprobaciones simultáneas de `/advertencias`, incluidas las de `ver` y `retirar`. Si el bot te avisa que está ocupado, probá de nuevo.

### Pausa, reconexión y reinicio

Pausar moderación suspende el filtro y la gestión de advertencias. La consulta personal sigue disponible y los plazos continúan. Si reactivás el módulo antes de que venza una protección, puede volver a intervenir. Para terminar la protección de forma definitiva, desactivala en el canal antes de pausar el módulo.

Una reconexión conserva el estado. Reiniciar el proceso borra las advertencias y deja el antispam apagado. Se conservan los límites y las exclusiones. La salida de una persona elimina sus advertencias cuando el bot recibe el evento. Para eso necesita [los eventos de miembros](bienvenida.md#preparar-el-bot). Podés consultar la política de privacidad en las fuentes de tu versión con `/fuente`.

## Preparar el bot

1. En **Ajustes del servidor → Roles**, abrí el rol del bot y activá los permisos de la tabla que vayas a usar. Para `/limpiar` también necesita **Ver canales** y **Leer el historial de mensajes**. No le des administrador.
2. Arrastrá el rol del bot por encima de los roles que tiene que moderar.
3. Volvé a registrar los comandos. En Windows, cerrá el bot y abrí `iniciar.cmd`. En Linux, ejecutá de nuevo el instalador.

Podés cambiar quién ve cada comando en **Ajustes del servidor → Integraciones**. El bot comprueba igual el permiso de cada persona.

## Límites

- Nadie puede moderar a la persona dueña del servidor, a sí mismo, al bot ni a quien tenga un rol igual o superior al suyo. La persona dueña puede moderar al resto.
- Discord no permite silenciar a quien tiene permiso de administrador.
- `/limpiar` revisa los últimos 100 mensajes anteriores al comando. No borra los fijados ni los que tienen casi 14 días o más, porque Discord no permite borrarlos en lote.
- El [modo HTTP](http.md) no puede moderar, porque no tiene el token.

Para las sanciones solicitadas a Discord, el bot envía al registro de auditoría el motivo y la cuenta que pidió la acción. El historial temporal de advertencias es local y no se publica en Discord.
