# 0007 · Recorrido de los medios

El selector en filas de 0006 facilitaba la comparación pero perdía la relación visual entre la tarjeta y sus copias. Recuperamos esa relación sin ampliar el área de trabajo.

Con al menos 840 puntos libres en la columna de medios y 580 de altura de ventana, el original se conecta a dos destinos alineados. En la vista de escritorio normal cada destino ocupa 112 puntos más el borde. El conjunto ocupa 242 puntos sin avisos. Los motivos de conflicto pueden ampliar el área. En espacios menores se mantienen las filas.

Las líneas indican asignación. La confirmación de copia verificada sigue dependiendo del motor. El selector, el arrastre, los avisos y la protección durante el volcado comparten la misma lógica en ambas vistas.

`cargo test --locked --features gui --lib gui::tests` comprueba la geometría, los tres selectores en ambos modos y la visibilidad de Jornada.
