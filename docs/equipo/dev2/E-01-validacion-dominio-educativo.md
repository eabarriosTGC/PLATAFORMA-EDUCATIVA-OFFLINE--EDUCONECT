# E-01 — Validación del dominio educativo contra los flujos reales

**Unidad:** E-01 (DEV2 — flujos profesor–alumno, dominio educativo, accesibilidad).
**Naturaleza:** diseño, no implementación. No se escribe código de producto en esta unidad.
**Línea base de los `archivo:línea`:** `educonect-baseline-v1` (`2858404`).
**Regla aplicada:** donde esta página y el código discrepan, manda el código.

---

## 0. Advertencia previa: los insumos de esta unidad no estaban en la rama

Este documento se escribió con tres hallazgos documentales que condicionan todo lo que sigue.

**0.1 — Los documentos del contrato no estaban en `feat/dev2-profesor-alumno`.** `docs/equipo/` existía
sólo como archivo sin trackear, y `docs/equipo/contratos/modelo-educativo.md`,
`docs/equipo/agenda-decisiones-conjuntas.md`, `docs/equipo/onboarding/dev1-firebase.md`,
`docs/equipo/licencias/inventario-decisiones.md` y `odd/tasks/fase1-baseline-onboarding.md` no estaban
en disco. Viven únicamente en `origin/docs/pr-b-equipo-contratos` (commit `7991355`, sin mergear). Fueron
materializados sin commit para poder escribir esto; si esa rama cambia, este documento queda desfasado.

**0.2 — `evidencias/` no existe en ninguna rama ni en el historial de git.** `modelo-educativo.md:33`
declara como base `evidencias/RD-02A/MODELO-DOMINIO.md` y `PROPUESTA-ESQUEMA.md`; §3.3, §3.4 y §3.5
remiten a ese archivo, y el onboarding (§7) lo cita para aula/grupo/membresía (§3.8–3.11) y ledger de
intentos (§3.16). **Ninguno de esos archivos está en el repositorio.** `git log --all -- evidencias` no
devuelve un solo commit.

Consecuencia directa: **G0 no puede evaluarse**. El gate G0 exige aprobación de `MODELO-DOMINIO`,
`IDENTIDAD-Y-PERMISOS` y `PROPUESTA-ESQUEMA` (`modelo-educativo.md:153-160`), y los tres son justamente
los archivos ausentes. Y `modelo-educativo.md:158` es explícito: «Ninguna unidad de esquema debe empezar
sin G0 y G1». Sin esos tres documentos, este E-01 puede validar los flujos, pero no puede cerrar el
modelo.

**0.3 — E-01 figura en dos lugares incompatibles de la agenda.** `agenda-decisiones-conjuntas.md:166`
la ubica aguas abajo de G3 (contenido); `:172` la lista entre «lo que puede empezar ya, sin ninguna
decisión previa». La reconciliación que da la propia agenda es «es propuesta, no implementación». Este
documento se apoya en esa lectura: **E-01 se escribe hoy, pero no desbloquea E.1, E.2, E.4 ni E.8**
hasta que pasen G1 → G0 → G2 → G3.

---

## 1. Recorrido real del docente

Todo lo que sigue es lo que el código **permite**, no lo que la documentación promete.

### 1.1 Entrada y sesión

| Paso | Qué pasa | Evidencia |
|---|---|---|
| Llega al panel | `/profesor/` sirve `static/profesor.html` | `main.rs:444`; `main.rs:981-988` |
| Formulario de login | Campo `usuario` **precargado con `"admin"`** | `profesor.html:433-450`, `:439` |
| Envía | `POST /admin/login` con `{usuario,password}` | `profesor.html:587-600`; `main.rs:1405-1444` |
| Límite | 5 intentos/minuto por IP | `main.rs:1410-1415` |
| Credencial | **Una sola fila** en `admin_usuarios`, sembrada desde `ADMIN_INITIAL_PASSWORD` | `db.rs:318-346`; `migrations/002_auth.sql:4-9` |
| Token | `sessionStorage`: `educonect_profesor_token` + `educonect_profesor_usuario` | `profesor.html:605-606` |
| Vida | 24 h, leeway 60 s | `auth.rs:141-143` |
| Arranque | El panel **confía en el token guardado sin validarlo**; el primer 401 lo manda al login | `profesor.html:997-999`, `:695-698` |
| Logout | Borra sólo esas 2 claves | `profesor.html:565-573`, `:615` |

Lo que el docente **cree** que tiene y no tiene: un usuario y una contraseña propios. En realidad hay una
cuenta de administrador del dispositivo, compartida, y el badge «Docente» (`profesor.html:459`) es
cosmético.

### 1.2 Pestaña «Dashboard»

`GET /api/profesor/reporte` (`profesor.html:747`) alimenta cuatro tarjetas y una tabla de rendimiento por
curso (`profesor.html:470-481`, `:788`). Todos los números salen de `progreso` (`db.rs:901-960`).

### 1.3 Pestaña «Estudiantes» — la nómina

