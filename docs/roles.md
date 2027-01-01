# Verificación y roles

`/verificacion` y `/roles` requieren el Gateway en modo servidor, una carpeta de datos y la [clave original](almacenamiento.md). Las respuestas son privadas. La verificación empieza apagada y no hay ningún panel hasta que lo publiques.

## Preparación

1. En **Ajustes del servidor → Roles**, activá **Gestionar roles** en el rol del bot y arrastralo por encima de los roles que va a repartir. No le des administrador.
2. Permitile ver el canal del panel y enviar mensajes. Los paneles se publican en el canal donde ejecutás el comando, no en un hilo.
3. Activá **Server Members Intent** en el portal de Discord y reiniciá el bot. Sin ese permiso funcionan los paneles, pero no `/roles lote`, y el bot no se entera de quién sale ni de quién perdió un rol.

El bot no reparte roles con permisos de moderación o administración, roles de integraciones ni roles que no estén por debajo del suyo y del de quien configura. Lo comprueba al configurar y en cada entrega. No revisa los permisos especiales que un rol tenga en cada canal. Revisalos antes de ofrecerlo.

## Verificación

1. Escribí las reglas y elegí el rol con `/verificacion reglas`. Admiten hasta 1800 caracteres. Usá `\n` para saltar de línea.
2. Elegí el modo. **Entregar el rol** lo da al aceptar. **Esperar al equipo** deja un pedido para revisar. Si no elegís, entrega el rol.
3. Publicá el panel con `/verificacion panel` en el canal que vean quienes recién entran. Eso activa la función.

| Comando | Quién | Resultado |
| --- | --- | --- |
| `/verificacion aceptar` | Cada persona | Equivale al botón del panel |
| `/verificacion estado` | Cada persona | Muestra su verificación y sus roles temporales |
| `/verificacion revisar` | Aislar temporalmente a miembros | Lista los pedidos en espera |
| `/verificacion aprobar`, `/verificacion rechazar` | Aislar temporalmente a miembros | Resuelve un pedido por su número |
| `/verificacion reglas` | Gestionar servidor y Gestionar roles | Cambia las reglas, el rol o el modo. Sin opciones los muestra |
| `/verificacion panel` | Gestionar servidor y Gestionar roles | Publica el panel. Con `apagar:True` deja de aceptar pedidos |

- La espera de reglas propia de Discord es otra cosa. Mientras Discord espere que una persona las acepte, el bot no le entrega el rol.
- Mientras haya una [contención](contencion.md) de varios canales abierta o invitaciones pausadas por el bot, todos los pedidos esperan al equipo, también en el modo de entrega directa. Lo mismo pasa si el bot no puede consultar la contención. Cuando termina, los pedidos que ya esperaban no se aprueban solos.
- Rechazar no expulsa ni banea. La persona puede volver a intentarlo a los 10 minutos. Nadie decide sobre su propio pedido.
- Un pedido vence a los 14 días. Hay un máximo de 500 en espera.
- Cambiar el texto apaga la verificación hasta que publiques otro panel. También quita los pedidos en espera, porque aceptaron otras reglas. No afecta a quienes ya tienen el rol.

## Paneles de roles

`/roles` necesita **Gestionar roles**. `/roles panel` publica botones y `/roles menu` una lista, con hasta 10 roles cada uno. Elegir un rol que ya tenés lo quita. En la lista hay además un botón para quitarse todos los del panel.

| Comando | Resultado |
| --- | --- |
| `/roles editar` | Cambia el texto o los roles. Si elegís roles, reemplazan a los anteriores. Los botones de la versión vieja dejan de valer |
| `/roles eliminar` | Lista los paneles o borra uno. Nadie pierde los roles que tenía |
| `/roles maximo` | Limita cuántos roles de ese panel puede tener cada persona. Con 0 no hay límite |
| `/roles exclusivos` | Define roles que nadie puede tener juntos. Sin opciones los muestra. Con `quitar` deshace el grupo de un rol |
| `/roles requisitos` | Pide tener un rol antes de elegir otro. Con `rol` solo, le quita el requisito. Sin opciones los muestra |

