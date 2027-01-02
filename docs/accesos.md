# Accesos por función

Disponible desde la versión 0.9.0. Funciona por Gateway en modo servidor y necesita la carpeta y la [clave de datos](cumpleanos.md).

Permite que un rol o una persona use una función del bot sin recibir **Gestionar servidor**. Discord no se entera de estos accesos: el bot no cambia roles ni permisos.

| Función | Qué habilita |
| --- | --- |
| Encuestas | `/encuesta` |
| Sorteos | `/sorteo` |
| Recordatorios y agenda | `/recordatorio` y `/agenda` |
| Atención de soporte | Atender con `/soporte` los casos que no tienen área. No permite activar ni desactivar el servicio, cambiar las áreas ni asignar casos |

La moderación, los roles, los módulos y los ajustes no se pueden conceder. Para esas funciones usá los permisos de Discord.

## Conceder y quitar

Cualquier persona puede usar `/acceso comprobar`. Los demás comandos requieren **Administrador**.

| Comando | Qué hace |
| --- | --- |
| `/acceso listar` | Muestra los accesos concedidos |
| `/acceso asignar` | Concede una función a un rol. El plazo es opcional |
| `/acceso quitar` | Le quita una función a un rol, en todos los canales |
| `/acceso delegar` | Concede una función a una persona. El plazo es obligatorio |
| `/acceso revocar` | Le quita a una persona una función o todas |

Por ejemplo, para que una persona organice sorteos en un solo canal durante una semana:

```text
/acceso delegar funcion:Sorteos persona:@Ana dias:7 canal:#eventos
```

Después comprobá que Discord le muestre el comando. `/encuesta`, `/sorteo` y otros aparecen solo para quienes gestionan el servidor. Para mostrarlos, abrí **Ajustes del servidor → Integraciones**, elegí el bot y agregá el rol o la persona en ese comando. El bot no puede hacerlo por vos.

> [!WARNING]
> Con **Atención de soporte**, la persona puede leer todos los casos vigentes sin área, también los anteriores. Concedela solo a quien pueda ver esas consultas.

Los casos de un [área](soporte.md#áreas) los atienden los roles que se eligen con `/soporte colas`. Si la comunidad no creó áreas, este acceso alcanza a todos los casos, como antes.

## Límites

- Hay lugar para 40 accesos. El plazo va de 1 a 90 días.
- El acceso vale en el canal elegido y en sus hilos. Sin canal, vale en todo el servidor.
- Para publicar encuestas, sorteos o recordatorios, la persona también necesita permiso para escribir en ese canal. Las encuestas requieren además el permiso de Discord para crearlas.
- No se puede conceder a `@everyone` ni delegar a un bot o a vos.
- Un acceso concedido no permite conceder otros.
- Quitar un acceso rige desde el siguiente comando. No cambia lo que la persona pueda hacer con sus permisos de Discord ni cancela los avisos que haya creado.
- Al recibir el aviso de que una persona salió del servidor, el bot borra lo que tenía delegado. Si estaba desconectado, o si falla el disco y se reinicia antes de reintentarlo, el acceso sigue guardado hasta que venza.

## Dónde se guardan

Los accesos se guardan cifrados en `accesos-ID.bin`. No forman parte de las [copias](almacenamiento.md), para que recuperar una no devuelva un acceso que ya quitaste. Después de mudar la instalación, volvé a concederlos.

Si el archivo no se puede leer, no vale ningún acceso y el bot lo conserva sin cambios. Los permisos de Discord siguen funcionando.
