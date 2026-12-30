# Hosting sin entregar datos al host

Estado: aprobado. Las etapas 1 y 2 se publicaron en la versión 0.2.0. La etapa 3 está pendiente · 30 de diciembre de 2026

## Para qué

Que cualquiera pueda alojar T-CUM3.0 en Windows, Arch Linux, Debian y otros sistemas sin recibir el token del bot oficial, y con el menor acceso posible a los datos de quienes lo usan. Hay dos formas de alojarlo:

- **Copia propia.** Cada comunidad crea su aplicación de Discord y aloja su bot.
- **Bot oficial con voluntarios.** Otras personas prestan su equipo para el bot oficial.

## Qué se puede prometer y qué no

Quien controla un equipo puede leer la memoria de los programas que corren en él. Ni el cifrado ni un programa cerrado lo evitan. La única protección firme es no enviarle el dato.

| Quién aloja | Token del bot | Identidad de quien usa un comando | Qué puede falsear |
| --- | --- | --- | --- |
| Modo Gateway | Lo tiene | La ve al procesar | Todo lo que el token permita |
| Copia propia, modo HTTP | No lo necesita | La ve al procesar, sin guardarla | Las respuestas a los comandos |
| Voluntario detrás de la puerta | Nunca lo recibe | Nunca la recibe | Solo valores como los contadores |

La AGPL no permite prohibir usos del código. Alguien puede modificar una copia y usarla mal con su propia aplicación de Discord. Lo que sí se puede impedir es que lo haga con la identidad, el token o los usuarios del bot oficial.

## Enfoques

1. **Gateway con el token cifrado en disco.** Es lo más simple y admite todos los eventos, pero el host puede extraer el token de la memoria. Sirve solo si el host es dueño del bot.
2. **HTTP firmado.** Discord envía cada comando a una dirección HTTPS. El host comprueba la firma con una clave pública y responde sin token. No recibe eventos como mensajes o ingresos de miembros.
3. **Puerta y trabajadores.** La puerta, en un equipo de confianza, recibe los comandos y envía al voluntario solo la operación. Necesita que la puerta esté siempre encendida.
4. **Hardware confidencial (AMD SEV-SNP, Intel TDX).** Reduce lo que ve el host, pero exige servidores específicos y no funciona en equipos comunes.

**Elegido:** 2 para las copias propias y 3 para el bot oficial. El 1 se mantiene para quien aloja su propio bot. El 4 queda descartado por ahora.

## Etapa 1. Linux y servicio del sistema

- Un ejecutable estático para x86_64 y otro para ARM64. El mismo archivo sirve en Arch, Debian, Fedora, Alpine y derivados.
- Un servicio de systemd que arranca con el equipo, se reinicia si falla y corre con un usuario sin privilegios, sin escritura en el sistema, sin volcados de memoria y sin swap.
- En modo Gateway, el token se guarda con las credenciales cifradas de systemd. El bot lo lee de `$CREDENTIALS_DIRECTORY`. Requiere systemd 250 o posterior.
- Los sistemas sin systemd usan el mismo ejecutable con su propio gestor de servicios. macOS queda para después.

## Etapa 2. Modo HTTP para copias propias

- Un modo nuevo, `bot-discord serve`, que reutiliza el catálogo, el traductor y el verificador de firmas que ya incluye Serenity 0.12.5.
- Configuración: clave pública de la aplicación, ID del servidor y enlace a las fuentes. Si encuentra un token definido, no arranca y explica por qué.
- `register` se ejecuta una sola vez en el equipo de quien administra la aplicación. El token no se copia al host.
- Rechaza con 401 las firmas inválidas, y también los pedidos vencidos, repetidos o demasiado grandes.
- Escucha solo en el equipo local. Un proxy inverso aporta el HTTPS que exige Discord. Si se usa un túnel de terceros que descifra el tráfico, ese tercero también ve los datos. La guía lo va a advertir.
- No registra identificadores ni contenido, tampoco cuando hay errores.
- `/estado` omite sesiones y reanudaciones, que no existen en este modo.

Discord no permite usar Gateway y HTTP a la vez en la misma aplicación.

## Etapa 3. Puerta para el bot oficial

```mermaid
sequenceDiagram
    participant D as Discord
    participant P as Puerta (tuya)
    participant V as Voluntario
    D->>P: Comando con datos de la persona
    P->>P: Comprueba permisos y descarta la identidad
    P->>V: Operación y permiso (sí o no)
    V->>P: Resultado tipado
    P->>D: Texto de la respuesta
```

- La puerta es el bot actual en modo Gateway, en tu equipo y con tu token. Discord no necesita una dirección pública y se conservan los eventos para funciones futuras.
- El mensaje al voluntario contiene la versión, un número aleatorio, la operación y el permiso. No incluye usuario, servidor, canal, nombre ni la credencial de respuesta. Coincide con el contrato que ya existe entre el adaptador y la aplicación.
- El voluntario puede saber cuándo se usó un comando y cuál, pero no quién lo usó ni dónde.
- El voluntario devuelve datos con formato fijo y la puerta redacta el texto. Así no puede insertar enlaces ni mensajes engañosos.
- Cada voluntario inicia la conexión, sin abrir puertos en su equipo, y se identifica con una clave propia que podés revocar. La puerta sí necesita un puerto o túnel accesible. El cifrado va de extremo a extremo, así que el túnel no ve el contenido.
- Si no responde en 1,5 segundos, la puerta avisa que el servicio no está disponible.
- Una operación nueva que necesite texto de una persona no se envía a voluntarios salvo que se declare y se revise de forma explícita.

Con los tres comandos actuales la puerta podría responder sola. Los voluntarios se justifican cuando haya funciones pesadas.

## Contra el uso malicioso

- Sin permiso de administrador, sin lectura de mensajes y solo con operaciones del catálogo.
- Ejecutables compilados en GitHub Actions con certificado de origen, para comprobar que salieron de este código.
- El token oficial queda solo en tu equipo. Si se filtra, se regenera desde el portal.
- La política de privacidad se actualiza antes de habilitar cada modo.

## Consecuencia para las próximas funciones

Moderar mensajes, dar bienvenidas o expulsar personas requiere el Gateway o el token. Esas funciones tendrán que correr en un equipo de confianza, nunca en el de un voluntario. En las copias propias necesitan el modo Gateway, donde el host es dueño del bot.

## Cómo se comprueba

- Pruebas de firmas: válida, alterada, vencida y repetida.
- Una prueba que envía datos personales ficticios y verifica que ninguno aparece en el mensaje al voluntario ni en los registros.
- CI con contenedores de Debian, Arch, Fedora y Alpine, más una validación del servicio de systemd.
- Una prueba real en Linux antes de anunciar soporte.

## Fuera de alcance

Interfaz web, base de datos, integración con Backspace, reparto de carga entre muchos voluntarios y pagos.

## Decisiones propuestas, corregibles

- Orden: etapa 1, 2 y 3, cada una con su publicación.
- La puerta corre primero en la PC de la administración. Se puede mover a un servidor propio sin cambios en el código.
