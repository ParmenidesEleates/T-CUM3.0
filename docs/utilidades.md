# Utilidades

Cualquiera puede usar `/utilidad` en una instalación del Gateway, también en la prueba privada. Las respuestas son privadas y el bot no guarda nada. Se pausa con el módulo **Dados, moneda, elección y utilidades**.

| Subcomando | Ejemplo |
| --- | --- |
| `calcular` | `/utilidad calcular expresion:(3 + 4) * 2,5` |
| `convertir` | `/utilidad convertir valor:10 de:kilómetros a:millas` |
| `zona` | `/utilidad zona fecha:2027-06-10 hora:20:00 de:Argentina a:Madrid` |
| `hora` | `/utilidad hora zona:Japón` |
| `azar` | `/utilidad azar minimo:1 maximo:6 cantidad:3` |
| `color` | `/utilidad color color:#1E90FF fondo:#FFFFFF` |
| `enlace` | `/utilidad enlace mensaje:123456789012345678 canal:#general` |

## Cuentas y medidas

`calcular` admite `+`, `-`, `*`, `/`, `^`, `%` y paréntesis. El `%` da el resto de una división. Los decimales van con coma o con punto, y no se usa separador de miles: `1.500` es uno y medio. Una cuenta tiene hasta 200 caracteres, 30 niveles de paréntesis y un resultado de hasta mil billones. Los resultados muestran 15 cifras como máximo. Si hubo que redondear, aparece `≈` en lugar de `=`.

`convertir` ofrece una lista cerrada de unidades. No convierte monedas, porque el bot no consulta cotizaciones.

## Horarios

`zona` y `hora` conocen Argentina, Uruguay, Brasilia, Colombia, Perú, Ciudad de México, Madrid, Nueva York, Los Ángeles y Japón. También aceptan una diferencia con UTC, como `-03:00`.

Las reglas de horario de verano están escritas en el bot, se revisaron el 1 de enero de 2027 y valen de 2024 a 2028. Un país puede cambiarlas. Para otros años usá la diferencia con UTC.

Cuando el reloj se adelanta, hay una hora que no existe, y el bot lo explica. Cuando se atrasa, una hora ocurre dos veces y muestra las dos. Para convertir el horario de un evento y compartirlo, seguí usando [`/fecha`](horarios.md).

## Azar, color y enlaces

`azar` usa la fuente segura del sistema. Los límites van de -1.000.000.000 a 1.000.000.000, con hasta 20 números que pueden repetirse.

`color` muestra el valor hexadecimal, RGB, HSL y el número que usa Discord. El contraste indica si un texto de ese color se lee sobre el fondo elegido, o sobre blanco y negro si no elegís uno.

`enlace` da la dirección de un mensaje sin mostrar su contenido. Comprueba que el mensaje exista y que tanto vos como el bot puedan ver el canal y su historial. Si algo falla responde siempre lo mismo, para no revelar qué hay en un canal que no ves. Para un mensaje de un hilo, usá el comando dentro de ese hilo.
