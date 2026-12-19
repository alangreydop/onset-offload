![Onset Offload: comprueba que la copia está bien antes de formatear la tarjeta](docs/images/hero.png)

[English](README.md) · **Español**

# Onset Offload

[**Descargar Onset Offload 0.1.8 para Mac**](https://github.com/alangreydop/onset-offload/releases/download/v0.1.8/Onset-Offload-0.1.8.dmg) · Apple Silicon · macOS 12 o posterior · [SHA-256 y notas](https://github.com/alangreydop/onset-offload/releases/tag/v0.1.8)

**Onset Offload está hecho para profesionales del audiovisual.** Existe para mejorar el trabajo del DIT en producciones de cualquier tamaño, y para que todo el equipo pueda entregar una tarjeta con seguridad y tranquilidad.

Hasta que alguien la copia, la tarjeta de cámara es la única copia del trabajo del día. Onset Offload la copia a dos discos, comprueba que las dos copias coinciden con la tarjeta y deja preparada la documentación que necesita montaje.

Es una aplicación de escritorio y una herramienta de terminal, escrita en Rust. No necesita cuenta y puede trabajar sin conexión. La descarga de modelos de voz y los avisos por webhook son opcionales. Es gratuita, con licencia Apache 2.0.

[Instalación](#instalación) · [Cómo se usa](#cómo-se-usa) · [Qué comprueba](#qué-comprueba) · [Estado del proyecto](#estado-del-proyecto) · [Colaborar](#colaborar)

> [!WARNING]
> **Si compilaste Onset Offload antes de la versión 0.1.1 (17 de diciembre de 2026), actualízalo antes de volver a usarlo.** En esas versiones, **Deshacer** podía borrar otra tarjeta distinta, copiada en la misma jornada justo después de la que paraste. Además, las comprobaciones finales podían dar por buenos archivos que no habían leído. Las dos cosas están corregidas en la 0.1.1: mira el [registro de cambios](CHANGELOG.md). Si ya formateaste alguna tarjeta después de usar Deshacer, comprueba que sus archivos siguen en los dos discos.

## Para quién es

- **DIT y data wranglers** que responden del material y necesitan una prueba de que cada copia está bien.
- **Ayudantes de cámara y equipos pequeños** en los que una misma persona graba, copia y entrega.
- **Productoras locales** que quieren el mismo cuidado que un rodaje grande sin tener su presupuesto.
- **Producciones grandes** que necesitan las mismas carpetas, sumas de verificación e informes de cada cámara, todos los días.

Un documental de dos personas y una serie con varias cámaras tienen el mismo problema: cuando se formatea la tarjeta, solo quedan las copias. La aplicación quiere que ese momento sea tranquilo, sea cual sea el presupuesto.

## Qué obtienes de una tarjeta

| | |
|---|---|
| **Dos copias verificadas** | La tarjeta se lee una vez y se escribe en los dos discos a la vez. |
| **Sumas de verificación** | XXH64, MD5 y SHA-1 de cada archivo, y una lista MD5 en formato ASC MHL. |
| **Informe de cámara** | HTML y PDF, con tres fotogramas por clip, código de tiempo, códec, resolución y audio. |
| **Archivos para montaje** | Metadatos CSV y ALE para Resolve y Avid, archivos AMF de ACES y un XML de FCP7 para sincronizar la jornada. |
| **Proxies** | ProRes para montaje o H.264 para revisión, con LUT y datos sobreimpresos opcionales. |
| **Transcripción del sonido** | En tu Mac con Whisper y un modelo de voz local. |

![Informe de cámara hecho con cuatro clips de prueba generados](docs/images/report.png)

## Qué comprueba

- **Si falla un disco, el otro sigue.** Cada destino se escribe y se comprueba por separado.
- **Una copia interrumpida continúa.** El avance solo se guarda cuando todos los discos han escrito hasta ese punto. Si la parte guardada no coincide, la copia se para y te pregunta, en vez de adivinar.
- **Un archivo a medias nunca parece terminado.** Conserva la extensión `.onsetpart` hasta que está completo.
- **Dos carpetas en un mismo volumen no son una copia de seguridad.** La comprobación final las rechaza. No puede saber si dos volúmenes comparten el mismo disco físico, así que usa dos discos.
- **El programa nunca vacía una tarjeta.** No tiene ninguna orden para formatearla ni borrarla. La lista de liberación la firma una persona.

## Instalación

Abre el DMG y arrastra **Onset-Offload** a **Aplicaciones**. La aplicación está firmada con Developer ID y notarizada por Apple. Incluye FFmpeg, FFprobe, Whisper y ncc-cli.

Para transcribir sin conexión, abre Terminal y ejecuta este comando una sola vez mientras tengas internet. Descarga el modelo de voz opcional (1,62 GB) en tu cuenta de usuario.

```bash
/Applications/Onset-Offload.app/Contents/MacOS/onset-offload workflow transcribe-sound --download-model large-v3-turbo
```

### Compilar desde el código fuente

Necesitas [Rust](https://rustup.rs) y [FFmpeg](https://ffmpeg.org).

```bash
git clone https://github.com/alangreydop/onset-offload.git
cd onset-offload
cargo build --release --features gui
```

## Cómo se usa

Abre la aplicación:

```bash
./target/release/onset-offload app
```

1. En **Jornada**, revisa la fecha, la cámara y el roll. En ventanas estrechas, abre el panel desde la cabecera.
2. Pulsa **Medio original** y elige la tarjeta. Abre **Copia principal** y elige el disco de destino. Para una segunda copia, asigna otro disco físico a **Copia de seguridad**. También puedes arrastrar cada medio a su posición.
3. Confirma la cámara, el roll y los discos en la barra inferior. Revisa las carpetas en **Plan de copia**. Pulsa **Volcar y verificar**. Durante el volcado, **Detener** pide confirmación.
4. Si falla, conserva la tarjeta y abre **Ver registro**. Si la copia se verifica, comprueba los requisitos de entrega antes de mantener pulsado el control de liberación. Solo el DIT autoriza el formateo.

Lo mismo desde la terminal:

```bash
onset-offload workflow card-intake \
  --source /Volumes/CARD_A \
  --root /Volumes/SHUTTLE_SSD --root2 /Volumes/BACKUP_RAID \
  --date 2026-12-16 --episode-block EP101 --day Day01 --unit MU \
  --camera A_CAM --roll A_CAM_A001 \
  --copy-plan-b --asc-mhl --make-proxies --pdf
```

Al final de la jornada, vuelve a leer todos los archivos en los dos discos:

```bash
onset-offload workflow release-verify \
  --root /Volumes/SHUTTLE_SSD --root2 /Volumes/BACKUP_RAID \
  --date 2026-12-16 --episode-block EP101 --day Day01 --unit MU
```

Añade `--source /Volumes/CARD_A` para leer también la tarjeta y comprobar que todo lo que tiene está en las dos copias.

Los nombres de las cámaras y de las carpetas son los de tu proyecto. Ejecuta `onset-offload project init` y edita el archivo que crea.

La aplicación está en español y en inglés. El español es el idioma por defecto.

## Estado del proyecto

Versión 0.1.8. El desarrollo empezó antes que este repositorio; el historial anterior es privado porque nombra producciones reales. Consulta los [cambios](CHANGELOG.md) (en inglés).

- El autor usa la aplicación en rodajes reales. **El motor de copia se ha reescrito para esta versión pública y todavía no ha estado en un rodaje.** Hasta entonces, ten una segunda forma de comprobar tus copias.
- El instalador es para Mac con Apple Silicon. Windows y Linux superaron las pruebas automatizadas. Sus paquetes de CI no incluyen las herramientas multimedia.
- La detección de tarjetas conoce las carpetas de Sony, Canon, Panasonic, RED, ARRI, Blackmagic, DJI y GoPro. Las pruebas usan estructuras recreadas, no tarjetas reales.
- El archivo ASC MHL es una sola lista. No guarda la cadena de generaciones y no se ha comprobado con la herramienta oficial de la ASC.

## Próximos pasos

1. Historial ASC MHL completo, comprobado con la herramienta oficial.
2. Instaladores completos para Windows y Linux.
3. Listados reales de carpetas de más cámaras.
4. Todos los mensajes en inglés.

## Colaborar

No hace falta programar. Lo que más ayuda es el listado de archivos de una tarjeta real, con el modelo de cámara y el formato de grabación:

```bash
cd /Volumes/TU_TARJETA && find . -type f | head -200
```

Envía solo el listado, nunca el material, y cambia cualquier nombre que identifique una producción o a una persona. Puedes [abrir una incidencia](https://github.com/alangreydop/onset-offload/issues/new) en español. Para cambiar el código, lee la [guía para colaborar](CONTRIBUTING.md) (en inglés).

## Licencia

[Apache 2.0](LICENSE). La tipografía Outfit usa la [SIL Open Font License](src/assets/fonts/Outfit-OFL.txt) y los iconos de Bootstrap, la [licencia MIT](assets/icons/bootstrap/LICENSE.md).

Hecho por [@alangreydop](https://github.com/alangreydop).
