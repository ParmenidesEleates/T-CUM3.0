# Alojar una copia sin entregar el token

En el modo HTTP, Discord envía cada comando firmado al equipo que aloja el bot. El bot comprueba la firma con la clave pública de la aplicación y responde en la misma conexión. El token nunca llega a ese equipo.

| | Quien aloja el bot |
| --- | --- |
| Token | No lo recibe. No puede actuar como el bot fuera de los comandos. |
| Quién usa un comando | Lo recibe mientras lo procesa. El bot no lo guarda ni lo registra. |
| Respuestas | Podría alterarlas si modifica el programa. |

Quien controla un equipo puede leer su memoria. Elegí a alguien de confianza para tratar los datos de tu comunidad, aunque no tenga el token.

## Antes de empezar

- Usá una aplicación de Discord propia. Al configurar la dirección HTTP, los comandos dejan de llegar a las instancias que usan el token.
- El bot aparece desconectado en la lista de miembros, aunque responda. Este modo no recibe mensajes, ingresos ni otros eventos, y no puede moderar, dar la bienvenida, repartir roles ni saludar cumpleaños.
- `/ayuda` muestra los comandos disponibles sin token. Incluye `/estado` solo si tenés acceso al diagnóstico. Desde la versión 0.8.0 podés pedir una página concreta y consultar [horarios de eventos](horarios.md) con `/fecha` y `/cuenta-atras`.
- Necesitás un dominio con HTTPS que apunte al equipo.

## 1. Registrar los comandos

Hacelo en el equipo de quien administra la aplicación, con el token. Seguí la [preparación](discord.md#preparación) y la sección de registro, y ejecutá solo `register`. Los comandos quedan guardados en Discord.

Si ninguna otra instancia usa el token, podés regenerarlo en el portal al terminar y no guardarlo en ningún lado. Lo vas a necesitar de nuevo solo si cambian los comandos.

## 2. Instalar en Linux

Copiá la **Public Key** de **General Information** en el [portal de Discord](https://discord.com/developers/applications). No es secreta. En el equipo que aloja el bot, con el ejecutable [ya compilado](linux.md#compilar), ejecutá:

```sh
sudo bash deploy/linux/instalar.sh --http target/release/bot-discord
```

El servicio escucha en `127.0.0.1:8787` y systemd le bloquea las conexiones con otros equipos. Si una instalación anterior guardó el token o fechas de cumpleaños, el instalador los borra. Si hay casos de soporte, conserva el archivo de casos y la clave cifrada del equipo. El servicio HTTP no recibe esa clave ni procesa los vencimientos. Antes de cambiar de modo, resolvé los casos pendientes y planificá su eliminación.

En Windows y otros sistemas, definí las variables y ejecutá `serve`. El bot no arranca si encuentra un token. A partir de la versión 0.5.0, `bot-discord check http` comprueba la configuración del modo HTTP sin abrir un puerto ni conectarse.

```powershell
$env:DISCORD_PUBLIC_KEY = Read-Host 'Clave pública'
$env:DISCORD_GUILD_ID = Read-Host 'ID del servidor'
$env:BOT_SOURCE_URL = Read-Host 'URL HTTPS de las fuentes'
.\target\release\bot-discord.exe serve
```

## 3. Agregar HTTPS

Con [Caddy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy), que obtiene el certificado, alcanza con este archivo:

```caddyfile
bot.example.org {
    reverse_proxy /discord 127.0.0.1:8787
}
```

No registres el contenido de los pedidos. Si usás un túnel que descifra el tráfico, la empresa que lo ofrece también puede ver los datos. Informalo en tu política de privacidad.

## 4. Conectar con Discord

En **General Information** completá **Interactions Endpoint URL** con `https://tu-dominio/discord` y guardá. Discord envía pedidos de prueba y solo acepta la dirección si el bot valida bien las firmas. Después probá `/ping`, `/fuente` y `/estado`. Verificá que `/ayuda` omita las acciones que requieren token.

Desde la versión 0.8.0, comprobá que `/ayuda pagina:1` muestre `/fecha` y `/cuenta-atras`. Probá ambos comandos con `fecha:2028-02-29 hora:20:30 zona:-03:00`. Las dos respuestas deben ser privadas y mostrar la misma referencia de las 23:30 UTC del 29 de febrero.

Si Discord rechaza la dirección, revisá la clave pública, el certificado y la hora del equipo. El bot descarta pedidos con más de cinco minutos de diferencia.

Para volver al modo con token, borrá la dirección del portal.
