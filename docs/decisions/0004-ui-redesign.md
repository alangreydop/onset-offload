# 0004 — Rediseño de la interfaz: un solo titular, recorrido visible y barra fija

La primera implementación se rechazó por problemas de distribución. Las correcciones y pruebas de regresión están en [0005](0005-workspace-layout.md).

## Context

Los fallos graves e importantes de la interfaz ya están corregidos (0001–0003). La
propuesta siguiente reorganiza la pantalla alrededor de una pregunta
única: **¿está la tarjeta a salvo?** Hoy el estado se cuenta en cuatro sitios a la vez
(dos pastillas de cabecera, la franja «Card Release Gate», el job y el héroe), el
porcentaje se repite, los discos se leen como una rejilla de recuadros anidados y la
acción principal cambia de sitio según la altura de la ventana.

## Goal

Que lo primero que se lea sea si la tarjeta está a salvo, con un solo titular de estado,
un recorrido visible de la tarjeta a sus copias y una barra inferior fija con la acción
principal y el progreso dentro.

## Requirements

1. **Titular de estado único.** Sustituye a las dos pastillas de la cabecera, a la
   franja «Card Release Gate» y a los avisos repetidos. Icono, título y subtítulo según
   el estado (vacío, listo, copiando, fallido, verificado, liberado). El porcentaje sale
   una sola vez, dentro del botón.
2. **Recorrido visible.** La tarjeta se une con líneas a sus copias; un solo nivel de
   recuadros. Zona sin asignar = objetivo punteado («Arrastra aquí…»). La capacidad se
   lee completa (nunca cortada) incluso al 150 % de zoom.
3. **Panel de la Jornada** de 296 puntos a la derecha. En ventanas estrechas se abre con
   un botón de la cabecera (superposición). Debajo del formulario: interruptores,
   apariencia, idioma, perfil del proyecto, edición avanzada y revisión de clips.
4. **Barra inferior fija** con el botón principal y el progreso dentro; Detener y
   «Añadir a la cola» como botones grandes durante la copia. Detener, velocidad, tiempo
   restante y causa del fallo en la primera pantalla a 1440×900 y 1024×700.
5. **«Reintentar» en azul**; el rojo queda para el aviso de fallo.
6. **Vocabulario**: «volcado» para el proceso y «copia» para cada disco; mayúscula solo
   al principio. El inglés se revisa con el mismo criterio. El texto escrito en
   manifests y registros no cambia.
7. **Medidas**: letra 13/15/18/26; radios 12 en tarjetas y 8 en controles (10 en el
   botón principal de 48); espaciados 4/8/12/16/24. Azul de relleno con texto blanco
   `#0a6fdb` (oscuro) y `#0068d6` (claro); el resto de tokens en `dibujo.py`.
8. **Atajos**: ⌘↩ volcar, ⌘. detener (siempre por la confirmación habitual). Liberar y
   deshacer siguen exigiendo mantener pulsado 1,2 s y **no** tienen atajo.
9. **La ventana recuerda su tamaño** entre sesiones en el directorio de datos
   (`ONSET_DATA_DIR`), en un fichero aparte (`window.json`), con escritura atómica,
   clamp al tamaño mínimo y tolerancia a basura. No ensucia `config.json` ni las
   pruebas.
10. **Accesibilidad**: controles propios (interruptor, cabeceras desplegables, fichas)
    con nombre accesible (`widget_info`), anillo de foco visible y activación por
    teclado. Contraste mínimo 4,5 y letra mínima de 12 en ambos temas.

## Constraints (lo que no se puede romper)

- Las condiciones para liberar la tarjeta no cambian; liberar y deshacer exigen hold
  1.2 s; ningún atajo se lo salta.
- Un volcado fallido o detenido sigue en pantalla hasta copiar bien la tarjeta, deshacer,
  cambiar de tarjeta o empezar sesión.
- El estado se guarda como valor (`IngestOutcome`, `StatusTone`, titular derivado), nunca
  se deduce del texto pintado.
- Nunca decir que la tarjeta se puede formatear: eso lo decide y firma el DIT.
- Mantener los cuatro efectos aprobados: mantener pulsado, progreso dentro del botón,
  pastilla deslizante e interruptores.
- Nunca escribir en la tarjeta; un fichero ilegible es un error que se reporta.
- Sin dependencias nuevas (`--locked`); la feature `gui` sigue siendo opcional.
- En lo público no aparecen nombres privados de producciones, clientes ni personas.

## Acceptance criteria

