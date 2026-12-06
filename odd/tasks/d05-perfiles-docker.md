# D-05 — Perfiles Docker Core / Full (Persona C — backend e integración)

Feature ODD. Alcance de este documento: D-05 completo. Estado a 2026-12-06: **D-05a, D-05b y D-05c entregadas** (T1, T2, T3); D-05d, D-05e y D-05f siguen abiertas (T4, T5, T6).

Documento de referencia: `.git/coordinacion/tareas/D05.md` (diseño acordado), mensajes `pi-006`
(propuesta de perfiles), `pi-008` (ratificación y criterios de aceptación) y `pi-009` (ajustes y
códigos de `motivo`). Base de partida registrada: `main` @ `dc38c9e`.

## Specs

- **S1** — «Core: Compilación sin feature zim.»
- **S2** — «Sin dependencias nativas de ZIM.»
- **S3** — «Sin descarga de archivos ZIM.»
- **S4** — «Conservación del contrato HTTP de degradación.»
- **S5** — «Configuración válida para una base de datos nueva.»
- **S6** — «Full: Compilación explícita con feature zim.»
- **S7** — «Dependencias necesarias para ejecutar el lector.»
- **S8** — «Contenido ZIM mediante montaje externo.»
- **S9** — «Sin descargas masivas durante la construcción.»
- **S10** — «Funcionamiento degradado y explícito cuando falte contenido.»
- **S11** — «No modifiques todavía el router, frontend ni contrato de capacidades.»
- **S12** — «No implementes D-05b–f dentro de este cambio.»
- **S13** — «Se autoriza comenzar D-05a en un worktree independiente, desde una referencia estable y registrada de main.»
- **S14** — «Implementa los targets Core y Full según el diseño acordado en tareas/D05.md.»

## Tasks

| ID | Tarea | Specs | Ruta | Commit |
|---|---|---|---|---|
| T1 | **D-05a** — `Dockerfile` multi-etapa con targets `core` y `full` (`rust-builder` → `runtime-base` → `core`/`full`); `core` sin `libzim` ni feature, `full` con `--features zim` y `libzim`; ningún `.zim` dentro de la imagen; contenido sólo por montaje externo en `full`; compose por perfil; el mismo chequeo exige resultados **opuestos** en las dos patas | S1-S10, S13, S14 | `Dockerfile`, `Dockerfile.local`, `docker-compose*.yml` | daf166c |
| T2 | **D-05b** — fixture ZIM mínimo con procedencia, licencia y sha256 | — | `tests/fixtures/` | 9e86a3d |
| T3 | **D-05c** — CI diferenciado con las siete detecciones | — | `.github/workflows/ci.yml`, `scripts/` | d5b8dd2 |
| T4 | **D-05d** — `/api/capacidades` (espera a D-03, ya en `main`) | — | `src/main.rs` | — |
| T5 | **D-05e** — el frontend consume las capacidades | — | `edu-conect-rural-dashboard/`, `static/` | — |
| T6 | **D-05f** — `install.sh` consciente del perfil + actualización de T7 | — | `install.sh`, `docs/` | — |

T4 a T6 siguen **pendientes** y no se tocaron en las unidades entregadas (S12). El detalle verificado
de cada una está en la sección siguiente.

## Estado verificado (2026-12-06)

Reconciliación contra el código. El encabezado de este documento decía «lo que se ejecuta ahora es sólo
D-05a» cuando D-05b (L4) y D-05c (L3) ya estaban entregadas y verificadas.

