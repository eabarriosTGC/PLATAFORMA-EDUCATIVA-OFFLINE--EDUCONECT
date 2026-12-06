# Usuarios, roles y alta de cuentas

**Unidad:** DEV2 — identidad mínima para profesor y estudiante.
**Rama:** `feat/dev2-profesor-alumno`.
**Autorización:** el humano aprobó explícitamente implementar el esquema sin esperar G1/G0 (`L2`). Esto
**rompe a sabiendas** dos reglas del contrato: `S3` (revisión de los tres sobre `src/models.rs` y toda
migración) y `modelo-educativo.md:158` («Ninguna unidad de esquema debe empezar sin G0 y G1»). Queda
anotado para que la revisión de `S3` ocurra **antes del merge**, no antes de escribir.

---

## Specs

**S1.** El administrador del dispositivo crea las cuentas de docente.
> «el admin crea el docente» (`L2`)

**S2.** El docente **no** crea estudiantes por defecto. Puede hacerlo sólo como excepción, cuando un niño no
puede registrarse por sus propios medios.
> «el docente no creará estudiantes directamente, pero puede. Es decir, solo cuando un niño no pueda hacerlo
> por sus medios» (`L2`)

**S3.** Los estudiantes se auto-registran con **usuario y contraseña**. El nombre visible puede repetirse:
la identidad es el usuario, no el nombre. Si el estudiante no puede elegir contraseña, la pone el docente.
> «Lo estudiantes podrán crear su usuario» (`L2`)
> «La autenticación del estudiante será por usuario... Puede haber estudiantes con el mismo nombre. La
> contraseña puede ser lo que ellos decidan poner, o lo que el profesor vea viable si no ve al estudiante
> capaz.» (`L4`)

**S4.** Un estudiante es estudiante para **todos** los docentes. No hay paredes ni grupos por docente: un
estudiante registrado puede participar en cualquier actividad de cualquier docente.
> «serán estudiantes para todos los profesores, por ende no existirán paredes, como las de grupos para dicho
> profesor, un estudiante registrado puede participar en cualquier actividad de cualquier profesor» (`L2`)

**S5.** Al docente se le muestran los estudiantes **que participaron en la actividad que él realizó**.
> «al profesor le aparecerán los estudiantes que participaron en esa actividad que realizó» (`L2`)

**S6.** El rol vive en el usuario: un rol por persona.
> «En el usuario: un rol por persona» (`L2`)

**S7.** Campos del estudiante: `usuario`, `nombre`, `grado`, `idioma`, contraseña y `estado`. **No** hay
campo de institución ni datos personales de menores.
> «Más adelante aclararemos los campos que requiere el estudiante y profesor» (`L2`)
> «No guarda ni se manejan registro acerca de lo estudiantes o profesores en la nube, todo es local y lo
> maneja cada institución por aparte.» (`L6`)

El docente tiene los mismos campos salvo `grado` e `idioma`, que quedan NULL: un docente no cursa grado.

**S8.** El estudiante modifica su `grado` y su `idioma` desde su perfil, cuando quiera.
> «Los campos Grado E idioma el estudiante puede modificarlos cada que quiera en su perfil.» (`L7`)

**S9.** El admin crea las credenciales del docente con usuario, nombre y contraseña. El docente modifica su
**propio** perfil: todo menos `usuario`.
> «El admin podrá crear las credenciales del profesor, de usuario, nombre y contraseña, el profesor podrá
> modificar todo menos usuario.» (`L7`)

**S10.** El admin puede reasignar la contraseña de cualquier estudiante o docente que la haya olvidado. Ya
autenticado, cada uno cambia su propia contraseña cuando quiera.
> «el admin podrá cambiar la contraseña del estudiante o profesor en caso de estos la olviden (cuando estos
> logren iniciar sesion, podrán cambiarla a su antojo)» (`L7`)

