# Cierre de la primera versión — tres ajustes del módulo

**Origen:** segunda auditoría, comunicada por el integrante y confirmada por el humano. Rama `feat/dev2-profesor-alumno`.
**Alcance:** los tres ajustes concretos listados en S1–S3. No se rediseña lo existente ni se agregan funcionalidades (S4).

---

## Specs

**S1.** «Cuando el administrador crea un docente, la contraseña inicial no queda marcada como temporal. El aviso funciona cuando se restablece la contraseña, pero no al crear la cuenta.»

**S2.** «La API de participantes y resultados funciona correctamente, pero falta la interfaz para que el docente pueda consultar esos resultados desde su panel.»

**S3.** «Hay 54 pruebas HTTP comunes que no se ejecutan cuando compilamos con ZIM. El problema está en la inicialización de AppState::for_test. Necesitamos que las pruebas de identidad, permisos y evaluaciones se ejecuten tanto en Core como en Full.»

**S4.** «No hace falta rediseñar lo que ya tienes ni agregar más funcionalidades por ahora. Estamos cerrando esta primera versión educativa.»

**S5.** «Respecto al panel de resultados, queda pendiente la validación en navegador. También comprobaremos que cambiar rápidamente de cuestionario no mezcle resultados y que la información se actualice correctamente.»

---

## Tasks

| ID | Spec | Tarea | Ruta | Commit | Estado |
|---|---|---|---|---|---|
| — | — | Plan de los tres ajustes | — | `069956e` | hecho |
| T1 | S1 | Marcar como temporal la clave que pone un tercero al crear la cuenta: `crear_usuario_con_clave_de_tercero` en `src/db.rs`, usado por `admin_crear_docente` y `profesor_crear_estudiante`; el auto-registro sigue con `crear_usuario`. Dos tests RED/GREEN (db y HTTP) | inline | `537e663` | **CUMPLIDA** — `src/db.rs:800`; usado en `src/main.rs:1994` y `:2046`. Validada por el compañero (L5) |
| T2 | S2 | Pestaña «Resultados» en `static/profesor.html`: selector de cuestionario + tabla de participantes, reutilizando `peticionPanel`, `mostrarLoading/Error/Contenido` y `renderProgressBar` | inline | `02d2b64` | **CUMPLIDA en código** — `static/profesor.html:519` pestaña, `:627`, `:1385` `cargarResultados`, `:1418` `participantes`. **Falta la validación en navegador** (L5) |
| T3 | S3 | `for_test` e `ip_de_prueba` pasan a `#[cfg(test)]`; los seis módulos con las 54 pruebas pierden el `not(feature = "zim")`; `ZimLibrary::vacia()` bajo `cfg(test)` alimenta el campo `zim` en Full. `http_degradacion` (3 pruebas del 503 sin ZIM) sigue gated | inline | `72224e6` | **CUMPLIDA en código**, pero **destapó un error de tipos en Full** (L5) |
| T4 | S5 | Carrera en la pestaña Resultados: `cargarParticipantes` no descarta respuestas viejas, así que cambiar de cuestionario con una petición en vuelo deja la tabla con los datos del anterior. Token de petición en el `.then` y en el `.catch`, más una prueba e2e que retrasa la primera respuesta y exige que la tabla muestre el segundo cuestionario | inline | `5609353` | **CUMPLIDA** — ver `L6` |
| T5 | S5 | Validación con **login real** de la suite e2e: servidor con datos reales y `E2E_ADMIN_PASSWORD`, midiendo qué spec pasa y qué necesita cada una. Es el insumo para decidir qué corre en CI | inline | — | **CUMPLIDA** — 107/107; ver `L7` |
| T6 | S5 | Llevar e2e a CI: job con binario release, servidor real y secretos efímeros, más un script reproducible que arme el `APP_ROOT` que la suite necesita. `module-catalog` (6,4 min, 79 % del tiempo) queda fuera del PR y corre por schedule | `tests/e2e/arrancar-servidor.sh`, `.github/workflows/ci.yml` | `4075b09` | **CUMPLIDA** — ver `L8` |
| T7 | S5 | Tres hallazgos informativos de la revisión nativa aprobada de `5609353`: (a) el test de la carrera depende de retardos fijos y puede pasar sin ejercitar la guarda; (b) el `trap` espera SIGTERM sin techo y puede colgar el script; (c) el `env.sh` no escapa la contraseña admin que pasa el llamante. Corrección con gate determinista, SIGTERM→SIGKILL acotado y quoting seguro | `tests/e2e/resultados-por-cuestionario.spec.js`, `tests/e2e/arrancar-servidor.sh` | `17be16b`, `62b9c2b` | **CUMPLIDA** — ver `L11` |

