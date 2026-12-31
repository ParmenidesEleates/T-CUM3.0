# Configurar con un borrador

Disponible desde la versión 0.9.0. Funciona por Gateway en modo servidor y requiere **Gestionar servidor**.

`/configurar` prepara juntos la bienvenida, la despedida y el rol automático. Nada cambia hasta que aplicás el borrador. Los demás ajustes conservan sus propios comandos.

1. Con `/configurar iniciar` elegí lo que querés cambiar. Lo que no indiques queda igual. Para cambiar el rol automático también necesitás **Gestionar roles**.
2. Con `/configurar revisar` compará el borrador con los ajustes actuales.
3. Con `/configurar probar` comprobá si el bot puede escribir en los canales y entregar el rol. No envía mensajes ni guarda cambios.
4. Con `/configurar aplicar` guardá todo junto. El bot repite las comprobaciones antes de guardar.

Si el resultado no te convence, `/configurar revertir` recupera los ajustes anteriores al último borrador aplicado.

## Límites

- Cada persona tiene un solo borrador. Empezar otro reemplaza el anterior.
- El borrador vence a los 15 minutos y se puede revertir durante 24 horas. Ambos se pierden si el bot se reinicia.
- Si la bienvenida o los roles están [en pausa](modulos.md), el bot no prepara ni aplica cambios en esa función.
- Si alguien cambia estos ajustes mientras preparás el borrador, el bot no lo aplica. Empezá otro para no pisar ese cambio. Lo mismo pasa al revertir.
- La prueba describe el momento de la consulta. Un cambio posterior de permisos puede modificar el resultado.
- Revertir no borra los mensajes publicados ni quita los roles ya entregados.
