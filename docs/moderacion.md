# Moderación

Los comandos actúan a través del bot, así que tanto el bot como quien los usa necesitan el permiso correspondiente. Solo quien ejecuta el comando ve la respuesta.

| Comando | Opciones | Permiso de Discord |
| --- | --- | --- |
| `/silenciar` | persona, tiempo de 5 minutos a 28 días, motivo | Aislar temporalmente a miembros |
| `/desilenciar` | persona, motivo | Aislar temporalmente a miembros |
| `/expulsar` | persona, motivo | Expulsar miembros |
| `/banear` | persona o ID, motivo, mensajes recientes a borrar | Banear miembros |
| `/desbanear` | ID, motivo | Banear miembros |
| `/limpiar` | cantidad de 1 a 100, persona, motivo | Gestionar mensajes |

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

El motivo y la cuenta que pidió la acción quedan en el registro de auditoría de Discord. El bot no guarda un historial.
