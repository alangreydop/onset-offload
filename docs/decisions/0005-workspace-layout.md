# 0005 · Geometría y estados de la consola

La primera implementación de 0004 superponía Jornada a los destinos después de varios fotogramas. A 1440 puntos de ancho el título del panel ya empezaba en x=769 en el quinto fotograma. La cabecera también podía expulsar la velocidad y partir el tiempo restante letra a letra.

## Decisiones

- Fijar Jornada en 296 puntos desde 1200 × 750. Por debajo de ese umbral se abre desde la cabecera. Reservar espacio para tiempo, registro o liberación antes de medir el título.
- Mantener la acción principal en el pie. Al ampliar la interfaz, el recorrido de discos se desplaza para conservar legibles las fichas. La carpeta de un destino y la indicación de copia opcional siguen formando parte de su ficha.
- Medir cada disco antes de crear su contenedor. Con seis discos, el ajuste automático del contenedor ocultaba dos y permitía invadir Jornada.
- Distinguir copia verificada y liberación pendiente. El botón de repetir identifica la tarjeta actual. Las casillas sin medio anuncian su estado a las herramientas de accesibilidad.
- Comprobar las claves en ambos idiomas. El mecanismo de respaldo en español ocultaba nueve traducciones ausentes.

## Comprobaciones reproducibles

Desde la raíz de Rust, cada comando debe terminar con código 0 y ejecutar una prueba.

```sh
cargo test --features gui --lib workspace_keeps_progress_and_journal_in_bounds
cargo test --features gui --lib connected_disks_wrap_before_the_journal
cargo test --features gui --lib empty_slots_do_not_announce_a_ready_route
cargo test --features gui --test native_ui_test desktop_translations_have_matching_keys
```

Antes de distribuir, revisar la ventana a 1440 × 900 y 1024 × 700 en ambos temas, incluido el zoom al 150 %. Probar con medios de ensayo la asignación, la parada confirmada, un fallo, la repetición y la liberación. Las capturas con estados simulados solo demuestran la presentación.
