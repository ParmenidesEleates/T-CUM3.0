# Cumpleaños

El bot saluda en un canal a quienes guardaron su cumpleaños. Cada persona decide si lo guarda.

| Comando | Quién | Resultado |
| --- | --- | --- |
| `/cumple guardar` | Cualquier miembro | Guarda tu día y mes, o reemplaza los anteriores |
| `/cumple ver` | Cualquier miembro | Te muestra tu fecha |
| `/cumple borrar` | Cualquier miembro | Confirma la eliminación cuando queda guardada en disco |
| `/cumple proximos` | Cualquier miembro | Muestra quiénes cumplen en los próximos 30 días, entre quienes lo aceptaron |
| `/cumple calendario` | Cualquier miembro | Muestra los cumpleaños de un mes, entre quienes lo aceptaron |
| `/cumple visibilidad` | Cualquier miembro | Elige si aparecés en esas dos listas |
| `/cumple saludo` | Cualquier miembro | Elige si el bot te saluda |
| `/cumple-avisos activar` | Gestionar servidor | Elige el canal, la zona horaria, la hora y el texto |
| `/cumple-avisos desactivar` | Gestionar servidor | Deja de saludar, sin borrar las fechas |

El bot no pide el año. Nadie puede cargar la fecha de otra persona, tampoco la administración. Los comandos solo muestran las fechas de quienes aceptaron aparecer en el calendario. Solo se pueden guardar fechas mientras los saludos están activos.

## Calendario y saludo

Son dos decisiones separadas.

- **Saludo.** Al guardar tu fecha, el bot te saluda ese día. Con `/cumple saludo activar:False` deja de hacerlo y conserva la fecha.
- **Calendario.** Empieza apagado, también para quienes ya tenían su fecha guardada. Con `/cumple visibilidad mostrar:True` aceptás que cualquiera del servidor vea tu nombre, tu día y tu mes. Podés apagarlo cuando quieras.

Cambiar una no cambia la otra, y cambiar la fecha conserva las dos. Las listas son privadas, usan tu nombre actual en el servidor, no mencionan a nadie y nunca muestran un año. `/cumple proximos` usa la zona horaria de los saludos o, si no están configurados, UTC.

## Activar los saludos

1. Actualizá el bot con el lanzador de Windows o el instalador de Linux, que crean la clave de cifrado y registran los comandos.
2. Usá `/cumple-avisos activar` en el servidor. Elegí un canal donde el bot pueda escribir y la diferencia de tu zona con UTC. Argentina, por ejemplo, es UTC-3.
3. Si querés, elegí la hora y el texto. Sin elegirlos, saluda a las 9 con un texto inicial.

El texto tiene que incluir `{personas}` una vez. También podés usar `{servidor}` y `\n` para saltar de línea. La zona no sigue el horario de verano ni admite diferencias con media hora.

El bot saluda una vez por día. Si estaba apagado a esa hora, saluda al volver, siempre que siga siendo el mismo día. Si alguien guarda la fecha de hoy después del saludo, lo recibe el año siguiente. En los años no bisiestos, los cumpleaños del 29 de febrero se saludan el 28.

## Cómo se protegen las fechas

El bot guarda el identificador de cada cuenta con su día y mes en `cumples-ID.bin`, en la [misma carpeta que los ajustes](bienvenida.md#dónde-se-guardan-los-ajustes). El archivo está cifrado con una clave propia. Desde la versión 0.5.0 también guarda la fecha del último saludo reservado para cada persona. Al borrar el cumpleaños se elimina también esa marca.

Antes de enviar el saludo se guarda la reserva. Si el bot se detiene entre ambos pasos, puede faltar un saludo. La reserva ayuda a evitar repeticiones tras un reinicio o al desactivar y reactivar los avisos el mismo día. El archivo acepta fechas guardadas por la versión 0.4.0. Ejecutá una sola instancia por carpeta de datos.

| Instalación | Dónde está la clave |
| --- | --- |
| Windows, con `iniciar.cmd` | `.local/datos.credential.xml`, cifrada por Windows para tu usuario |
| Linux, como servicio | `/etc/credstore.encrypted/t-cum3.data_key`, cifrada por systemd |
| Otra | La que definas en `BOT_DATA_KEY`, con 64 dígitos hexadecimales aleatorios |

Quien controla el equipo donde corre el bot puede llegar a leer las fechas, porque el bot las descifra para saludar. Alojalo solo en un equipo de confianza.

Conservá la clave junto con el respaldo protegido de las fechas. Si falta la clave y hay fechas guardadas, o si el lanzador de Windows no puede abrir la clave existente, avisa y continúa con los cumpleaños deshabilitados. No reemplaza la clave ni los datos. Restaurá la clave original para volver a usarlos. Una clave nueva no recupera las fechas.

Evitá volver a la versión 0.4.0 a mitad del día. Esa versión puede descartar las marcas individuales al guardar cambios y repetir un saludo al volver a actualizar.

La fecha se borra cuando el bot recibe el aviso de salida. Para eso tiene que estar conectado y con [Server Members Intent](bienvenida.md#preparar-el-bot) activado. Si no recibió el aviso, comprueba la membresía antes de saludar. Cuando los saludos están desactivados esa comprobación queda pendiente. Para pedir el borrado, contactá a la administración.

Si la escritura falla después de confirmar una salida, el bot retira la fecha de la memoria y reintenta guardar la baja cada minuto, incluso con los saludos desactivados. También vuelve a intentarlo al guardar otro cambio y cuando termina el Gateway, incluso por un error de conexión. Para salir desde la consola usá Ctrl+C y esperá a que termine. Si la consola avisa que hay cambios pendientes, revisá los permisos de la carpeta y el espacio disponible. Si el proceso se corta antes de guardar la baja, la fecha anterior puede reaparecer al reiniciar.

Si falla tu propio pedido de `/cumple borrar`, volvé a intentarlo hasta recibir la confirmación o pedí ayuda a la administración.

Para eliminar todas las fechas, cerrá el bot y borrá `cumples-ID.bin`. Si perdés la clave, las fechas no se pueden recuperar. En ese caso el bot avisa, no toca el archivo y sigue con las demás funciones. Para empezar de nuevo, borrá el archivo.

La prueba privada y el [modo HTTP](http.md) no ofrecen cumpleaños.