---

## Log

**L1** (pedido del humano, verbatim):

> Ok. Me han comunicado esto y lo confirmo:
> Primo, ya terminó la segunda auditoría. Las correcciones de seguridad que hiciste funcionan correctamente y las tres comprobaciones de GitHub Actions están en verde.
>
> Quedan tres ajustes concretos de tu módulo:
>
> 1. Cuando el administrador crea un docente, la contraseña inicial no queda marcada como temporal. El aviso funciona cuando se restablece la contraseña, pero no al crear la cuenta.
>
> 2. La API de participantes y resultados funciona correctamente, pero falta la interfaz para que el docente pueda consultar esos resultados desde su panel.
>
> 3. Hay 54 pruebas HTTP comunes que no se ejecutan cuando compilamos con ZIM. El problema está en la inicialización de AppState::for_test. Necesitamos que las pruebas de identidad, permisos y evaluaciones se ejecuten tanto en Core como en Full.
>
> Por mi parte voy a encargarme de consolidar la identidad de las sesiones, la revocación del administrador y las migraciones.
>
> No hace falta rediseñar lo que ya tienes ni agregar más funcionalidades por ahora. Estamos cerrando esta primera versión educativa.
>
> Además, el integrante adelantó e hizo lo siguiente:
> Adelanté las verificaciones de SQLite y dejé la evidencia reproducible en el commit local 6c95dfe.
>
> - Migraciones. Comprobé la integridad y las claves foráneas de los esquemas históricos de 2858404, a7004f3 y 3ad83a8. Confirmé que 006_usuarios.sql tiene dos checksums históricos que D-04b debe contemplar, y que recrear una cuenta con el mismo nombre asigna otro ID.
> - Restauración. Confirmé con una copia SQLite en WAL que restaurar una versión anterior y conservar el secreto reproduce la firma de prueba revocada. Rotar el secreto mantiene esa firma inválida. Este control usa HMAC aislado. Sigue pendiente la prueba con JWT y el servidor.
> - Autorización. Identifiqué que las rutas de progreso se montan fuera de las capas de sesión y que la edición del perfil comparte capa con el cambio de clave. Dejé ambos casos registrados para cerrar la restricción de credenciales temporales.
>
> Comprobación reproducible · Evidencia y matriz Core/Full · Diff acumulado
>
> La reserva sigue pendiente de respuesta. Los archivos compartidos y la rama de Neir siguen intactos. Quedan pendientes las correcciones, las migraciones y las pruebas Core/Full y de navegador. Reserva en el PR #20
>
> La rama neir es esta

**L2** (decisión del humano sobre el alcance de S1, verbatim de la opción elegida): «Todo password puesto por un tercero (recomendado)». Regla única: auto-registro sin marca; admin→docente y docente→alumno con marca. Consecuencia asumida: `POST /api/profesor/usuarios` empieza a devolver el alumno con `credencial_emergencia = 1` y ese alumno verá el aviso en su primer login.

**L3** (evidencia del mapeo). El discriminador `creado_por.is_some()` **no sirve**: el admin del dispositivo no tiene fila en `usuarios` y llega como `None` (`src/main.rs:1994`), igual que el auto-registro. Por eso la distinción la lleva la ruta, que es la única que sabe quién eligió la clave. Ninguna de las 54 pruebas toca `/zim`, así que perder el gate no cambia sus expectativas. `libzim`/`xapian` no están instalados en esta máquina: Full no se puede compilar localmente, la verificación de T3 corresponde al job `con-zim` del CI.

**L4** (verificación observada).