`GET /api/profesor/estudiantes` (`profesor.html:797`) → tabla (`profesor.html:814`) con **cuatro
columnas**: Nombre · Cursos Iniciados · Promedio · Última Actividad

```sql
SELECT usuario, COUNT(curso_id), ROUND(AVG(porcentaje),1), MAX(ultima_vez)
FROM progreso GROUP BY usuario
```
(`db.rs:818-839`)

Tres consecuencias, cada una verificable:

1. **La fila ES la fila de `progreso`.** Un alumno que nunca escribió progreso **no existe** para el
   docente. No es un bug de la vista: no hay otra fuente.
2. **«Nombre» es el texto libre que tipeó el alumno** (`state.js:3`). No hay tabla de usuarios donde
   contrastarlo. «Juan», «juan» y «juan perez» son tres alumnos.
3. **Un progreso de 0 % crea un alumno fantasma con «Atención».** El botón «Iniciar» del dashboard Next
   escribe 0 % sin abrir el curso (`cursos-view.tsx:12-21`); la nómina lo marca con la clase `risk-row`
   (`profesor.html:823`) y el badge «Atención» (`:826`) por debajo de 40, el mismo umbral del filtro de
   estado (`:841-846`).

**No hay filtro de aula, grupo, institución ni nodo.** La consulta no tiene `WHERE`: el docente ve todas
las filas de progreso del dispositivo.

### 1.4 Ver un alumno concreto

Clic en la fila → `abrirDetalle(usuario)` (`profesor.html:833`, `:855`) → `GET
/api/profesor/progreso/{usuario}` (`db.rs:864-884`) → por curso: barra, %, fecha, ordenado por porcentaje
descendente (`profesor.html:875-897`).

**Lo que NO muestra, porque no existe en el esquema:** resultados de quizzes, avance por módulo, tiempo en
tarea, respuestas por pregunta, historial de sesiones, aula o grupo, dispositivo. El esquema de progreso es
`(usuario, curso_id, porcentaje, ultima_vez)` con `UNIQUE(usuario, curso_id)`
(`migrations/001_init.sql:14-24`).

> El docente pide «ver a un alumno concreto» el primer día. Lo que obtiene es un porcentaje por curso
> escrito por el propio alumno.

### 1.5 Pestaña «Progreso General» y exportación

`GET /api/profesor/progreso` (`profesor.html:926`) → columnas Estudiante · Curso · Avance · Estado · Última
Actividad (`profesor.html:961`), una fila por `(usuario,curso)` (`db.rs:841-862`). Los filtros se construyen
con los valores de las propias filas (`profesor.html:934-948`): no hay catálogo de aulas ni de alumnos.

CSV: botón en `profesor.html:478` → `GET /api/profesor/exportar` (`:984-995`). Columnas exactas
`usuario,curso,porcentaje,ultima_vez` (`db.rs:888-897`). Sin datos: sólo cabecera.

**Defecto encontrado (no es de esta unidad, se reporta):** `db.rs:951-955` documenta que se neutralizan los
prefijos `=`, `+`, `-`, `@` para evitar inyección de fórmulas en planillas; `db.rs:956-962` sólo escapa
coma, comilla y salto de línea. **El nombre lo tipea el alumno** y termina en un CSV que el docente abre en
Excel. No está implementado lo que el comentario promete.

### 1.6 Autoría de cuestionarios

`/profesor/quizzes/` reutiliza el mismo token (`profesor-quizzes.js:3`; distinto `sessionStorage` que el
panel, y con `clear()` total en 401, `:4`). Listar/crear/editar/borrar/publicar/duplicar/importar contra
`/api/profesor/quizzes*` (`profesor-quizzes.js:16-27`).

- El banco está **particionado por `propietario` tomado del JWT** (`quiz.rs:397-419`), y el único
  propietario posible es `admin`: **todos los docentes comparten un solo banco**.
- «Importar» es alias de «crear» (`main.rs:1064-1067`).
- «Exportar» vuelca el editor **sin guardar** (`profesor-quizzes.js:24`, `payload()` en `:15`).
- Validación de servidor: `quiz::validar` (`quiz.rs:188-314`) — título 1-160, 1-100 preguntas, tema 1-80,
  tipo en lista, tiempo 5-300, opciones ≥2 no vacías ni repetidas, índices en rango, `order` ≥2 ítems,
  `fill` con respuesta, numérica con `min≤max` y tolerancia ≥0.
- Cada pregunta vale lo mismo (`quiz.rs:126-160`). No hay peso por pregunta.
- **Nada liga un quiz a un curso, a un aula ni a un alumno.** Publicado = visible para todos
  (`quiz.rs:362-384`).

### 1.7 Controles que son fachada

| Control | Realidad | Evidencia |
|---|---|---|
| Badge «Docente» | La única cuenta es `admin` | `profesor.html:459` |
| «Gestionar Cursos» (Next) | Cambia a la vista de cursos del **alumno** | `profesores-view.tsx:265` |
| «Progreso de Estudiantes» (Next) | Igual: vista de progreso del alumno | `profesores-view.tsx:281` |
| Tarjeta «Estudiantes» (Next) | Guion fijo, no consulta | `profesores-view.tsx:243` |
| «Biblioteca Digital», «Módulos» | Abren páginas públicas | `profesores-view.tsx:301`, `:315` |

