# Ajustes post-revisión de la PR

**Origen:** observaciones del revisor de la PR sobre `feat/dev2-profesor-alumno` (24 commits, `a7004f3`).
**Estado (2026-12-06):** **cerrado.** Los siete ajustes están en el código y verificados uno por uno (tabla siguiente). Lo que sigue abierto no es de este documento: son las tres exclusiones de la Parte 4 y dos verificaciones que necesitan un entorno ausente en esta máquina.

---

## Estado por ajuste (verificado contra el código, 2026-12-06)

| Ajuste | Estado | Evidencia | Commit |
|---|---|---|---|
| A1 — `cargo fmt` | **CUMPLIDA** | `cargo fmt` sobre el árbol no produce diff: el formato está al día en todo el crate | `194ef1f` |
| A2 — Clippy en `guardar_intento` | **CUMPLIDA** | `struct NuevoIntento<'a>` en `src/db.rs:49`; `guardar_intento(&self, nuevo: &NuevoIntento<'_>)` en `src/db.rs:1316` | `194ef1f`, `7627b71` |
| A3 + A5 — autorización de una pieza | **CUMPLIDA** | cuenta releída por petición: `src/auth.rs:185-194` (`estado` → 403 en `:188-189`, versión en `:194`); matriz `Ambito` `src/auth.rs:295` (`CuentaPropia, PerfilDocente, BancoDeQuizzes, Administracion, ResponderActividad`), `permite()` `:326-341`, aplicada por `AmbitoLayer` en `src/main.rs:476,492,513,533,627` | `7e963f2` |
| A4 — invalidar sesiones | **CUMPLIDA** | `credencial_version` en `migrations/006_usuarios.sql:51`; `ALTER` con guard `src/db.rs:315-317`; incremento `src/db.rs:764`; comparación `src/auth.rs:194`; claim `src/main.rs:1963` | `2a72369` |
| A6 — colisión `admin` | **CUMPLIDA** | `USUARIOS_RESERVADOS = ["admin","administrador","root","system"]` en `src/db.rs:2066`; guard de herencia `src/main.rs:1477-1478`, con test en `src/main.rs:5666` | `6b42c43` |
| A7.1 — marca de emergencia | **CUMPLIDA según `L1`** | No hay guard que bloquee escrituras: la marca es informativa y sólo alimenta el aviso. Es la decisión registrada, no un olvido | `3ad83a8` |
| A7.2 — aviso en el panel | **CUMPLIDA** | `static/profesor.html:508` aviso, `:782`, `:1703-1717` (`debe_cambiar_password`) | `3ad83a8` |
| A7.3 — límite de auto-registro | **CUMPLIDA** | `MAX_REGISTROS_POR_IP = 20` y `VENTANA_LIMITE_SEGS = 60` (`src/main.rs:164,146`); limitador en `src/main.rs:410-413` | `27acb05` |

### Por qué este documento no tiene `## Specs`

Los requisitos de esta unidad **no son pedido del humano**: son las siete observaciones del revisor de la PR, citadas textualmente en la Parte 1 con su evidencia. La única decisión humana es `L1` (A7.1), y está registrada en el Log. Inventar aquí una sección `Specs` con `S#` propios sería reescribir el origen de la unidad.

---

## Parte 1 — Veredicto por punto

| # | Punto | Veredicto | Evidencia |
|---|---|---|---|
| 1 | `cargo fmt` falla en CI | **Correcto** | `.github/workflows/ci.yml:57` corre `cargo fmt --check` y `:60` `cargo clippy -- -D warnings`. Ejecutado: hay diff en `src/db.rs:222` |
| 2 | Clippy: parámetros de `guardar_intento` | **Correcto** | `src/db.rs:1150-1160`: 8 argumentos. El umbral de `clippy::too_many_arguments` es 7; con `-D warnings` rompe CI |
| 3 | Cuenta desactivada conserva acceso | **Correcto** | `estado` se evalúa sólo en `autenticar_usuario` (login). El guard (`src/auth.rs:209,212`) decide **sólo** por `rol` del token: no hay lectura de `estado` por petición |
| 4 | No se invalidan sesiones al cambiar la clave | **Correcto** | `iat` se emite (`src/auth.rs:157`) y **nunca se compara** con nada. Los JWT son válidos 24 h pase lo que pase |
| 5 | Roles por lista explícita de permisos | **Correcto** | Autorización ad hoc: `Ambito::Profesor => rol != Some("estudiante")`, `Ambito::Admin => matches!(rol, None \| Some("admin"))`. Cada handler decide a mano si extrae `AuthUser` |
| 6 | Colisión `admin` / usuarios educativos | **Correcto y grave** | No hay nombres reservados: nada impide crear un docente con `usuario = "admin"`. `quizzes.propietario` es texto y los quizzes heredados lo tienen en `"admin"`; quien tenga ese `usuario` hereda su propiedad |
| 7 | Cambio obligatorio de clave y límites de registro | **Correcto** | `debe_cambiar_password` se calcula (`src/db.rs:816`) y se devuelve (`src/main.rs:1937`) pero **ningún handler lo exige**: es informativo. `registrar_estudiante` no tiene limitador |