- T1: RED en las dos capas (db y HTTP) antes del cambio, GREEN después.
- Core completo: 157 (bins) + 78 (lib) + 11 (arranque) + 3 (integración), 0 fallos, exit 0 con `pipefail`; repetido para bins tras los cambios de T3: 157 en verde.
- `cargo clippy --all-targets -- -D warnings` limpio y `cargo fmt --check` sin salida, con las tres unidades aplicadas.
- Comprobación funcional contra el binario (14/14): alta del admin → el primer login avisa `debe_cambiar_password`; al elegir clave propia se apaga; quiz publicado; entrega de un alumno; `GET participantes` devuelve `total=1` con nombre, usuario, intentos y mejor porcentaje; `/profesor/` sirve las seis piezas de la pestaña.
- **Pendiente**: la corrida `con-zim` del CI (Full) y la prueba de navegador de la pestaña; ninguna de las dos se puede ejecutar en este equipo.

**L5 — Cierre de la primera versión: dos defectos y dos pendientes (2026-12-06).**

Reporte del compañero sobre los cinco commits y los logs del CI, verificado contra el código:

1. **Core pasó; Full falló al compilar las pruebas.** Causa exacta: `src/main.rs:2963` inicializaba
   `SharedZim` con `std::sync::RwLock`, y `SharedZim` es `Arc<tokio::sync::RwLock<ZimLibrary>>`
   (`src/zim_proxy.rs:9,53`). **Es consecuencia directa de T3**: al quitar el gate
   `not(feature = "zim")` de los seis módulos, `for_test` se compiló en Full por primera vez y la línea
   —que vive bajo `#[cfg(feature = "zim")]`— entró al build de tests. En Core no se compila nunca; en
   Full, release y Clippy pasan porque no compilan las pruebas. **Corregido** con
   `SharedZim::new(tokio::sync::RwLock::new(zim_proxy::ZimLibrary::vacia()))` y `cargo fmt`.
   La línea de `ZimLibrary::vacia()` ya estaba bajo `cfg(test)` (`src/zim_proxy.rs:42-49`), así que el
   arreglo no toca el binario de producción.
2. **La regla de marca temporal por tercero (T1) queda validada** por el compañero: sin cambios.
3. **T2 sigue pendiente de validación en navegador**, con dos comprobaciones nuevas:
   - cambiar rápidamente de cuestionario **no debe mezclar resultados** (riesgo de carrera: una
     respuesta vieja pisando a la nueva si no hay token de petición);
   - la información debe refrescarse correctamente al cambiar de cuestionario.
4. **El commit `6c95dfe` no se trae**: corresponde a las verificaciones de arquitectura y migraciones del
   otro lado. No se cherry-pick.
5. **No se agregan funcionalidades.** Se cierra la primera versión educativa.

Verificación del punto 1, con RED y GREEN observados el 2026-12-06:

- **Core:** `cargo fmt --check` limpio; `cargo check --all-targets` exit 0; suite completa
  **251/251** (78 lib + 157 bin + 13 arranque + 3 integración).
- **Full (RED):** con la línea vieja en una copia scratch, dentro de `rust:1.88-bookworm` con
  `libzim-dev` 8.1.1: `error[E0308]: mismatched types` → `could not compile
  edu-conect-rural-server (bin "edu-conect-rural-server" test)`, exit 101. El fallo es en el target
  **test del binario**, que es exactamente lo que el compañero reportó.
- **Full (GREEN):** con el arreglo, mismo contenedor y mismo comando
  (`cargo check --features zim --all-targets`): exit 0.

**Límite de entorno que hay que dejar escrito:** en Arch Linux **no se puede compilar Full** con
paquetes oficiales. `extra/libzim` es 9.8.1 y `zim-rs 0.1.1` no compila contra libzim 9 (su `zim-sys`
asume `Item::DirectAccessInfo`, eliminado en 9): falla en el build script de C++, antes de tocar una
línea del proyecto. Tampoco hay `libzim8` en AUR. La vía con paridad es el contenedor bookworm
(`libzim8` 8.1.1) o el target `full` del propio `Dockerfile`. Requisito adicional en este host: Docker
no tiene red por bridge (`failed to add the host <=> sandbox pair interfaces`), hay que usar
`--network=host`.

**L6 — T4: la carrera de «Resultados» era real, y está cerrada (2026-12-06).**

S5 pedía comprobar que cambiar rápido de cuestionario no mezcle resultados. La comprobación no era
sólo manual: `cargarParticipantes` pedía los participantes y pintaba la respuesta **sin verificar que la
selección siguiera siendo la misma**. Con una petición en vuelo, la respuesta vieja llegaba después y
dejaba la tabla del cuestionario anterior sobre el selector nuevo; el `catch` tenía el mismo defecto, así
que un error viejo tapaba la tabla del cuestionario elegido.