### 1.8 Dos paneles docentes que no coinciden

El panel vanilla cuenta estudiantes distintos y promedio desde `progreso` (`db.rs:901-960`). El panel Next
consulta `GET /admin/estadisticas` y cuenta **cursos** y `total_registros_progreso`
(`profesores-view.tsx:42`; `main.rs:1474-1495`). Dos definiciones distintas de «curso» y de «estudiante» en
el mismo producto. Además usan tokens distintos: `educonect_profesor_token` en `sessionStorage`
(`profesor.html:605`) contra `educonect_admin_token` en `localStorage` (`profesores-view.tsx:69`) — un
docente logueado en Next debe loguearse otra vez en `/profesor/quizzes/`.

### 1.9 Dónde el docente necesita lo que el sistema no tiene

| Necesidad | Estado en código |
|---|---|
| Identidad propia y roles | No hay `usuarios` ni roles; «Profesor = admin» |
| «Mi aula» | No hay `aulas`, `grupos` ni membresía |
| Ver a un alumno concreto con evidencias | Sólo `%` por curso escrito por el alumno |
| Resultados de quiz | **No se persisten en ningún lado** |
| Asignar tarea a un grupo con excepciones | No hay asignaciones; publicar es global |
| Separar su banco de quizzes | `propietario` único = `admin` |

---

## 2. Recorrido real del alumno

### 2.1 Identidad

**Vanilla:** al cargar, `usuario = localStorage['educonect_estudiante'] || ''` (`state.js:3`). Si está
vacío, se abre un modal «¿Quién está aprendiendo?» (`dashboard.html:350-363`, `dashboard.js:170-213`) cuya
única validación es longitud ≥2 tras colapsar espacios (`dashboard.js:192-196`). Se guarda en
`localStorage` (`:199`). Se puede renombrar desde el encabezado (`dashboard.html:194-197`), y al hacerlo se
vuelve a pedir el progreso de ese nombre (`dashboard.js:202-209`).

**Next:** no se pregunta nada. `usuario` es el literal `"estudiante"` (`app-state.tsx:64`), el encabezado
imprime «Estudiante» (`app/page.tsx:57`; `header.tsx:17`) y la vista de progreso muestra
`Estudiante: estudiante` (`progreso-view.tsx:52-54`). **Todas las escrituras del dashboard Next caen bajo el
mismo nombre compartido.**

### 2.2 Abrir un curso

| Superficie | Qué hace | Evidencia |
|---|---|---|
| Vanilla, curso normal | Abre el PDF en iframe y contrasta con la clave local `curso-progreso-<id>` y con el progreso del servidor | `dashboard.js:371-378`; `curso-viewer.js:97`, `:205`; clave local `:19-21`; contraste con servidor `:118-127` |
| Vanilla, curso tipo `XX-999` | **Navega fuera** a `/modulos/<id>/` y no escribe nada | `curso-viewer.js:53-89` |
| Vanilla, cerrar | Guarda `{page, porcentaje, timestamp}` local y `POST /api/progreso` si `pct>0` | `curso-viewer.js:139-147` |
| Vanilla, «Marcar completado» | Escribe 100 | `curso-viewer.js:154-165` |
| Next, «Iniciar» | `saveProgreso(usuario, cursoId, 0)` + `alert()`; **nunca abre el curso** | `cursos-view.tsx:12-21`, `:94-103` |

**Defecto encontrado:** `totalPages` se asigna **una sola vez** en todo el archivo, con el valor `1`
(`curso-viewer.js:10`), y nada lo actualiza después. El porcentaje se calcula como `page/totalPages`
(`:140`), así que con `totalPages = 1` **cerrar el curso en cualquier página publica 100 %**. «Marcar
completado» fuerza 100 de todos modos (`:154-165`).

### 2.3 Hacer un quiz

Catálogo de publicados (`quiz.rs:362-384`) → abrir (`GET /api/quizzes/{id}/jugar`, payload sin soluciones,
`quiz.rs:104-124`) → enviar (`POST /api/quizzes/{id}/responder`) → el servidor **califica y devuelve**, sin
escribir nada (`main.rs:1020-1031`) → la UI colorea cada pregunta y muestra el puntaje
(`quizzes-estudiante.js:97-110`).

El único rastro es `localStorage['educonect_quiz_ultimo_'+id] = {porcentaje, fecha, estudiante}`
(`quizzes-estudiante.js:102`). **Una sola ranura por quiz:** el botón «Intentar de nuevo»
(`quizzes-estudiante.js:106`) **sobrescribe el resultado anterior**. No hay historial, ni número de intento,
ni identificador.

El módulo `modulos/quiz-601/index.html` no hace `fetch` ni toca `localStorage`: sus rondas viven en memoria
de página.

