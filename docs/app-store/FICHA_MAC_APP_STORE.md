# Onset Offload · ficha de Mac App Store (rellenada, sin enviar)

Estado a 2026-12-19. Nada de esto está publicado en App Store Connect. Los textos salen de `docs/app-store/LISTING.md` (rama `feat/mac-app-store`), revisados contra el código, el binario y `docs/PRIVACY.md`.

## Resumen

| Campo | Estado |
|---|---|
| Icono 1024×1024 sin transparencia | **Listo** → `AppIcon-1024-opaque.png` (1024×1024, sin canal alfa, comprobado) |
| Nombre, subtítulo, descripción, palabras clave | **Listo** (ES y EN, abajo) |
| Texto promocional | **Listo** (ES y EN, abajo) |
| URL de soporte y de privacidad | **Listo**: ambas existen en el repositorio público |
| Categoría, precio, distribución, SKU | **Listo** (abajo) |
| Plataforma y arquitectura | **Listo**: macOS, solo Apple silicon (el binario es arm64, comprobado con `lipo`) |
| Respuestas de privacidad | **Listo como propuesta**, coherente con `docs/PRIVACY.md` (comprobado). Falta tu confirmación |
| Clasificación por edad | **Propuesta** 4+. La respondes tú en el formulario |
| Exportación (cifrado) | **Propuesta**: HTTPS estándar. Falta tu confirmación |
| Notas para la revisión | **Listo** (versión limpia, abajo, sin «Control editorial») |
| Capturas de pantalla | **Listo**: 4, 2880×1800, sin datos reales |
| Datos de contacto para la revisión | **Falta**: son tuyos |
| Copyright | **Falta confirmar** (propuesta abajo) |
| Archivo de prueba OnsetQA.zip | **Falta** tu visto bueno para adjuntarlo |

## Datos básicos

- **Idioma principal:** español (España). Localización: inglés.
- **Nombre:** Onset Offload
- **Identificador (bundle):** app.onsetoffload.desktop
- **App ID en App Store Connect:** 6849580800
- **SKU:** 723666. Ya está asignado en la ficha; no se cambia después de crearla. El propuesto `ONSET-MAC-001` queda descartado.
- **Categoría principal:** Vídeo · **Secundaria:** Utilidades
- **Precio:** gratis · **Disponibilidad:** todos los países y regiones · **Lanzamiento:** manual tras aprobación
- **Plataforma:** macOS (Apple silicon)
- **URL de soporte:** https://github.com/alangreydop/onset-offload/blob/main/docs/SUPPORT.md
- **URL de privacidad:** https://github.com/alangreydop/onset-offload/blob/main/docs/PRIVACY.md
- **URL de marketing (opcional):** https://github.com/alangreydop/onset-offload

## Español

**Subtítulo** (26 de 30 caracteres)
> Volcado y copia verificada

**Texto promocional** (170 máximo)
> Copia tu material de cámara a uno o dos discos y comprueba cada archivo antes de devolver la tarjeta. Gratis, sin cuenta y con funcionamiento sin conexión.

**Descripción**
> Onset Offload copia el material de cámara y comprueba cada archivo antes de que entregues la tarjeta. Pensada para DIT, rodajes y postproducción.
>
> Qué hace:
>
> • Copia a uno o dos discos (principal y de seguridad) y verifica cada archivo.
>
> • Genera manifiestos ASC MHL para comprobar la copia más adelante.
>
> • Crea proxies de edición en ProRes y de revisión.
>
> • Genera un informe PDF de la cámara y metadatos para el montaje.
>
> • Organiza las carpetas por jornada, episodio, unidad y cámara, con numeración automática de rolls. Puedes guardar un preset por proyecto.
>
> • Modo sonido, con rolls S### para grabadoras.
>
> • Muestra un plan de copia antes de empezar: espacio, carpetas y rutas.
>
> • Si interrumpes una copia, comprueba los datos parciales antes de continuar.
>
> • Transcripción de sonido opcional, sin conexión una vez descargado el modelo.
>
> • Aviso por webhook al terminar, desactivado por defecto.
>
> No formatea tarjetas. La liberación de la tarjeta es una decisión manual del DIT. No recoge datos, no necesita cuenta y funciona sin conexión.

**Palabras clave** (73 de 100)
> DIT,cámara,rodaje,tarjeta,copia,verificación,vídeo,disco,checksum,dailies

Comprobado contra el código: el destino es «una o dos raíces de destino» (`rust/src/offload.rs`). No hay ninguna orden de formateo en el código (`diskutil erase`, `mkfs`, `format`), así que «No formatea tarjetas» se sostiene.

## English

**Subtitle** (28 of 30)
> Verified camera card backups

**Promotional text** (170 max)
> Copy camera media to one or two drives and verify every file before you hand the card back. Free, no account needed, works offline.

