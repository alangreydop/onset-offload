# 0006 · Lectura vertical del volcado

El diagrama anterior reservaba al original el alto de dos destinos y obligaba a buscar el espacio libre en posiciones distintas. El formulario de Jornada dejaba fuera de pantalla parte de las opciones.

## Decisión

- El original, la copia principal y la copia de seguridad comparten columnas de función, medio, capacidad y acciones. La altura de las filas es de 60, 72 u 84 puntos según la ventana.
- Se puede pulsar una fila vacía, usar el teclado o arrastrar un disco. El segundo destino sigue siendo opcional.
- Jornada alinea cada etiqueta con su control. El texto y el interruptor permiten cambiar la misma opción.
- El titular explica la siguiente acción. El pie conserva la confirmación de los destinos incluso al desplazar la lista. Durante la copia muestra los destinos del trabajo activo.

Se mantienen el umbral de Jornada y las reglas de seguridad de 0005. Esta decisión sustituye la disposición de fichas de 0005.

## Comprobaciones

`cargo test --locked --features gui --lib gui::tests` comprueba la alineación de los medios en tres tamaños, la visibilidad de la última opción a 1440 × 900 y la persistencia de los destinos en el pie.
