# Cumpleaños

El bot saluda en un canal a quienes guardaron su cumpleaños. Cada persona decide si lo guarda.

| Comando | Quién | Resultado |
| --- | --- | --- |
| `/cumple guardar` | Cualquier miembro | Guarda tu día y mes, o reemplaza los anteriores |
| `/cumple ver` | Cualquier miembro | Te muestra tu fecha |
| `/cumple borrar` | Cualquier miembro | La elimina en el momento |
| `/cumple-avisos activar` | Gestionar servidor | Elige el canal, la zona horaria, la hora y el texto |
| `/cumple-avisos desactivar` | Gestionar servidor | Deja de saludar, sin borrar las fechas |

El bot no pide el año. Nadie puede cargar ni consultar la fecha de otra persona, tampoco la administración. Solo se pueden guardar fechas mientras los saludos están activos.

## Activar los saludos

1. Actualizá el bot con el lanzador de Windows o el instalador de Linux, que crean la clave de cifrado y registran los comandos.
2. Usá `/cumple-avisos activar` en el servidor. Elegí un canal donde el bot pueda escribir y la diferencia de tu zona con UTC. Argentina, por ejemplo, es UTC-3.
3. Si querés, elegí la hora y el texto. Sin elegirlos, saluda a las 9 con un texto inicial.

El texto tiene que incluir `{personas}` una vez. También podés usar `{servidor}` y `\n` para saltar de línea. La zona no sigue el horario de verano ni admite diferencias con media hora.

El bot saluda una vez por día. Si estaba apagado a esa hora, saluda al volver, siempre que siga siendo el mismo día. Si alguien guarda la fecha de hoy después del saludo, lo recibe el año siguiente. En los años no bisiestos, los cumpleaños del 29 de febrero se saludan el 28.

## Cómo se protegen las fechas

El bot guarda el identificador de cada cuenta con su día y mes en `cumples-ID.bin`, en la [misma carpeta que los ajustes](bienvenida.md#dónde-se-guardan-los-ajustes). El archivo está cifrado con una clave propia.

| Instalación | Dónde está la clave |
| --- | --- |
| Windows, con `iniciar.cmd` | `.local/datos.credential.xml`, cifrada por Windows para tu usuario |
| Linux, como servicio | `/etc/credstore.encrypted/t-cum3.data_key`, cifrada por systemd |
| Otra | La que definas en `BOT_DATA_KEY`, con 64 dígitos hexadecimales aleatorios |

Quien controla el equipo donde corre el bot puede llegar a leer las fechas, porque el bot las descifra para saludar. Alojalo solo en un equipo de confianza.

La fecha se borra cuando la persona sale del servidor. Para eso el bot tiene que estar conectado y con [Server Members Intent](bienvenida.md#preparar-el-bot) activado. Si no, se borra el día de su cumpleaños, cuando el bot comprueba que ya no está.

Para eliminar todas las fechas, cerrá el bot y borrá `cumples-ID.bin`. Si perdés la clave, las fechas no se pueden recuperar. En ese caso el bot avisa, no toca el archivo y sigue con las demás funciones. Para empezar de nuevo, borrá el archivo.

La prueba privada y el [modo HTTP](http.md) no ofrecen cumpleaños.