**Description**
> Onset Offload copies camera media and verifies every file before you hand the card back. Built for DITs, shoots and post-production.
>
> What it does:
>
> • Copies to one or two drives (main and backup) and verifies every file.
>
> • Creates ASC MHL manifests to check the copy later.
>
> • Creates ProRes editing proxies and review proxies.
>
> • Creates a PDF camera report and metadata for the edit.
>
> • Organises folders by shoot day, episode, unit and camera, with automatic roll numbering. You can save a preset per project.
>
> • Sound mode, with S### rolls for field recorders.
>
> • Shows a copy plan before you start: space, folders and paths.
>
> • If you interrupt a copy, it checks the partial data before continuing.
>
> • Optional speech transcription, offline once the model is downloaded.
>
> • Optional webhook notification when a job ends, off by default.
>
> It never formats cards. Releasing a card is a manual decision for the DIT. It collects no data, needs no account and works offline.

**Keywords** (72 of 100)
> DIT,camera,card,backup,offload,verification,video,media,checksum,dailies

## Privacidad (propuesta, coherente con `docs/PRIVACY.md`)

- **Recogida de datos:** «Datos no recogidos». El documento dice: sin analítica, sin telemetría, sin servicio de informes de fallos, sin servidor de licencias (las licencias se verifican sin conexión) y sin cuenta.
- **Salidas de red, todas iniciadas por el usuario y opcionales:**
  1. Descarga del modelo de voz para transcribir (una vez, desde Hugging Face). Se puede evitar con un modelo ya instalado.
  2. Aviso por webhook al terminar (desactivado por defecto). Lo envía la app al destino que configura el usuario; no es recogida por el desarrollador.
- **Cifrado:** HTTPS (rustls) para uso estándar. Confirma la exención de cifrado estándar en el formulario de exportación.

## Clasificación por edad (propuesta)

Sin violencia, contenido sexual, apuestas ni contenido generado por usuarios. Resultado esperado: **4+**. Lo respondes tú en el formulario de Apple.

## Capturas de pantalla

Formato macOS 16:10. Tamaños aceptados: 1280×800, 1440×900, 2560×1600, 2880×1800. Mínimo 3, máximo 10.

Hechas (4; todas 2880×1800, volúmenes ficticios, fila de discos reales tapada):
1. Origen y destino: `store-shot-01-origen-destino-2880x1800.png`.
2. Plan de copia calculado: `02-plan-redacted.png`.
3. Copia en curso, «Cerrando el volcado»: `03-copia-en-curso.png`.
4. Resultado verificado, con destino y liberación pendiente: `04-resultado-verificado.png`.

Las capturas 2 a 4 salen de la misma copia de prueba (DEMO CARD a DEMO DRIVE A). Hay dos clips ficticios de 30 s y 5 s y la copia de seguridad está vacía. La captura 2 es del plan de la copia anterior, con un solo clip; si quieres que coincidan del todo, se repite.

**Regla de privacidad:** solo volúmenes ficticios (DEMO CARD, DEMO DRIVE A, DEMO DRIVE B), sin nombres reales de carpetas ni de personas, y nunca capturas de tus discos de trabajo. Las capturas 2 a 4 requieren copiar entre los volúmenes ficticios; eso lo apruebas tú antes.

## Notas para la revisión (versión final, sin notas internas)

Onset Offload is a free camera media utility for Apple silicon. No account or camera hardware is needed. Please use disposable media for this test.

1. Unzip the attached OnsetQA.zip. The review folder contains one five-second ProRes test clip under DCIM/100MEDIA.
2. Select the review folder as the original using the macOS folder picker. Select an empty destination on another volume. A second independent destination is optional. Grant each folder separately.
3. Choose Camera, B_CAM and automatic roll numbering. Enable verified copy, ASC MHL, Editorial ProRes proxies and PDF report. Leave notifications off.
4. Choose Offload & verify. Cancel once to verify that copying requires confirmation. Repeat and confirm. Wait for verification. The original remains intact. Card release is a separate manual decision.
5. Check each destination for A001_C001.mov, a .mhl manifest, a camera report PDF and A001_C001_proxy.mov.
6. Speech transcription is optional. Requesting it without a model prompts for a model download. Run transcription again once the model is installed. No recording is sent to the model host. An optional completion webhook sends job details only to the configured endpoint.

Cambios frente a `docs/app-store/LISTING.md`:
- Se quita la sección «Control editorial». Sigue dentro de `LISTING.md`; quitarla del repositorio es un cambio que confirmas tú.
- Si no adjuntas OnsetQA.zip, hay que quitar el paso 1 y reescribir los pasos 2 a 5 con medios de prueba propios.
- Los pasos describen la interfaz y hay que comprobarlos en TestFlight antes de enviarlos.

## Pendiente tuyo

1. Datos de contacto de la revisión (nombre, correo, teléfono).
2. Texto de copyright (propuesta: «2026 Alan Rafael Baeza Cabrisas»).
3. Confirmar las respuestas de privacidad, edad y exportación.
4. Decidir si se adjunta OnsetQA.zip (`fuera de este repositorio`). No se sube a Apple sin tu visto bueno.
5. Decisión sobre la licencia de FFmpeg (opción A o B). No está en esta ficha, pero bloquea el envío.

Nada de esto se envía sin tu confirmación. Enviar a revisión es la última acción y la haces tú.