### 2.4 Ver su propio progreso

`#view-progreso` (`dashboard.html:297-306`) se llena desde el **servidor** (`progreso-dashboard.js:12-99`):
iniciados, completados, promedio y lista por curso. Pero **condiciona la existencia del dato a claves
locales** (`progreso-dashboard.js:29-44`): el número viene del servidor, la decisión de mostrarlo viene del
navegador.

### 2.5 Qué se pierde, qué se mezcla y qué se puede falsear

**Al cambiar de dispositivo o limpiar el navegador se pierde todo menos
`(usuario, curso_id, porcentaje, ultima_vez)`.** Se pierden: el nombre, la página de cada curso, la página de
cada libro, la posición en cada video, el último puntaje de cada quiz, el historial de descargas.

**Tablet compartida:**
- El nombre queda en `localStorage`: el alumno B hereda la identidad de A hasta que alguien abra el modal.
- Las claves `curso-progreso-*`, `libro-page-*`, `video-pos-*`, `educonect_quiz_ultimo_*` **no están
  namespaced por alumno**: B ve la página y el último puntaje de A.
- Si ambos usan el mismo nombre, las filas de `progreso` se fusionan por UPSERT (`db.rs:247-260`) y el
  porcentaje más reciente pisa al anterior.

**Suplantación:** `GET /api/progreso/{usuario}` y `POST /api/progreso` son públicos (`main.rs:415-416`).
Escribir otro nombre devuelve las cifras del otro, y cualquier escritura posterior las modifica. **No hay
validación de identidad en ninguna capa.**

### 2.6 La misma cosa con dos valores en pantalla

1. El porcentaje de la tarjeta del curso viene del servidor (`dashboard.js:349-358`); el de la barra dentro
   del curso viene de `page/totalPages` local (`curso-viewer.js:44-50`), que puede ser de otro alumno.
2. La tarjeta de acceso rápido imprime «X de N módulos · Y%» con filas del servidor pero decide si hay
   datos con claves locales (`progreso-dashboard.js:29-52`).
3. En Next, el encabezado dice «Estudiante» (`header.tsx:17`) mientras la vista imprime `usuario`
   (`progreso-view.tsx:52`), y la lista usa el `progreso` pedido al montar (`app/page.tsx:38-41`): tras
   «Iniciar» (que escribe 0 %) la vista sigue mostrando la foto anterior hasta recargar.

### 2.7 Claves de almacenamiento del navegador

★ = única copia de un hecho pedagógico (no respaldado por el servidor).

| Clave | Dónde | Qué guarda |
|---|---|---|
| ★ `educonect_estudiante` | `state.js:3`; `dashboard.js:199` | identidad (texto libre) |
| ★ `curso-progreso-<id>` | `curso-viewer.js:19-21`, `:36` | página del PDF + % local |
| ★ `libro-page-<id>` | `libro-viewer.js:12-14` | página del libro |
| ★ `video-pos-<id>` | `video-player.js:15-17` | posición del video |
| ★ `video-progress-<id>` | `video-modal.tsx:18`, `:71` | posición del video (Next) |
| ★ `educonect_quiz_ultimo_<id>` | `quizzes-estudiante.js:102` | **único registro de cualquier resultado de quiz** |
| `educonect_downloads` | `videos.html:808` | historial de descargas |
| `educonect_profesor_token`, `educonect_profesor_usuario` | `profesor.html:605-606` | sesión docente (vanilla) |
| `educonect_admin_token` | `profesores-view.tsx:23`, `:69` | sesión docente (Next) |

---

## 3. Contraste con `E1–E12`, regla por regla

Veredicto sobre el **flujo observado**, no sobre la elegancia del modelo.

### E1 — Una sola tabla `usuarios`, roles como atributo
**Le falta.** El flujo observado muestra dos personas en el mismo dispositivo (docente y alumno) y un
docente que en escuela multigrado dicta en varios grados. Si el rol es atributo del usuario, ese docente no
puede ser «docente de 4.º» y «docente de 5.º» sin duplicar identidad. Es exactamente la pregunta abierta en
`modelo-educativo.md:57-62`: si un usuario puede ser docente en un aula y estudiante en otra, **el rol es
atributo de la membresía**, y eso cambia E1 y E4.
**Cambio propuesto:** `rol` en `membresias`, no en `usuarios`.

### E2 — Id opaco, sin imponer versión de UUID
**Sirve; no la toca el flujo observado.** El conflicto es documental (`contratos-integracion.md:54` manda
UUIDv7; `modelo-educativo.md:100` dice que no pueden convivir). No hay consecuencia funcional para
profesor/alumno. **Nota:** hoy los ids son `i64` (`models.rs:7-13`, `models.rs:26`) y la clave real del
alumno es su **nombre tipeado**, no un id.

