# Historial de moderación

En desarrollo para 0.10.0-dev. Funciona por Gateway en modo servidor y necesita la carpeta y la [clave de datos](cumpleanos.md).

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

Con `/caso buscar` podés filtrar por persona, responsable o acción.

## Si algo falla

El bot anota la acción antes de pedirla y guarda el resultado después.

| Resultado | Qué significa |
| --- | --- |
| hecha | Discord confirmó la acción |
| rechazada por Discord | No tuvo efecto |
| sin confirmar | Se perdió la respuesta o el bot se cerró en el medio. Comprobá en Discord qué pasó y anotalo con `/caso rectificar` |

- **Si no puede anotar la acción**, por ejemplo con el disco lleno, el bot no sanciona y te avisa. Para moderar igual, usá `/registro pausar` o las herramientas de Discord.
- **Si no puede guardar el resultado**, la acción ya ocurrió. No la repitas. El bot reintenta el guardado.
- **Si el archivo no se puede abrir**, el bot lo conserva sin cambios y sigue moderando sin guardar casos. La ventana o el registro del bot lo avisa al iniciar.

## Qué se guarda

La cuenta afectada, quién actuó, la acción, el canal, la fecha, el resultado, el motivo elegido de una lista, las notas y las correcciones. No se guardan los mensajes borrados ni el texto que escribís en `motivo` al sancionar, que solo va al registro de auditoría de Discord.

Entran hasta 2000 casos, con 10 notas de 300 caracteres cada uno. Con el historial lleno se reemplaza el caso resuelto más antiguo. Los abiertos nunca se borran antes de vencer.

Los casos se guardan cifrados en `historial-ID.bin` y se incluyen en las [copias](almacenamiento.md). Salir del servidor no borra los casos de una persona. Cada persona puede ver los suyos con `/privacidad exportar`, sin las notas ni quién actuó.