- Los grupos incompatibles y los requisitos valen para toda la comunidad. El máximo es de cada panel. Un rol puede estar en un solo grupo y pedir un solo rol.
- Al elegir un rol incompatible con otro que ya tenés, primero se quita el anterior. Si no se puede quitar, no se entrega el nuevo. Si falla la entrega, el bot informa cuál quitó.
- El bot rechaza reglas que se contradicen: requisitos en círculo, un rol que pide otro incompatible o un máximo que lo vuelve imposible de elegir.
- Una regla nueva no cambia los roles que cada persona ya tiene. Quitar un rol que otro pedía tampoco quita el segundo.
- Se admiten hasta 25 paneles, 20 grupos y 50 requisitos.

Los paneles de [`/panel-roles`](bienvenida.md#roles), también los anteriores a esta versión, siguen funcionando y respetan los grupos incompatibles y los requisitos. Si el archivo de reglas existe pero no se puede abrir, sus botones no cambian nada hasta recuperarlo. El [rol automático](bienvenida.md#roles) no se suma a un rol incompatible.

## Roles temporales

- `/roles temporal` entrega un rol por un plazo de 30 minutos a 90 días. Se rechaza si la persona ya lo tenía, si tiene uno incompatible o si no aceptó las reglas en Discord. Los requisitos y los máximos de los paneles no se aplican.
- `/roles renovar` suma tiempo al vencimiento actual, hasta 90 días desde ese momento.
- `/roles vencer` muestra las tareas. Con `tarea` quita el rol antes de tiempo. Con `conservar:True` cierra la tarea y deja el rol sin vencimiento.

El bot revisa los vencimientos al conectarse y cada minuto, hasta 50 por revisión. Los que ocurrieron mientras estaba apagado se resuelven al volver. Antes de quitar un rol consulta si la persona lo conserva. Si Discord no confirma el resultado, vuelve a consultar antes de repetirlo. Si Discord lo rechaza, la tarea queda para revisar y se reintenta cada hora.

Si el bot sabe que alguien quitó el rol durante el plazo, cancela la tarea. También la borra cuando la persona sale del servidor.

> [!IMPORTANT]
> Discord no informa quién dio cada rol al consultar a una persona. Si alguien quita un rol temporal y lo vuelve a dar a mano mientras el bot está apagado o sin **Server Members Intent**, el bot no puede distinguirlo y lo va a quitar al vencer. Para evitarlo, cerrá la tarea con `/roles vencer tarea:número conservar:True`. Si una entrega quedó sin confirmar durante más de cinco minutos, el bot no adivina: la deja para revisar.

## Cambios en lote

`/roles lote` da o quita un rol a quienes tengan otro. Por ejemplo, `accion:Dar rol:@Torneo tienen:@Miembro`.

1. Sin `confirmar`, muestra a cuántas personas alcanza y no cambia nada.
2. Para aplicarlo, repetí el mismo comando con `confirmar:True` antes de dos minutos.

Se aplica solo a las personas de la vista previa, hasta 100 por orden y sin bots. Antes de cada cambio vuelve a comprobar que la persona cumpla las condiciones. Omite a quienes tengan un rol incompatible o no hayan aceptado las reglas en Discord. Los requisitos y los máximos de los paneles no se aplican, porque la decisión la toma el equipo. Se detiene si fallan tres cambios. Al empezar y cada diez personas comprueba que conserves el permiso y que el rol siga siendo seguro. Si no, también se detiene. Al final informa cuántos cambios hizo. Revisa hasta 10 000 miembros. Lo que quitó o dio no se deshace solo.

## Pausas, datos y copias

[Pausar el módulo de roles](modulos.md) detiene los paneles, las entregas y la aceptación. Siguen disponibles las consultas, el rechazo de pedidos, `/roles eliminar`, `/roles vencer` y los vencimientos.

El archivo cifrado `ingreso-ID.bin` contiene las reglas, los paneles, los pedidos y las tareas. **No entra en las copias**, porque una copia vieja podría volver a quitar o entregar roles. Antes de migrar, resolvé los roles temporales con `/roles vencer` o trasladá el archivo vigente con el bot detenido. Nunca lo reemplaces por uno anterior. Sin ese archivo hay que volver a publicar los paneles y nadie pierde sus roles, pero los temporales dejan de vencer.

Consultá qué se guarda de cada persona en la [política de privacidad](../PRIVACY.md).