### E3 — Aula y grupo en `colecciones` con `padre_id`
**Le falta lo esencial para este flujo.** El docente no tiene hoy ninguna agrupación: la consulta de nómina
no filtra nada (`db.rs:818-839`). Antes de discutir contención vs. dos ejes, profundidad o ciclos
(`modelo-educativo.md:80-89`), el flujo necesita **un nivel con dueño**: «mi aula» como unidad de filtro.
Una jerarquía sin propietario no resuelve el problema observado, que es que la nómina es del dispositivo.
**Cambio propuesto:** la colección necesita propietario/institución antes que profundidad.

### E4 — `membresias` única por `(usuario_id, coleccion_id)`
**Sirve y es indispensable.** Es la única regla que convierte la nómina en nómina. Dos observaciones del
flujo:
- El alumno fantasma (0 % por «Iniciar», `cursos-view.tsx:12-21`) desaparece recién cuando la membresía, y
  no una fila de progreso, define quién está en el aula.
- **Falta decidir qué pasa con las filas históricas con nombre libre** (agenda `E.7`, `:116`). Migrarlas
  exige mapear texto a identidad, y eso no se hace sin decisión del humano.

### E5 — `asignaciones` a exactamente un destino
**No cubre el caso real.** «Tarea para 4.º A excepto estos tres»: con destino único hay que crear N
asignaciones individuales para los tres excluidos, y entonces:
- ya no se distingue «excepción» de «asignación individual deliberada»;
- cuando el aula recibe un alumno nuevo, la asignación de aula lo alcanza y la excepción no se recalcula;
- el docente no puede ver su propia regla, sólo su expansión.

Tres salidas con costes distintos (agenda `E.2`, `:111`): **exclusión explícita**, **grupo ad-hoc**, o
**alumno por alumno** aceptando el costo. Mi recomendación para el flujo observado: grupo ad-hoc con
membresía explícita — es lo que un docente ya hace mentalmente («los de 4.º menos los tres de apoyo») y no
agrega una tabla de exclusiones que nadie audita.
**Y una advertencia de secuencia:** hoy publicar un quiz es global (`quiz.rs:362-384`). Mientras no exista
asignación, *cualquier* alumno del dispositivo ve *cualquier* quiz publicado. E5 no es un refinamiento: es
la diferencia entre un banco común y una tarea.

### E6 — `progreso` monotónico 0..100
**Sirve como estado de avance; no sirve como calificación.** Dos casos del flujo lo rompen:
- **Reprueba y repite:** si el progreso nunca retrocede, el retroceso no tiene dónde vivir salvo en
  `intentos`, y sólo una vista derivada (E8) puede mostrarlo. Eso obliga a que la **nota del período no se
  lea de `progreso`**.
- **Repetir un quiz para subir nota:** con `progreso` monotónico y el intento nuevo peor, el avance sube
  igual. Es correcto si `progreso` significa «llegué hasta acá» y no «me fue bien». **Hay que decirlo con
  esas palabras en el esquema**, o el docente va a leer el 100 % como un 10.

Hoy el progreso ni siquiera es monotónico: lo escribe el cliente y puede bajar (`curso-viewer.js:135-150`),
o saltar a 100 al cerrar el PDF (`:136-137`).
**Veredicto:** E6 es correcta **si y sólo si** `resultados` (E8) deriva de `intentos` (E7) y la nota del
período (E.4) tiene regla propia de agregación.

### E7 — `intentos` inmutables con `clave_idempotencia`
**Sirve y es la precondición de todo el seguimiento académico.** Hoy: cero persistencia
(`main.rs:1020-1031`), una ranura por quiz que se sobrescribe (`quizzes-estudiante.js:102`, `:106`).
Falta lo que la agenda pone en `E.5` (`:114`): quién genera la clave (offline ⇒ el cliente), formato y
longitud, y qué pasa si el mismo alumno envía desde dos dispositivos. **Sin esa decisión, el reporte del
docente cuenta doble.**

### E8 — `resultados` como vista derivada, nunca tabla escrita
**Sirve para el resultado de un intento; puede no alcanzar para la nota del período.** Si el docente quiere
escribir una nota (evaluación oral, trabajo en clase), «un solo lugar calcula» deja de ser cierto y hace
falta decidir si eso es un `intento` de tipo manual o un campo aparte. Es la agenda `E.4` (`:113`), y es
co-decisión con el humano.

### E9 — Compatibilidad aditiva
**Sirve, con un costo que hay que mirar de frente.** `progreso.usuario` (texto) es hoy la clave de la nómina
y del CSV. Agregar `usuario_id` de forma aditiva deja **dos verdades activas**: la nómina seguirá leyendo el
texto hasta que alguien cambie la consulta. Y la «regla de oro» de `modelo-educativo.md:182` —ningún cambio
de esquema puede exigir tocar el frontend en la misma unidad— garantiza que ese cambio se va a postergar.
**Riesgo concreto:** esquema nuevo, nómina vieja, y nadie se enteró.

