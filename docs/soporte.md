# Soporte privado

Disponible en el Gateway en modo público desde la versión 0.5.0. Empieza desactivada. La instalación necesita almacenamiento local y una clave de datos válida. La prueba privada y el modo HTTP no atienden casos. Las áreas, los avisos privados y las demás acciones nuevas están desde la versión 0.14.0.

## Si necesitás ayuda

Tu consulta será visible para vos, para **quienes tengan el permiso Gestionar servidor** y para [quienes atienden](#quién-ve-cada-caso) el área del caso. Quien controla el equipo del bot también puede acceder a los datos. Evitá enviar contraseñas, tokens u otros secretos.

1. Usá `/ticket abrir` con el mensaje. Conservá el número de caso. Con `/ticket listar` podés recuperarlo.
2. Volvé a `/ticket ver` para consultar la última respuesta. Elegí una página para leer un mensaje anterior. Las respuestas son privadas. El bot no crea canales.
3. Con `/ticket responder` podés agregar información. Cuando termines, usá `/ticket cerrar`. El cierre impide nuevas respuestas y permite abrir otro caso.
4. Para eliminar la conversación, usá `/ticket borrar` con el número y la confirmación. Esperá la respuesta de éxito. Si el equipo no pudo guardar el cambio, volvé a intentarlo.

### Otras acciones

| Comando | Qué hace |
| --- | --- |
| `/ticket avisos` | Activa o apaga los [avisos privados](#avisos-privados) de tu caso abierto |
| `/ticket categoria` | Muestra las áreas o pasa tu caso abierto a una. El nombre `general` lo deja sin área |
| `/ticket reabrir` | Reabre un caso cerrado. Conserva el vencimiento original y descarta la valoración |
| `/ticket valorar` | Puntúa de 1 a 5 un caso cerrado. Es opcional |
| `/ticket descargar` | Te da la conversación en un archivo de texto, en privado |

La descarga llama «Equipo» a quien respondió, sin nombrarlo. El bot no guarda ese archivo. Quien lo reciba puede leerlo.

Si cambiás de área, quienes la atienden leen la conversación entera y la persona responsable sigue a cargo si puede atender el área nueva.

### Avisos privados

Los avisos empiezan apagados en cada caso. Si los activás, el bot te manda un mensaje directo cuando el equipo responde o cierra el caso. Solo dice que hay novedades y en qué servidor. **No incluye el número, el tema, el texto ni quién respondió.** No manda otro hasta que abras el caso con `/ticket ver`.

Si Discord rechaza el mensaje, la novedad queda marcada en `/ticket listar` y en `/ticket ver`. El bot nunca avisa en un canal. Si no puede confirmar que llegó, por ejemplo por un corte, lo dice ahí y no lo repite. Un aviso que no pudo salir en una hora se descarta y queda la marca. Borrar el caso, apagar los avisos o salir del servidor cancela el que estaba por salir. Si el envío ya empezó, el mensaje todavía puede llegar.

## Si atendés consultas

Con **Gestionar servidor** usá `/soporte activar` para habilitar el servicio. Revisá `/soporte pendientes` periódicamente. La lista no incluye textos. Elegí un caso y usá `/soporte ver`, `/soporte responder` o `/soporte cerrar`. Para delegar la atención sin dar ese permiso, la administración puede [conceder el acceso](accesos.md). Quien lo recibe atiende los casos sin área, pero no puede activar ni desactivar el servicio.

Para pausar la recepción usá `/soporte desactivar`. La pausa impide abrir casos y agregar mensajes. La consulta, el cierre y el borrado de los casos propios se conservan. Tampoco salen avisos privados.

### Áreas

Sin áreas, todo sigue funcionando como antes. Para repartir los casos, usá **Gestionar servidor** y `/soporte colas`.

```text
/soporte colas accion:agregar area:Pagos rol:@Tesorería
/soporte colas accion:agregar area:Dirección rol:@Dirección
/soporte colas accion:escalado area:Dirección
```

- `agregar` crea el área o le suma un rol. Sin roles, la ve solo quien gestiona el servidor.
- `quitar` le saca un rol. Rige desde el pedido siguiente.
- `escalado` elige el área que recibe los casos de `/soporte escalar`.
- `borrar` elimina el área. Sus casos no pasan a otra: los ve solo quien gestiona el servidor, hasta que los transfiera.

Discord puede ocultar `/soporte` a los roles de un área. Habilitalo en **Ajustes del servidor → Integraciones**.

### Quién ve cada caso

| El caso | Lo ven |
| --- | --- |
| No tiene área | Gestionar servidor y quienes tengan el acceso [Atención de soporte](accesos.md) |
| Está en un área | Gestionar servidor y los roles de esa área |
| Quedó en un área borrada | Solo Gestionar servidor |

El bot consulta los roles y los accesos actuales en cada lectura y en cada respuesta. Si Discord no contesta, no muestra ni cambia nada. Un caso que no podés ver recibe la misma respuesta que uno que no existe.

### Repartir el trabajo

| Comando | Qué hace |
| --- | --- |
| `/soporte tomar` | Te deja a cargo. Si dos personas lo piden a la vez, queda una sola y la otra recibe una explicación |
| `/soporte asignar` | Con **Gestionar servidor**, pone a cargo a otra persona que pueda atender el área |
| `/soporte transferir` | Pasa el caso a otra persona, a otra área o a ambas |
| `/soporte escalar` | Lo manda al área de escalado, sin responsable |
| `/soporte prioridad` | Baja, normal, alta o urgente. Ordena la lista |
| `/soporte etiqueta` | Indica de qué trata. Solo la ve el equipo |
| `/soporte plantilla` | Muestra o envía una respuesta preparada. Guardarla y borrarla exige **Gestionar servidor** |
| `/soporte estadisticas` | Cantidades y tiempos agrupados |

**Solo quien tenga Gestionar servidor puede sacarle un caso a otra persona.** Quien lo tiene a cargo puede transferirlo. Mientras tanto, el resto del área lo puede leer, pero no responder ni cambiar. Hay una excepción: si quien lo tenía perdió el acceso o salió del servidor, otra persona del área puede tomarlo.

`/soporte ver` con `movimientos` muestra quién tomó, pasó, priorizó, etiquetó, cerró o reabrió el caso, y cuándo. No guarda textos. Se conservan los últimos 40 y vencen con el caso. Lo ve el mismo equipo que puede leer el caso. Quien lo abrió no.

Las estadísticas cubren los casos vigentes que podés atender. No separan por persona del equipo. Con menos de cinco casos no muestran nada, y si un grupo tiene menos de cinco se oculta ese desglose. El tiempo de respuesta aparece en rangos. A partir de cinco valoraciones se muestra solo la cantidad.

## Límites y conservación

Cada persona puede tener un caso abierto. El servidor admite hasta 100 casos entre abiertos y cerrados. Cada caso permite 20 mensajes de hasta 400 unidades UTF-16 cada uno. Muchos emojis ocupan dos o más unidades. Se muestran cinco casos por página. Puede haber 10 áreas con 10 roles cada una y 20 respuestas preparadas.

Los casos vencen a los 30 días de su apertura, incluso si recibieron respuestas recientes. El bot los deja de mostrar y los retira durante la limpieza. También intenta eliminarlos al recibir el aviso de salida del titular. Para recibir esos avisos necesita estar conectado y tener el [permiso de eventos de miembros](bienvenida.md#preparar-el-bot).

Los casos se guardan cifrados en `soporte-ID.bin`, separados de los cumpleaños y de los ajustes. Ejecutá una sola instancia por carpeta de datos y mantené en hora el reloj del equipo. Si falta la clave, recuperá la original. Cambiar de clave no permite leer los casos anteriores.

Los casos de versiones anteriores se abren con sus fechas de siempre. El archivo cambia de formato recién al guardar algo de la 0.14.0, como un área, un responsable, un aviso o un cierre. Desde ese momento, una versión anterior del bot lo rechaza sin modificarlo.

Los casos entran en las [copias](almacenamiento.md) con sus áreas y respuestas preparadas. Al abrir una copia en otra carpeta, el bot quita los roles de las áreas, los responsables y los avisos. Lo reconoce por `soporte-ID.lugar`, un archivo sin datos personales que no se copia. Si falta ese archivo, hace lo mismo.

La limpieza se ejecuta al iniciar el Gateway público, cada minuto y al salir. Si falla una escritura, puede quedar una copia temporal cifrada en `soporte-ID.tmp`. Las bajas pendientes se vuelven a intentar mientras el proceso esté activo. Si el proceso termina antes de guardar una salida, al reiniciar puede volver a aparecer el caso de la persona que se fue. Los casos vencidos se vuelven a detectar por su fecha. Protegé las copias de seguridad y retirá las copias vencidas.
