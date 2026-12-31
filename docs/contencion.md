# Contener una oleada y recuperar canales

Desde la 0.11.0, los tres comandos requieren el Gateway en modo servidor, una carpeta de datos y la [clave original](almacenamiento.md). La observación de oleadas y la vigilancia de cambios empiezan apagadas. Las respuestas a comandos son privadas.

## Preparación

1. Creá un canal de texto del equipo. Denegá **Ver canal** a `@everyone`, revisá qué otros roles lo ven y permití al bot verlo y enviar mensajes. Configurá el destino con `/antiraid alertas canal:#equipo` y `/integridad alertas canal:#equipo`. Sin la opción de canal se desactiva cada aviso. El bot vuelve a comprobar el acceso general antes de publicar.
2. Para recibir ingresos, activá **Server Members Intent** en la aplicación y reiniciá el bot. Consultá `/antiraid estado`. Si faltan eventos, la ausencia de datos no demuestra que haya calma.
3. Probá primero en un canal sin actividad y mantené una vía de administración disponible. El bot evita restringir los canales configurados para avisos.

| Función | Quién puede pedirla | Permisos del bot |
| --- | --- | --- |
| Modo lento | Gestionar canales y ver el canal | Ver canal y Gestionar canales |
| Restringir o restaurar la escritura | Además, Gestionar permisos en el canal | Ver canal, Gestionar permisos, Enviar mensajes, Enviar mensajes en hilos y Crear hilos públicos y privados |
| Vigilar ingresos y configurar avisos | Gestionar servidor | Para avisos, ver y escribir en el destino |
| Contención de varios canales | Gestionar servidor y los permisos de la medida en cada canal | Los de la medida. Para pausar invitaciones también Gestionar servidor |
| Inventario y cambios | Administración del servidor | Gestionar webhooks para incluirlos. Sin ese permiso el inventario puede ser parcial |

El bot no necesita Administrador. Discord documenta la [edición de permisos de un canal](https://docs.discord.com/developers/resources/channel#edit-channel-permissions) y la [pausa de invitaciones](https://docs.discord.com/developers/resources/guild#modify-guild-incident-actions).

## Si entran muchas personas

- Con `/antiraid observar activo:True` habilitás los avisos. El umbral inicial es de 10 ingresos en 60 segundos. Cambialo con `/antiraid umbrales ingresos:15 segundos:90`. Admite entre 3 y 500 ingresos y entre 10 y 600 segundos.
- El equipo recibe como máximo un aviso de oleada cada diez minutos. Se indica si al menos la mitad de las cuentas tienen menos de siete días o si se repitió la oleada en menos de una hora. También puede ser un evento legítimo. La observación nunca sanciona ni cierra canales.
- Para reducir el ritmo, usá `/antiraid contener medida:lento tiempo:30`. La vista previa propone 30 segundos entre mensajes durante media hora. Con la medida de cierre se restringe la escritura general. Si omitís medida y tiempo, propone cerrar durante una hora.
- Elegí hasta cinco canales con las opciones `canal-1` a `canal-5`. Sin selección se consideran hasta 25 canales públicos aptos por tanda. Revisá el alcance antes de seguir. La opción `invitaciones:True` también propone pausar invitaciones.
- Solo quien pidió la vista previa puede aplicarla con `/antiraid contener confirmar:True` dentro de dos minutos. Un error puede dejar una parte aplicada. Consultá `/canal revisar` y `/antiraid estado`.
- `/antiraid levantar` intenta deshacer las restricciones de grupo y la pausa de invitaciones que reconoce como propia. Las órdenes individuales se deshacen aparte. `/antiraid observar activo:False` detiene los avisos de oleadas.

Los recuentos de ingresos son aproximados. Dos altas del mismo milisegundo con la misma categoría de antigüedad pueden contarse como una sola al filtrar repeticiones. Evitá cambiar la pausa de invitaciones mientras el bot la está actualizando.

## Un solo canal

Las órdenes individuales se aplican al enviarlas. La opción `canal` permite elegir otro destino. Las medidas temporales admiten 10 o 30 minutos y 1, 3, 6, 12 o 24 horas.

| Comando | Resultado |
| --- | --- |
| `/canal lento espera:10 tiempo:30` | Diez segundos entre mensajes durante media hora |
| `/canal bloquear tiempo:60` | Cierre temporal de la escritura por una hora |
| `/canal desbloquear` | Intenta deshacer el cierre temporal y el modo lento del bot |
| `/canal cerrar` | Restringe la escritura sin fecha de fin |
| `/canal reabrir` | Deshace el cierre sin fecha de fin |
| `/canal revisar` | Muestra las tareas abiertas, primero las que requieren intervención. Usá `pagina` para recorrerlas o `tarea` para comparar una con el canal actual |

El cierre modifica los permisos generales de escritura de `@everyone`. Pueden seguir escribiendo quienes tengan permisos propios que lo permitan. Los hilos dependen del canal principal. Evitá editar simultáneamente los mismos permisos mientras el bot aplica o revierte la orden.

## Recuperación

El bot guarda el valor anterior y el previsto antes de modificar el canal. Al conectarse y aproximadamente cada minuto revisa hasta 50 vencimientos. El apagado, problemas de red o de disco y la falta de permisos pueden demorar la recuperación. La pausa del módulo de moderación impide iniciar nuevas restricciones y permite deshacer las anteriores.

Si el valor cambió por otra intervención, el bot deja el canal para revisión. Comprobá `/canal revisar tarea:3`. Corregí el canal a mano si corresponde. **Aceptar conserva el estado actual y cancela la restauración pendiente**. Usá `/canal revisar tarea:3 aceptar:True` solamente si querés ese resultado.

El archivo cifrado `contencion-ID.bin` contiene las tareas, la configuración y los inventarios. Una copia vieja podría volver a cambiar canales, por eso se excluye de los respaldos. Al migrar, resolvé las tareas antes o trasladá el archivo vigente con la instancia detenida, la misma clave y el mismo servidor. Si no abre, conservá el original y revisá en Discord el modo lento y los permisos generales de cada canal afectado. La pausa de invitaciones tiene vencimiento propio en Discord.

## Vigilar cambios

1. Revisá `/integridad inventario`. Para fijar la referencia usá `/integridad inventario aceptar:True`. `/integridad comparar` muestra diferencias respecto de esa referencia.
2. Activá `/integridad vigilar activo:True`. Si falta una referencia, se toma la actual. Se comparan aproximadamente cada minuto roles y sus permisos, canales y permisos de roles, bots con rol propio y webhooks disponibles. De los permisos individuales solo se compara la cantidad. Discord le muestra al bot únicamente los canales que puede ver, así que uno que le ocultaron aparece como borrado u oculto. Cambios hechos y deshechos entre consultas pueden pasar inadvertidos.
3. Consultá `/integridad cambios` con `pagina` opcional. Los avisos automáticos priorizan cambios graves como permisos delicados nuevos, creación de webhooks o tres o más bajas de canales o roles en una revisión. El bot no identifica al autor ni revierte cambios de administración.
4. Con `/integridad incidente accion:abrir` iniciás un seguimiento. Usá `ver` para consultar el resumen y `cerrar` para terminarlo. Para detener las comparaciones usá `/integridad vigilar activo:False`.

Se conservan hasta 500 tareas, 300 cambios y 50 incidentes. Las tareas y los incidentes abiertos se mantienen hasta resolverlos. Los cambios y los elementos terminados duran hasta 30 días. Más detalles en la [política de privacidad](../PRIVACY.md).