**S11.** El docente consulta la lista de **todos** los estudiantes, busca por usuario y puede **establecer
una contraseña de emergencia** a un alumno. Esa acción es sólo un POST: **no abre sesión como el alumno**.
El alumno entra con esa clave y la cambia.
> «creo que sería buena idea que el profesor tambíen pueda consultar la lista de todos los estudiantes,
> buscar por usuario y en caso de que un estudiante requiera cambiar su contraseña, el profesor pueda
> ayudarlo (si es muy temprano para implementarlo aún, tenlo presente).» (`L7`)
> «podrá darle a un botón que diga establecer contraseña de emergencia. Esto solo hará un post pero no habrá
> inicio de sesión; entonces el estudiante podrá iniciar sesión y cambiar su contraseña como le parezca. Lo
> ideal es que el admin no tenga que solucionar el problema de cada estudiante» (`L8`)

**S12.** Mientras la contraseña vigente sea de emergencia, el login del alumno informa que debe cambiarla, y
al cambiarla la marca se apaga.
> «entonces el estudiante podrá iniciar sesión y cambiar su contraseña como le parezca» (`L8`)

**S13.** Un intento se persiste **sólo si el alumno está autenticado**. El `POST /api/quizzes/{id}/responder`
exige token; un token de admin califica pero no persiste (`persistido: false`). Reenviar la misma
`clave_idempotencia` devuelve el intento ya guardado, no crea otro.

**S14.** El alumno tiene login y registro en el dashboard vanilla. El token vive en `sessionStorage`: al
cerrar la pestaña la sesión muere, porque la tablet es compartida. La identidad que muestra la pantalla sale
del login, no del nombre libre de `localStorage`.

**S15.** Un intento persistido tiene techo: ni la cantidad de respuestas ni el tamaño del JSON crecen sin
límite (`R1-001`). Y `GET /api/profesor/quizzes/{id}/participantes` revalida el rol del llamante **en la
base**, no en el JWT, igual que hace el responder (`R1-002`, E11).
> Hallazgos informativos de la revisión nativa aprobada (`lineage review-19a5d368bd3ffd6b`).

**S16.** El límite de intentos de login se cuenta en **dos ejes**: por cuenta y por dispositivo, con techos
distintos. Un alumno que se equivoca bloquea **su propia cuenta** un minuto, nunca el dispositivo de la clase.
`/admin/login` conserva su límite actual (5 por minuto por IP) sin cambios.
> «C es la que corresponde para este producto… un chico que se equivoca bloquea su propia cuenta un minuto,
> nunca el dispositivo de la clase.» (`L14`)

**S17.** El docente elige por quiz: **un solo intento** o **los que quiera**. Se cuenta por filas guardadas:
un reenvío del mismo intento no consume uno nuevo, y un envío que nunca llegó no gastó nada.

**S18.** El docente decide si al terminar se **muestran las respuestas correctas**. Sin habilitarlo, el alumno
ve sólo su puntaje.
> «Otra opción, si el profesor desea que se vea las respuestas correcta al quizz, lo habilita, sino, solo
> muestra el puntaje» (`L14`)

**L14.** Cuarta ronda de decisiones del humano (verbatim, dos puntos):
> «La C me suena mejor: C es la que corresponde para este producto… La regla queda fácil de explicar: un chico
> que se equivoca bloquea su propia cuenta un minuto, nunca el dispositivo de la clase.»
> «Otra opción, si el profesor desea que se vea las respuestas correcta al quizz, lo habilita, sino, solo
> muestra el puntaje»

**L15.** Investigación de los 965 s que tardó `http_usuarios` en la verificación de T10/T11. **No reproduce.**
Mismo código y misma máquina: 965 s en paralelo durante esa verificación, 85 s en secuencia y **37 s en
paralelo con la máquina libre**. Fue carga del entorno, no una regresión del limitador ni del guard. Quedan
como deuda real, aunque no eran la causa, que cada test siembra el catálogo completo y que `for_test` muta
`std::env` desde todos los hilos.

