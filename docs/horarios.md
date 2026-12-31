# Horarios de eventos

Disponible desde la versión 0.8.0. Las consultas funcionan por Gateway y por HTTP firmado. Solo vos ves la respuesta. El bot no guarda el horario ni publica un aviso.

Usá `/ayuda` para ver los comandos disponibles. Si la lista ocupa más de una página, pedí la siguiente con `/ayuda pagina:2`. El bot vuelve a comprobar tus permisos y las funciones activas en cada consulta. Si algo cambia mientras leés, algunos comandos pueden cambiar de página y podrías saltearlos o verlos dos veces. En ese caso, volvé a empezar con `/ayuda`.

## Compartir un horario

Si organizás una partida el 29 de febrero de 2028 a las 20:30 en Argentina, escribí lo siguiente.

```text
/fecha fecha:2028-02-29 hora:20:30 zona:-03:00
```

El horario equivale a las 23:30 UTC del mismo día. Copiá el código de tiempo de la respuesta y pegalo en el anuncio. Discord lo mostrará según la hora local de cada persona.

## Consultar cuánto falta

```text
/cuenta-atras fecha:2028-02-29 hora:20:30 zona:-03:00
```

La diferencia se calcula al hacer la consulta y queda fija en la respuesta. Si la fecha ya pasó, indica el tiempo transcurrido. Un día equivale a 24 horas. Para programar un mensaje en el canal usá `/recordatorio` si tu instalación usa el Gateway y tenés permiso.

## Qué acepta cada campo

| Campo | Formato | Ejemplo |
| --- | --- | --- |
| Fecha | Año de 1970 a 9999, mes y día de dos cifras | `2028-02-29` |
| Hora | Reloj de 24 horas con minutos | `09:05` |
| Zona | `Z` para UTC o desplazamiento fijo entre `-12:00` y `+14:00` | `+05:30` |

Para UTC también sirve `+00:00`. No uses `-00:00`. El instante convertido a UTC debe quedar entre 1970 y 9999. El bot no infiere tu ciudad ni los cambios de horario de verano. Elegí el desplazamiento que corresponda al día del evento.

## Probar sin Discord

Desde el proyecto, con las dependencias disponibles, podés comprobar la conversión a segundos Unix y consultar la diferencia en segundos.

```sh
cargo run --frozen -p bot-local -- fecha 1970-01-01 05:30 +05:30
cargo run --frozen -p bot-local -- cuenta-atras 2028-02-29 20:30 -03:00
```

El primer ejemplo debe dar cero.