| ID | Estado | Evidencia | Qué falta |
|---|---|---|---|
| T1 (D-05a) | **CUMPLIDA** | `Dockerfile:61` `binario-core`, `:65-66` `binario-full` con `--features zim`, `:153` target `full` (instala `libzim8` en `:156`), `:176` target `core`; ningún `.zim` copiado (`:127` sólo `modulos/`); `docker-compose.yml:29` `target: ${EDUCONECT_PROFILE:-core}` y ZIM por montaje externo (`:10-17`) | — |
| T2 (D-05b) | **CUMPLIDA** | `tests/fixtures/zim/` versionado: `fixture_d05b.zim` (37 777 B, `sha256 16c061a95a897967fc92e690a4702f12f90178998092fcf51a916f3f95b9893b`, recomputado en esta verificación y coincidente), `LICENCIA.md`, `FICHA.md`, `generar-fixture.py`, cuatro páginas fuente y `.gitignore` que exceptúa sólo ese binario | — |
| T3 (D-05c) | **CUMPLIDA** | `ci.yml:94` job `docker`; `:118` `--target core`, `:126` `--target full`; sondas `verificar-perfiles.sh`, `autoprueba-d05c.sh`, `esperar-salud.sh`, `verificar-configuracion.sh`, `verificar-aislamiento-buildkit.sh` (`ci.yml:139,148,149,158,167-168,175`) | — |
| T4 (D-05d) | **ABIERTA** | `grep capacidades src/main.rs` → 0 apariciones. El contrato existe sólo como documento (`docs/equipo/contratos/api-capacidades-v1.md`) | Ruta `/api/capacidades` en `src/main.rs` |
| T5 (D-05e) | **ABIERTA** | `grep capacidades` en `static/` → 0; el dashboard sólo lee `modulos/*/manifest.json` | Consumo de capacidades en el frontend |
| T6 (D-05f) | **ABIERTA** | `install.sh:373-406` sólo conoce `download-content` con los niveles `mini`, `schools` y `full` — perfiles de **contenido**, no de build | Lógica de perfil core/full en el instalador, y actualización de T7 de `fase0` |

**Consecuencia de las tres abiertas:** hoy no hay ninguna superficie —ni API ni UI— que le diga al
producto ni al operador qué capacidades tiene la build que está corriendo. La degradación existe y es
correcta (503 explícito en `/zim/*`), pero se descubre llamando a la ruta, no consultándola.

## Log

**L1 — Encargo del humano (verbatim):**

> «Fase 3 — D-05a: Docker Core/Full
>
> Se autoriza comenzar D-05a en un worktree independiente, desde una referencia estable y registrada
> de main.
>
> Implementa los targets Core y Full según el diseño acordado en tareas/D05.md.
>
> Core:
>
> - Compilación sin feature zim.
> - Sin dependencias nativas de ZIM.
> - Sin descarga de archivos ZIM.
> - Conservación del contrato HTTP de degradación.
> - Configuración válida para una base de datos nueva.
>
> Full:
>
> - Compilación explícita con feature zim.
> - Dependencias necesarias para ejecutar el lector.
> - Contenido ZIM mediante montaje externo.
> - Sin descargas masivas durante la construcción.
> - Funcionamiento degradado y explícito cuando falte contenido.
>
> No modifiques todavía el router, frontend ni contrato de capacidades.
>
> No implementes D-05b–f dentro de este cambio.»

**L2 — Verificación independiente de D-05a (26/11):**

Veredicto: **S1–S14 cumplidas**, S11 y S12 respetadas (nada bajo `src/`, `dashboard/`, `static/`; ninguna
unidad de D-05b-f colada). El verificador reutilizó las imágenes del autor y comprobó su procedencia
contra las etapas del Dockerfile antes de medir.

Lo que la verificación **sí** demostró, y que la entrega no había demostrado:

- **`full` sirve contenido real por montaje externo.** Con `wikiquote_es.zim` montado read-only en
  `/data/contenido/zim`, `/api/wikipedia/zims` responde 200 con `{"default":"wikiquote_es","zims":[{…,"articles":16306}]}`,
  `/zim/` redirige 307 a `Main_Page` (200) y `/zim/A/Amor` devuelve 73 062 bytes. El **mismo montaje**
  sobre `core` sigue respondiendo 503: nunca lee el archivo. Eso convierte S8 en algo medido y no sólo
  declarado.
- **La sonda no es tautológica, en las dos direcciones.** Con el mismo artefacto en los dos huecos da 1;
  con el artefacto `core` en los dos huecos da 1 y nombra las tres fallas; con una imagen que contiene un
  `.zim` falso da 1 y el detector dispara; sin argumentos, con imagen inexistente o con la misma ruta da
  **2** («no verificable») y nunca 0.
- **La limitación de BuildKit es real y está bien documentada.** `docker buildx` no existe en esta
  máquina y el constructor clásico compila toda etapa ubicada **antes** del target: como `binario-full`
  (`Dockerfile:65`) y `full` (`:153`) van antes de `core` (`:176`), un build de `core` acá compila
  también la pata ZIM. Los targets siguen eligiendo el artefacto correcto; el aislamiento del grafo sólo
  se verá en CI.