### Notas de diseño que estas specs obligan

- **`usuario` es inmutable para todos**, incluido el admin. Cambiarlo es cambiar de persona: los intentos
  pasados dejarían de corresponder a quien los hizo.
- **Cambio de contraseña propio exige la contraseña actual.** Sin eso, una sesión abierta en una tablet
  compartida alcanza para apropiarse de la cuenta para siempre.
- **Reasignación por admin queda auditada** en `credencial_actualizada_en` / `credencial_actualizada_por`.
  Es el único acto del sistema que permite entrar como otra persona sin saber su clave.
- **La contraseña de emergencia no elimina el riesgo; lo hace visible.** Que el docente no abra sesión en
  la UI no cambia que, si estableció la clave, la conoce. Lo que sí cambia con S11+S12:
  1. el acto queda auditado (`credencial_actualizada_por`, `credencial_actualizada_en`);
  2. la cuenta queda marcada (`credencial_emergencia = 1`) hasta que el alumno cambie la clave;
  3. el alumno es avisado al entrar y puede cerrar la puerta inmediatamente.

  Lo que **no** se promete: que un docente no pueda entrar como el alumno mientras la marca está
  encendida. Ningún diseño con clave conocida por tercero puede prometerlo. Si algún día una nota tiene
  que ser incontestable, se consulta esa marca antes de aceptarla.
- **Enforcement pendiente y anotado:** hoy la marca + el aviso al entrar son una invitación, no un
  candado. Para que sea candado hay que bloquear las escrituras (progreso, intentos) mientras
  `credencial_emergencia = 1`. Se decide más adelante; si se activa sin UI de cambio probada, un alumno
  queda sin poder entregar nada.

### Consecuencias que las specs obligan a resolver en el diseño

- **S4 elimina `aulas` y `grupos` como concepto de agrupamiento para el docente.** Las reglas `E3`
  (colecciones con `padre_id`), `E4` (membresías) y `E5` (asignación a un destino) **no se implementan en
  esta unidad**. La actividad es abierta a todo estudiante registrado.
- **S5 hace que la nómina se derive de los intentos, no del progreso.** Sin tabla `intentos` el docente
  sigue sin nómina. Por eso esta unidad incluye el ledger, aunque `E7` figure como «falta concurrencia».
- **S3 cierra la credencial del estudiante.** Hay usuario único y contraseña siempre. `usuario` es
  `UNIQUE`; `nombre` es visible y se repite. Consecuencia de pantalla: **toda lista de alumnos debe mostrar
  usuario + nombre**, o el docente no distingue dos «Juan Pérez».
- **Riesgo que queda:** dos alumnos con nombres iguales y usuarios distintos son inconfundibles para el
  sistema, pero no para el docente si la pantalla muestra sólo el nombre. Y una contraseña elegida por un
  niño de 8 años se puede adivinar; el sistema no debe prometer más de lo que da.

---

## Tasks

