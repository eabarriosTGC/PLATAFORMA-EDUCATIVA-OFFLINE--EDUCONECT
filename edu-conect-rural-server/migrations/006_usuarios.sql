-- 006: identidad mínima (un rol por usuario) y ledger de intentos.
--
-- Idempotente a propósito: no hay ledger de migraciones (G1 abierto), así que este
-- script se re-ejecuta completo en cada arranque. Toda sentencia debe poder repetirse.
--
-- Decisiones que refleja (odd/tasks/usuarios-roles-y-alta.md):
--   S1  el admin del dispositivo crea los docentes.
--   S2  el docente crea estudiantes sólo como excepción (niño que no puede registrarse).
--   S3  el estudiante se auto-registra con usuario y contraseña propia; la contraseña
--       la elige él o, en la excepción, el docente.
--   S4  no hay aulas ni grupos: la actividad es abierta a todo estudiante registrado.
--   S5  la nómina del docente se deriva de los intentos, no del progreso.
--   S6  el rol vive en el usuario: un rol por persona.
--
-- Dos alumnos pueden llamarse igual: `nombre` es visible y se repite; `usuario` es la
-- credencial y es única. Toda pantalla que liste alumnos debe mostrar usuario + nombre,
-- o el docente no puede distinguirlos.
--
-- NO hay columna de institución: cada institución tiene su propio nodo y su propia base.
-- El aislamiento entre instituciones lo da el despliegue, no el esquema. La nube sólo
-- distribuye contenido (documentos, PDF, clases); no guarda alumnos ni docentes.

CREATE TABLE IF NOT EXISTS usuarios (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Credencial de acceso. Único en todo el nodo: un alumno es alumno de todos los
    -- docentes, así que no hay espacio de nombres por curso ni por aula.
    usuario         TEXT    NOT NULL UNIQUE,
    -- Nombre visible. Puede repetirse: dos "Juan Pérez" son dos personas distintas.
    nombre          TEXT    NOT NULL,
    -- Grado que cursa. NULL en docentes y admins. Sin CHECK a propósito: la lista de
    -- grados cambia entre instituciones y no queremos migrar por eso.
    grado           TEXT,
    -- Lengua de trabajo del alumno (esperado: 'es', 'wayuunaiki'). NULL = sin declarar.
    idioma          TEXT,
    rol             TEXT    NOT NULL CHECK (rol IN ('estudiante', 'docente', 'admin')),
    -- bcrypt, misma familia que admin_usuarios.password_hash. Siempre presente:
    -- si el alumno no puede elegirla, la pone el docente.
    credencial_hash TEXT    NOT NULL,
    estado          TEXT    NOT NULL DEFAULT 'activo' CHECK (estado IN ('activo', 'inactivo')),
    -- Quién dio de alta la cuenta: admin → docente (S1); docente → estudiante en la
    -- excepción (S2); auto-registro deja NULL (S3).
    creado_por      INTEGER REFERENCES usuarios(id) ON DELETE SET NULL,
    creado_en       TEXT    NOT NULL DEFAULT (datetime('now')),
    -- Contraseña de emergencia vigente: 1 = alguien ajeno al alumno la estableció (docente o
    -- admin). El alumno debe cambiarla al entrar. No es un permiso: es una marca de que la
    -- credencial actual es conocida por un tercero.
    credencial_emergencia     INTEGER NOT NULL DEFAULT 0 CHECK (credencial_emergencia IN (0, 1)),
    -- Version de la credencial: se incrementa en cada escritura de hash y viaja en el
    -- token. Un token con version distinta a la de la fila se rechaza con 401, que es
    -- como cambiar o reasignar una contrasena invalida las sesiones ya abiertas.
    credencial_version         INTEGER NOT NULL DEFAULT 0,
    -- Reasignación de contraseña: quién y cuándo. El admin puede cambiarle la clave a
    -- cualquiera que la haya olvidado (S10) y el docente puede dejar una de emergencia a un
    -- alumno (S11). Sin estas dos columnas ese acto no deja rastro y una nota discutida
    -- después no se puede reconstruir.
    credencial_actualizada_en  TEXT,
    credencial_actualizada_por INTEGER REFERENCES usuarios(id) ON DELETE SET NULL
);

CREATE INDEX IF NOT EXISTS idx_usuarios_rol ON usuarios (rol);
CREATE INDEX IF NOT EXISTS idx_usuarios_nombre ON usuarios (nombre);

CREATE TABLE IF NOT EXISTS intentos (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    quiz_id            INTEGER NOT NULL REFERENCES quizzes(id) ON DELETE CASCADE,
    usuario_id         INTEGER NOT NULL REFERENCES usuarios(id) ON DELETE CASCADE,
    -- Secuencia del intento para (actividad, usuario): E7.
    numero             INTEGER NOT NULL CHECK (numero > 0),
    -- Generada por el cliente porque el envío puede ocurrir offline (E.5, E12).
    clave_idempotencia TEXT    NOT NULL,
    respuestas         TEXT    NOT NULL,
    porcentaje         REAL    NOT NULL CHECK (porcentaje >= 0 AND porcentaje <= 100),
    correctas          INTEGER NOT NULL CHECK (correctas >= 0),
    total              INTEGER NOT NULL CHECK (total > 0),
    enviado_en         TEXT    NOT NULL DEFAULT (datetime('now')),
    UNIQUE (quiz_id, usuario_id, numero),
    UNIQUE (clave_idempotencia)
);

CREATE INDEX IF NOT EXISTS idx_intentos_quiz ON intentos (quiz_id, enviado_en DESC);
CREATE INDEX IF NOT EXISTS idx_intentos_usuario ON intentos (usuario_id, enviado_en DESC);

-- E7: un intento es inmutable una vez enviado. Se impide la reescritura en la base,
-- no sólo por convención. No se bloquea DELETE para no romper el ON DELETE CASCADE
-- de usuarios y quizzes (un alumno dado de baja arrastra sus intentos).
CREATE TRIGGER IF NOT EXISTS intentos_inmutables
BEFORE UPDATE ON intentos
BEGIN
    SELECT RAISE(ABORT, 'los intentos son inmutables');
END;