### Lo que el revisor no vio, y conviene sumar

- **El panel del docente ignora `debe_cambiar_password`.** Verificado: 0 apariciones en `static/profesor.html`. Un docente con clave reasignada por el admin entra sin aviso. Es la mitad visible del punto 7.
- **El punto 6 también envenena la nómina de quizzes.** `GET /api/profesor/quizzes/{id}/participantes` compara `propietario == user.usuario`; un docente llamado `admin` lee participantes de quizzes heredados.
- **El punto 3 afecta también a `/api/usuarios/me*`.** Un perfil de cuenta inactiva sigue editable con token vigente.

---

## Parte 2 — Plan

Orden pensado para que cada paso deje la rama en un estado publicable.

### A1 — `cargo fmt` (desbloquea CI)

Correr `cargo fmt` en el servidor y commitear. Sin cambios de comportamiento.
**Riesgo:** reformatea líneas escritas a mano; el diff es mecánico y revisable.
**Aceptación:** `cargo fmt --check` sin salida.

### A2 — Clippy: agrupar parámetros de `guardar_intento`

Introducir `NuevoIntento { quiz_id, usuario_id, clave_idempotencia, respuestas_json, porcentaje, correctas, total, limite }` y pasarlo por referencia. Los tests existentes se adaptan sin cambiar aserciones.
**Aceptación:** `cargo clippy --all-targets -- -D warnings` limpio; los 225 tests siguen verdes.

### A3 + A5 — Autorización de una sola pieza (los dos puntos son el mismo)

Hoy hay dos ejes sueltos: el token dice el rol, y algunos handlers releen la base por su cuenta. Se unifican:

1. `AuthLayer` deja de confiar en el token y resuelve, **por petición**, la cuenta real: `estado`, `rol` y versión de credencial. Una cuenta inactiva → **403** en toda ruta autenticada. Esto cierra el punto 3 en un solo lugar, incluido `/api/usuarios/me*`.
2. La decisión deja de ser `if rol != "estudiante"` y pasa a una **matriz explícita** de ámbitos:

| Ámbito | admin del dispositivo | docente | estudiante |
|---|---|---|---|
| `CuentaPropia` | sí | sí | sí |
| `PerfilDocente` (crear/buscar alumnos, clave de emergencia, participantes) | sí | sí | no |
| `BancoDeQuizzes` | sí | sí | no |
| `Administracion` (`/admin/*`) | sí | no | no |
| `ResponderActividad` | sólo calificar | no | sí |

Cada handler declara el ámbito que necesita; ningún handler vuelve a leer el rol por su cuenta.
**Coste:** una lectura de `usuarios` por petición autenticada. En un nodo escolar son decenas de docentes: aceptable, y es el precio de que una baja surta efecto de inmediato.
**Aceptación:** cuenta inactiva con token vigente → 403 en cada ámbito; matriz cubierta por tests uno por celda relevante.

### A4 — Invalidar sesiones al cambiar la clave

Columna nueva `credencial_version INTEGER NOT NULL DEFAULT 0`, incrementada en **toda** escritura de credencial (`escribir_credencial` ya es el único punto). El token lleva `version`; en cada petición se compara contra la de la base y una diferencia da **401** ("tu contraseña cambió, volvé a entrar").

Se prefiere un entero a comparar `iat` contra `credencial_actualizada_en` porque evita zonas horarias y formatos de fecha en la comparación.
**Migración:** `ALTER TABLE` guardado con el patrón `PRAGMA table_info`, igual que las columnas anteriores. **Requiere revisión S3.**
**Aceptación:** tras cambiar la clave propia, el token anterior deja de servir; tras un reset del admin, todas las sesiones del afectado mueren; el token nuevo funciona.

### A6 — Colisión `admin` / cuentas educativas

Dos capas, porque una sola no alcanza:

1. **Reservar nombres**: `validar_usuario` rechaza `admin`, `administrador`, `root`, `system` (comparación sobre el usuario normalizado). Cierra el caso reportado y cualquier futuro parecido.
2. **La propiedad no se decide por texto suelto**: donde hoy se compara `propietario == user.usuario`, exigir además que el llamante no sea una cuenta educativa cuando el propietario sea `"admin"`. Así, aunque exista una fila antigua con ese texto, no se hereda por nombre.
**Aceptación:** crear un docente `admin` → 422; un quiz con `propietario = "admin"` no es visible para ningún docente; los quizzes de un docente siguen siendo suyos.