| ID | Tarea | Specs | Ruta | Commit |
|---|---|---|---|---|
| T1 | Migración `006_usuarios.sql`: `usuarios` + `intentos`, y su cableado en `db.rs` | S1-S7 | inline | sí |
| T2 | `src/models.rs`: `Usuario`, `Rol`, `Intento` (requiere revisión `S3`) | S6 | inline | sí |
| T3 | Alta de cuentas: admin crea docente, docente crea estudiante (excepción), estudiante se auto-registra | S1-S3 | inline | sí |
| T4 | Persistir el intento en `quiz_estudiante_responder` (hoy no guarda nada) | S5 | inline | sí |
| T5 | Endpoint docente: estudiantes que participaron en una actividad | S5 | inline | sí |
| T6 | Tests: alta por cada rol, unicidad del nombre, intento persistido, nómina derivada de intentos | S1-S6 | inline | con T3-T5 |
| T7 | Perfil y contraseña: alumno edita `grado`/`idioma`; docente edita su nombre; cambio de contraseña propio con verificación de la actual; reasignación por admin auditada | S8-S10 | inline | sí |
| T8 | Listado y búsqueda de estudiantes para el docente (`GET /api/profesor/usuarios?q=`) | S11 | inline | sí |
| T9 | Contraseña de emergencia: `POST /api/profesor/usuarios/{id}/credencial-emergencia` (sin sesión del alumno), marca `credencial_emergencia = 1`, auditada; el login informa `debe_cambiar_password` y el cambio propio apaga la marca | S11-S12 | inline | sí |
| T15 | Acotar cantidad y tamaño de `respuestas` antes de persistir un intento | S15 | inline | sí |
| T16 | `participantes` revalida el rol en la base en vez de confiar en el JWT | S15 | inline | sí |
| T18 | Límite de login en dos ejes: por cuenta (5/min) y por dispositivo (techo alto), sin tocar `/admin/login` | S16 | inline | sí |
| T17 | Modo de intentos por quiz (uno solo o ilimitado) + interruptor de mostrar respuestas al terminar | S17-S18 | inline | sí |

### Tareas cerradas que no tienen fila propia

Reconciliación del 2026-12-06: la tabla de arriba sólo lista T1–T9, T15–T18. Estas tareas existen en el
Log y están cerradas, pero nunca se les dio fila. No se les inventa descripción: se enlaza la entrada
que las cierra.

| ID | Estado | Dónde se cierra |
|---|---|---|
| T10, T11 | Cerradas | Verificación de las unidades de identidad y alta; `L13`/`L15` miden su tiempo de ejecución |
| T12 | **CUMPLIDA** | `L18`: README del servidor con rutas de cuentas y profesor, y nota fechada en `docs/contratos-integracion.md` |
| T13 | **CUMPLIDA** | `L18`: rutas de Windows (`Path::new` enraizado sin unidad) resueltas con `PathBuf::join` sobre raíces absolutas |
| T19 | **CUMPLIDA** | `L16`: tope de intentos evaluado dentro de la transacción `BEGIN IMMEDIATE` de `guardar_intento` |
| T20 | **CUMPLIDA** | `L18`: fragilidad de `arranque_sin_config` diagnosticada como inanición de arranque y acotada |

**Estado del documento:** cerrado. Al cierre de la unidad la suite quedó en **225/225** con el árbol quieto
(73 lib + 136 bin + 13 arranque + 3 integración), según `L18`. **Medición del 2026-12-06:** la misma suite
corre **251/251** (78 lib + 157 bin + 13 arranque + 3 integración), exit 0 — la diferencia son las pruebas
que agregaron `ajustes-post-revision` y esta misma unidad de cierre, que nunca se reflejó en la cifra.
Lo que sigue pendiente no es de esta unidad: la revisión de los tres que exige `S3` sobre `src/models.rs`
y las migraciones, y el cierre formal de los tres tramos que quedaron sin aprobación nativa (`L12`).

---

## Log

**L1.** Solicitud original (verbatim):
> «Bueno. De momento lo más esencial que debo hacer es deinifir cómo funcionará el rol de estudiantes y
> profesor y cómo estos se crearán; así como preparar las herramientas para que el profesor pueda realizar
> sus actividades y creo que para ello debo tocar la base de datos local, así como lo que conlleva, como la
> api o model.rs»

**L2.** Decisiones del humano (verbatim, 3 respuestas):
> 1. «Quiero lo siguiente, el admin crea el docente, pero el docente no creará estudiantes directamente,
> pero puede. Es decir, solo cuando un niño no pueda hacerlo por sus medios. Lo estudiantes podrán crear su
> usuario y serán estudiantes para todos los profesores, por ende no existirán paredes, como las de grupos
> para dicho profesor, un estudiante registrado puede participar en cualquier actividad de cualquier
> profesor; al profesor le aparecerán los estudiantes que participaron en esa actividad que realizó. Más
> adelante aclararemos los campos que requiere el estudiante y profesor.»
> 2. «En el usuario: un rol por persona»
> 3. «Implementa la migración de igual forma. He dado la información y ha sido aprobada.»