### E10 — Sin RLS: el filtro va en la capa de consulta
**Sirve, y hoy está violada desde el primer día.** `listar_estudiantes` no tiene `WHERE`
(`db.rs:818-839`), y los cinco handlers de lectura del docente **nunca extraen `AuthUser`**
(`main.rs:1118`, `:1125`, `:1132`, `:1145`, `:1152`). E10 dice «cada consulta debe filtrar»; las consultas
que sostienen el área DEV2 son justamente las que no filtran. Y el diseño de esa garantía es `E.6`
(DEV1 + DEV3, agenda `:115`), donde DEV2 **no participa**.

### E11 — Rol revalidado en BD en cada petición
**Sirve; hoy es imposible.** No hay tabla de roles, y los claims son `{sub, exp, iat}` (`models.rs:58-65`;
`auth.rs:139-155`). Contradicción documental a resolver: `contratos-integracion.md:56` (`I5`) dice «un rol
se declara en el token y se verifica en el servidor», E11 dice «no confiado del JWT». Sólo son compatibles
si «verificado en servidor» significa «releído de la base»; como está escrito, no lo dice.

### E12 — Sin sincronización en esta etapa
**Sirve, y tiene una consecuencia que nos obliga:** el ledger de intentos va a ser local y **nadie va a
resolver conflictos**. Por eso `numero` de intento debe asignarse localmente y no cambiar nunca, y la
clave de idempotencia debe ser estable frente a reconexión. No se agregan `updated_at` «por si acaso».

### Resumen del contraste

| Regla | Veredicto | Acción que propone DEV2 |
|---|---|---|
| E1 | Le falta | `rol` en `membresias` |
| E2 | Sirve | ninguna (conflicto documental ajeno) |
| E3 | Le falta | propietario de la colección antes que profundidad |
| E4 | Sirve, indispensable | + decisión sobre filas históricas (E.7) |
| E5 | **No cubre el caso real** | grupo ad-hoc con membresía explícita |
| E6 | Sirve si la nota no se lee de `progreso` | E8 deriva de E7; E.4 con regla propia |
| E7 | Sirve, precondición | cerrar E.5 (clave, formato, conflicto) |
| E8 | Sirve parcialmente | decidir si la nota escrita por el docente es intento o campo |
| E9 | Sirve, con riesgo | plan explícito para `progreso.usuario` texto |
| E10 | Sirve, hoy violada | requiere E.6 (DEV1 + DEV3) |
| E11 | Sirve, hoy imposible | resolver I5 vs E11 |
| E12 | Sirve | `numero` local y estable |

---

## 4. Taxonomía y metadatos: qué necesita un docente para encontrar algo

Punto de partida real: la tabla `cursos` tiene `titulo`, `descripcion`, `categoria`, `archivo_path`
(`migrations/001_init.sql:4`). Eso es todo. Los quizzes tienen `tema` como texto libre
(`migrations/005_quizzes.sql:1-11`). La búsqueda existe vía FTS5 (`migrations/004_search.sql`).

Del flujo docente observado, cada campo se justifica por una tarea concreta:

| Campo propuesto | Tarea del docente que lo exige |
|---|---|
| `grado` (lista, no texto) | «necesito algo para 4.º», hoy imposible: el grado vive dentro del título |
| `area` (Matemáticas, Lenguaje, …) | agrupar por área; hoy `categoria` mezcla tipo de recurso con materia |
| `tema` (vocabulario controlado) | el `tema` de quizzes es texto libre: «fracciones» y «Fracciones» no se encuentran entre sí |
| `idioma` | hay contenido en español y material wayuunaiki; sin campo no se filtra |
| `duracion_estimada` | planear una clase de 45 minutos |
| `licencia` + `atribucion` | **obligatorio por G3**; sin `atribucion` no se puede distribuir lo que sí está permitido (`inventario-decisiones.md:120`) |
| `disponible_offline` | el docente tiene que saber si el recurso abre sin red antes de mandarlo de tarea |
| `propietario` | distinguir el banco del docente del banco común |
| `nivel_lectura` | textos de una misma área con exigencias muy distintas |

**No propongo** campos que el flujo no pida: etiquetas libres, puntuaciones, popularidad, «recomendado».
Cada campo que se agrega hay que llenarlo a mano (no hay datos semilla) y nadie lo mantiene.

**Restricción de secuencia:** G3 es el gate de contenido (`modelo-educativo.md:146-151`), y `E.8` está
asignada a DEV2 (agenda `:117`). La taxonomía se propone aquí; no se implementa antes de G3.

---

## 5. Brechas de accesibilidad, priorizadas por impacto en el aula

El onboarding (§6) lista brechas observadas. La verificación contra el código **corrige tres** y agrega
otras. Prioridad pensada para una tablet compartida y un lector de pantalla real, no para un checklist.

### Bloquean una tarea

| # | Brecha | Evidencia | Por qué bloquea |
|---|---|---|---|
| 1 | Barras de progreso sin `role="progressbar"` ni `aria-valuenow` | `progreso-view.tsx:158-162`; `continuar-estudiando.tsx:25-32`; `quiz-601/index.html:667` | El dato central de la pantalla es invisible para un lector de pantalla |
| 2 | Acierto/error sólo por color | `dashboard.css:1111` (`.quiz-correct`/`.quiz-wrong`) | Daltonismo = información perdida; falta ícono o texto |
| 3 | Feedback con `alert()` sin `aria-live` | `cursos-view.tsx:16`, `:18`; `quizzes-estudiante.js:104` | No hay **ningún** `aria-live` en `static/`: la confirmación no se anuncia |
| 4 | `modulos/quiz-601/index.html` sin un solo atributo `aria-*` | módulo completo | Es el módulo interactivo con más carga pedagógica |

