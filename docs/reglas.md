# Purgas y reglas automáticas

Desde la versión 0.12.0 podés revisar un borrado antes de hacerlo, ajustar el antispam y administrar reglas de AutoMod. Estas funciones requieren el Gateway en modo servidor. Las respuestas a los comandos son privadas.

| Comando | Permiso de la persona | Permiso del bot |
| --- | --- | --- |
| `/purga` | Ver canal, Leer el historial de mensajes y Gestionar mensajes, en el canal | Los mismos |
| `/antispam` | Gestionar servidor y Gestionar mensajes | Ver canal. Para proteger, Gestionar mensajes. Para simular, Leer el historial de mensajes |
| `/automod` | Gestionar servidor | Gestionar servidor. Además, ver y escribir en el canal de avisos |

## Borrar solo lo que revisaste

1. Buscá con un filtro. Por ejemplo, `/purga autor persona:@Ana cantidad:20` o `/purga intervalo desde:60 hasta:30`, que abarca desde hace una hora hasta hace media hora. Para combinar filtros usá `/purga prever`.
2. Revisá la vista previa. Indica cuántos mensajes borraría, entre qué fechas y cuántos descarta con su motivo. Todavía no borró nada.
3. Confirmá en el mismo canal con `/purga ejecutar` antes de dos minutos. Los mensajes borrados no se recuperan.

Solo se borra el conjunto que viste. Lo que se publicó después queda afuera. Si alguien fija uno de esos mensajes después de la vista previa, también se borra: pedí otra. La vista previa es tuya, sirve una sola vez y se reemplaza al pedir otra. El bot vuelve a comprobar los permisos antes de borrar.

Se revisan como máximo los 500 mensajes anteriores a la orden y se eligen hasta 100. Se descartan los fijados y los que tienen casi 14 días, porque Discord no permite borrarlos en lote. Funciona en canales de texto, de anuncios y de voz. En un hilo usá `/limpiar`, que no cambió.

Si el [historial](historial.md) está activo, cada purga confirmada queda anotada como un caso.

### Enlaces y adjuntos