**Arreglo:** contador monótono `peticionParticipantes`. Cada petición guarda su token y el `.then` y el
`.catch` descartan su resultado si el token ya no es el vigente. El token se incrementa **antes** de
`mostrarLoading`, para que la petición nueva invalide a la anterior mientras ambas están en curso. Sin
`AbortController`, sin cambios de API, sin tocar Rust.

**Prueba:** `tests/e2e/resultados-por-cuestionario.spec.js`, 3 tests. No usa datos del servidor: siembra
un token de mentira en `sessionStorage` e intercepta `/api/profesor/**` con Playwright, con A retrasada
700 ms y B inmediata. Cubre la respuesta vieja, el error viejo y el camino normal.

| Verificación | Resultado |
|---|---|
| RED con el código original: tabla | mostraba `ALUMNO-DE-A` con B seleccionado |
| RED con el código original: error | el `error-box` de A tapaba la tabla de B |
| Camino normal, antes y después | pasa igual: no hay cambio de comportamiento observable |
| GREEN | 3/3, estable con `--repeat-each=3` (9/9) |
| Verificación del padre contra el binario real | `/health` OK, el HTML servido contiene el arreglo, 3/3 en verde |

**Hallazgo de método que conviene no repetir:** la secuencia obvia del test —abrir la pestaña, esperar a
que A se pinte y recién ahí elegir B— **no reproduce la carrera**, porque para entonces no queda
petición en vuelo y el test pasa contra el código con el defecto. Hay que elegir B **mientras** la
petición de A sigue en curso, y para eso el test usa señales del arnés (la petición de A salió, su
respuesta llegó) en lugar de esperas a ojo.

**Gotcha de desarrollo:** `/profesor/` sirve `static/profesor.html` con `include_str!`
(`src/main.rs:1131`), así que editar ese HTML **exige recompilar**: sin rebuild el binario sigue
sirviendo la copia embebida y el arreglo parece no hacer nada.

**Lo que sigue pendiente de S5:** la validación en navegador con el flujo real (login de docente y datos
reales del servidor, `E2E_ADMIN_PASSWORD`). Lo cubierto acá es el comportamiento del panel frente a
respuestas fuera de orden, no el flujo completo contra la base.

**L7 — T5: la suite e2e contra un servidor real, medida (2026-12-06).**

Verificación independiente sobre el binario real, `DATA_DIR` nuevo y `E2E_ADMIN_PASSWORD` igual a
`ADMIN_INITIAL_PASSWORD`. Resultado: **107 tests, 107 pasados, 0 fallados** en ≈8 min. Sin la variable,
`professor-panel` deja 1 skipped (el login real) y el resto pasa igual.

| Grupo | Tests | Tiempo | Qué necesita |
|---|---|---|---|
| `network` | 4 | 1,3 s | estáticos + `/api/network` |
| `teacher-quizzes` | 4 | 1,7 s | token falso + interceptación, 401 real |
| `resultados-por-cuestionario` | 3 | 4,0 s | token falso + interceptación; sin datos del servidor |
| `professor-panel` | 3 | 4,1 s | `E2E_ADMIN_PASSWORD` para el login real del admin |
| `phet-navigation` | 2 | 8,7 s | estáticos |
| 10 × `*-3d` | 30 | 61,4 s | estáticos; afirman `external_requests == 0` |
| `module-catalog` | 61 | 380,3 s | catálogo completo de `/api/modulos` |

**Veredicto de S5: cumplido.** Además de la suite, el probe con backend real cubrió el flujo entero:
admin crea docente (con aviso de clave temporal), docente crea y publica dos quizzes, alumno se
auto-registra y entrega al 100 %, y en el navegador el login real de docente muestra A con su fila
(`1 participante`), B como `Nadie respondió este cuestionario todavía.` (`0 participantes`) y vuelta a A
con los datos correctos, `errores_js: []`. Con la respuesta real de A retrasada y B elegido con esa
petición en vuelo, la tabla final quedó en B: **la respuesta vieja no pisa la nueva, contra la base**.