- Contra el criterio ratificado en `pi-008` (`ldd` sin la cadena ZIM), `core` cumple: su clausura es
  libc/libm/libgcc. `libzim8` y `libxapian30` no están instalados.

**Hallazgos de la verificación, y qué se hizo con cada uno:**

| # | Hallazgo | Acción |
|---|---|---|
| 1 | La comprobación de contraste comparaba cadenas sin validarlas: un error del demonio en una pata y 200 en la otra satisfacía la desigualdad y la prueba pasaba en falso | **Corregido** en esta unidad: sólo `200` y `503` cuentan como medición; cualquier otra cosa es falla declarada |
| 2 | La prueba de resultados opuestos sólo corre **sin** contenido; la forma más fina (core montado vs full montado) no estaba en la sonda | Se verificó a mano; llevarlo a la sonda exige el fixture, que es D-05b |
| 3 | El build sigue descargando 87 MB que no son ZIM (16 PDF de la biblioteca, manifiesto con SHA-256) | Preexistente, sin cambios en esta unidad. Leído al pie de la letra, S9 no está cumplida; en el contexto de D-05 (prohibición del ZIM enciclopédico) sí. Decisión aparte |
| 4 | `core` embarca `libicu72` y `libstdc++6` por `ffmpeg`→`libxml2`, no por la cadena ZIM | Cumple S2 bajo el criterio `ldd`. Exigir «ni un paquete con nombre ZIM» también se cumple; exigir «ni siquiera libicu» obliga a sacar `ffmpeg`, que es otra decisión |
| 5 | `Dockerfile.local` figura en T1 y en `tareas/D05.md` pero nunca existió en el repositorio | Registrado acá: no hay nada que actualizar. Si D-05f necesita un override local, se crea entonces |

**Control negativo durable:** `tests/docker/autoprueba-verificar-perfiles.sh` (propuesto por el
verificador, incorporado). Deja en el repositorio la garantía de que la sonda **puede fallar**, en lugar
de depender de que alguien la repita a mano. Corre en 1 s sobre cualquier imagen ya construida.

**Estado de la entrega:** sonda de perfiles 15/15 y autoprueba OK después de la corrección; ambos
perfiles sanos sobre volumen nuevo con secretos efímeros; contraseña vacía o ausente falla con exit 101
nombrando la variable.

**Hallazgo para unidad posterior, no implementado (S11):** con `full` sin contenido, el mensaje de
arranque de `src/zim_proxy.rs` («El paquete incluido vive en la imagen») pasó a ser falso, porque la
imagen ya no incluye el paquete. Es texto de `src/` y va como hallazgo, no como parte de D-05a.

**L3 — D-05c: el CI de Docker, recuperado (27/11):**

