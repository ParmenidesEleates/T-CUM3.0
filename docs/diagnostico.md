# Diagnóstico de permisos

Disponible desde la versión 0.9.0. Funciona solo por Gateway en modo servidor. Las respuestas son privadas y ninguna consulta cambia algo en Discord ni en los ajustes del bot.

## Averiguar por qué falla una función

`/diagnostico` requiere **Gestionar servidor**.

| Acción | Qué revisa |
| --- | --- |
| `/diagnostico permisos` | Una función: tu permiso, el módulo, la instalación, la configuración, los permisos del bot y la jerarquía de roles |
| `/diagnostico canal` | Los permisos del bot en un canal. Si no elegís uno, usa el actual |
| `/diagnostico modulos` | Si cada módulo está listo, en pausa, sin configurar o le falta algo a la instalación |
| `/diagnostico servidor` | Los permisos generales del bot, a qué funciones afecta cada faltante y cuántos roles tiene por debajo |
| `/diagnostico latencia` | Cuánto tarda una consulta a Discord y si la hora del equipo parece correcta |
| `/diagnostico almacenamiento` | Si están disponibles los ajustes, los cumpleaños, el soporte, el historial de moderación y los accesos concedidos |

Por ejemplo, si `/panel-roles` no te deja ofrecer un rol o los botones no lo entregan, elegí la función y ese rol.

```text
/diagnostico permisos funcion:panel-roles rol:@Jugadores
```

La respuesta separa lo que está mal de lo que no se pudo comprobar. Si Discord no responde a una consulta, el dato aparece sin verificar y no como un permiso faltante. El bot no necesita **Administrador**: otorgale solo el permiso que indique la respuesta.

## Consultar tu propio acceso

Cualquier persona puede usar `/acceso comprobar`. Muestra qué funciones admiten tus permisos en el canal donde lo escribís. No revisa los permisos del bot ni el acceso de otras personas. También incluye lo que te hayan [concedido](accesos.md).

## Límites

- La revisión describe el momento de la consulta. Un cambio posterior de roles o permisos puede modificar el resultado.
- La jerarquía para silenciar, expulsar o banear depende de la persona elegida y queda sin verificar. Lo mismo pasa con `panel-roles` si no indicás un rol.
- En un hilo se revisan los permisos de su canal superior. En un hilo privado puede quedar sin verificar si el bot participa. No se comprueba si el hilo está bloqueado.
- `/diagnostico servidor` revisa el rol del bot en todo el servidor. Un canal puede quitarle permisos.
- `/diagnostico almacenamiento` no escribe una prueba. No detecta un disco lleno ni una carpeta que pasó a ser de solo lectura.
- `/diagnostico modulos` no consulta a Discord, así que no detecta un canal o un rol guardado que ya no existe.
- `/acceso` no avisa si a la instalación le falta algo. Para eso usá `/diagnostico permisos`.
- Solo podés revisar canales que ves. Un canal que no ves recibe la misma respuesta que uno inexistente.
- El modo HTTP no tiene token y no puede hacer estas consultas.
