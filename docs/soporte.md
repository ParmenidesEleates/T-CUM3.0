# Soporte privado

Disponible en el Gateway en modo público desde la versión 0.5.0. Empieza desactivada. La instalación necesita almacenamiento local y una clave de datos válida. La prueba privada y el modo HTTP no atienden casos.

## Si necesitás ayuda

Tu consulta será visible para vos, para **quienes tengan el permiso Gestionar servidor** y para las personas o roles que la administración haya [autorizado a atender casos](accesos.md). Quien controla el equipo del bot también puede acceder a los datos. Evitá enviar contraseñas, tokens u otros secretos.

1. Usá `/ticket abrir` con el mensaje. Conservá el número de caso. Con `/ticket listar` podés recuperarlo.
2. Volvé a `/ticket ver` para consultar la última respuesta. Elegí una página para leer un mensaje anterior. Las respuestas son privadas. El bot no crea canales, no envía mensajes directos ni avisa cuando llega una respuesta.
3. Con `/ticket responder` podés agregar información. Cuando termines, usá `/ticket cerrar`. El cierre impide nuevas respuestas y permite abrir otro caso.
4. Para eliminar la conversación, usá `/ticket borrar` con el número y la confirmación. Esperá la respuesta de éxito. Si el equipo no pudo guardar el cambio, volvé a intentarlo.

## Si atendés consultas

Con **Gestionar servidor** usá `/soporte activar` para habilitar el servicio. Revisá `/soporte pendientes` periódicamente. La lista no incluye textos. Elegí un caso y usá `/soporte ver`, `/soporte responder` o `/soporte cerrar`. Para delegar la atención sin dar ese permiso, la administración puede [conceder el acceso](accesos.md). Quien lo recibe lee y responde todos los casos vigentes, pero no puede activar ni desactivar el servicio.

Para pausar la recepción usá `/soporte desactivar`. La pausa impide abrir casos y agregar mensajes. La consulta, el cierre y el borrado de los casos propios se conservan.

## Límites y conservación

Cada persona puede tener un caso abierto. El servidor admite hasta 100 casos entre abiertos y cerrados. Cada caso permite 20 mensajes de hasta 400 unidades UTF-16 cada uno. Muchos emojis ocupan dos o más unidades. Se muestran cinco casos por página.

Los casos vencen a los 30 días de su apertura, incluso si recibieron respuestas recientes. El bot los deja de mostrar y los retira durante la limpieza. También intenta eliminarlos al recibir el aviso de salida del titular. Para recibir esos avisos necesita estar conectado y tener el [permiso de eventos de miembros](bienvenida.md#preparar-el-bot).

Los casos se guardan cifrados en `soporte-ID.bin`, separados de los cumpleaños y de los ajustes. Ejecutá una sola instancia por carpeta de datos y mantené en hora el reloj del equipo. Si falta la clave, recuperá la original. Cambiar de clave no permite leer los casos anteriores.

La limpieza se ejecuta al iniciar el Gateway público, cada minuto y al salir. Si falla una escritura, puede quedar una copia temporal cifrada en `soporte-ID.tmp`. Las bajas pendientes se vuelven a intentar mientras el proceso esté activo. Si el proceso termina antes de guardar una salida, al reiniciar puede volver a aparecer el caso de la persona que se fue. Los casos vencidos se vuelven a detectar por su fecha. Protegé las copias de seguridad y retirá las copias vencidas.