**L3.** Riesgos advertidos al humano antes de la aprobación, y que siguen vigentes: las migraciones se
ejecutan en cada arranque sin ledger (`db.rs:126-128`, `:136`, `:327-329`), así que toda sentencia de
`006_usuarios.sql` debe ser idempotente y cualquier `ALTER` necesita guard manual; `src/main.rs` está
reservado por Persona C / D-03; `src/models.rs` y las migraciones exigen revisión de los tres (`S3`).

**L4.** Segunda ronda de decisiones del humano (verbatim):
> «La autenticación del estudiante será por usuario... Puede haber estudiantes con el mismo nombre. La
> contraseña puede ser lo que ellos decidan poner, o lo que el profesor vea viable si no ve al estudiante
> capaz.»

**L5.** Verificación ejecutable de `006_usuarios.sql` (python + sqlite3, dos pasadas y siete casos):
idempotente, `UPDATE` sobre `intentos` aborta, `usuario` duplicado rechazado, nombre repetido aceptado,
rol fuera de la lista rechazado, `credencial_hash` obligatorio, `numero > 0`, `clave_idempotencia` única y
cascada de intentos al borrar el usuario. `cargo check --all-targets` exit 0.

**L6.** Aclaración del humano sobre la nube y el alcance institucional (verbatim):
> «La nube no nos afecta en nada. Esto es como una biblioteca virtual, la nube solo almacena nuevo
> contenido para lo estudiantes, documentos, pdf, clases, etc. No guarda ni se manejan registro acerca de
> lo estudiantes o profesores en la nube, todo es local y lo maneja cada institución por aparte.»

Consecuencia de diseño: **no hay columna de institución ni de nodo.** Una institución = una instalación =
una base local. El aislamiento entre instituciones lo da el despliegue. La nube sólo distribuye contenido.
Decisión derivada: los campos del alumno son `usuario`, `nombre`, `grado`, `idioma`, contraseña y `estado`
(S7); se descartó `institucion` y se descartaron datos personales de menores (nacimiento, dirección,
contacto del acudiente, foto).

**L7.** Tercera ronda de decisiones del humano (verbatim, tres puntos):
> «Los campos Grado E idioma el estudiante puede modificarlos cada que quiera en su perfil.»
> «El admin podrá crear las credenciales del profesor, de usuario, nombre y contraseña, el profesor podrá
> modificar todo menos usuario.»
> «Otra cosa, el admin podrá cambiar la contraseña del estudiante o profesor en caso de estos la olviden
> (cuando estos logren iniciar sesion, podrán cambiarla a su antojo), creo que sería buena idea que el
> profesor tambíen pueda consultar la lista de todos los estudiantes, buscar por usuario y en caso de que un
> estudiante requiera cambiar su contraseña, el profesor pueda ayudarlo (si es muy temprano para
> implementarlo aún, tenlo presente).»

Interpretación aplicada: «el profesor podrá modificar todo menos usuario» = **su propio perfil**, no los
perfiles de los alumnos. Si el humano quería lo segundo, es una unidad aparte porque el docente editando
identidades de alumnos rompe la trazabilidad de los intentos.

**L8.** Aclaración del humano sobre la contraseña de emergencia (verbatim):
> «El docente no inicirá como el estudiante, solo buscará al estudiante que requiera su ayuda en una lista,
> podrá darle a un botón que diga establecer contraseña de emergencia. Esto solo hará un post pero no habrá
> inicio de sesión; entonces el estudiante podrá iniciar sesión y cambiar su contraseña como le parezca. Lo
> ideal es que el admin no tenga que solucionar el problema de cada estudiante»

