# Directorio, invitaciones y ausencias

Estas funciones necesitan el Gateway en modo servidor, una carpeta de datos y la clave de cifrado que crean los instaladores. No dependen de un [módulo](modulos.md), así que siguen disponibles durante una pausa.

## Directorio

Cualquiera puede consultar `/directorio`. Para cargarlo hace falta **Gestionar servidor** y se usan las opciones del mismo subcomando. Las respuestas son privadas.

| Subcomando | Qué muestra | Cómo se carga |
| --- | --- | --- |
| `reglas` | El texto de las reglas y su canal | `texto`, `canal`, o los dos |
| `canales` | Para qué sirve cada canal | `canal` y `descripcion` |
| `equipo` | Roles que atienden la comunidad, nunca personas | `rol` y `descripcion` |
| `recursos` | Enlaces útiles | `nombre` y `enlace`, que tiene que empezar con `https://` |
| `idioma` | Una orientación en el idioma que cada persona eligió en Discord | `idioma` y `texto` |

Para quitar algo, usá la misma opción que lo identifica con `quitar` en verdadero. En `reglas`, `quitar` solo borra el texto y el canal. Cargar dos veces lo mismo reemplaza lo anterior. Se admiten 25 canales, 15 roles, 15 recursos y 25 idiomas. Los textos de reglas y de orientación tienen hasta 800 caracteres. Cargá siempre la orientación en español, porque es la que ven quienes usan otro idioma.

### Canales que no todas las personas ven

En cada consulta el bot le pregunta a Discord qué canales puede ver esa persona. Los demás no se nombran ni se cuentan, y si no queda ninguno la respuesta es la misma que si no hubiera nada cargado. Si Discord no responde, no muestra ningún canal y avisa que no pudo comprobarlo.

Por eso los textos no pueden nombrar ni enlazar un canal: los leería también quien no lo ve. Igual evitá describir un canal reservado en las reglas o en un recurso, porque esos textos son para todo el servidor. Quien carga un canal también tiene que poder verlo.

La [bienvenida](bienvenida.md#imagen-y-botón-de-guía) puede llevar un botón que abre un resumen del directorio.

## Invitaciones

`/invitaciones` requiere **Gestionar servidor**.

| Subcomando | Qué hace | Permisos del bot |
| --- | --- | --- |
| `crear` | Crea una invitación con vencimiento de hasta 7 días y de 1 a 100 usos | **Ver canal** y **Crear invitación** en ese canal. Quien la pide también necesita **Crear invitación** |
| `listar` | Muestra las vigentes que creó el bot, con su enlace | Ninguno |
| `caducar` | Anula una por su número. Pide confirmación | **Gestionar servidor**, o **Gestionar canales** en ese canal |
| `resumen` | Muestra totales por canal y los ingresos contados | **Gestionar servidor** |
| `origen` | Enciende o apaga el recuento de ingresos | **Gestionar servidor** y [Server Members Intent](bienvenida.md#preparar-el-bot) |

Las invitaciones de otras cuentas solo aparecen sumadas en `resumen`, sin sus códigos. El bot nunca las borra. Ningún subcomando muestra las que llevan a un canal que no ves. Los dos totales de ingresos por otras invitaciones y sin origen conocido son de todo el servidor.

El enlace completo se ve solo en la respuesta privada al crear la invitación y en `listar`. La consola no lo escribe. Si el bot crea una invitación y no puede guardarla, la anula. Si no recibe respuesta de Discord, no repite el pedido y te indica dónde revisarlo. Una invitación que alguien borró desde Discord sigue en la lista hasta que vence o la caducás.

### Recuento de ingresos

Empieza apagado. Discord no informa qué invitación usó cada persona, así que el bot compara los usos antes y después de cada ingreso. Guarda solo totales: cuántos ingresos hubo por cada invitación del bot, cuántos por otras y cuántos sin origen conocido.

El ingreso cuenta como desconocido si:

- entran dos personas casi a la vez;
- la conexión se cortó y todavía no hay otra lista para comparar;
- Discord no responde o cambian varias invitaciones;
- desaparece una invitación a la que le quedaba un solo uso;
- la persona entró por la dirección personalizada del servidor o por otro medio sin invitación.

Los ingresos durante una desconexión que Discord no avisa después no se cuentan. Apagar el recuento borra los totales y encenderlo empieza otra cuenta.

## Ausencias

Con `/ausente activar` avisás que no vas a estar, entre 1 hora y 30 días. El motivo es opcional y tiene hasta 100 caracteres. **Cualquiera del servidor puede consultarlo** con `/ausente estado`, así que no escribas datos privados.

El bot no lee los mensajes. No se entera si alguien te menciona ni responde por vos: quien quiera saber si estás tiene que consultarlo.

La ausencia termina al vencer el plazo, con `/ausente volver` o al salir del servidor. Activarla otra vez reemplaza la anterior. Podés verla y borrarla con `/privacidad`.

## Dónde se guardan

Todo está en `comunidad-ID.bin`, cifrado, en la [carpeta de datos](bienvenida.md#dónde-se-guardan-los-ajustes). **No entra en las [copias](almacenamiento.md)**, porque tiene enlaces vigentes y datos personales que una copia vieja volvería a traer. Para mudar el directorio, trasladá ese archivo con el bot detenido y conservá la misma clave. Si el archivo está dañado, es de otra clave o de una versión posterior, el bot no lo modifica y sigue sin estas funciones.