### Degradan la tarea

| # | Brecha | Evidencia |
|---|---|---|
| 5 | Sin skip link en ninguna de las dos cáscaras | `app/page.tsx:47`; `dashboard.html` |
| 6 | Pestañas con `role="tab"`/`aria-selected` sin `aria-controls`, `aria-labelledby` ni navegación por flechas | `profesor.html:466-468`; `:629-641` |
| 7 | Toggle de docente sin `aria-pressed` | `sidebar.tsx:92-102` |
| 8 | Checkbox de rol con nombre accesible **ambiguo** (hereda el texto del `<label>`), sin `role="switch"` | `dashboard.html:181-186` |

### Correcciones al onboarding §6

- **«Pestañas sin `tabpanel`»: falso.** Los `tabpanel` existen (`profesor.html:472`, `:486`, `:518`). Falta
  la relación `aria-controls`/`aria-labelledby` y el foco por flechas.
- **«Checkbox sin nombre accesible»: falso.** Está envuelto en `<label class="toggle-rol">`
  (`dashboard.html:181-186`): tiene nombre, pero el texto del contenedor lo vuelve ambiguo.
- **«`state.js:2` duplica `usuario` hardcodeado»: falso.** Ahí se lee de `localStorage` (`state.js:3`). El
  hardcode real es `useState("estudiante")` en `app-state.tsx:64`.

### Lo que está bien y no hay que romper

`video-grid.tsx:44` (`alt={video.title}`); `video-modal.tsx:152,175,252`; `sidebar.tsx:61` (hamburguesa con
`aria-label`); `profesor.html:823` (`role="button"`, `tabindex="0"`, Enter y Espacio, `aria-label` con el
nombre del alumno); `profesor.html:438-444` (login etiquetado + `role="alert"`); `dashboard.html:351-360`
(modal con `aria-modal` y `aria-labelledby`, modal de identidad); `quizzes-estudiante.js:46-47` (tarjetas
con `tabindex=0`, `role=button` y teclado); cada vista Next con `aria-labelledby` en su `<section>`
(`cursos-view.tsx:25`, `progreso-view.tsx:46`, `profesores-view.tsx:91`, `:186`,
`quick-access-grid.tsx:128`, `continuar-estudiando.tsx:88`).

**Nota de contexto:** el modal de identidad (`dashboard.html:350-363`) es el punto de accesibilidad más
crítico del producto **y** el más frágil: es el único momento en que el alumno dice quién es, y su
validación es «al menos 2 caracteres» (`dashboard.js:192-196`).

---

## 6. Decisiones que DEV2 necesita de DEV1

| Necesidad | ¿Cubierta por DEV1? | Estado | Evidencia |
|---|---|---|---|
| Tabla `usuarios` | No | Abierta (G1 + G0) | `dev1-firebase.md:105` |
| Roles estudiante/docente/admin | No | Abierta (G2.3, E1) | `dev1-firebase.md:135`, `:137` |
| Alcance por institución/nodo | Sólo el formato de `node_id` | Abierta (G2.7) | `dev1-firebase.md:185` |
| Vida y política del token | Parcial (JWT de 24 h existe) | Abierta (G2.4, G2.6) | `auth.rs:139-141`; `dev1-firebase.md:127` |
| Identidad offline en dispositivo compartido | No | Abierta (G2.4) | `dev1-firebase.md:208`, `:211` |
| Login de estudiante | No existe | Abierta (G2.1) | `dev1-firebase.md:138` |
| Persistencia de intentos | No | Abierta (E.3, E.5) | `main.rs:1020-1031` |

**Lo que quiero saber de DEV1, en una pregunta cada uno:**

1. ¿El login de estudiante existirá en el nodo offline, y cómo se verifica sin red ni reloj fiable? De eso
   depende si el ledger de intentos se puede atribuir a una persona o sólo a un dispositivo.
2. El token docente vive en `sessionStorage` (`profesor.html:605`), **muere al cerrar la pestaña y no hay
   ruta de refresco** (`dev1-firebase.md:211`). ¿Se corrige antes de agregar claims, o hay que convivir con
   sesiones de una pestaña?
3. Extender los claims a `{sub, rol, nodo}` **invalida todas las sesiones vivas**
   (`modelo-educativo.md:63-65`). ¿Hay ventana de convivencia?
4. `I5` vs `E11`: ¿el rol se relee de la base en cada petición o se confía del token?
5. `I4` dice que `sub` es el `user_id`; el código pone `sub: usuario` (`auth.rs:145-149`, `:190`). ¿Se
   cambia el contrato o el código?