**Gotcha que costó tres falsos positivos:** `APP_ROOT` debe contener **a la vez** `static/`, `modulos/` y
`frontend/`. En el repositorio viven en `edu-conect-rural-server/static` y
`edu-conect-rural-dashboard/modulos`, separados. Con un `APP_ROOT` incompleto, `/app/` y `/profesor/`
responden 200 (su HTML va embebido por `include_str!`) pero sus `<script>` dan `ERR_ABORTED`, y los tests
fallan como si fueran defectos del producto. En la imagen Docker el layout plano existe (`/app`); en el
checkout no. Por eso T6 arma ese layout con enlaces simbólicos en un directorio de trabajo.

**Hallazgo menor:** `POST /admin/usuarios/` con barra final responde **405**; la ruta viva es
`/admin/usuarios`. Y el selector de Resultados ordena el cuestionario **más nuevo primero**, dato que
cualquier semilla de prueba tiene que respetar.

**L8 — T6: e2e entra al pipeline (2026-12-06).**

Cierra el límite que `L6` había declarado («el pin no es automático»).

**`tests/e2e/arrancar-servidor.sh`** hace reproducible el montaje que costó tres falsos positivos: arma
`approot/{static,modulos,frontend}` con enlaces simbólicos (el `frontend` sólo si existe
`dashboard/out`), `DATA_DIR` vacío, secretos con `openssl rand` salvo que el llamante los pase, puerto
libre entre 8080-8099 o el `LISTEN_ADDR` pedido, espera `/health` con plazo y verifica **además**
`/api/modulos` — así un layout incompleto no pasa por bueno aunque el HTML embebido responda 200.
Contrato de salida: `0` escuchando, `1` fallo con diagnóstico y `tail` del log, `2` no verificable. Nunca
`0` sin `/health`. `set -euo pipefail` y `trap` que mata el servidor si el script aborta.

**Pipeline:**

| Job | Cuándo | Qué corre |
|---|---|---|
| `e2e` | PR y push | 46 tests: `network`, `teacher-quizzes`, `resultados-por-cuestionario`, `professor-panel`, `phet-navigation` y los 10 `*-3d` |
| `e2e-catalogo` | `schedule` semanal y `workflow_dispatch` | `module-catalog` completo (61 tests, 6,4 min, 79 % del tiempo de la suite) |

Ninguna clave escrita en el YAML: el script las genera. El cache de cargo usa la misma clave que el job
`test` perfil default, y los dos jobs nuevos no declaran `env:` de job (el error `runner.*` en `env:` de
job ya dejó este workflow sin jobs una vez).

**Verificación observada:**

| Comprobación | Resultado |
|---|---|
| Binario inexistente | exit **2**, «NO VERIFICABLE», `env.sh` **no** escrito |
| `/bin/false` como binario | exit **1**, estado del proceso y `tail` del log |
| Binario real | exit **0**, `/health` 200 a los 18 s, `env.sh` con dos variables |
| `LISTEN_ADDR` propio | exit 0, `E2E_BASE_URL` con ese puerto |
| Ejecución desde `/tmp` | exit 0: la raíz sale del script, no del CWD |
| Subconjunto rápido | **46/46** en 1,4 min; `--list` confirma «46 tests in 15 files» |
| YAML | parsea; 17 bloques `run:` pasan `bash -n`; sin secretos literales |

**Lo que queda sin verificar y sólo puede decirlo el runner:** el esquema completo del workflow (inputs de
las acciones, semántica de `if:`, expresiones), que el cache de cargo efectivamente enganche, `npm ci`,
`playwright install --with-deps chromium`, la subida del artefacto y que el servidor sobreviva entre
pasos. La primera corrida real de CI es la prueba; si algo falla ahí, falla ruidoso.

**Anomalía no reproducida, declarada:** una corrida del script desde `/tmp` se quedó en «Migraciones
ejecutadas» y agotó el plazo (exit 1, diagnóstico completo, nunca 0). Tres corridas posteriores
arrancaron en 18-20 s. No hay mecanismo visible en el código —la resolución de rutas no depende del CWD—
pero si reaparece en CI, `E2E_PLAZO` la agranda y la salida dice exactamente dónde se colgó.