Consecuencia: T9 deja de estar diferida. Se implementa el POST de emergencia sin sesión, con la marca
`credencial_emergencia` y el aviso al entrar. El riesgo residual (el docente que fijó la clave la conoce) se
mitiga con auditoría y marca, no se elimina.

**L9.** Commits de la unidad en `feat/dev2-profesor-alumno`: `728370a` identidad (T1-T3), `f233e8f8`
materialización del paquete de contratos, `ccfed55` E-01.

**Corte del slice:** 5228 líneas cambiadas en 3 commits, muy por encima de las ~400 de un slice revisable.
El excedente **no es autoría de esta unidad**: ~5000 líneas son el paquete documental copiado de
`origin/docs/pr-b-equipo-contratos` (14 archivos). La unidad de código real es T1-T3: una migración y cuatro
archivos de `src/`. Al publicar, el commit `f233e8f8` debe descartarse si el PR B se mergea antes, para no
duplicar documentos.

**L10.** Decisión del humano sobre la identidad del alumno al persistir intentos (elección entre tres
opciones planteadas): «Exigir sesión y agregar el login del alumno» en la misma unidad. Motivo del bloqueo
que obligó a decidir: `POST /api/quizzes/{id}/responder` era público y el alumno no tenía pantalla de login,
así que no había forma de atribuir un intento a una persona. Exigir token sin arreglar el cliente habría
roto el quiz que hoy funciona. Se implementa por tanto T4 + T5 + S14 juntos.

**L11.** Commit `b46e483` (T4 + T5 + S14). Corte de slice actualizado: **6727 líneas en 4 commits** desde
`origin/main`; el excedente sigue siendo el paquete documental de `f23e8f8`, no autoría de código. Deuda
declarada en el cuerpo del commit: el login del alumno no tiene test automatizado, `state.js` neutraliza el
`submit` heredado de `dashboard.js` sobre `#student-profile-form` (dos scripts sobre el mismo formulario), un
token de docente también persiste intentos, los quizzes legados con `propietario='admin'` no muestran
participantes a ningún docente, y el reintento ante la carrera por `numero` no tiene test de concurrencia.

**L12.** RDD desactivado **en este clon** por decisión del humano (`gentle-ai review mode disable --scope clone`;
el switch global sigue en `on`), después de cuatro rechazos del plan de corrección repartidos en tres lineages.
Estado de la revisión nativa al apagarla:

- **Con aprobación nativa:** `review-19a5d368bd3ffd6b`, aprobada y reconocida (autoridad quemada). Cubre el tramo
  de código `f23e8f8..HEAD` hasta el árbol `c6a09087`: identidad, alta, login, intentos, nómina y las
  correcciones de los cinco primeros hallazgos CRITICAL.
- **Sin aprobación nativa:** T15 (`b00e275`, límites de tamaño y cantidad de la entrega), T16 (`b00e275`, rol
  releído de la base en `participantes`) y la corrección del login (`ec2e142`, contraseña en pantalla tras un
  intento fallido). Las tres están aplicadas, verificadas con tests y commiteadas; su revisión no pudo cerrarse.
- **Lineages trabados en `correction_required`:** `review-48141399f4dcd072`, `review-5f654f915ff125e7` y
  `review-ade58b78abb6fb4d`. El camino `correction-plan` rechaza como stale el binding que el propio proveedor
  acaba de emitir; se probaron las dos formas de binding, con árbol limpio y corrección ya commiteada.

Balance: la revisión nativa encontró y ayudó a corregir **siete hallazgos CRITICAL**, ninguno era ruido. El cierre
formal de estos tramos pasa a la revisión de los tres que exige `S3`.

**L13.** Investigación de los 965 s que tardó `http_usuarios` en la verificación de T10/T11. **No reproduce.**
Mismo código y misma máquina: 965 s en paralelo durante esa verificación, 85 s en secuencia y **37 s en paralelo
con la máquina libre**. Fue carga del entorno (el worker cerrando su propia verificación), no una regresión del
limitador ni del guard.