Estos dos filtros necesitan que Discord entregue el contenido de los mensajes. El bot comprueba si la aplicación tiene activado [**Message Content Intent**](https://docs.discord.com/developers/events/gateway#message-content-intent) en el portal. Si falta, lo explica y solo dejan de funcionar esos dos filtros. Activarlo es opcional y no cambia los eventos que el bot pide al conectarse.

El contenido se mira en memoria durante la orden, sin guardarlo ni registrarlo. Un mensaje que llega sin datos aparece entre los descartes y no se borra.

## Ajustar el antispam

Los [pasos para observar y proteger](moderacion.md#observar-antes-de-proteger) son los mismos. Estas acciones se suman.

| Acción | Resultado |
| --- | --- |
| `/antispam simular mensajes:5 segundos:10` | Aplica ese límite a los últimos 500 mensajes del canal, como máximo. Dice cuántos se habrían pasado y de cuántas personas, sin nombrarlas ni borrar nada |
| `/antispam configurar mensajes:5 segundos:10` | Cambia el límite del canal. Admite de 3 a 20 mensajes y de 5 a 60 segundos |
| `/antispam excluir` | Agrega o quita un rol exento o un canal que no se mide. Hasta 20 roles y 50 canales |
| `/antispam metricas` | Resume los canales vigilados que podés ver |
| `/antispam restablecer` | Vuelve a 8 mensajes en 10 segundos en el canal. Con `todo:True` también borra los demás límites y todas las exclusiones |

Cambiar un límite, restablecerlo o quitar un rol exento devuelve los canales afectados a observación. Así podés mirar los resultados antes de volver a proteger. Ninguna de estas acciones renueva los cupos de consultas y borrados por minuto.

Los límites y las exclusiones se guardan con los ajustes del servidor. La vigilancia y la protección se pierden al reiniciar y hay que volver a activarlas.

## Reglas de AutoMod

`/automod` administra [reglas nativas de Discord](https://docs.discord.com/developers/resources/auto-moderation). Discord revisa los mensajes y decide qué bloquear. El bot no tiene filtros propios de texto, porque las reglas nativas alcanzan para palabras, menciones, invitaciones y enlaces sin que el bot lea conversaciones. Tampoco recibe los eventos de cada coincidencia, que incluyen el texto. Del aviso que Discord publica en el canal del equipo solo se entera de que hay un mensaje, sin su contenido.

### De la prueba a la protección

1. Creá un canal de texto que solo vea el equipo y permití que el bot lo vea y escriba en él. Los avisos de Discord muestran el mensaje y a su autor. El bot rechaza un canal que pueda ver `@everyone`, pero solo lo comprueba al crear, activar o restaurar una regla. Si después cambiás los permisos del canal, revisalos.
2. Creá una regla. Por ejemplo, `/automod regla tipo:Palabras avisos:#equipo palabras:spam, *estafa*`. Queda apagada.
3. Ensayala con `/automod probar frase:esto es una estafa`. La frase no se publica ni se guarda.
4. Copiá el número que muestra `/automod listar` y activá los avisos con `/automod activar regla:NÚMERO modo:Observar`. Los mensajes se siguen publicando.
5. Esperá a que lleguen avisos y revisalos. El bot no controla cuánto tiempo observaste. Si son los esperados, usá `/automod activar regla:NÚMERO modo:Proteger`. Discord pasa a impedir la publicación. No hay sanciones, tampoco por acumulación.
6. Para volver atrás, elegí de nuevo **Observar** o usá `/automod desactivar regla:NÚMERO`.

| Tipo | Qué reconoce | Máximo por servidor |
| --- | --- | --- |
| Palabras | Tu lista, de hasta 100 palabras o frases. `gat*` reconoce «gato» y `*gat*` también «regata» | 6, compartido con invitaciones y enlaces |
| Invitaciones | Enlaces de invitación a servidores de Discord | Uno del bot, dentro de esos 6 |
| Enlaces | Direcciones que empiezan con `http://` o `https://` | Uno del bot, dentro de esos 6 |
| Menciones | Más menciones distintas que `maximo`, que empieza en 10 | 1 |
| Spam | Lo que Discord considera spam | 1 |

Las reglas creadas por otras personas ocupan los mismos lugares. `/automod excepcion` agrega o quita un rol o un canal exento de una regla del bot.

El ensayo es una aproximación. Responde que no lo puede saber con las reglas de spam, las listas de Discord, las expresiones agregadas a mano y las palabras con un signo pegado. No tiene en cuenta las excepciones de roles y canales.

### Reglas ajenas y cambios a mano

`/automod listar` muestra todas las reglas y separa las que creó la cuenta del bot. El bot nunca edita, apaga ni borra las demás, aunque tengan el mismo nombre.

Si alguien cambia en Discord una regla del bot, `/automod sincronizar` muestra las diferencias, hasta cuatro por vez. Tenés dos minutos para elegir.

- **Adoptar** guarda lo que hay en Discord, sin cambiarlo. No adopta reglas con sanciones.
- **Restaurar** vuelve a poner lo guardado. Si la regla se borró, crea otra apagada, que vuelve a empezar por la observación.

Mientras haya una diferencia, el bot no activa esa regla ni cambia sus excepciones. Siempre la podés desactivar.

Si Discord no confirma un cambio, pudo haberse hecho. Compará con `/automod sincronizar` antes de repetirlo.

## Pausa y cierre

Pausar la moderación detiene las purgas, el antispam, la creación de reglas y las activaciones. **Las reglas de AutoMod que ya estaban activas siguen funcionando en Discord**, también con el bot apagado o desinstalado. Podés consultarlas, probarlas y desactivarlas durante la pausa. Antes de retirar el bot, apagalas o administralas en **Ajustes del servidor → AutoMod**.

Las reglas del bot, con sus palabras y excepciones, se guardan sin cifrar en los [ajustes](modulos.md#qué-guarda-el-bot).
