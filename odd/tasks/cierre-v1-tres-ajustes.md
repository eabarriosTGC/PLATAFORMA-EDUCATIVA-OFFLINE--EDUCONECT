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

**Cobertura de la prueba — límite declarado:** el CI **no ejecuta la suite e2e**. `ci.yml` no tiene
`node`, `npm` ni Playwright: corre `cargo` y los jobs de Docker, y nada más. La prueba de esta unidad, y
las otras diecisiete de `tests/e2e/`, sólo corren cuando alguien las corre a mano. Consecuencia honesta:
el defecto está corregido y pineado, pero **el pin no es automático**; una regresión futura de esta carrera
no la detecta el pipeline. Llevar `tests/e2e` a CI es un cambio de pipeline (item de riesgo 5) y va como
decisión aparte, no colado en el cierre de v1.