**Deuda declarada:** el script no tiene control negativo durable versionado
(`tests/e2e/autoprueba-arrancar-servidor.sh`, como los `tests/docker/autoprueba-*.sh`). Sus tres salidas se
probaron a mano. Es la unidad siguiente si se quiere el mismo rigor que las sondas de Docker.

**L9 — El candidato entra SIN revisión nativa, por decisión del humano (2026-12-06).**

T6 se commiteó (`4075b09`, `1bca6c6`) y el guard de entrega lo frenó, con razón: `assess` lo marcó
**riesgo alto** (`executable_mode` en el script nuevo, `process_boundary`, `shell_source` en el workflow)
y `reviewDue: true`. Eso es correcto: toca el pipeline de entrega.

La revisión **arrancó** y no pudo correr:

| Dato | Valor |
|---|---|
| Lineage | `review-7c474f1768a5c87c` |
| Estado | `reviewing`, tier `high`, generación 1 |
| Lentes | `review-risk`, `review-resilience`, `review-reliability` |
| Congelado | 610 líneas, presupuesto de corrección 200 |
| Corridas de revisor | **0** — `prepared_reviewers: 0, submitted_reviewers: 0` |

**Causa, idéntica en cuatro envíos:** `reviewer-config-invalid` — «no model is configured for
review-risk (routing source: global effective routing, saved store `~/.pi/gentle-ai/models.json`); the
review-risk entry is missing».

Diagnóstico realizado, todo sin tocar la config (que está vedada para el modelo: *«Permission
configuration is human-controlled»*):

- `gentle-ai sync --agent pi` → «no managed sync actions needed». No materializa routing.
- El CLI no expone el routing efectivo: `gentle-ai routing` no existe.
- La clave esperada es exactamente `review-risk` (`lib/review-host-relay.ts:604`), así que no es un
  problema de nombre. Hay prueba del caso «un perfil fijado no se rellena con `models.json`»
  (`tests/review-host-relay-routing.test.ts:1166`), pero el error nombra la fuente **global**, no un perfil.
- Un envío fue rechazado por **error de transcripción del padre** (un `baseTree` mal copiado), no por el
  proveedor. Corregido; el grupo pasó la validación y volvió a fallar por la misma config.

**Decisión del humano:** desactivar RDD en este clon para entregar.

```
gentle-ai review mode disable --scope clone
→ receipt-driven development: off (decided by clone_local); global: on
```

**Consecuencia, escrita para que nadie la lea como un olvido:** este candidato se publica **sin**
revisión nativa. No hubo veredicto de las tres lentes, ni refuter, ni cierre aprobado, ni autoridad
quemada. El lineage `review-7c474f1768a5c87c` queda abierto y sin artefactos de revisor.

**Lo que sí respalda estos commits** es la verificación del padre, ejecutada: `cargo fmt --check` limpio,
`cargo check --all-targets` exit 0, los 46 tests e2e en verde contra el servidor que arranca el script,
el script fallando en voz alta con binario inexistente (exit 2, sin `env.sh`), el YAML parseado, la clave
de cache idéntica a la del job `test`, y los jobs nuevos sin `env:` a nivel de job. Eso no reemplaza una
revisión de terceros: es lo que hay.

**Qué desbloquearía la revisión:** una entrada `review-risk` en `~/.pi/gentle-ai/models.json` (con
`model` y `thinking`) más un reinicio de Pi, porque el routing se materializa al arrancar. Después: STATUS
fresco sobre el lineage y el binding reofrecido.

**L10 — El job `e2e` corrió de verdad en el runner (2026-12-06).**

Run `47692304119` sobre `1bca6c6`. Resultado de los cinco jobs: `test (default)` ✅, `test (con-zim)` ✅,
`docker` ✅, **`e2e` ✅**, `e2e-catalogo` **skipped** (así está diseñado: sólo `schedule` o
`workflow_dispatch`).

Lo que el log del job `e2e` demuestra, y que `L8` había dejado como «sólo puede decirlo el runner»:

| Comprobación | Observado |
|---|---|
| Montaje del `APP_ROOT` | `static/` y `modulos/` enlazados; `frontend/` omitido porque `dashboard/out` no existe en el checkout — el script lo maneja sin fallar |
| Puerto | eligió `127.0.0.1:8080` por estar libre |
| Secretos efímeros | `JWT_SECRET` 64 caracteres, `ADMIN_INITIAL_PASSWORD` 32, generados en el runner |
| Arranque | `health → 200` con espera acotada |
| Pruebas | **`46 passed (27.2s)`** |
| `npm ci` + Playwright en Ubuntu | funcionaron |
| Servidor vivo entre pasos | sí: lo levantó un paso y lo consumió el siguiente |