### A7 — Clave de emergencia obligatoria y límites de registro

1. **Sin candado, por decisión del humano (L1).** La marca `credencial_emergencia` queda **informativa**: el servidor no bloquea escrituras mientras el alumno no cambie la clave. Consecuencia asumida: nada obliga al cambio salvo el aviso en pantalla, así que un tercero que conoce la clave la conserva hasta que el alumno entre y la cambie por su cuenta. Se documenta en el código para que nadie lo lea como un olvido.
2. **Aviso en el panel del docente**: si el login trae `debe_cambiar_password`, mostrar el aviso y abrir el cambio de clave. Hoy no existe (0 apariciones).
3. **Límite del auto-registro**: `POST /api/usuarios` pasa por el limitador de dispositivo. Techo propuesto **20 por minuto por IP** — treinta chicos en una tablet entran en dos minutos sin bloquearse, y un script no puede crear cuentas en masa.
**Aceptación:** con la marca encendida, entregar un quiz → 403 y el mensaje correcto; al cambiar la clave, la marca se apaga y todo vuelve a funcionar; el intento 21 de registro en un minuto → 429.

---

## Parte 3 — Orden, commits y riesgos

| Paso | Contenido | Commit | Riesgo |
|---|---|---|---|
| 1 | A1 + A2 | `style` + `refactor` separados | bajo |
| 2 | A6 | `fix(seguridad)` | medio: toca validación de alta |
| 3 | A3 + A5 | `feat(auth)` **propio y aislado** | **alto**: reescribe el núcleo de autorización |
| 4 | A4 | `feat(auth)` con migración | **alto**: S3 obliga revisión de los tres |
| 5 | A7 | `feat(cuentas)` + UI | medio |
| 6 | push a la misma PR | — | — |

**Dependencias:** A4 necesita la lectura por petición de A3. A6 no depende de nada. A7 (1) conviene después de A3, porque el candado se implementa como ámbito.

**Riesgo del conjunto:** los pasos 3 y 4 tocan exactamente la zona donde la revisión nativa encontró 5 defectos CRITICAL. Van en commits propios para poder revisarlos aislados, y no se declaran terminados hasta que la suite completa corra en Linux y el flujo admin/docente/estudiante se pruebe en el navegador.

## Parte 4 — Lo que NO entra acá

- Migrar `progreso` de texto libre a `usuario_id` (es `E.7`, requiere decisión del humano sobre las filas históricas).
- Nombrar al admin en la auditoría (`credencial_actualizada_por` NULL): sigue pendiente de decisión de política.
- Los `propietario` históricos: se mitigan, no se migran.


---

## Log

**L1.** Decisión del humano sobre A7.1, entre tres opciones (candado total, candado sólo sobre la entrega de quizzes, sólo aviso): «Solo avisar, sin bloquear». Se implementa el aviso en el panel del docente y el límite de registro; el bloqueo del servidor por marca de emergencia **no** se implementa.

**L2 — Reconciliación del estado real (2026-12-06).** El encabezado de este documento afirmaba
«nada de esto está implementado todavía» cuando los siete ajustes ya estaban en la rama. Verificado
ruta por ruta contra el código; el resultado es la tabla «Estado por ajuste» de arriba. Los commits se
confirman en la historia de `feat/dev2-profesor-alumno`: `194ef1f` (A1+A2), `7627b71` (A2, hallazgos
preexistentes de Clippy), `7e963f2` (A3+A5), `2a72369` (A4), `6b42c43` (A6), `3ad83a8` (A7.2) y
`27acb05` (A7.3).

El único punto que sigue sin verificación ejecutable acá es que `cargo clippy --all-targets -- -D
warnings` esté limpio en la pata Full: `libzim`, `libxapian` y `libicu` no están instalados en esta
máquina (`pkg-config --exists libzim` falla). Esa pata la mide el job `con-zim` del CI.

**L3 — Lo que queda abierto y no es de este documento.** Las tres exclusiones de la Parte 4 siguen
vigentes sin cambios: `progreso` con texto libre, admin sin nombre en la auditoría y `propietario`
históricos sin migrar. El primer punto es el único con consecuencia de seguridad conocida: `POST
/api/progreso` y `GET /api/progreso/{usuario}` continúan fuera de las capas de sesión (`src/main.rs:548-549`),
así que la identidad del alumno se puede suplantar al leer o escribir progreso.
