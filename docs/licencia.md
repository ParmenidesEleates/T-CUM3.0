# Licencia y acceso al código fuente

El código propio de CUMpleañito_bot, incluidos sus adaptadores, se ofrece bajo la [GNU Affero General Public License, versión 3](../LICENSE). Se aplica únicamente esa versión, identificada por [SPDX como AGPL-3.0-only](https://spdx.org/licenses/AGPL-3.0-only.html). El ejemplo al final de la licencia ilustra cómo aplicarla a otros programas.

Por decisión del proyecto, cada incorporación de código, incluidas las dependencias transitivas, requiere una licencia libre compatible. Conservá los avisos y cumplí las condiciones de cada dependencia. Discord es un servicio externo. El adaptador debe seguir siendo libre.

## Antes de habilitar el bot para otras personas

La [sección 13 de la AGPL](https://www.gnu.org/licenses/agpl-3.0.html#section13) exige que una versión modificada que admita interacción remota ofrezca de forma destacada a todos sus usuarios remotos acceso gratuito al código fuente correspondiente por red. El proyecto adopta esa práctica para cada despliegue.

1. Prepará una copia de la versión exacta que vas a ejecutar, incluidos los cambios locales. Incorporá el código necesario para modificarla, compilarla, instalarla y ejecutarla, con los scripts, las fuentes de las dependencias aplicables y las instrucciones de construcción. La [sección 1](https://www.gnu.org/licenses/agpl-3.0.html#section1) define el alcance y las excepciones.
2. Usá ejemplos de configuración. Excluí tokens, claves privadas, registros y datos de usuarios.
3. Alojá la copia en una URL estable que permita descargarla sin costo. Configurá `/fuente` con ese enlace, hacé visible la oferta en cada plataforma y comprobá el acceso con una cuenta sin privilegios. Repetí la prueba después de cada actualización.

## Generar el paquete de fuentes

Desde la raíz de desarrollo ejecutá `python -B tools/package_source.py` con Python 3.12 y Cargo. El script comprueba las licencias declaradas, obtiene las dependencias bloqueadas y genera en `dist/` un ZIP identificado por versión. Imprime su SHA-256. No sube archivos a ningún servicio.

Para publicar otra versión, actualizá los manifiestos y el archivo de bloqueo. Generá el ZIP desde una copia limpia del commit de la versión. Subilo como adjunto de la release correspondiente, sin reemplazar las fuentes de versiones previas. El [lanzador de Windows](../tools/iniciar.ps1) usa la versión del ejecutable para formar el enlace. Verificá que `.\iniciar.cmd -MostrarFuente` apunte al ZIP publicado antes de arrancar. Los archivos que GitHub genera automáticamente a partir del repositorio no contienen las dependencias incluidas en el ZIP del proyecto.

Incluye los manifiestos, el código Rust, la documentación, el logo, los scripts Python, la licencia, un inventario TSV y las dependencias de Cargo con sus avisos y configuración para compilar sin conexión. Revisa la lista de inclusión del script al agregar formatos nuevos. No agregues secretos a ninguno de los archivos incluidos.

Extraé el ZIP en una carpeta nueva, conservá `.cargo/config.toml` y ejecutá `cargo test --workspace --frozen`. Comprobá que los archivos son los que se usaron para el despliegue, que no hay datos privados y que se conservan los avisos aplicables. Tras alojar la copia, verificá la descarga y configurá `BOT_SOURCE_URL` según la [guía de Discord](discord.md).

El [control de licencias](../tools/check_licenses.py) revisa paquetes directos y transitivos en todos los destinos, incluidos los de pruebas. Rechaza licencias desconocidas o ausentes y muestra la alternativa elegida en expresiones múltiples. Para los datos de certificados de `webpki-roots` admite [CDLA-Permissive-2.0](https://cdla.dev/permissive-2-0/). El control se basa en declaraciones de Cargo. La revisión del contenido de cada paquete, componentes nativos, activos y condiciones de redistribución sigue siendo necesaria.

## Si distribuís copias

- Para código fuente, adjuntá la [licencia](../LICENSE), mantené los avisos de autoría, licencia y ausencia de garantía, e indicá los cambios y su fecha en versiones modificadas. Revisá también los avisos de las interfaces interactivas según las [secciones 4 y 5](https://www.gnu.org/licenses/agpl-3.0.html#section4).
- Para binarios descargables, una opción de la [sección 6(d)](https://www.gnu.org/licenses/agpl-3.0.html#section6) es ofrecer al lado de cada descarga acceso equivalente al código fuente correspondiente sin cargo adicional. Mantené disponibles las fuentes de cada versión ofrecida.
