# Historial de moderación

Disponible desde la versión 0.10.0. Funciona por Gateway en modo servidor y necesita la carpeta y la [clave de datos](cumpleanos.md).

Guarda un caso por cada sanción hecha con los comandos del bot, para poder revisar después qué pasó y por qué. **Empieza apagado.** Las sanciones aplicadas desde Discord o con otro bot no aparecen.

## Activarlo

`/registro` requiere **Gestionar servidor**. Antes de activarlo, contale a la comunidad que se van a guardar las sanciones y durante cuánto tiempo.

| Comando | Qué hace |
| --- | --- |
| `/registro activar` | Empieza a guardar casos. Pide confirmación |
| `/registro pausar` | Deja de guardar casos nuevos y conserva los anteriores hasta que venzan |
| `/registro consultar` | Muestra las reglas y cuántos casos hay |
| `/registro retencion` | Elige cuántos días se conserva cada caso, de 7 a 90. Al empezar son 30 |
| `/registro tipos` | Elige qué acciones se guardan |
| `/registro excluir` | No guarda lo que se haga desde un canal |
| `/registro destino` | Avisa cada caso en un canal, con el número, la acción y el resultado. No nombra a nadie |

Si acortás el plazo, los casos más viejos se borran en ese momento. El bot te dice cuántos son y pide confirmación.

## Revisar un caso

`/caso` requiere **Aislar temporalmente a miembros**. Quien tenga ese permiso puede leer y corregir todos los casos. Las respuestas son privadas.

1. Después de una sanción, el bot te da el número del caso. Indicá el motivo con `/caso motivo`.
2. Sumá contexto con `/caso nota` y vinculá casos entre sí con `/caso relacionar`.
3. Cuando termines, usá `/caso resolver`. Ya no admite notas ni cambios de motivo.
4. Si había un error, usá `/caso rectificar`. El valor anterior queda a la vista, con la fecha y quién lo cambió.

Si hay varias páginas, usá `/caso ver` con el número de caso y la opción `pagina` para recorrer todas las notas y correcciones. Con `/caso buscar` podés filtrar por persona, responsable o acción.

## Denunciar y apelar

Usá `/denuncia crear` para avisar al equipo de un problema. No publiques la denuncia en el canal. Conservá el número para usar `/denuncia estado`, `/denuncia ampliar` y `/denuncia retirar`. Se aceptan hasta cinco denuncias por día, incluso si se retiran, y hasta tres solicitudes abiertas por persona. Si moderás, usá `/denuncia revisar` y `/denuncia resolver`. Revisá el contexto antes de intervenir.

Si recibiste una sanción, buscá el número de caso en `/apelacion ver` y usá `/apelacion abrir` dentro de los 30 días, mientras el caso siga vigente. El equipo puede cargar una solicitud externa con la opción `persona`. Usá `/apelacion responder` para contestar. El equipo usa `/apelacion asignar` y `/apelacion decidir`. Con `/apelacion cerrar` podés desistir. Quien aplicó la sanción no puede revisarla. Si ya no tenés acceso al servidor, usá la vía externa de contacto de su administración. Conviene que la administración publique esa vía antes de habilitar el registro.

No se envían mensajes directos. Consultá el estado con `/denuncia estado` o `/apelacion ver`. Si solo modera la persona denunciada, contactá a la administración por otra vía.

Las decisiones no ejecutan sanciones ni deshacen las anteriores. Quien modera debe aplicar la medida con el comando correspondiente. Las respuestas de los comandos son privadas.

## Baneos temporales

Necesitás **Banear miembros**, el historial activo para baneos y un canal que no esté excluido. El bot también debe poder banear. Antes de usarlo, asegurate de que el equipo pueda mantenerse conectado.

| Comando | Resultado |
| --- | --- |
| `/moderacion ban-temporal` | Banea y guarda un vencimiento de entre una hora y 90 días, según la opción elegida |
| `/moderacion programar` | Programa el fin de un baneo que el bot puede identificar por su marca |
| `/moderacion pendientes` | Lista vencimientos y tareas que requieren revisión |
| `/moderacion revisar` | Comprueba si sigue vigente el mismo baneo. Con `levantar` en verdadero puede adelantar el desbaneo |
| `/moderacion cancelar` | Cancela la tarea. **La persona sigue baneada** |
| `/moderacion historial` | Muestra tareas terminadas |

El vencimiento depende del bot. Con el bot apagado o la moderación en pausa, la persona puede seguir baneada después del plazo. Cuando está activo, el bot revisa la cola al conectar y luego a intervalos de un minuto. Antes de levantar el baneo compara su marca. Si cambió, falta o hay dudas, intervení manualmente tras verificar el registro de Discord. Evitá cambiar la misma sanción durante esa comprobación.

La cola queda en `sanciones-ID.bin` y no se restaura desde copias antiguas. Revisá las tareas pendientes antes de migrar a otro equipo.

## Si algo falla

El bot anota la acción antes de pedirla y guarda el resultado después.

| Resultado | Qué significa |
| --- | --- |
| hecha | Discord confirmó la acción |
| rechazada por Discord | No tuvo efecto |
| sin confirmar | Se perdió la respuesta o el bot se cerró en el medio. Comprobá en Discord qué pasó y anotalo con `/caso rectificar` |

- **Si no puede anotar la acción**, por ejemplo con el disco lleno, el bot no sanciona y te avisa. Para moderar igual, usá `/registro pausar` o las herramientas de Discord.
- **Si no puede guardar el resultado**, la acción ya ocurrió. No la repitas. El bot reintenta el guardado.
- **Si el archivo no se puede abrir**, el bot lo conserva sin cambios y bloquea los comandos manuales de sanción hasta que recuperes el archivo y su clave. La ventana o el registro del bot lo avisa al iniciar.

## Qué se guarda

La cuenta afectada, quién actuó, la acción, el canal, la fecha, el resultado, el motivo elegido de una lista, las notas y las correcciones. No se guardan los mensajes borrados ni el texto que escribís en `motivo` al sancionar, que solo va al registro de auditoría de Discord.

Entran hasta 2000 casos, con 10 notas de 300 caracteres cada uno. Con el historial lleno se reemplaza el caso resuelto más antiguo. Los abiertos nunca se borran antes de vencer. Los casos sin confirmar también vencen. Revisalos antes de esa fecha. El plazo para apelar termina al vencer el caso o al cumplirse 30 días desde la sanción, lo que ocurra primero.

Los casos se guardan cifrados en `historial-ID.bin` y se incluyen en las [copias](almacenamiento.md). Salir del servidor no borra los casos de una persona. Cada persona puede ver los suyos con `/privacidad exportar`, sin las notas ni quién actuó.
