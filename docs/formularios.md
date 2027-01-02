# Formularios y preguntas frecuentes

Disponibles desde la versión 0.14.0 en el Gateway en modo público. Necesitan la carpeta de datos y una clave válida. La prueba privada y el modo HTTP no los ofrecen.

## Responder un formulario

Tocá **Responder** en el mensaje del formulario y completá la ventana. También podés usar comandos:

1. `/formulario enviar` muestra los que están abiertos.
2. Con el nombre en `formulario`, te muestra los campos, **qué rol lee las respuestas** y cuándo se borran.
3. Repetí el comando con el código completo de `revision` que aparece ahí, incluidos los dos puntos, y tus respuestas en `respuesta1`, `respuesta2` y siguientes.

Cada persona tiene una sola respuesta por formulario. Si enviás otra, reemplaza la anterior. Para borrarla, usá `/formulario enviar` con `quitar:True`. Si el formulario cambió o se cerró mientras escribías, el bot rechaza el envío y no guarda nada. Volvé a abrirlo para ver la versión actual.

No escribas contraseñas, tokens ni códigos de verificación.

## Crear un formulario

Hace falta **Gestionar servidor**.

```text
/formulario crear nombre:Equipo descripcion:Sumate al equipo rol:@Selección dias:30
/formulario campo formulario:Equipo nombre:¿Por qué querés sumarte?
/formulario publicar formulario:Equipo
```

- `crear` elige el rol que lee las respuestas y cuántos días se conservan, de 1 a 90. **El rol no se puede cambiar después**, para que nadie lea lo que se escribió para otras personas. No acepta `@everyone`.
- `campo` agrega, cambia o quita un campo. Hay lugar para cinco. Rechaza los que parecen pedir contraseñas, tokens o códigos. Ese control no reconoce todas las formas de pedirlos, así que revisá cada pregunta. No se pueden cambiar los campos si ya hay respuestas.
- `publicar` abre el formulario y deja el botón en el canal. Cambiar un campo lo vuelve a borrador y hay que publicarlo otra vez.
- `cerrar` deja de recibir respuestas y no se puede deshacer. Las que llegaron se conservan hasta su plazo.
- `borrar` elimina el formulario con todas sus respuestas. Pide confirmación.

### Quién lee las respuestas

`/formulario respuestas` funciona solo con el rol elegido, comprobado en Discord cada vez. **Gestionar servidor no alcanza.** Si perdés el rol, perdés el acceso. Si se borra el rol en Discord, nadie puede leerlas: borrá el formulario y creá otro. Quien controla el equipo del bot también puede acceder a los datos.

Se admiten 10 formularios, con 100 respuestas cada uno y hasta 400 unidades UTF-16 por campo.

## Preguntas frecuentes

`/faq buscar` encuentra respuestas sin distinguir mayúsculas ni tildes. Con `/faq sugerir` podés proponer una pregunta. El equipo ve tu cuenta y decide. Nada se publica solo, tampoco lo que se conversa en un caso de soporte.

Con **Gestionar servidor**:

| Comando | Qué hace |
| --- | --- |
| `/faq crear` | Sin opciones, muestra las sugerencias. Con `pregunta` y `respuesta`, publica. Con `sugerencia`, aprueba esa propuesta y permite cambiar el texto |
| `/faq editar` | Cambia una respuesta publicada |
| `/faq retirar` | Quita una respuesta o descarta una sugerencia |

Cualquier miembro puede leer lo publicado. Por eso no acepta menciones a canales, que podrían revelar uno privado. Al aprobar una sugerencia, el bot deja de guardar quién la propuso.

Hay lugar para 50 respuestas y 50 sugerencias, con un máximo de tres sugerencias por persona. Las que nadie revisa se borran a los 30 días.

## Dónde se guardan

Todo está en `atencion-ID.bin`, cifrado, en la [carpeta de datos](bienvenida.md#dónde-se-guardan-los-ajustes). **No entra en las [copias](almacenamiento.md)**, porque una vieja volvería a traer respuestas retiradas. Para mudarlo, trasladá ese archivo con el bot detenido y conservá la misma clave. Si está dañado, es de otra clave o de una versión posterior, el bot no lo modifica y sigue sin estas funciones.

Con `/privacidad` podés consultar, exportar y borrar tus respuestas y sugerencias. También se borran cuando el bot recibe el aviso de que saliste del servidor. Si estaba desconectado, se borran al cumplirse su plazo.
