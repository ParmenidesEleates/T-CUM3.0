# Bienvenida y roles

| Comando | Opciones | Permiso de Discord |
| --- | --- | --- |
| `/bienvenida activar` | canal, texto | Gestionar servidor |
| `/bienvenida probar`, `/despedida probar` | | Gestionar servidor |
| `/bienvenida plantilla`, `/despedida plantilla` | texto, original | Gestionar servidor |
| `/bienvenida imagen` | url o quitar | Gestionar servidor |
| `/bienvenida guia` | activar | Gestionar servidor |
| `/bienvenida canal` | canal | Gestionar servidor |
| `/despedida activar` | canal, texto | Gestionar servidor |
| `/rol-automatico activar` | rol | Gestionar roles |
| `/panel-roles` | texto, de 1 a 10 roles | Gestionar roles |
| `/ajustes` | | Gestionar servidor |

Para apagar una función usá `desactivar` en lugar de `activar`. Para quitar un panel de roles, borrá el mensaje.

## Preparar el bot

1. En el [portal de Discord](https://discord.com/developers/applications), abrí tu aplicación, entrá en **Bot** y activá **Server Members Intent**. Sin ese permiso Discord no avisa quién entra o sale. El panel de roles y el resto de los comandos funcionan igual.
2. En **Ajustes del servidor → Roles**, activá **Gestionar roles** en el rol del bot y arrastralo por encima de los roles que va a repartir. No le des administrador.
3. Dale permiso para ver el canal elegido y enviar mensajes.
4. Volvé a registrar los comandos. En Windows, cerrá el bot y abrí `iniciar.cmd`. En Linux, ejecutá de nuevo el instalador.

La [prueba privada](discord.md#prueba-privada-en-windows) permite configurar los mensajes, pero no los publica cuando entra o sale gente.

## Textos

En los mensajes de bienvenida y despedida podés usar tres marcadores.

| Marcador | Se reemplaza por |
| --- | --- |
| `{persona}` | La mención de quien entra, o el nombre de quien se fue |
| `{servidor}` | El nombre del servidor |
| `{cantidad}` | La cantidad aproximada de personas que informa Discord. Si no la informa, dice «muchas» |

 Para saltar de línea escribí `\n`. Si no elegís un texto, el bot usa uno inicial. Al cambiar solo el canal, conserva el texto anterior.

Con `plantilla` cambiás solo el texto. Sin opciones muestra el actual y con `original` vuelve al inicial. Un marcador desconocido, como `{nombre}`, se rechaza con una explicación. Un texto guardado antes de la versión 0.13.0 que tuviera `{cantidad}` lo sigue mostrando tal cual hasta que lo vuelvas a guardar.

Con `probar` ves el mensaje en privado, con una persona y un servidor de ejemplo. No publica nada ni menciona a nadie.

La bienvenida menciona a quien entra. Si el mensaje es demasiado largo, se recorta el texto y se conserva la mención. La despedida muestra su nombre de usuario sin mencionarlo. Ningún texto notifica a `@everyone` ni a un rol, aunque lo incluya.

## Imagen y botón de guía

`/bienvenida imagen` agrega una imagen. Usá una dirección que empiece con `https://` y que cualquiera pueda abrir. En el canal, el bot necesita también **Insertar enlaces**. El bot no abre ni descarga la imagen: le pasa la dirección a Discord, que la busca y la muestra. Quien la aloja no recibe ningún dato del bot ni de la persona que entró. Puede cambiar o borrar la imagen cuando quiera, así que conviene usar un sitio propio.

`/bienvenida guia` agrega un botón que le muestra el [directorio](comunidad.md) a quien lo toca, en privado y sin mensajes directos. Cada persona ve solo los canales que Discord le permite ver. Cargá el directorio antes de activarlo.

`/bienvenida canal` cambia dónde se publica y conserva el texto, la imagen y el botón. Antes de guardar comprueba que el bot pueda escribir ahí.

## Roles

Para configurar el rol automático o publicar un panel necesitás el permiso **Gestionar roles** al enviar el comando. Antes de guardar o publicar, el bot vuelve a consultar tus roles para comprobar la jerarquía. Si Discord no responde, la operación se cancela. Volvé a intentarlo cuando se restablezca la conexión.

El bot no reparte roles con permisos de moderación o administración, roles de integraciones ni roles iguales o superiores al suyo o al de quien configura. La persona dueña del servidor puede ofrecer cualquier rol que esté por debajo del bot. Los permisos se revisan otra vez en cada entrega, por si el rol cambió. El bot no revisa los permisos especiales que un rol tenga en cada canal.

Si el servidor pide aceptar las reglas al entrar, el rol automático se entrega después de aceptarlas. Si el bot se reinicia mientras alguien no las aceptó, esa persona no recibe el rol y hay que dárselo a mano. Tampoco lo recibe quien entra mientras el bot está apagado.

En el panel, cada botón agrega el rol o lo quita si la persona ya lo tiene. Para paneles editables, roles incompatibles, requisitos, roles con vencimiento y la aceptación de reglas de la comunidad, usá [`/roles` y `/verificacion`](roles.md).

## Dónde se guardan los ajustes

El bot guarda canales, roles, textos y la dirección de la imagen en `ajustes-ID.json`, sin cifrar, donde `ID` es el del servidor. No guarda datos de quienes entran o salen. Las fechas de [cumpleaños](cumpleanos.md) van en otro archivo, cifrado.

| Instalación | Carpeta |
| --- | --- |
| Windows, con los lanzadores | `.local` en la carpeta del proyecto |
| Linux, como servicio | `/var/lib/t-cum3`, que se borra al desinstalar |
| Otra | La que indiques en la variable `BOT_DATA_DIR` |

Si el archivo está dañado, el bot no arranca ni lo reemplaza. Corregilo o movelo para empezar de nuevo.

El [modo HTTP](http.md) no ofrece estas funciones, porque no tiene el token.
