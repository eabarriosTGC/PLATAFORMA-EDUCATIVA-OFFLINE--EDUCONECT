# Estado del trabajo ODD

Corte: **2026-12-06**, rama `feat/dev2-profesor-alumno`.
Fuente de verdad: el código de esta rama, verificado tarea por tarea. Los documentos de `tasks/` tenían
encabezados y tablas desactualizados; se reconciliaron todos y cada uno registra la evidencia en su Log.

## Por feature

| Documento | Estado | Abierto |
|---|---|---|
| `tasks/usuarios-roles-y-alta.md` | **CERRADA** — 225/225 (73 lib + 136 bin + 13 arranque + 3 integración) | Fuera de la unidad: revisión de los tres que exige `S3` sobre `src/models.rs` y migraciones; cierre formal de los tres tramos sin aprobación nativa (`L12`) |
| `tasks/ajustes-post-revision.md` | **CERRADA** — A1–A7 en el código y verificados | Parte 4: `progreso` con texto libre, admin sin nombre en la auditoría, `propietario` históricos |
| `tasks/cierre-v1-tres-ajustes.md` | **T1–T7 CUMPLIDAS** — CI verde en `default`, `con-zim` y `docker`; e2e en el pipeline; dos revisiones nativas aprobadas | Primera corrida real de `e2e-catalogo` (sólo schedule o dispatch) |
| `tasks/fase0-estabilizacion.md` | **PARCIAL** — 6 cumplidas, 2 parciales, 2 abiertas | T5 y T6 abiertas; T2 y T8 parciales |
| `tasks/d05-perfiles-docker.md` | **PARCIAL** — D-05a, D-05b y D-05c entregadas | T4, T5 y T6 (contrato de capacidades sin implementar) |

## Lo que está abierto, por consecuencia

### Efecto visible en el producto

1. **T5 de `fase0` — el visor de cursos apunta a una ruta que no existe.** `static/js/curso-viewer.js`
   llama `/api/cursos/{id}/archivo` en cinco lugares; esa ruta no está en el router. Hoy es **404**. Antes
   de implementarla hay que decidir el contrato: las semillas declaran la ubicación como
   `/contenido/*.pdf`, que tampoco es una ruta servida.
2. **T6 de `fase0` — el catálogo de módulos no coincide con el disco.** 16 de las 37 filas de
   `seeds/002_modulos.sql` apuntan a directorios inexistentes, y hay ~34 directorios servibles sin fila.
3. **T4/T5 de `d05` — no existe `/api/capacidades`.** El contrato
   `docs/equipo/contratos/api-capacidades-v1.md` describe una API que todavía no se implementó, y ningún
   frontend consume capacidades. La degradación de ZIM funciona (503 explícito), pero se descubre llamando
   a la ruta, no consultándola.

### Riesgo de seguridad conocido

4. **`POST /api/progreso` y `GET /api/progreso/{usuario}` están fuera de las capas de sesión**
   (`src/main.rs:548-549`) y `progreso.usuario` es texto libre: la identidad del alumno se puede
   suplantar leyendo o escribiendo progreso. La migración a `usuario_id` es `E.7` y está diferida por
   decisión, no por olvido.

### Decisión humana pendiente

5. **`T10` de `fase0` borró tres acepciones wayuu legítimas** (`mochila`, `atüjaa`, `a'yatawaa`) al
   conservar el `id` mínimo. La alternativa que las preserva —índice único de cuatro columnas— está
   propuesta y **no aplicada**, porque cambia la identidad de fila fijada en `L6`. Es pérdida de datos
   ya ocurrida en bases existentes; no se revierte sin esa decisión.

### Verificación que necesita otro entorno

6. **Validación del panel con login real** (T4 de `cierre-v1`): la carrera de respuestas fuera de orden
ya está cerrada y pineada con e2e, pero el flujo completo —login de docente contra la base y consulta de
resultados reales— no se corrió (`E2E_ADMIN_PASSWORD`).
7. **Arranque nativo en Windows** (T8 de `fase0`): sólo hay evidencia bajo Wine y la VM es RDP sin WinRM.

### Cobertura que no se ejecuta sola

8. **El catálogo de módulos corre sólo por semana.** `module-catalog` son 61 de los 107 tests e2e y
   6,4 min: el 79 % del tiempo de la suite. Corre por `schedule` (lunes 06:00 UTC) y por
   `workflow_dispatch`, no en cada PR. Los otros 46 tests sí corren en PR y push.
9. **El arranque del servidor para e2e no tiene control negativo versionado.** Sus tres salidas (0/1/2)
   se probaron a mano, pero no hay `tests/e2e/autoprueba-arrancar-servidor.sh` como los
   `tests/docker/autoprueba-*.sh`. Una sonda sin control negativo no deja probado que pueda fallar.

### Estado de la revisión nativa

10. **`4075b09` y `1bca6c6` se publicaron sin revisión nativa.** El bloqueo original fue
    `reviewer-config-invalid` (faltaba el modelo de `review-risk`); en ese momento el humano desactivó RDD
    en el clon para poder entregar. **RDD volvió a estar `on`** cuando se asignaron y materializaron los
    modelos de revisor, y desde entonces hay dos revisiones aprobadas y con autoridad quemada:
    `review-0538c74a8dc7d45c` sobre `5609353` y `review-79b570de13326071` sobre `17be16b`. `62b9c2b` fue
    evaluado con `reviewDue: false` (instrumentación de test). Detalle en `L9` y `L11` de
    `tasks/cierre-v1-tres-ajustes.md`.
11. **El target de rama entera se declara explícitamente NO revisado (2026-12-06).** El harness lo
    vuelve a ofrecer con otro hash cada vez que entra un commit, porque lo calcula como diff acumulado
    desde `28584049` (49 commits, ~16.500 líneas, 47 paths). No es un candidato de revisión: la
    disciplina pide unidad de trabajo o slice de PR, y las dos últimas lo fueron. Lanzarlo por lente
    terminaría casi con certeza en `lens_context_budget_exceeded`, que es terminal. El histórico anterior
    a esos slices ya tuvo su propia revisión aprobada en su momento (`review-19a5d368bd3ffd6b`, ver
    `L12` de `tasks/usuarios-roles-y-alta.md`). Decisión del humano: dejarlo declarado, sin invocar.