**Un verde de job no prueba nada por sí solo; esto sí:** el conteo es 46, exactamente el subconjunto
diseñado, y no cero. Un job que no ejecuta pruebas también sale verde, y este repositorio ya pagó ese
error una vez con el job `docker`.

**Lo que sigue sin ejecutarse nunca:** `e2e-catalogo` (sus 61 tests sólo corren por schedule semanal o a
pedido; el `skipped` es correcto y no es evidencia de que funcione), y la subida del artefacto de
Playwright, que sólo se dispara `if: failure()` y por tanto no se ejerció. La clave de cache de cargo
coincide con la del job `test`, pero que *enganche* no lo medí: se infiere de la clave, no del tiempo.

**L11 — T7: el bucle de revisión se cerró en dos vueltas (2026-12-06).**

La revisión nativa de `5609353` (lineage `review-0538c74a8dc7d45c`, **aprobada**) dejó cinco hallazgos
informativos; T7 los corrige. La revisión de `17be16b` (lineage `review-79b570de13326071`, **aprobada**)
dejó dos más, que resultaron ser el mismo defecto y se cerraron en `62b9c2b`. Revisores
`deepseek/deepseek-flash` vía `pi_host_relay`, dos corridas por vuelta (170-230 s cada una).

| Hallazgo | Corrección | Verificación observada |
|---|---|---|
| `env.sh` sin escapar (R3-003/R4-001) | `cita_env` aplica la secuencia POSIX `'\''`; se escapa en vez de rechazar porque el producto sólo exige longitud (`config.rs:30`) | Con `clave'; echo INYECTADO; echo 'x`: el script viejo imprime **INYECTADO** y sale 0; el nuevo deja el valor exacto y **no ejecuta nada** |
| `trap` sin techo (R3-002) | SIGTERM → `E2E_APAGADO_PLAZO` (5 s) → SIGKILL → `wait` que sólo recolecta | Servidor que ignora SIGTERM: antes **colgaba** (`timeout 20` → 124), ahora **exit 1 en 4 s** |
| Test con retardos fijos (R3-001/R4-002) | Compuerta liberada **después** de elegir B, y espera observable de que el navegador terminó de leer el cuerpo; cero tiempos fijos en el camino crítico | RED contra el binario sin guarda: la tabla muestra `ALUMNO-DE-A` con B elegido. **Repetido con 6 busy-loops en 2 núcleos: falla igual** |
| Instrumentación sólo al cumplirse (R3-001/R4-001 de la 2.ª vuelta) | `62b9c2b`: se anota la URL cuando la lectura termina, se cumpla o falle | `--repeat-each=3`: **9 passed (12.6 s)**, la rama de error en ~0,8 s por corrida, sin colgarse |

**Lectura honesta del bucle:** cada corrección generó hallazgos nuevos sobre el arreglo. Se cortó acá
porque el residuo era instrumentación de test, no comportamiento del producto, y ya estaba pineado. Un
tercer ciclo sobre la misma superficie sería ceremonia, no rigor.

**Deuda que queda anotada de esta vuelta:** `diagnostico()` de `arrancar-servidor.sh` dice «sigue vivo,
pero no respondió `/health`» en la rama de `/api/modulos` aunque el proceso esté vivo y `/health` haya
respondido. Es texto previo, ajeno a los tres hallazgos, y no se tocó.

**Cobertura de la prueba — límite declarado:** el CI **no ejecuta la suite e2e**. `ci.yml` no tiene
`node`, `npm` ni Playwright: corre `cargo` y los jobs de Docker, y nada más. La prueba de esta unidad, y
las otras diecisiete de `tests/e2e/`, sólo corren cuando alguien las corre a mano. Consecuencia honesta:
el defecto está corregido y pineado, pero **el pin no es automático**; una regresión futura de esta carrera
no la detecta el pipeline. Llevar `tests/e2e` a CI es un cambio de pipeline (item de riesgo 5) y va como
decisión aparte, no colado en el cierre de v1.