- `cargo fmt --check`, `cargo clippy --locked --all-targets --features gui -- -D
  warnings` y `cargo test --locked --features gui` en verde (más las pruebas nuevas de
  esta spec, en rojo antes del cambio y verde después).
- Pruebas pintadas: escala tipográfica, contraste de rellenos, porcentaje único,
  presupuesto de puntos al 150 % sobre la ventana mínima, titular como valor.
- Capturas reales de todos los estados (claro, oscuro, EN, 1024×700, 1.5×) revisadas
  visualmente.

## Decisions

- Los pliegues de la zona principal («Plan de copia», «Acciones y verificación»,
  «Registro») sustituyen a la columna de Operación; la Jornada pasa a la derecha.
- En ventana mínima los pliegues siguen accesibles (la columna central desplaza); el
  dibujo los ocultaba, pero eso dejaba sin destino al botón «Ver registro» del fallo.
- El botón de mantener pulsado para liberar vive en el titular (estado verificado) y el
  héroe inferior pasa a la acción siguiente, como en el dibujo.
- «Cambiar carpeta» / «Quitar» conservan su texto completo como enlaces dentro de la
  ficha (el dibujo abrevia a «Cambiar»; la guía de egui pide que el botón nombre su
  acción).

## Tried and rejected

- Hallmark como guía de rediseño: es para webs.
- Deducir el estado buscando palabras en el texto pintado: se rompe con cada idioma.
- Ocultar los pliegues en ventana mínima (como el dibujo): deja «Ver registro» sin
  destino y esconde el registro en la ventana más pequeña.
## Ledger

**Decidido:**

- `panels.rs` se reescribió entero en vez de parchear: los guardas viejos
  («primera pantalla», «failed_before») estaban entrelazados con el estado
  intermedio del tema y no se arreglaban por capas.
- Las líneas punteadas del recorrido se dibujan a mano (`dashed_segment`):
  egui 0.34.3 no tiene `Stroke::dashed`.
- `hold_button` lleva tamaño y peso fijos (48 px, 15/600): un control de
  seguridad no puede tener variante pequeña.
- `BoardDrop` agrupa disco candidato y conflicto para que `route_card` no
  pase de siete argumentos (clippy lo marca en ocho).
- Los guardas de dominio que sólo usan las pruebas (`display_status`,
  `display_status_color`, `physical_route_ready`, `verified_caption`,
  `progress_label`, `progress_percent`, `destination_count`,
  `job_card_visible`, `status_glow`, `FAIL_FILL`) viven detrás de
  `#[cfg(test)]`: no son código de la app y no pueden quedar muertos en el
  binario.
- El texto de pista de los campos es `weak_text_color` con alfa 255: la
  prueba de color exige alfa completo y el hint por defecto viene con alfa.
- `VISUAL_SYSTEM_ID` pasa a `onset-offload-ui-redesign-2026-12`.
- Vocabulario en los dos idiomas: ES «volcado»/«copia»; EN «offload»/«copy»
  (`group.ingesta` = Offload, `plan.title` = Copy Plan, …).
- Los pins fuente de `native_ui_test.rs` que clavaban la consola 2026-07
  (29 tests) se sustituyeron por seis guardas del rediseño 2026-12
  (estructura, escala de tipo, hold de 1,2 s, atajos, sin emoji a color,
  tamaño de ventana recordado).

**Descartado:**

- Iconos de tipo por disco en el recorrido: `DiskCardState` no trae campo de
  tipo; inventarlo sería dato falso.
- `AppIcon::Ingest` y `AppIcon::Plus`: nadie los construye tras el rediseño.
- `status_text_chip`, `usage_fraction`, `card_frame`, `panel_frame` y el tono
  `ButtonTone::Danger`: muertos o sustituidos por los controles nuevos.
- Menú nativo de Mac (`muda`): aplazado.
- Speedtest de terceros para medir transferencias: no aplica a esta tarea.

**Probado y NO funciona:**

- `egui::Visuals::hint_text_color` no existe en 0.34.3; el campo es
  `weak_text_color: Option<Color32>`.
- `drop(painter)` sobre una referencia no suelta el borrow: con NLL el
  borrow ya termina en el último uso y el `drop` sobra (clippy
  `drop_ref`).
- Literales `100_000_000_000_u64` dentro de `json!` no compilan (E0308);
  van como `json!(100_000_000_000u64)`.
- Parches de `capturas.patch` hechos a mano sobre el árbol nuevo: los hunks
  no cuadran; el parche adaptado `capturas-2026-12.patch` se generó con
  `diff -u` desde una copia adaptada y se verifica con `patch --dry-run`.