El job `docker` estaba **rojo en `main` desde `dc38c9e`**, antes de D-05a, y nadie lo veía: su
condición era `if: github.event_name == 'push' && github.ref == 'refs/heads/main'` (`ci.yml:81` al
integrar #15), así que en los PR salía **omitido** y el check aparecía verde. Al integrar, el job sí
corrió y falló en `main` dos veces seguidas.

Causa, reproducida con el comando exacto del workflow: `JWT_SECRET=test-secreto-para-ci` tiene 20
caracteres y D-02 exige 32 como mínimo. El contenedor arranca, la validación lo mata con exit 1,
`sleep 10` espera un proceso ya muerto y `curl -sf` devuelve 7 sin mostrar la razón. Faltaba además
`ADMIN_INITIAL_PASSWORD`, que una base nueva necesita para inicializar el administrador.

Lo que el job mide ahora, reutilizando las sondas de D-05a en vez de duplicar lógica:

| Comprobación | Dónde |
|---|---|
| Construcción explícita `--target core` y `--target full` | `ci.yml` |
| Aislamiento de BuildKit en las dos direcciones, desde `--progress=plain` | `verificar-aislamiento-buildkit.sh` |
| Ausencia de `.zim`, clausura `ldd` por perfil, sanidad sobre volumen nuevo, contraste 503/200, contraseña vacía | `verificar-perfiles.sh` (D-05a, reutilizada) |
| Espera acotada de `/health` con el log adjunto, puerto publicado con `-P` | `esperar-salud.sh` |
| Tres configuraciones inválidas, exigiendo exit ≠ 0 y la variable nombrada con su motivo | `verificar-configuracion.sh` |
| Que las sondas puedan fallar | `autoprueba-d05c.sh` (18 comprobaciones, sin demonio) |
| Limpieza por etiqueta de corrida en `if: always()` | `ci.yml` |

Ninguna validación del producto se relajó: el producto sigue rechazando la configuración mala y es CI
la que ahora manda configuración buena (secreto de 64 caracteres y contraseña efímeros, volumen nuevo
por corrida).

**Limitación declarada:** el aislamiento de BuildKit **no se puede probar en este host** (sin `buildx`,
y el constructor clásico rechaza `--progress` y compila las etapas de `full` aun con `--target core`).
La comprobación devuelve 2 —«no verificable»— ante un log que no es de BuildKit, en lugar de aprobar
en falso; en `ubuntu-latest` sí aplica. Es un punto de mantenimiento si BuildKit cambia el formato de
las cabeceras de etapa.

**L4 — D-05b: el fixture ZIM mínimo, integrado y montado en las dos patas (27/11):**

T2 deja de ser preparación externa: el fixture vive en el repositorio y la sonda de perfiles lo usa.
Nada de D-05b–f se implementó en D-05a; esto es la unidad de D-05b, en su propia rama
(`feat/d05b-fixture-zim`, desde `ca49362`).

**Qué se integró** (todo bajo `tests/fixtures/zim/`, el único binario del repositorio):

| Ruta | Tamaño | Qué es |
|---|---|---|
| `fixture_d05b.zim` | **37 777 B** | el paquete; `sha256` **`16c061a95a897967fc92e690a4702f12f90178998092fcf51a916f3f95b9893b`** |
| `paginas/portada.html`, `observatorio-del-rio.html`, `estacion-la-esperanza.html`, `glosario.html` | 1 641 / 1 347 / 1 389 / 1 096 B | las cuatro fuentes CC0-1.0 que lo producen |
| `LICENCIA.md` | 1 592 B | CC0-1.0 del contenido + GPL-3.0-or-later de la herramienta |
| `FICHA.md` | 18 674 B | procedencia, checksums, HTTP medido, pasos de reproducción |
| `generar-fixture.py` | 12 902 B | el generador determinista (`--out`, `--paginas`, `--fecha`, `--uuid`, `--uuid-xapian`, `--crudo`) |
| `.gitignore` | — | exceptúa `fixture_d05b.zim` (y sólo ése) de la regla `*.zim` del `.gitignore` raíz |

El binario no se regeneró: se copió tal cual el material aceptado y su `sha256` se verificó al copiarlo.
Lo único que se adaptó del generador son sus **dos rutas por defecto** (`fixture_d05b.zim` y `paginas/`,
hermanas del script); el contenido no cambia. Comprobado sin red: con las fuentes versionadas y el
generador adaptado, la rueda ya presente en la máquina reproduce el paquete **idéntico byte a byte**
(`cmp` sin diferencias, mismo `sha256`, 37 777 B).

**Cómo se mide ahora: la sonda existente, no una segunda.** `tests/docker/verificar-perfiles.sh` pasó de
15 a **24 comprobaciones**. Se conservan todas las anteriores y se agregan:

- **Sección 0 (nueva, antes de medir):** el paquete que se va a montar es el declarado. La comprobación
  es `tests/docker/verificar-fixture-zim.sh` (nuevo): tamaño, `sha256` y que estén las cuatro páginas, la
  licencia y el generador. **Sin red, sin `pip`, sin python-libzim**: sólo `sha256sum`. Si el `.zim`
  difiere en un byte, la sonda falla en voz alta y no monta nada.
- **Secciones 3-4 (extendidas):** el **mismo** directorio `tests/fixtures/zim/` se monta read-only en
  `/data/contenido/zim` en **las dos** patas. `full` debe listar el paquete (200, `slug=fixture_d05b`,
  `articles=4`, `default=fixture_d05b`), redirigir `/zim/` con 307 a `/zim/A/Portada` y servir las cuatro
  páginas con 200 y su texto declarado. `core` debe responder 503 con el cuerpo canónico en las mismas
  rutas y **sin una sola línea del contenido**. El contraste se exige sobre estados medidos (200/503) y,
  además, sobre el contenido (4.6).

Resultados opuestos observados con el fixture montado en las dos patas (imágenes `educonect-rural:d05a-core`
y `:d05a-full`): `full` 200 con `{"default":"fixture_d05b","zims":[{…,"articles":4,"slug":"fixture_d05b"…}]}`,
`/zim/` 307 → `/zim/A/Portada`, y 200 en `Portada` (2 860 B), `Observatorio_del_R%C3%ADo` (2 568 B),
`Estaci%C3%B3n_La_Esperanza` (2 593 B) y `Glosario` (2 316 B); `core` 503 en `/api/wikipedia/zims` y en
`/zim/A/Portada` con el mismo montaje. Sonda: **24/24, exit 0**.

**Control negativo.** `tests/docker/autoprueba-d05c.sh` pasó de 18 a **24 comprobaciones contadas**
(más las aserciones de texto): pincha la copia alterada en un byte (debe salir 1 y nombrar el `sha256`),
el directorio sin paquete (1), y corre la sonda entera contra un `docker` falso que modela los dos
perfiles —con el fixture montado (0), con un `core` que sirve el paquete que debía ignorar (1, nombrando
la pata) y con el paquete alterado (1, sin medir nada más)—. Sin ese control, las comprobaciones nuevas
del fixture podrían estar aprobando siempre. `tests/docker/autoprueba-verificar-perfiles.sh` sigue
pasando sin cambios: **el verificador falla cuando debe y reserva 2 para «no verificable»**.

**Procedencia aceptada (desviación declarada).** La rueda de `python-libzim` 4.1.0 se descomprimió con
`zipfile` de la biblioteca estándar en un contenedor que ya tenía Python 3.11.2, porque ninguna imagen
local trae `pip` e instalarlo habría sido una descarga no autorizada. Es la misma rueda (20 020 495 B,
`sha256` `cd26c60e…`) y el mismo libzim 9.8.2; el producto no gana ninguna dependencia de Python.
Documentado en `tests/fixtures/zim/FICHA.md` §9.1. En esta unidad no se instaló ni descargó nada.

**Hallazgo de CI (no se tocó `ci.yml`).** No hace falta un paso nuevo: el job `docker` ya ejecuta
`verificar-perfiles.sh` sobre el checkout, así que las comprobaciones del fixture viajan con él; el
fixture se versiona gracias a la excepción de `.gitignore` descrita arriba, y `ubuntu-latest` tiene
`python3` y `sha256sum`, que es todo lo que la sección 0 necesita. Si algún día CI dejara de tener
`sha256sum`, la sonda devuelve 2 —«no verificable»—, nunca 0.

**Lo que no se verificó acá.** Las imágenes no se reconstruyeron desde esta rama (se usaron las de D-05a,
que son las que hay en este host); ningún lector de ZIM abre el paquete en el repositorio (`zimcheck`,
`kiwix-manage` y python-libzim no están en CI, y la lectura la ejerce el producto al servir las páginas);
`kiwix-serve` y `/api/wikipedia/search` siguen sin medirse, como en D-05b. No se tocaron `src/`, el
frontend, `install.sh` ni el contrato de capacidades (S11), ni `esperar-salud.sh`, ni los otros dos
verificadores de D-05c.

**L5 — Reconciliación del estado real (2026-12-06).** El encabezado decía «lo que se ejecuta ahora es
sólo D-05a» con D-05b y D-05c ya entregadas. Corregido, junto con la columna de commits vacía de T1, T2
y T3 (`daf166c`, `9e86a3d`, `d5b8dd2`).

Verificación de esta pasada, sin reconstruir imágenes:

- **T1:** los cuatro targets existen y el aislamiento de contenido ZIM sigue por montaje externo
  (`Dockerfile:61,65-66,153,156,176`; `docker-compose.yml:10-17,29`).
- **T2:** el fixture está versionado y su `sha256` recomputado es exactamente el declarado
  (`16c061a9…93b`, 37 777 B). Es la única pieza binaria del repositorio y su `.gitignore` exceptúa sólo
  ese archivo.
- **T3:** el job `docker` del CI referencia las cinco sondas y los dos targets.

**Las tres restantes siguen abiertas y sin cambios** (T4, T5, T6). No hay `/api/capacidades` en `src/`
ni consumo de capacidades en `static/` ni en el dashboard, y `install.sh` sólo distingue perfiles de
descarga de contenido, no de build. Eso significa que el contrato
`docs/equipo/contratos/api-capacidades-v1.md` describe una API **que todavía no existe**, y es el único
punto donde este documento se contradice con la documentación de contratos.