6. ¿Quién garantiza que ninguna consulta se olvide de filtrar (E10) cuando no hay RLS? Hoy cinco handlers
   docentes no extraen `AuthUser`.

---

## 7. Qué validación con usuarios reales falta, y cómo hacerla sin datos personales

**Lo que hoy no existe:** ninguna validación con navegador real, lector de pantalla ni hardware. La casilla
de aceptación de RD-01B está sin marcar y no hay auditoría de accesibilidad en `docs/`; sólo una afirmación
de marketing en `docs/comparativa-alternativas.md:122-129`. Todo lo de la sección 5 es análisis de código,
no de uso.

### Protocolo propuesto

1. **Quiénes:** 2 docentes de aula multigrado y 2 estudiantes (uno con lector de pantalla si es posible).
   Reclutamiento por la institución aliada; se registra sólo el rol, el grado que dicta y los años de
   experiencia en rango.
2. **Hardware:** una tablet de gama baja **compartida entre dos participantes**, que es el escenario real, y
   una laptop. Sin red, con el nodo apagado, para probar el caso offline.
3. **Tareas guionadas y observadas,** no entrevistas: (a) encontrar contenido para una clase de 45 minutos;
   (b) asignarlo a un grupo de 12 con 3 excepciones; (c) encontrar qué hizo un alumno concreto la semana
   pasada; (d) un alumno completa un quiz y luego cambia de dispositivo; (e) dos alumnos usan la misma
   tablet. Cada tarea se mide por **éxito/fracaso y tiempo**, no por opinión.
4. **Sin datos personales:** nombres ficticios provistos por el facilitador, sin cámara, sin grabación de
   audio. La observación se registra en una planilla con un código opaco por sesión (`S1`, `S2`) que no se
   liga a la persona; se destruye la lista de correspondencia al cerrar el análisis. Nada de nombres de
   alumnos reales, ni de la institución.
5. **Salida:** un informe por tarea con citas textuales anonimizadas, y una lista de brechas confirmadas que
   reemplace la sección 5 donde el uso contradiga al análisis de código.

**Criterio de cierre de E-01:** este documento más el informe de las sesiones. Ni uno ni otro habilitan
esquema: eso requiere G1 → G0 → G2 → G3.

---

## 8. Defectos encontrados fuera del alcance de esta unidad

Se reportan, no se corrigen acá:

| Defecto | Evidencia | Por qué importa al área DEV2 |
|---|---|---|
| El comentario promete neutralizar `=`, `+`, `-`, `@` en el CSV y el código no lo hace | `db.rs:951-955` vs `:956-962` | El nombre lo tipea el alumno y termina en Excel |
| `totalPages` fijo en 1 y nunca actualizado: cerrar el PDF publica 100 % | `curso-viewer.js:10`, `:140` | Contamina la nómina |
| «Iniciar» en Next escribe 0 % sin abrir el curso | `cursos-view.tsx:12-21` | Crea alumnos fantasma con «Atención» |
| `GET/POST /api/progreso` públicos, clave = nombre libre | `main.rs:415-416` | Suplantación y lectura cruzada entre alumnos |
| Los cinco handlers de lectura docente no extraen `AuthUser` | `main.rs:1118-1152` | La nómina es del dispositivo, no del docente |
| Dos paneles docentes con definiciones distintas de «curso» y «estudiante» | `db.rs:901-960` vs `main.rs:1474-1495` | El docente ve dos números y no sabe cuál creer |
| Dos políticas de sesión (`sessionStorage` vs `localStorage`) | `profesor.html:605` vs `profesores-view.tsx:69` | Obliga a loguearse dos veces |
| Referencias `archivo:línea` desactualizadas en `dev1-firebase.md` | p. ej. `create_token` en `auth.rs:139`, no `:57` | Las conclusiones son correctas; las citas no |

---

## 9. Actualización posterior a la línea base

Todo lo anterior describe la línea base `2858404`. En la rama `feat/dev2-profesor-alumno` el código ya no
coincide con tres afirmaciones de este documento. Se dejan escritas, marcadas, para que nadie las lea como
estado actual:

| Afirmación original | Estado hoy |
|---|---|
| §2.3 y E7: los intentos **no** se persisten; el único rastro es `localStorage` | **Superado** por `b46e483`: tabla `intentos` inmutable, con clave de idempotencia, y `POST /api/quizzes/{id}/responder` la escribe. `localStorage` ya no es el único registro |
| §2.5 y §2.7: el resultado del quiz se pierde al cambiar de dispositivo | **Superado** por lo mismo: el puntaje queda en la fila, no sólo en el navegador |
| §3/E1 y §7: no existen `usuarios` ni roles | **Superado** por `728370a`: `usuarios` con rol único y `POST /api/login` con rol en el token |

Sigue vigente: la ausencia de aulas y grupos (decisión del humano: «no existirán paredes»), la nómina
derivada de intentos —ahora implementada—, las brechas de accesibilidad del §5 y todas las dependencias de
DEV1 del §6, que no cambiaron porque nadie las resolvió todavía.