Dos cosas quedan como deuda real, aunque no son la causa: cada test corre el catálogo completo de semillas
porque `AppState::for_test` usa `Database::open` normal (≈10 s por test en secuencia), y `for_test` hace
`std::env::set_var("ADMIN_INITIAL_PASSWORD", …)` desde todos los hilos de test a la vez, que es una mutación
global del proceso. Nota: una medición intermedia «por test» de 0-1 s fue inválida (se usó `--exact` sin el
prefijo del módulo y no corría ningún test); se descartó.

**L16.** T19 aplicado: el tope de intentos se evalúa **dentro** de la transacción `BEGIN IMMEDIATE` de
`guardar_intento`, después de resolver el reenvío idempotente (el reenvío nunca es rechazado por el tope).
`DbError::LimiteAlcanzado` mapea a 409 con el mismo mensaje; el chequeo previo del handler se eliminó para
que haya una sola fuente de verdad. `es_reenvio_de_intento` y el `contar_intentos` público quedaron sin uso y
se borraron. **La concurrencia real NO está probada**: la garantía se apoya en que SQLite admite un solo
escritor `IMMEDIATE` a la vez, lo cual es un argumento de diseño, no una observación. Cambio de precedencia
declarado: un envío que está a la vez pasado de tamaño y en el tope ahora recibe 400/413 y no 409.

**L17.** `arranque_sin_config` es **frágil**: trece tests que levantan el servidor real, cada uno con su base y
su espera de `/health`. En una corrida completa falló `app_root_no_depende_del_cwd` en el `expect` del spawn;
en solitario pasa (12 s) y una re-corrida completa pasa 13/13 tanto con `--test-threads=1` como en paralelo.
No es regresión de T19. Corolario honesto: la afirmación «214 tests, 0 fallos» de L15 era más fuerte de lo que
los datos sostenían; lo correcto es «la suite pasa salvo un test que depende de no correr bajo carga».

**L18.** Cierre de T12, T13 y T20.

**T12:** README del servidor con las rutas de cuentas y profesor, más la suite real (225) y cómo
correrla desde WSL. `docs/contratos-integracion.md` corregido con nota fechada: la fila «solo los
administradores se autentican» ya no describe el código; la fila del progreso por texto libre SIGUE
vigente porque `progreso` no se migró.

**T13:** la causa de los cinco tests rojos en Windows **no era el separador**. En Windows
`Path::new("/perfil/AppData/Local")` es enraizado pero no absoluto (sin unidad), así que `absolutizar`
lo empuja contra el CWD y `PathBuf::push` reemplaza todo salvo el prefijo `C:`. Normalizar separadores
habría hecho pasar los tests comparando cosas distintas. Ahora las dos partes se construyen con
`PathBuf::join` sobre raíces absolutas reales. Sensibilidad probada mutando el resolutor: 6 tests fallan,
entre ellos los cinco tocados. La pata de Windows no se pudo ejecutar acá (SAC).

**T20:** la fragilidad de `arranque_sin_config` **no era el `spawn`** (ese síntoma nunca reprodujo): era
inanición de arranque. El binario siembra el catálogo completo antes de abrir el listener, así que un
servidor sembrando no acepta conexiones; con 13 tests en paralelo alguno superaba los 60 s de espera y
fallaba por timeout, no por defecto del producto. Reproducido a voluntad con 5 instancias del target en
paralelo. Arreglo: cota de concurrencia (un servidor a la vez, igual que `--test-threads=1`, que nunca
falló) más mensajes de fallo que nombran escenario, error del sistema, programa, CWD del hijo y evidencia
de la espera. **No demostrado imposible:** un proceso externo puede robar el puerto entre la búsqueda y
el bind, y bajo carga extrema un arranque todavía puede pasarse; ahora se ve por qué.

**Cierre:** suite completa 225/225 con el árbol quieto (73 lib + 136 bin + 13 arranque + 3 integración).
