# Cumpleaños

Estado: aprobado · 30 de diciembre de 2026

## Para qué

Que el bot salude en un canal a quienes cumplen años y quieran que se los salude. Es el primer dato personal que guarda T-CUM3.0, así que tiene que pedir lo mínimo, protegerlo en disco y borrarse con facilidad.

## Comandos

| Comando | Quién | Qué hace |
| --- | --- | --- |
| `/cumple guardar` día, mes | Cualquier miembro | Guarda o reemplaza tu fecha |
| `/cumple ver` | Cualquier miembro | Te muestra la fecha guardada |
| `/cumple borrar` | Cualquier miembro | La elimina en el momento |
| `/cumple-avisos activar` canal, zona, hora, texto | Gestionar servidor | Activa los saludos o cambia su configuración |
| `/cumple-avisos desactivar` | Gestionar servidor | Deja de saludar, sin borrar las fechas |

Las respuestas solo las ve quien ejecuta el comando. `/ajustes` suma el canal, la hora y el texto de los saludos.

Al guardar, el bot responde algo así:

> Guardé tu cumpleaños, 5 de marzo. Ese día voy a publicar un saludo con tu mención en #general. Podés borrarlo con `/cumple borrar`.

El saludo inicial es `🎂 ¡Feliz CUMpleaños, {personas}!`.

## Reglas

- Se guardan el identificador de la cuenta, el día y el mes. Nunca se pide el año.
- Nadie puede cargar, consultar ni listar la fecha de otra persona, tampoco la administración.
- `/cumple guardar` se rechaza si los saludos están desactivados. Así no se juntan datos sin uso. `/cumple ver` y `/cumple borrar` funcionan siempre.
- La fecha se borra cuando la persona sale del servidor. Si el bot estaba apagado o le falta **Server Members Intent**, se borra el día de su cumpleaños, al comprobar que ya no está. En ese caso puede quedar guardada hasta un año.
- `hora` va de 0 a 23 y empieza en 9. `zona` es la diferencia en horas con UTC, y se elige de una lista entre -11 y 13. Es obligatoria, porque el equipo puede estar en otro país. No sigue el horario de verano ni admite zonas con media hora.
- El texto debe incluir `{personas}`, que se reemplaza por las menciones. También acepta `{servidor}` y `\n`.
- El bot saluda una vez por día, a la hora elegida o después si estaba apagado, siempre que siga siendo el mismo día en esa zona.
- Quien guarda la fecha de hoy después del saludo lo recibe el año siguiente. El bot lo aclara.
- El 29 de febrero se saluda el 28 en los años no bisiestos.
- El saludo solo notifica a quienes cumplen. Si son más de 30, se reparte en varios mensajes.

## Formas de guardar las fechas

1. **Archivo cifrado con una clave propia. Elegida.** Una copia del archivo no sirve sin la clave, y regenerar el token no afecta las fechas. Hay que crear y proteger otra clave en cada instalador.
2. **Archivo cifrado con una clave derivada del token.** No agrega otra clave, pero las fechas se pierden al regenerar el token.
3. **Archivo sin cifrar en una carpeta privada.** Es lo más simple, pero cualquier copia expone los datos.

Quien controla el equipo donde corre el bot puede llegar a leer las fechas en los tres casos, porque el bot las descifra para saludar. La política de privacidad lo va a decir.

## Archivo y clave

- `cumples-<servidor>.bin`, en la misma carpeta que los ajustes. Se cifra completo con ChaCha20-Poly1305 mediante `ring`, que ya es una dependencia de la conexión TLS. Cada escritura usa un valor aleatorio nuevo y queda ligada al ID del servidor. Se reemplaza de forma atómica, igual que los ajustes.
- La clave tiene 32 bytes aleatorios. El bot la recibe en `BOT_DATA_KEY` o en el archivo `data_key` de `$CREDENTIALS_DIRECTORY`.
- **Windows:** `iniciar.ps1` la crea la primera vez y la guarda cifrada para el usuario en `.local/datos.credential.xml`. Si ese archivo existe y no se puede abrir, se detiene en vez de crear otra clave.
- **Linux:** el instalador la crea con `systemd-creds` y la conserva al actualizar. Desinstalar borra la clave y las fechas. Pasar al modo HTTP también, porque ahí el equipo puede ser ajeno.
- **Otros sistemas:** quien instala define la variable.
- Si falta la clave o el archivo no se puede descifrar, el bot arranca con el resto de las funciones, avisa en su ventana y no modifica el archivo. `/cumple` explica que no está disponible.

La fecha del último saludo se guarda en los ajustes. No es un dato personal.

## Dónde encaja

- **Aplicación:** una operación nueva para la fecha propia, permitida a cualquier miembro. `/cumple-avisos` usa el permiso de mensajes que ya existe.
- **Adaptador de Discord:** un módulo para el archivo cifrado y otro para los comandos y el saludo. Una tarea revisa la hora cada minuto mientras el bot está conectado en modo servidor.
- Antes de saludar se comprueba que cada persona siga en el servidor. Si Discord no responde, se reintenta al minuto siguiente. Si rechaza el mensaje, por ejemplo por falta de permisos, se reintenta a la hora. Cada mensaje lleva un identificador del día para que Discord descarte un reintento repetido.
- El modo HTTP y la prueba privada no ofrecen cumpleaños.

## Cómo se comprueba

- El archivo no contiene identificadores legibles. No se abre con otra clave, con otro servidor ni si fue alterado, y en esos casos no se sobrescribe.
- Guardar, reemplazar, borrar y reiniciar. Salir del servidor borra la fecha.
- Hora y zona: cambio de día y de año, arranque tardío, un solo saludo por día y 29 de febrero.
- Contra el Discord simulado: quien ya no está se borra y no se menciona, y solo se notifica a quienes cumplen.
- Los instaladores conservan la clave al actualizar, y la de Linux no queda legible en disco.
- Una prueba en el servidor real antes de anunciar que funciona.

Se actualizan la política de privacidad, los términos y las guías en la misma versión, la 0.4.0.

## Fuera de alcance

Edad, lista pública de cumpleaños, recordatorios previos, mensajes privados y rol especial durante el día.
