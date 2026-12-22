use rusqlite::{params, Connection};
use std::str::FromStr;
use thiserror::Error;

use crate::models::{
    ActualizarPerfil, AdminUsuario, ArchivoResponse, Curso, EstudianteListado, NuevoProgreso,
    NuevoUsuario, PerfilUsuario, Progreso, Rol, Usuario,
};
use serde::Serialize;

/// Resultado de búsqueda unificado
#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub tipo: String, // "curso" | "video" | "libro"
    pub id: i64,
    pub titulo: String,
    pub descripcion: String,
    pub categoria: String,
    pub rango: Option<i64>, // relevancia FTS5
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archivo_path: Option<String>, // ruta para libros
}

/// Intento recién guardado, o recuperado por su `clave_idempotencia` (S13).
///
/// `respuestas` viene del intento **guardado**: en un reenvío es lo que se
/// envió la primera vez, no lo que traiga el cuerpo repetido.
#[derive(Debug, Clone, Serialize)]
pub struct IntentoGuardado {
    pub id: i64,
    pub numero: i64,
    pub respuestas: String,
    /// Puntaje con el que quedó registrado el intento. Es la verdad: la fila es
    /// inmutable, así que un reenvío devuelve estos números y no una
    /// recalificación contra el cuestionario actual (R1-001).
    pub porcentaje: f64,
    pub correctas: i64,
    pub total: i64,
    /// `true` cuando la fila ya existía y no se insertó nada (reenvío).
    pub reenviado: bool,
}

/// Intento calificado, listo para guardarse (S13, S17).
///
/// Agrupa los datos que `Database::guardar_intento` necesita con un nombre por
/// campo: los mismos que antes viajaban como ocho argumentos sueltos, cuyo
/// orden era invisible en cada llamada.
#[derive(Debug, Clone, Copy)]
pub struct NuevoIntento<'a> {
    pub quiz_id: i64,
    pub usuario_id: i64,
    pub clave_idempotencia: Option<&'a str>,
    pub respuestas_json: &'a str,
    pub porcentaje: f64,
    pub correctas: i64,
    pub total: i64,
    /// `None` = los intentos que el alumno quiera; `Some(n)` = techo de `n`
    /// filas guardadas, igual que `quizzes.intentos_permitidos`.
    pub limite: Option<i64>,
}

/// Estudiante que participó en una actividad (S5: la nómina sale de `intentos`).
#[derive(Debug, Clone, Serialize)]
pub struct ParticipanteQuiz {
    pub usuario: String,
    pub nombre: String,
    pub grado: Option<String>,
    pub intentos: i64,
    pub mejor_porcentaje: f64,
    pub ultimo_enviado_en: String,
}

/// Cuenta recién autenticada, con lo que el login necesita avisar (S12).
///
/// El aviso viaja aparte de `Usuario` a propósito: el modelo público no gana
/// campos que sólo una pantalla usa, y la lista de estudiantes tiene su propia
/// forma fija.
#[derive(Debug, Clone)]
pub struct CuentaAutenticada {
    pub usuario: Usuario,
    /// `true` mientras la credencial vigente la estableció un tercero (docente o
    /// admin): el alumno debe cambiarla al entrar (S11, S12).
    pub debe_cambiar_password: bool,
    /// `usuarios.credencial_version` de la fila autenticada (A4). Viaja en el
    /// token que emite el login y es lo que invalida las sesiones anteriores en
    /// cuanto la contraseña cambia.
    pub credencial_version: i64,
}

/// Resultado de un cambio de credencial propio (S10).
///
/// La contraseña actual incorrecta **no** es un fallo del sistema: es un
/// intento rechazado que no escribe nada, así que se devuelve como valor y no
/// como error, para que la capa HTTP lo traduzca a 401 sin confundirlo con un
/// 422 de validación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CambioCredencial {
    /// El hash se reemplazó y `credencial_emergencia` quedó en 0.
    Hecho,
    /// La contraseña actual no coincide: no se escribió nada.
    ActualIncorrecta,
}

/// Único `estado` de una cuenta utilizable (A3).
///
/// El esquema sólo admite `activo` e `inactivo` (`006_usuarios.sql`); toda
/// comprobación de vigencia compara contra esta constante para no repetir el
/// texto en dos capas.
pub const ESTADO_ACTIVO: &str = "activo";

/// Cuenta real de una sesión, resuelta **en cada petición** (A3, A5).
///
/// El token sólo aporta el `sub`; el rol y el estado vigentes se leen de
/// `usuarios`, así una baja o un cambio de rol surten efecto con el token que el
/// usuario ya tiene en la mano.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuentaDeSesion {
    /// Fila `usuarios.id`: el actor que auditan las escrituras.
    pub id: i64,
    /// Rol vigente en la base (`estudiante`, `docente` o `admin`).
    pub rol: String,
    /// `estado` vigente (ver [`ESTADO_ACTIVO`]).
    pub estado: String,
    /// Versión vigente de la credencial (A4). El token de la sesión lleva la
    /// versión con la que se emitió; una diferencia significa que la contraseña
    /// cambió después y la sesión ya no rige.
    pub credencial_version: i64,
}

/// Errores tipificados de la capa de base de datos.
#[derive(Error, Debug)]
pub enum DbError {
    #[error("{0}")]
    NoEncontrado(String),

    #[error("{0}")]
    Validacion(String),

    /// El alumno ya agotó los intentos que el docente fijó para esta actividad
    /// (S17). Lleva el mensaje en español que ve el cliente; la capa HTTP lo
    /// traduce a 409.
    #[error("{0}")]
    LimiteAlcanzado(String),

    #[error("Error de base de datos: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("Error de pool de conexiones: {0}")]
    Pool(#[from] r2d2::Error),
}

/// Contenedor thread-safe del pool SQLite + configuración.
#[derive(Clone)]
pub struct Database {
    pool: r2d2::Pool<r2d2_sqlite::SqliteConnectionManager>,
    pub jwt_secret: String,
}

// La política de `ADMIN_INITIAL_PASSWORD` vive en
// `config::validar_politica_password`, que es la única fuente de la regla.

impl Database {
    /// Helper privado: obtiene una conexión del pool o devuelve error.
    pub(crate) fn conn(
        &self,
    ) -> Result<r2d2::PooledConnection<r2d2_sqlite::SqliteConnectionManager>, DbError> {
        Ok(self.pool.get()?)
    }

    /// Abre (o crea) la base de datos y ejecuta migraciones + seeds.
    /// `jwt_secret` ya viene validado desde `config::jwt_secret_requerido()`.
    /// `ADMIN_INITIAL_PASSWORD` se lee del entorno solo si se necesita
    /// crear o rotar el administrador inicial.
    ///
    /// Orden de arranque (una sola puerta de entrada a SQLite):
    /// 1. Conexión bootstrap única.
    /// 2. PRAGMAs persistentes (journal_mode=WAL se fija UNA vez, fuera de transacción).
    /// 3. Migraciones y seeds con exclusividad sobre la misma conexión.
    /// 4. Cierre del bootstrap.
    /// 5. Pool r2d2 definitivo (8 conexiones) con PRAGMAs por conexión.
    pub fn open(
        path: &str,
        jwt_secret: &str,
        initial_password: Option<&str>,
    ) -> Result<Self, DbError> {
        Self::open_internal(
            path,
            jwt_secret.to_string(),
            initial_password.map(|s| s.to_string()),
        )
    }

    /// Núcleo de `open`, testeable sin depender del entorno.
    /// `initial_password` es `ADMIN_INITIAL_PASSWORD` (None si no está definida).
    fn open_internal(
        path: &str,
        jwt_secret: String,
        initial_password: Option<String>,
    ) -> Result<Self, DbError> {
        // 1-2. Bootstrap: WAL, foreign_keys, busy_timeout y synchronous.
        let mut bootstrap = Connection::open(path)?;
        bootstrap.execute_batch(
            "PRAGMA journal_mode = WAL; \
             PRAGMA foreign_keys = ON; \
             PRAGMA busy_timeout = 5000; \
             PRAGMA synchronous = NORMAL;",
        )?;

        // 3. Migraciones y seeds con exclusividad.
        Self::ejecutar_migraciones(&mut bootstrap)?;
        Self::ejecutar_seeds(&mut bootstrap)?;
        Self::ejecutar_migraciones_auth(&mut bootstrap, initial_password)?;
        Self::ejecutar_migraciones_content(&mut bootstrap)?;
        Self::ejecutar_migraciones_search(&mut bootstrap)?;
        Self::ejecutar_migraciones_quizzes(&mut bootstrap)?;
        Self::ejecutar_migraciones_usuarios(&mut bootstrap)?;
        Self::reindex_search(&mut bootstrap)?;

        // 4. Cierre del bootstrap antes de crear el pool.
        drop(bootstrap);

        // 5. Pool definitivo: PRAGMAs por conexión (journal_mode ya quedó fijo).
        let manager = r2d2_sqlite::SqliteConnectionManager::file(path).with_init(
            |c: &mut Connection| -> Result<(), rusqlite::Error> {
                c.execute_batch(
                    "PRAGMA foreign_keys = ON; \
                     PRAGMA busy_timeout = 5000; \
                     PRAGMA synchronous = NORMAL;",
                )
            },
        );
        let pool = r2d2::Pool::builder().max_size(8).build(manager)?;

        let db = Self { pool, jwt_secret };
        tracing::info!("Base de datos lista: {path} (pool r2d2, max_size=8)");
        Ok(db)
    }

    // ── migraciones / seeds ──────────────────────────────────────────

    /// Migración base, atómica. Los scripts no traen BEGIN/COMMIT propios.
    fn ejecutar_migraciones(conn: &mut Connection) -> Result<(), DbError> {
        let sql = include_str!("../migrations/001_init.sql");
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.commit()?;
        tracing::info!("Migraciones ejecutadas");
        Ok(())
    }

    /// Esquema de cuestionarios, idempotente: el archivo se re-ejecuta en cada
    /// arranque y las columnas posteriores se agregan solo si faltan.
    ///
    /// `intentos_permitidos` (S17): NULL = los que el alumno quiera; un entero
    /// positivo = techo del docente (1 = un solo intento).
    /// `mostrar_respuestas` (S18): si el alumno ve, al terminar, qué contestó
    /// bien; apagado por omisión.
    fn ejecutar_migraciones_quizzes(conn: &mut Connection) -> Result<(), DbError> {
        let tx = conn.transaction()?;
        tx.execute_batch(include_str!("../migrations/005_quizzes.sql"))?;
        let columnas = {
            let mut stmt = tx.prepare("PRAGMA table_info(quizzes)")?;
            let nombres = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            nombres
        };
        if !columnas.iter().any(|nombre| nombre == "publicado") {
            tx.execute_batch(
                "ALTER TABLE quizzes ADD COLUMN publicado INTEGER NOT NULL DEFAULT 0 \
                 CHECK(publicado IN (0,1));",
            )?;
        }
        if !columnas
            .iter()
            .any(|nombre| nombre == "intentos_permitidos")
        {
            tx.execute_batch(
                "ALTER TABLE quizzes ADD COLUMN intentos_permitidos INTEGER \
                 CHECK(intentos_permitidos IS NULL OR intentos_permitidos >= 1);",
            )?;
        }
        if !columnas.iter().any(|nombre| nombre == "mostrar_respuestas") {
            tx.execute_batch(
                "ALTER TABLE quizzes ADD COLUMN mostrar_respuestas INTEGER NOT NULL DEFAULT 0 \
                 CHECK(mostrar_respuestas IN (0,1));",
            )?;
        }
        tx.commit()?;
        tracing::info!("Migración de cuestionarios ejecutada");
        Ok(())
    }

    /// Usuarios (un rol por persona) y ledger de intentos.
    ///
    /// Idempotente: el script usa `IF NOT EXISTS` porque se re-ejecuta en cada
    /// arranque. Ver `odd/tasks/usuarios-roles-y-alta.md` (T1).
    ///
    /// A4 suma `credencial_version` con el mismo patrón guardado de las columnas
    /// de `quizzes`: `PRAGMA table_info` y `ALTER` sólo si falta. La columna no
    /// está en `006_usuarios.sql` porque la base de la unidad anterior no la
    /// tiene y hace falta agregarla sin un ledger de migraciones.
    ///
    /// **Esquema nuevo: requiere revisión S3 antes de fusionar.**
    fn ejecutar_migraciones_usuarios(conn: &mut Connection) -> Result<(), DbError> {
        let tx = conn.transaction()?;
        tx.execute_batch(include_str!("../migrations/006_usuarios.sql"))?;
        let columnas = {
            let mut stmt = tx.prepare("PRAGMA table_info(usuarios)")?;
            let nombres = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            nombres
        };
        if !columnas.iter().any(|nombre| nombre == "credencial_version") {
            tx.execute_batch(
                "ALTER TABLE usuarios ADD COLUMN credencial_version INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        tx.commit()?;
        tracing::info!("Migración de usuarios e intentos ejecutada");
        Ok(())
    }

    /// Seeds, atómicos en una sola transacción (idempotentes: INSERT OR IGNORE).
    fn ejecutar_seeds(conn: &mut Connection) -> Result<(), DbError> {
        let sql1 = include_str!("../seeds/001_cursos.sql");
        let sql2 = include_str!("../seeds/002_modulos.sql");
        let sql5 = include_str!("../seeds/005_biblioteca_fts.sql");
        let sql6 = include_str!("../seeds/006_diccionarios.sql");
        let sql7 = include_str!("../seeds/007_biblioteca_unicos.sql");
        let sql8 = include_str!("../seeds/008_diccionario_unicos.sql");
        let tx = conn.transaction()?;
        tx.execute_batch(sql1)?;
        tx.execute_batch(sql2)?;
        tx.execute_batch(sql5)?;
        tx.execute_batch(sql6)?;
        // 007: deduplica la biblioteca y crea el UNIQUE del que depende el OR IGNORE.
        tx.execute_batch(sql7)?;
        // 008: deduplica el diccionario y crea su UNIQUE, en ese orden (D-04).
        tx.execute_batch(sql8)?;
        tx.commit()?;
        tracing::info!(
            "Semillas cargadas (cursos + módulos + biblioteca + diccionarios + dedupe biblioteca + dedupe diccionario)"
        );
        Ok(())
    }

    // ── cursos ───────────────────────────────────────────────────────

    /// Retorna todos los cursos.
    pub fn listar_cursos(&self) -> Result<Vec<Curso>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, titulo, descripcion, categoria, archivo_path FROM cursos ORDER BY id",
        )?;

        let cursos = stmt
            .query_map([], |row| {
                Ok(Curso {
                    id: row.get(0)?,
                    titulo: row.get(1)?,
                    descripcion: row.get(2)?,
                    categoria: row.get(3)?,
                    archivo_path: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(cursos)
    }

    /// Retorna un curso por su id.
    pub fn obtener_curso(&self, id: i64) -> Result<Curso, DbError> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT id, titulo, descripcion, categoria, archivo_path FROM cursos WHERE id = ?1",
            params![id],
            |row| {
                Ok(Curso {
                    id: row.get(0)?,
                    titulo: row.get(1)?,
                    descripcion: row.get(2)?,
                    categoria: row.get(3)?,
                    archivo_path: row.get(4)?,
                })
            },
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => {
                DbError::NoEncontrado(format!("Curso con id={id} no encontrado"))
            }
            other => DbError::Sqlite(other),
        })
    }

    // ── progreso ─────────────────────────────────────────────────────

    /// Guarda (upsert) progreso de un estudiante.
    /// Si ya existe registro para ese usuario+curso, lo actualiza.
    pub fn guardar_progreso(&self, payload: &NuevoProgreso) -> Result<Progreso, DbError> {
        // Validar datos
        if payload.usuario.trim().is_empty() {
            return Err(DbError::Validacion(
                "El campo 'usuario' no puede estar vacío".into(),
            ));
        }
        if !(0.0..=100.0).contains(&payload.porcentaje) {
            return Err(DbError::Validacion(format!(
                "El campo 'porcentaje' debe estar entre 0 y 100. Valor recibido: {}",
                payload.porcentaje
            )));
        }

        // Verificar que el curso existe
        self.obtener_curso(payload.curso_id)?;

        let conn = self.conn()?;

        // UPSERT: INSERT ... ON CONFLICT DO UPDATE
        conn.execute(
            "INSERT INTO progreso (usuario, curso_id, porcentaje, ultima_vez) \
             VALUES (?1, ?2, ?3, datetime('now')) \
             ON CONFLICT(usuario, curso_id) DO UPDATE SET \
                porcentaje = excluded.porcentaje, \
                ultima_vez = excluded.ultima_vez",
            params![payload.usuario, payload.curso_id, payload.porcentaje],
        )?;

        // Devolver el registro recién insertado/actualizado
        drop(conn);
        self.obtener_un_progreso(&payload.usuario, payload.curso_id)
    }

    /// Progreso de un usuario en todos los cursos.
    pub fn progreso_por_usuario(&self, usuario: &str) -> Result<Vec<Progreso>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, usuario, curso_id, porcentaje, ultima_vez \
             FROM progreso WHERE usuario = ?1 ORDER BY ultima_vez DESC",
        )?;

        let resultados = stmt
            .query_map(params![usuario], |row| {
                Ok(Progreso {
                    id: row.get(0)?,
                    usuario: row.get(1)?,
                    curso_id: row.get(2)?,
                    porcentaje: row.get(3)?,
                    ultima_vez: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        Ok(resultados)
    }

    /// Obtiene un progreso específico (usuario + curso).
    fn obtener_un_progreso(&self, usuario: &str, curso_id: i64) -> Result<Progreso, DbError> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT id, usuario, curso_id, porcentaje, ultima_vez \
             FROM progreso WHERE usuario = ?1 AND curso_id = ?2",
            params![usuario, curso_id],
            |row| {
                Ok(Progreso {
                    id: row.get(0)?,
                    usuario: row.get(1)?,
                    curso_id: row.get(2)?,
                    porcentaje: row.get(3)?,
                    ultima_vez: row.get(4)?,
                })
            },
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => DbError::NoEncontrado(format!(
                "Progreso no encontrado para usuario={usuario} curso={curso_id}"
            )),
            other => DbError::Sqlite(other),
        })
    }

    // ── autenticación ────────────────────────────────────────────────

    /// Crea el admin inicial o rota la contraseña heredada `admin123`.
    ///
    /// Casos:
    /// - Sin admins → crea `admin` con `ADMIN_INITIAL_PASSWORD` (obligatoria).
    /// - Algún admin cuyo hash verifica `admin123` → rota a `ADMIN_INITIAL_PASSWORD`.
    /// - Admins con otra contraseña → no toca nada.
    ///
    /// La contraseña jamás se registra ni se devuelve.
    fn ejecutar_migraciones_auth(
        conn: &mut Connection,
        initial_password: Option<String>,
    ) -> Result<(), DbError> {
        let sql = include_str!("../migrations/002_auth.sql");
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;

        // Estado actual de los admins.
        let mut stmt = tx.prepare("SELECT id, password_hash FROM admin_usuarios ORDER BY id")?;
        let filas: Vec<(i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        if filas.is_empty() {
            // Sin admin: crear con la contraseña inicial (exigida).
            let pwd = Self::initial_password_requerida(initial_password)?;
            let hash = bcrypt::hash(&pwd, 12).expect("Error al hashear contraseña inicial");
            tx.execute(
                "INSERT INTO admin_usuarios (usuario, password_hash) VALUES (?1, ?2)",
                params!["admin", hash],
            )?;
            tracing::info!("🔑 Admin inicial creado desde ADMIN_INITIAL_PASSWORD");
        } else {
            // Detectar credencial heredada verificando el hash, no solo su existencia.
            let heredados: Vec<i64> = filas
                .iter()
                .filter(|(_, hash)| bcrypt::verify("admin123", hash).unwrap_or(false))
                .map(|(id, _)| *id)
                .collect();

            if !heredados.is_empty() {
                let pwd = Self::initial_password_requerida(initial_password)?;
                let hash = bcrypt::hash(&pwd, 12).expect("Error al hashear contraseña inicial");
                for id in &heredados {
                    tx.execute(
                        "UPDATE admin_usuarios SET password_hash = ?1 WHERE id = ?2",
                        params![hash, id],
                    )?;
                }
                tracing::info!(
                    "🔑 Contraseña heredada (admin123) rotada en {} administrador(es)",
                    heredados.len()
                );
            } else {
                tracing::info!("🔑 Admin existente con contraseña configurada: no se modifica");
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// Valida `ADMIN_INITIAL_PASSWORD` delegando la política en `config`.
    ///
    /// La regla vive en un solo lugar: `config::validar_politica_password`.
    /// Este método solo aporta lo que es específico del arranque: exigir que la
    /// variable exista cuando la base necesita crear o rotar el administrador.
    fn initial_password_requerida(candidata: Option<String>) -> Result<String, DbError> {
        let pwd = candidata.map(|s| s.trim().to_string()).unwrap_or_default();
        crate::config::validar_politica_password(&pwd).map_err(DbError::Validacion)?;
        Ok(pwd)
    }

    /// Obtiene un admin por nombre de usuario.
    pub fn obtener_admin(&self, usuario: &str) -> Result<AdminUsuario, DbError> {
        let conn = self.conn()?;
        conn.query_row(
            "SELECT id, usuario, password_hash FROM admin_usuarios WHERE usuario = ?1",
            params![usuario],
            |row| {
                Ok(AdminUsuario {
                    id: row.get(0)?,
                    usuario: row.get(1)?,
                    password_hash: row.get(2)?,
                })
            },
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => {
                DbError::NoEncontrado(format!("Admin '{usuario}' no encontrado"))
            }
            other => DbError::Sqlite(other),
        })
    }

    /// Total de registros de progreso.
    pub fn total_registros_progreso(&self) -> Result<i64, DbError> {
        let conn = self.conn()?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM progreso", [], |row| row.get(0))?;
        Ok(count)
    }

    /// Total de administradores registrados.
    pub fn total_admins(&self) -> Result<i64, DbError> {
        let conn = self.conn()?;
        let count: i64 =
            conn.query_row("SELECT COUNT(*) FROM admin_usuarios", [], |row| row.get(0))?;
        Ok(count)
    }

    // ── usuarios y roles ─╨─

    /// Normaliza y valida la credencial `usuario` (S3: la identidad es el usuario).
    ///
    /// Minúsculas, sin espacios en los extremos, entre 3 y 40 caracteres de
    /// `[a-z0-9._-]`, empezando por letra. Es la regla única del alta; el login
    /// solo normaliza, porque ahí un valor raro es una credencial incorrecta y
    /// no un error de formulario.
    ///
    /// La comprobación de nombres reservados va aquí, sobre el valor ya
    /// normalizado, para que valga en todas las vías de alta que comparten este
    /// método (auto-registro, docente → alumno, admin → docente).
    fn normalizar_usuario(usuario: &str) -> Result<String, DbError> {
        let normalizado = usuario.trim().to_lowercase();
        if !(3..=40).contains(&normalizado.chars().count()) {
            return Err(DbError::Validacion(
                "El usuario debe tener entre 3 y 40 caracteres".into(),
            ));
        }

        let empieza_por_letra = normalizado
            .chars()
            .next()
            .map(|c| c.is_ascii_lowercase())
            .unwrap_or(false);
        let solo_permitidos = normalizado
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
        if !empieza_por_letra || !solo_permitidos {
            return Err(DbError::Validacion(
                "El usuario solo admite letras, números, punto, guion y guion bajo, \
                 y debe empezar por una letra"
                    .into(),
            ));
        }

        // `admin` es a la vez el `usuario` del admin del dispositivo y el
        // `propietario` de los cuestionarios heredados (A6).
        if USUARIOS_RESERVADOS.contains(&normalizado.as_str()) {
            return Err(DbError::Validacion(MENSAJE_USUARIO_RESERVADO.into()));
        }
        Ok(normalizado)
    }

    /// Mapea una fila de `usuarios` al modelo público.
    ///
    /// El SELECT que lo alimenta nunca pide `credencial_hash`: el hash no sale
    /// de la capa de datos.
    fn fila_a_usuario(row: &rusqlite::Row<'_>) -> rusqlite::Result<Usuario> {
        let rol = Self::rol_de_texto(row.get(5)?, 5)?;
        Ok(Usuario {
            id: row.get(0)?,
            usuario: row.get(1)?,
            nombre: row.get(2)?,
            grado: row.get(3)?,
            idioma: row.get(4)?,
            rol,
            estado: row.get(6)?,
            creado_en: row.get(7)?,
        })
    }

    /// Rol a partir del texto de la columna.
    ///
    /// El `CHECK` de la tabla impide un valor fuera de los tres roles; si llega
    /// uno, es corrupción y se convierte en un error de conversión, no en un
    /// pánico.
    fn rol_de_texto(texto: String, indice: usize) -> rusqlite::Result<Rol> {
        Rol::from_str(&texto).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                indice,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            )
        })
    }

    /// Normaliza un campo de texto opcional: trim y vacío → NULL.
    fn limpiar_opcional(valor: &Option<String>) -> Option<String> {
        valor
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| v.to_string())
    }

    /// Regla única del nombre visible: con contenido y hasta 80 caracteres.
    ///
    /// La comparten el alta y la edición del perfil propio, para que un nombre
    /// que el alta acepta no sea rechazado después (ni al revés).
    fn validar_nombre(nombre: &str) -> Result<String, DbError> {
        let nombre = nombre.trim().to_string();
        if nombre.is_empty() || nombre.chars().count() > 80 {
            return Err(DbError::Validacion(
                "El nombre debe tener entre 1 y 80 caracteres".into(),
            ));
        }
        Ok(nombre)
    }

    /// Regla única de la contraseña de una cuenta (S3): al menos 4 caracteres.
    ///
    /// La comparten el alta, el cambio propio (S10) y las dos reasignaciones
    /// ajenas (S10, S11): una contraseña de emergencia no puede ser más débil
    /// que la que el alumno eligió.
    fn validar_password(password: &str) -> Result<(), DbError> {
        if password.chars().count() < 4 {
            return Err(DbError::Validacion(
                "La contraseña debe tener al menos 4 caracteres".into(),
            ));
        }
        Ok(())
    }

    /// Deriva el hash bcrypt de una contraseña ya validada.
    ///
    /// Mismo algoritmo que `admin_usuarios`. Coste 10 en vez del 12 del
    /// arranque: esto lo usan niños en un aula, no un despliegue.
    fn hashear_password(password: &str) -> Result<String, DbError> {
        bcrypt::hash(password, 10)
            .map_err(|e| DbError::Validacion(format!("No se pudo proteger la contraseña: {e}")))
    }

    /// Lee una fila de `usuarios` por id con el SELECT público (sin el hash).
    fn leer_usuario(conn: &Connection, id: i64) -> Result<Usuario, DbError> {
        conn.query_row(
            "SELECT id, usuario, nombre, grado, idioma, rol, estado, creado_en \
             FROM usuarios WHERE id = ?1",
            params![id],
            Self::fila_a_usuario,
        )
        .map_err(DbError::Sqlite)
    }

    /// Rol de una cuenta por id. `None` si el id no existe.
    fn rol_de_usuario_id(&self, id: i64) -> Result<Option<String>, DbError> {
        let conn = self.conn()?;
        match conn.query_row("SELECT rol FROM usuarios WHERE id = ?1", params![id], |r| {
            r.get::<_, String>(0)
        }) {
            Ok(rol) => Ok(Some(rol)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    /// Única escritura de `credencial_hash` de una cuenta.
    ///
    /// Concentra las cuatro invariantes de toda reasignación de contraseña, para
    /// que ninguna ruta pueda olvidar una: el hash nuevo es verificable, la
    /// marca de emergencia queda como la fija el llamante, la auditoría
    /// (`credencial_actualizada_en` / `_por`) se escribe siempre y la
    /// `credencial_version` sube en uno (A4), lo que invalida de inmediato todo
    /// token emitido con la contraseña anterior. El actor sólo es `None` cuando
    /// quien reasigna es el admin del dispositivo, que no tiene fila en
    /// `usuarios` (mismo criterio que `creado_por`).
    fn escribir_credencial(
        &self,
        id: i64,
        nueva: &str,
        actor: Option<i64>,
        emergencia: bool,
    ) -> Result<(), DbError> {
        Self::validar_password(nueva)?;
        let hash = Self::hashear_password(nueva)?;
        let conn = self.conn()?;
        conn.execute(
            "UPDATE usuarios SET credencial_hash = ?1, credencial_emergencia = ?2, \
             credencial_actualizada_en = datetime('now'), credencial_actualizada_por = ?3, \
             credencial_version = credencial_version + 1 WHERE id = ?4",
            params![hash, emergencia as i64, actor, id],
        )?;
        Ok(())
    }

    /// Crea una cuenta con el rol que fija la ruta (S1 admin→docente, S2
    /// docente→estudiante, S3 auto-registro→estudiante).
    ///
    /// El rol nunca viene del payload. `creado_por` es la fila del docente o
    /// admin que dio el alta, o `NULL` en el auto-registro. Un `usuario`
    /// duplicado es un error de validación con mensaje propio, no un error de
    /// SQLite filtrado al usuario.
    ///
    /// El auto-registro entra por acá: el alumno eligió su propia clave, así
    /// que la cuenta nace sin la marca de credencial temporal. Las altas donde
    /// la clave la pone un tercero (admin → docente, docente → alumno) usan
    /// `crear_usuario_con_clave_de_tercero` (S1, S12).
    pub fn crear_usuario(
        &self,
        nuevo: &NuevoUsuario,
        rol: Rol,
        creado_por: Option<i64>,
    ) -> Result<Usuario, DbError> {
        self.crear_usuario_con_origen(nuevo, rol, creado_por, false)
    }

    /// Alta donde la contraseña inicial la eligió un tercero (admin → docente,
    /// docente → alumno). La cuenta nace con la marca de credencial temporal
    /// encendida: el primer login avisa que hay que cambiarla, igual que tras
    /// una reasignación (S1, S12).
    ///
    /// La distinción no se puede deducir de `creado_por`: el admin del
    /// dispositivo no tiene fila en `usuarios` y llega como `None`, igual que en
    /// el auto-registro. Por eso la decide la ruta, que es la única que sabe
    /// quién eligió la clave.
    pub fn crear_usuario_con_clave_de_tercero(
        &self,
        nuevo: &NuevoUsuario,
        rol: Rol,
        creado_por: Option<i64>,
    ) -> Result<Usuario, DbError> {
        self.crear_usuario_con_origen(nuevo, rol, creado_por, true)
    }

    fn crear_usuario_con_origen(
        &self,
        nuevo: &NuevoUsuario,
        rol: Rol,
        creado_por: Option<i64>,
        clave_ajena: bool,
    ) -> Result<Usuario, DbError> {
        let usuario = Self::normalizar_usuario(&nuevo.usuario)?;
        let nombre = Self::validar_nombre(&nuevo.nombre)?;
        Self::validar_password(&nuevo.password)?;

        // Un docente o un admin no cursa grado ni declara lengua de trabajo:
        // se ignoran aunque vengan en el cuerpo (el rol manda, S6).
        let (grado, idioma) = if rol == Rol::Estudiante {
            (
                Self::limpiar_opcional(&nuevo.grado),
                Self::limpiar_opcional(&nuevo.idioma),
            )
        } else {
            (None, None)
        };

        // Mismo algoritmo que `admin_usuarios`, en un solo sitio para todas las
        // escrituras de credencial (`hashear_password`).
        let hash = Self::hashear_password(&nuevo.password)?;

        let conn = self.conn()?;
        // Una sola regla para las tres rutas de alta: si el password no lo
        // eligió el dueño, es temporal (S1, S12).
        let emergencia = clave_ajena as i64;
        conn.execute(
            "INSERT INTO usuarios (usuario, nombre, grado, idioma, rol, credencial_hash, creado_por, credencial_emergencia) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                usuario,
                nombre,
                grado,
                idioma,
                rol.as_str(),
                hash,
                creado_por,
                emergencia
            ],
        )
        .map_err(|e| match &e {
            // UNIQUE(usuario): la credencial ya existe en el nodo.
            rusqlite::Error::SqliteFailure(err, Some(msg))
                if err.code == rusqlite::ErrorCode::ConstraintViolation
                    && msg.contains("usuarios.usuario") =>
            {
                DbError::Validacion("Ya existe una cuenta con ese usuario".into())
            }
            _ => DbError::Sqlite(e),
        })?;

        let id = conn.last_insert_rowid();
        Self::leer_usuario(&conn, id)
    }

    /// Autentica a un docente o estudiante contra `usuarios` (S3).
    ///
    /// Usuario desconocido y contraseña incorrecta devuelven el **mismo**
    /// mensaje: el login no puede decir qué parte falló. La cuenta inactiva se
    /// anuncia solo después de verificar la contraseña, para no revelar qué
    /// usuarios existen.
    ///
    /// Devuelve también si la credencial vigente es de emergencia (S12): el
    /// login la convierte en `debe_cambiar_password`.
    pub fn autenticar_usuario(
        &self,
        usuario: &str,
        password: &str,
    ) -> Result<CuentaAutenticada, DbError> {
        const CREDENCIAL_INVALIDA: &str = "Usuario o contraseña incorrectos";

        let buscado = usuario.trim().to_lowercase();
        if buscado.is_empty() || password.is_empty() {
            return Err(DbError::Validacion(CREDENCIAL_INVALIDA.into()));
        }

        let conn = self.conn()?;
        let fila = conn.query_row(
            "SELECT id, usuario, nombre, grado, idioma, rol, credencial_hash, estado, creado_en, \
             credencial_emergencia, credencial_version FROM usuarios WHERE usuario = ?1",
            params![buscado],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                ))
            },
        );
        let (
            id,
            usuario_guardado,
            nombre,
            grado,
            idioma,
            rol_texto,
            hash,
            estado,
            creado_en,
            emergencia,
            credencial_version,
        ) = match fila {
            Ok(fila) => fila,
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                return Err(DbError::Validacion(CREDENCIAL_INVALIDA.into()))
            }
            Err(e) => return Err(DbError::Sqlite(e)),
        };

        if !bcrypt::verify(password, &hash).unwrap_or(false) {
            return Err(DbError::Validacion(CREDENCIAL_INVALIDA.into()));
        }

        if estado != ESTADO_ACTIVO {
            return Err(DbError::Validacion(
                "La cuenta está inactiva. Consulta con tu docente.".into(),
            ));
        }

        let rol = Rol::from_str(&rol_texto)
            .map_err(|e| DbError::Validacion(format!("Rol inválido en la cuenta: {e}")))?;
        Ok(CuentaAutenticada {
            usuario: Usuario {
                id,
                usuario: usuario_guardado,
                nombre,
                grado,
                idioma,
                rol,
                estado,
                creado_en,
            },
            debe_cambiar_password: emergencia != 0,
            credencial_version,
        })
    }

    /// Lista las cuentas de un rol (el admin lista docentes; el docente,
    /// estudiantes). El nombre se repite (S3): `usuario` desempata.
    pub fn listar_usuarios_por_rol(&self, rol: Rol) -> Result<Vec<Usuario>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, usuario, nombre, grado, idioma, rol, estado, creado_en FROM usuarios \
             WHERE rol = ?1 ORDER BY nombre COLLATE NOCASE, usuario",
        )?;
        let usuarios = stmt
            .query_map(params![rol.as_str()], Self::fila_a_usuario)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(usuarios)
    }

    /// Cuenta real de una sesión, leída **en cada petición autenticada** (A3, A5).
    ///
    /// `None` cuando el `sub` del token no tiene fila en `usuarios`: es el caso
    /// del admin del dispositivo, que vive en `admin_usuarios`. Quién decide que
    /// esa ausencia es una sesión de administrador es `auth::AuthLayer`, y sólo
    /// cuando el token no declara rol; un token con rol cuya fila desapareció no
    /// se convierte en admin por esta vía.
    ///
    /// **Coste asumido:** una lectura de `usuarios` por petición autenticada. En
    /// un nodo escolar son decenas de cuentas y un `SELECT` por índice único de
    /// una base local; es el precio de que una baja o un cambio de rol surtan
    /// efecto de inmediato en lugar de esperar a que caduque un token de 24 h.
    ///
    /// **Punto único de extensión (A4):** el token de la sesión lleva la
    /// `credencial_version` con la que se emitió; el llamante (`auth::AuthLayer`)
    /// la compara contra esta y rechaza la petición si difieren. Aquí sólo se
    /// lee la fila: la decisión de rechazar vive en la capa de autenticación.
    pub fn cuenta_de_sesion(&self, usuario: &str) -> Result<Option<CuentaDeSesion>, DbError> {
        let conn = self.conn()?;
        match conn.query_row(
            "SELECT id, rol, estado, credencial_version FROM usuarios WHERE usuario = ?1",
            params![usuario.trim().to_lowercase()],
            |row| {
                Ok(CuentaDeSesion {
                    id: row.get(0)?,
                    rol: row.get(1)?,
                    estado: row.get(2)?,
                    credencial_version: row.get(3)?,
                })
            },
        ) {
            Ok(cuenta) => Ok(Some(cuenta)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    /// Fila propia con la marca de emergencia, para `GET /api/usuarios/me` (S8, S12).
    ///
    /// `None` cuando el token no tiene fila en `usuarios`: el admin del
    /// dispositivo. Esa sesión no tiene perfil que leer, y la capa HTTP lo dice
    /// con un 400 explícito (nunca un 401, que se leería como sesión vencida).
    pub fn perfil_propio(&self, usuario: &str) -> Result<Option<PerfilUsuario>, DbError> {
        let conn = self.conn()?;
        match conn.query_row(
            "SELECT id, usuario, nombre, grado, idioma, rol, estado, credencial_emergencia \
             FROM usuarios WHERE usuario = ?1",
            params![usuario.trim().to_lowercase()],
            |row| {
                Ok(PerfilUsuario {
                    id: row.get(0)?,
                    usuario: row.get(1)?,
                    nombre: row.get(2)?,
                    grado: row.get(3)?,
                    idioma: row.get(4)?,
                    rol: Self::rol_de_texto(row.get(5)?, 5)?,
                    estado: row.get(6)?,
                    credencial_emergencia: row.get(7)?,
                })
            },
        ) {
            Ok(perfil) => Ok(Some(perfil)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    /// Edita el perfil propio (`PUT /api/usuarios/me`): nombre para todos,
    /// `grado` e `idioma` sólo para estudiantes (S8, S9).
    ///
    /// `usuario` no aparece aquí a propósito: es inmutable para todos, incluido
    /// el admin, porque cambiarlo es cambiar de persona. Un docente que manda
    /// `grado` o `idioma` es un error de formulario (422), no algo que se
    /// ignore en silencio: el docente no tiene esos campos (S7).
    ///
    /// El UPDATE es una sola sentencia con `CASE`: no hay lectura-modificación
    /// -escritura, así que un campo que no viene en el cuerpo **no** se pisa.
    pub fn actualizar_perfil(
        &self,
        usuario: &str,
        cambios: &ActualizarPerfil,
    ) -> Result<Usuario, DbError> {
        let (id, rol) = self.id_y_rol_usuario(usuario)?.ok_or_else(|| {
            DbError::NoEncontrado("Esta sesión no tiene una cuenta de usuario que editar".into())
        })?;

        let es_estudiante = rol == "estudiante";
        if !es_estudiante && (cambios.grado.is_some() || cambios.idioma.is_some()) {
            return Err(DbError::Validacion(if rol == "docente" {
                "Un docente no cursa grado".into()
            } else {
                "El rol de esta cuenta no cursa grado".into()
            }));
        }

        let nombre = match &cambios.nombre {
            Some(nombre) => Some(Self::validar_nombre(nombre)?),
            None => None,
        };
        let grado = (
            es_estudiante && cambios.grado.is_some(),
            Self::limpiar_opcional(&cambios.grado),
        );
        let idioma = (
            es_estudiante && cambios.idioma.is_some(),
            Self::limpiar_opcional(&cambios.idioma),
        );

        let conn = self.conn()?;
        conn.execute(
            "UPDATE usuarios SET \
               nombre = COALESCE(?2, nombre), \
               grado  = CASE WHEN ?3 = 1 THEN ?5 ELSE grado  END, \
               idioma = CASE WHEN ?4 = 1 THEN ?6 ELSE idioma END \
             WHERE id = ?1",
            params![
                id,
                nombre,
                grado.0 as i64,
                idioma.0 as i64,
                grado.1,
                idioma.1
            ],
        )?;
        Self::leer_usuario(&conn, id)
    }

    /// Cambia la credencial propia verificando la actual (`PUT
    /// /api/usuarios/me/credencial`, S10).
    ///
    /// Sin la contraseña actual, una sesión abierta en una tablet compartida
    /// bastaría para quedarse con la cuenta para siempre. La comprobación **no**
    /// toca ningún limitador de login: verificar la clave dentro de una sesión
    /// ya abierta no es un intento de entrada, y no debe bloquear la cuenta.
    ///
    /// El cambio apaga `credencial_emergencia` (S12): la clave vuelve a ser sólo
    /// del alumno, y se audita a sí mismo.
    pub fn cambiar_credencial_propia(
        &self,
        usuario: &str,
        actual: &str,
        nueva: &str,
    ) -> Result<CambioCredencial, DbError> {
        let (id, _rol) = self.id_y_rol_usuario(usuario)?.ok_or_else(|| {
            DbError::NoEncontrado("Esta sesión no tiene una cuenta de usuario que editar".into())
        })?;

        // La regla de la nueva se valida antes de leer el hash: un cuerpo
        // inválido no gasta una verificación bcrypt ni una escritura.
        Self::validar_password(nueva)?;

        let hash: String = {
            let conn = self.conn()?;
            conn.query_row(
                "SELECT credencial_hash FROM usuarios WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )?
        };

        if !bcrypt::verify(actual, &hash).unwrap_or(false) {
            return Ok(CambioCredencial::ActualIncorrecta);
        }

        self.escribir_credencial(id, nueva, Some(id), false)?;
        Ok(CambioCredencial::Hecho)
    }

    /// Reasigna la contraseña de cualquier cuenta (S10: el admin ayuda a quien la
    /// olvidó).
    ///
    /// Deja `credencial_emergencia = 1`: quien la reasigna conoce la clave nueva,
    /// así que el dueño tiene que cambiarla al entrar (S12). `actor` es la fila
    /// del admin que la reasigna, o `None` para el admin del dispositivo, que no
    /// tiene fila en `usuarios`.
    pub fn reasignar_credencial(
        &self,
        id: i64,
        nueva: &str,
        actor: Option<i64>,
    ) -> Result<(), DbError> {
        if self.rol_de_usuario_id(id)?.is_none() {
            return Err(DbError::NoEncontrado(format!(
                "No existe una cuenta con id {id}"
            )));
        }
        self.escribir_credencial(id, nueva, actor, true)
    }

    /// Contraseña de emergencia de un alumno, puesta por un docente (S11).
    ///
    /// Sólo estudiantes: el docente no reasigna claves de otros docentes ni del
    /// admin (eso es de S10 y de la ruta del admin). Igual que
    /// `reasignar_credencial`, enciende la marca y audita al actor — aquí, el
    /// docente.
    ///
    /// **No** crea ninguna sesión ni emite token: es una escritura y nada más.
    /// El alumno entra por su cuenta y cambia la clave. Que el docente no abra
    /// sesión en la UI no cambia el hecho de que conoce la clave: por eso queda
    /// auditada y marcada.
    pub fn credencial_de_emergencia(
        &self,
        id: i64,
        nueva: &str,
        docente: Option<i64>,
    ) -> Result<(), DbError> {
        match self.rol_de_usuario_id(id)?.as_deref() {
            None => Err(DbError::NoEncontrado(format!(
                "No existe una cuenta con id {id}"
            ))),
            Some("estudiante") => self.escribir_credencial(id, nueva, docente, true),
            Some(_) => Err(DbError::Validacion(
                "Esa cuenta no es de un estudiante: la contraseña de emergencia es sólo para alumnos"
                    .into(),
            )),
        }
    }

    /// Estudiantes del nodo para el panel del docente, con búsqueda opcional
    /// (`GET /api/profesor/usuarios`, S11).
    ///
    /// Filtra sólo `rol = 'estudiante'`: un docente no aparece en la nómina de
    /// alumnos. `q` es una subcadena sin distinguir mayúsculas sobre `usuario`
    /// **o** `nombre` (S3: el nombre se repite, el usuario no).
    ///
    /// El plegado de mayúsculas se hace en Rust, no con `LIKE`: el `lower()` de
    /// SQLite sólo pliega ASCII, así que «PÉREZ» no encontraría «Pérez». La
    /// lista de un nodo escolar son decenas de filas, no millones.
    ///
    /// Ordena por `nombre COLLATE NOCASE` y desempata por `usuario`, igual que
    /// `listar_usuarios_por_rol`, para que dos «Ana Pérez» queden en un orden
    /// estable. Nunca devuelve el hash.
    pub fn buscar_estudiantes(&self, q: Option<&str>) -> Result<Vec<EstudianteListado>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, usuario, nombre, grado, idioma, estado, credencial_emergencia \
             FROM usuarios WHERE rol = 'estudiante' \
             ORDER BY nombre COLLATE NOCASE, usuario",
        )?;
        let estudiantes = stmt
            .query_map([], |row| {
                Ok(EstudianteListado {
                    id: row.get(0)?,
                    usuario: row.get(1)?,
                    nombre: row.get(2)?,
                    grado: row.get(3)?,
                    idioma: row.get(4)?,
                    estado: row.get(5)?,
                    credencial_emergencia: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;

        // `trim` antes de decidir: un `?q=` vacío o de espacios es «sin filtro».
        let buscado = q.map(|t| t.trim().to_lowercase()).unwrap_or_default();
        if buscado.is_empty() {
            return Ok(estudiantes);
        }
        Ok(estudiantes
            .into_iter()
            .filter(|e| {
                e.usuario.to_lowercase().contains(&buscado)
                    || e.nombre.to_lowercase().contains(&buscado)
            })
            .collect())
    }

    /// Id y rol de una cuenta. El rol decide si la cuenta puede escribir un
    /// intento: solo un estudiante produce un intento propio (S13, R3-001).
    pub fn id_y_rol_usuario(&self, usuario: &str) -> Result<Option<(i64, String)>, DbError> {
        let conn = self.conn()?;
        match conn.query_row(
            "SELECT id, rol FROM usuarios WHERE usuario = ?1",
            params![usuario.trim().to_lowercase()],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        ) {
            Ok(valor) => Ok(Some(valor)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    // ── intentos (S5, S13) ──────────────────────────────────────

    /// Busca el intento de una `clave_idempotencia` y a quién pertenece.
    ///
    /// La tabla tiene `UNIQUE (clave_idempotencia)` global (006_usuarios.sql),
    /// así que se devuelve también el `quiz_id` guardado: reutilizar la misma
    /// clave en otra actividad no es un reenvío y no puede pasar por tal
    /// (R3-002).
    fn intento_por_clave(
        conn: &Connection,
        clave: &str,
    ) -> Result<Option<(i64, i64, IntentoGuardado)>, DbError> {
        let fila = conn.query_row(
            "SELECT usuario_id, quiz_id, id, numero, respuestas, porcentaje, correctas, total \
             FROM intentos WHERE clave_idempotencia = ?1",
            params![clave],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    IntentoGuardado {
                        id: row.get(2)?,
                        numero: row.get(3)?,
                        respuestas: row.get(4)?,
                        porcentaje: row.get(5)?,
                        correctas: row.get(6)?,
                        total: row.get(7)?,
                        reenviado: true,
                    },
                ))
            },
        );
        match fila {
            Ok(fila) => Ok(Some(fila)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    /// Guarda un intento ya calificado (S13).
    ///
    /// Los datos llegan agrupados en [`NuevoIntento`], un nombre por campo, así
    /// que la firma no depende del orden de ocho valores sueltos.
    ///
    /// Reglas que impone, todas **dentro de la misma transacción** `IMMEDIATE`:
    /// - Primero el reenvío: misma `clave_idempotencia` + mismo alumno ⇒ se
    ///   devuelve el intento ya guardado (`reenviado: true`), sin insertar, y el
    ///   techo **nunca** lo rechaza (S13, S17).
    /// - Después el techo (`limite`, S17): si el alumno ya tiene `n` filas en
    ///   esta actividad se aborta con `DbError::LimiteAlcanzado`. La cuenta va
    ///   dentro de la transacción a propósito: fuera de ella dos envíos
    ///   simultáneos la pasan los dos y guardan dos filas.
    /// - `numero` correlaciona por `(quiz_id, usuario_id)`: `MAX(numero) + 1`.
    /// - Sin clave del cliente se compone una estable y determinista
    ///   (`srv-{quiz}-{alumno}-{numero}`), nunca un valor aleatorio.
    /// - La carrera por el mismo `numero` se reintenta **una** vez.
    ///
    /// `limite`: `None` = los intentos que el alumno quiera; `Some(n)` = techo
    /// de `n` filas guardadas, igual que `quizzes.intentos_permitidos`.
    ///
    /// Solo inserta: el trigger `intentos_inmutables` (BEFORE UPDATE) no puede
    /// dispararse desde aquí.
    pub fn guardar_intento(&self, nuevo: &NuevoIntento<'_>) -> Result<IntentoGuardado, DbError> {
        let NuevoIntento {
            quiz_id,
            usuario_id,
            clave_idempotencia,
            respuestas_json,
            porcentaje,
            correctas,
            total,
            limite,
        } = *nuevo;

        let clave = match clave_idempotencia.map(str::trim).filter(|c| !c.is_empty()) {
            Some(clave) if clave.chars().count() > 200 => {
                return Err(DbError::Validacion(
                    "La clave de idempotencia no puede superar 200 caracteres".into(),
                ))
            }
            Some(clave) => Some(clave.to_string()),
            None => None,
        };

        let mut ultimo_error: Option<rusqlite::Error> = None;
        for intento in 0..=1 {
            let mut conn = self.conn()?;
            // `IMMEDIATE` serializa a los escritores antes de leer el MAX: sin eso
            // dos envíos simultáneos pueden calcular el mismo `numero`. El
            // reintento de abajo cubre lo que quede.
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;

            // (a) El reenvío va primero y gana siempre: la misma clave de este
            // alumno en esta actividad es el mismo intento, y el techo no puede
            // rechazarlo (S17: «un reenvío del mismo intento no consume uno
            // nuevo»).
            if let Some(clave) = &clave {
                if let Some(guardado) = Self::intento_ya_guardado(&tx, clave, usuario_id, quiz_id)?
                {
                    return Ok(guardado);
                }
            }

            // (b) El techo se cuenta aquí dentro, sobre las filas guardadas. Si
            // viviera antes de `BEGIN IMMEDIATE` dos envíos simultáneos lo
            // pasarían los dos y guardarían dos filas.
            if let Some(limite) = limite {
                let guardados = Self::contar_intentos_en(&tx, quiz_id, usuario_id)?;
                if guardados >= limite {
                    return Err(DbError::LimiteAlcanzado(mensaje_techo_alcanzado(limite)));
                }
            }

            let numero: i64 = tx.query_row(
                "SELECT COALESCE(MAX(numero), 0) + 1 FROM intentos \
                 WHERE quiz_id = ?1 AND usuario_id = ?2",
                params![quiz_id, usuario_id],
                |row| row.get(0),
            )?;
            let clave_final = clave
                .clone()
                .unwrap_or_else(|| format!("srv-{quiz_id}-{usuario_id}-{numero}"));

            let insercion = tx.execute(
                "INSERT INTO intentos \
                 (quiz_id, usuario_id, numero, clave_idempotencia, respuestas, porcentaje, correctas, total) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    quiz_id,
                    usuario_id,
                    numero,
                    clave_final,
                    respuestas_json,
                    porcentaje,
                    correctas,
                    total
                ],
            );

            match insercion {
                Ok(_) => {
                    let id = tx.last_insert_rowid();
                    tx.commit()?;
                    return Ok(IntentoGuardado {
                        id,
                        numero,
                        respuestas: respuestas_json.to_string(),
                        porcentaje,
                        correctas,
                        total,
                        reenviado: false,
                    });
                }
                Err(e) => {
                    // Rollback explícito: la transacción muere sin escribir nada.
                    drop(tx);
                    // La clave la ganó otro envío concurrente: mismo intento.
                    if let Some(clave) = &clave {
                        if let Some(guardado) =
                            Self::intento_ya_guardado(&conn, clave, usuario_id, quiz_id)?
                        {
                            return Ok(guardado);
                        }
                    }
                    let colision_numero = matches!(
                        &e,
                        rusqlite::Error::SqliteFailure(err, Some(msg))
                            if err.code == rusqlite::ErrorCode::ConstraintViolation
                                && msg.contains("intentos.numero")
                    );
                    ultimo_error = Some(e);
                    if !colision_numero || intento == 1 {
                        break;
                    }
                }
            }
        }

        Err(DbError::Sqlite(
            ultimo_error.expect("un intento solo falla cuando hay error guardado"),
        ))
    }

    /// Intento ya guardado con esa clave, si la clave es de este alumno **y de
    /// esta misma actividad**.
    fn intento_ya_guardado(
        conn: &Connection,
        clave: &str,
        usuario_id: i64,
        quiz_id: i64,
    ) -> Result<Option<IntentoGuardado>, DbError> {
        match Self::intento_por_clave(conn, clave)? {
            Some((dueno, quiz_guardado, guardado))
                if dueno == usuario_id && quiz_guardado == quiz_id =>
            {
                Ok(Some(guardado))
            }
            // Misma clave, mismo alumno, otra actividad: no es un reenvío.
            Some((dueno, _, _)) if dueno == usuario_id => Err(DbError::Validacion(
                "Esa clave de idempotencia ya se usó en otra actividad".into(),
            )),
            Some(_) => Err(DbError::Validacion(
                "Esa clave de idempotencia ya pertenece a otro intento".into(),
            )),
            None => Ok(None),
        }
    }

    /// Intentos guardados de este alumno en esta actividad, leídos con la
    /// conexión (o transacción) de quien llama (S17).
    ///
    /// Cuenta **filas**, no envíos: un reenvío con la misma
    /// `clave_idempotencia` no inserta fila, y un envío que nunca llegó al
    /// servidor no dejó ninguna, así que no gastó un intento.
    fn contar_intentos_en(
        conn: &Connection,
        quiz_id: i64,
        usuario_id: i64,
    ) -> Result<i64, DbError> {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM intentos WHERE quiz_id = ?1 AND usuario_id = ?2",
            params![quiz_id, usuario_id],
            |row| row.get(0),
        )?)
    }

    /// Historial propio: no devuelve respuestas ni claves de idempotencia.
    pub fn historial_estudiante(
        &self,
        usuario_id: i64,
        antes_de: i64,
    ) -> Result<Vec<serde_json::Value>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT i.id, i.quiz_id, q.titulo, i.numero, i.porcentaje, \
                    i.correctas, i.total, i.enviado_en \
             FROM intentos i JOIN quizzes q ON q.id = i.quiz_id \
             WHERE i.usuario_id = ?1 AND i.id < ?2 \
             ORDER BY i.id DESC LIMIT 51",
        )?;
        let filas = stmt.query_map(params![usuario_id, antes_de], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, i64>(0)?,
                "quiz_id": row.get::<_, i64>(1)?,
                "titulo": row.get::<_, String>(2)?,
                "numero": row.get::<_, i64>(3)?,
                "porcentaje": row.get::<_, f64>(4)?,
                "correctas": row.get::<_, i64>(5)?,
                "total": row.get::<_, i64>(6)?,
                "enviado_en": row.get::<_, String>(7)?
            }))
        })?;
        Ok(filas.collect::<Result<Vec<_>, _>>()?)
    }

    /// Nómina de una actividad (S5): quién envió al menos un intento.
    ///
    /// Solo estudiantes: un intento de un docente o del admin no es un
    /// participante del aula. Orden por nombre visible y `usuario` para
    /// desempatar dos "Juan Pérez" (S3).
    pub fn listar_participantes_por_quiz(
        &self,
        quiz_id: i64,
    ) -> Result<Vec<ParticipanteQuiz>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT u.usuario, u.nombre, u.grado, COUNT(i.id) AS intentos, \
                    MAX(i.porcentaje) AS mejor_porcentaje, \
                    MAX(i.enviado_en) AS ultimo_enviado_en \
             FROM intentos i JOIN usuarios u ON u.id = i.usuario_id \
             WHERE i.quiz_id = ?1 AND u.rol = 'estudiante' \
             GROUP BY i.usuario_id \
             ORDER BY u.nombre COLLATE NOCASE, u.usuario",
        )?;
        let filas = stmt.query_map(params![quiz_id], |row| {
            Ok(ParticipanteQuiz {
                usuario: row.get(0)?,
                nombre: row.get(1)?,
                grado: row.get(2)?,
                intentos: row.get(3)?,
                mejor_porcentaje: row.get(4)?,
                ultimo_enviado_en: row.get(5)?,
            })
        })?;
        Ok(filas.collect::<Result<Vec<_>, _>>()?)
    }

    /// `propietario` de un cuestionario, sin filtrar por quién pregunta.
    ///
    /// `obtener_quiz` exige ser el dueño; la nómina necesita primero saber de
    /// quién es el quiz para poder responder 403 (o 404 si no existe). Quién
    /// puede reclamar ese propietario lo decide `propietario_reclamable` (A6).
    pub fn propietario_de_quiz(&self, quiz_id: i64) -> Result<Option<String>, DbError> {
        let conn = self.conn()?;
        match conn.query_row(
            "SELECT propietario FROM quizzes WHERE id = ?1",
            params![quiz_id],
            |row| row.get::<_, String>(0),
        ) {
            Ok(propietario) => Ok(Some(propietario)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(DbError::Sqlite(e)),
        }
    }

    // ── contenido ────────────────────────────────────────────────────

    fn ejecutar_migraciones_content(conn: &mut Connection) -> Result<(), DbError> {
        let sql = include_str!("../migrations/003_content.sql");
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.commit()?;
        tracing::info!("Migraciones de contenido ejecutadas");
        Ok(())
    }

    pub fn total_videos(&self) -> Result<i64, DbError> {
        let conn = self.conn()?;
        Ok(
            conn.query_row("SELECT COUNT(*) FROM videos WHERE activo=1", [], |r| {
                r.get(0)
            })?,
        )
    }

    pub fn total_archivos(&self) -> Result<i64, DbError> {
        let conn = self.conn()?;
        Ok(conn.query_row("SELECT COUNT(*) FROM archivos", [], |r| r.get(0))?)
    }

    pub fn insertar_curso(
        &self,
        titulo: &str,
        descripcion: &str,
        categoria: &str,
        archivo_path: &str,
    ) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute("INSERT INTO cursos (titulo, descripcion, categoria, archivo_path) VALUES (?1, ?2, ?3, ?4)",
            params![titulo, descripcion, categoria, archivo_path])?;
        Ok(())
    }

    pub fn actualizar_curso(
        &self,
        id: i64,
        titulo: &str,
        descripcion: &str,
        categoria: &str,
        archivo_path: &str,
    ) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute("UPDATE cursos SET titulo=?1, descripcion=?2, categoria=?3, archivo_path=?4 WHERE id=?5",
            params![titulo, descripcion, categoria, archivo_path, id])?;
        Ok(())
    }

    pub fn eliminar_curso(&self, id: i64) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute("DELETE FROM cursos WHERE id=?1", params![id])?;
        Ok(())
    }

    pub fn insertar_video(
        &self,
        titulo: &str,
        canal: &str,
        duracion: &str,
        thumbnail: &str,
        categoria: &str,
        archivo: &str,
    ) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute("INSERT INTO videos (titulo, canal, duracion, thumbnail, categoria, archivo) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![titulo, canal, duracion, thumbnail, categoria, archivo])?;
        Ok(())
    }

    pub fn eliminar_video(&self, id: i64) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute("DELETE FROM videos WHERE id=?1", params![id])?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn insertar_archivo(
        &self,
        tipo: &str,
        nombre: &str,
        ruta: &str,
        tamano: i64,
        mime: &str,
    ) -> Result<(), DbError> {
        let conn = self.conn()?;
        conn.execute("INSERT INTO archivos (tipo, nombre_original, ruta_archivo, tamano, mime_type) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![tipo, nombre, ruta, tamano, mime])?;
        Ok(())
    }
    pub fn listar_archivos(&self) -> Result<Vec<ArchivoResponse>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare("SELECT id, tipo, nombre_original, ruta_archivo, tamano, mime_type FROM archivos ORDER BY id DESC")?;
        let items = stmt
            .query_map([], |row| {
                Ok(ArchivoResponse {
                    id: row.get(0)?,
                    tipo: row.get(1)?,
                    nombre_original: row.get(2)?,
                    ruta_archivo: row.get(3)?,
                    tamano: row.get(4)?,
                    mime_type: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(items)
    }

    // ── búsqueda full-text ──────────────────────────────────────────

    fn ejecutar_migraciones_search(conn: &mut Connection) -> Result<(), DbError> {
        let sql = include_str!("../migrations/004_search.sql");
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.commit()?;
        tracing::info!("Índices FTS5 creados");
        Ok(())
    }

    /// Re-indexa contenido existente en los índices FTS5
    fn reindex_search(conn: &mut Connection) -> Result<(), DbError> {
        let tx = conn.transaction()?;
        tx.execute("INSERT INTO cursos_fts(cursos_fts) VALUES('rebuild')", [])?;
        tx.execute("INSERT INTO videos_fts(videos_fts) VALUES('rebuild')", [])?;
        tx.execute(
            "INSERT INTO biblioteca_fts(biblioteca_fts) VALUES('rebuild')",
            [],
        )?;
        tx.execute(
            "INSERT INTO diccionario_fts(diccionario_fts) VALUES('rebuild')",
            [],
        )?;
        tx.commit()?;
        tracing::info!("Índices FTS5 reconstruidos (cursos, videos, biblioteca, diccionario)");
        Ok(())
    }

    /// Búsqueda full-text en cursos, videos y biblioteca.
    /// Retorna resultados combinados ordenados por relevancia.
    pub fn buscar(&self, query: &str, limite: i64) -> Result<Vec<SearchResult>, DbError> {
        let conn = self.conn()?;
        let mut resultados = Vec::new();

        // Buscar en cursos
        if let Ok(mut stmt) = conn.prepare(
            "SELECT c.id, c.titulo, c.descripcion, c.categoria, rank
             FROM cursos_fts f
             JOIN cursos c ON c.id = f.rowid
             WHERE cursos_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        ) {
            if let Ok(rows) = stmt.query_map(params![query, limite], |row| {
                Ok(SearchResult {
                    tipo: "curso".into(),
                    id: row.get(0)?,
                    titulo: row.get(1)?,
                    descripcion: row.get(2)?,
                    categoria: row.get(3)?,
                    rango: Some(row.get::<_, f64>(4).unwrap_or(0.0) as i64),
                    archivo_path: None,
                })
            }) {
                for r in rows.flatten() {
                    resultados.push(r);
                }
            }
        }

        // Buscar en videos
        if let Ok(mut stmt) = conn.prepare(
            "SELECT v.id, v.titulo, v.categoria, v.canal, rank
             FROM videos_fts f
             JOIN videos v ON v.id = f.rowid
             WHERE videos_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        ) {
            if let Ok(rows) = stmt.query_map(params![query, limite], |row| {
                Ok(SearchResult {
                    tipo: "video".into(),
                    id: row.get(0)?,
                    titulo: row.get(1)?,
                    descripcion: row.get::<_, String>(3).unwrap_or_default(),
                    categoria: row.get(2)?,
                    rango: Some(row.get::<_, f64>(4).unwrap_or(0.0) as i64),
                    archivo_path: None,
                })
            }) {
                for r in rows.flatten() {
                    resultados.push(r);
                }
            }
        }

        // Buscar en biblioteca
        if let Ok(mut stmt) = conn.prepare(
            "SELECT b.id, b.titulo, b.descripcion, b.categoria, b.archivo_path, rank
             FROM biblioteca_fts f
             JOIN biblioteca b ON b.id = f.rowid
             WHERE biblioteca_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        ) {
            if let Ok(rows) = stmt.query_map(params![query, limite], |row| {
                Ok(SearchResult {
                    tipo: "libro".into(),
                    id: row.get(0)?,
                    titulo: row.get(1)?,
                    descripcion: row.get(2)?,
                    categoria: row.get(3)?,
                    rango: Some(row.get::<_, f64>(5).unwrap_or(0.0) as i64),
                    archivo_path: Some(row.get(4)?),
                })
            }) {
                for r in rows.flatten() {
                    resultados.push(r);
                }
            }
        }

        // Ordenar por relevancia (menor rank = más relevante en FTS5)
        resultados.sort_by_key(|a| a.rango);
        resultados.truncate(limite as usize);

        Ok(resultados)
    }

    // ── biblioteca ────────────────────────────────────────────────────

    /// Búsqueda full-text exclusiva en la biblioteca digital.
    #[allow(dead_code)]
    pub fn buscar_en_biblioteca(
        &self,
        query: &str,
        limite: i64,
    ) -> Result<Vec<SearchResult>, DbError> {
        let conn = self.conn()?;
        let mut resultados = Vec::new();

        let mut stmt = conn.prepare(
            "SELECT b.id, b.titulo, b.descripcion, b.categoria, b.archivo_path, rank
             FROM biblioteca_fts f
             JOIN biblioteca b ON b.id = f.rowid
             WHERE biblioteca_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        )?;

        let rows = stmt.query_map(params![query, limite], |row| {
            Ok(SearchResult {
                tipo: "libro".into(),
                id: row.get(0)?,
                titulo: row.get(1)?,
                descripcion: row.get(2)?,
                categoria: row.get(3)?,
                rango: Some(row.get::<_, f64>(5).unwrap_or(0.0) as i64),
                archivo_path: Some(row.get(4)?),
            })
        })?;

        for r in rows {
            resultados.push(r?);
        }

        Ok(resultados)
    }

    pub fn listar_biblioteca(&self) -> Result<Vec<SearchResult>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, titulo, descripcion, categoria, archivo_path FROM biblioteca ORDER BY id DESC"
        )?;
        let items = stmt
            .query_map([], |row| {
                Ok(SearchResult {
                    tipo: "libro".into(),
                    id: row.get(0)?,
                    titulo: row.get(1)?,
                    descripcion: row.get(2)?,
                    categoria: row.get(3)?,
                    rango: None,
                    archivo_path: Some(row.get(4)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(items)
    }

    // ── diccionario ──────────────────────────────────────────────────

    pub fn buscar_en_diccionario(
        &self,
        query: &str,
        limite: i64,
    ) -> Result<Vec<serde_json::Value>, DbError> {
        let conn = self.conn()?;
        let exacta = conn.query_row(
            "SELECT id, palabra, definicion, tipo, categoria, sinonimos, antonimos, relacionadas
             FROM diccionario WHERE palabra = ?1 LIMIT 1",
            params![query],
            |row| {
                Ok(serde_json::json!({
                    "id": row.get::<_, i64>(0)?,
                    "palabra": row.get::<_, String>(1)?,
                    "definicion": row.get::<_, String>(2)?,
                    "tipo": row.get::<_, String>(3)?,
                    "categoria": row.get::<_, String>(4)?,
                    "sinonimos": row.get::<_, String>(5)?,
                    "antonimos": row.get::<_, String>(6)?,
                    "relacionadas": row.get::<_, String>(7)?,
                    "coincidencia": "exacta",
                }))
            },
        );
        if let Ok(entry) = exacta {
            return Ok(vec![entry]);
        }
        let fts_query = format!(
            "\"{}\" OR {}*",
            query.replace('"', ""),
            query.replace('"', "")
        );
        let mut stmt = conn.prepare(
            "SELECT d.id, d.palabra, d.definicion, d.tipo, d.categoria,
                    d.sinonimos, d.antonimos, d.relacionadas, rank
             FROM diccionario_fts f JOIN diccionario d ON d.id = f.rowid
             WHERE diccionario_fts MATCH ?1 ORDER BY rank LIMIT ?2",
        )?;
        let results = stmt
            .query_map(params![fts_query, limite], |row| {
                Ok(serde_json::json!({
                    "id": row.get::<_, i64>(0)?,
                    "palabra": row.get::<_, String>(1)?,
                    "definicion": row.get::<_, String>(2)?,
                    "tipo": row.get::<_, String>(3)?,
                    "categoria": row.get::<_, String>(4)?,
                    "sinonimos": row.get::<_, String>(5)?,
                    "antonimos": row.get::<_, String>(6)?,
                    "relacionadas": row.get::<_, String>(7)?,
                    "coincidencia": "fts",
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(results)
    }

    pub fn sugerir_palabras(
        &self,
        prefijo: &str,
        limite: i64,
    ) -> Result<Vec<serde_json::Value>, DbError> {
        let conn = self.conn()?;
        let pattern = format!("{prefijo}%");
        let mut stmt = conn.prepare(
            "SELECT DISTINCT palabra FROM diccionario WHERE palabra LIKE ?1 ORDER BY palabra LIMIT ?2",
        )?;
        let results = stmt
            .query_map(params![pattern, limite], |row| {
                Ok(serde_json::json!({"palabra": row.get::<_, String>(0)?}))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(results)
    }

    pub fn palabra_del_dia(&self) -> Result<serde_json::Value, DbError> {
        let conn = self.conn()?;
        let entry = conn.query_row(
            "SELECT id, palabra, definicion, tipo, categoria, sinonimos, antonimos, relacionadas
             FROM diccionario WHERE categoria = 'general' AND definicion != ''
             ORDER BY RANDOM() LIMIT 1",
            [],
            |row| {
                Ok(serde_json::json!({
                    "id": row.get::<_, i64>(0)?,
                    "palabra": row.get::<_, String>(1)?,
                    "definicion": row.get::<_, String>(2)?,
                    "tipo": row.get::<_, String>(3)?,
                    "categoria": row.get::<_, String>(4)?,
                    "sinonimos": row.get::<_, String>(5)?,
                    "antonimos": row.get::<_, String>(6)?,
                    "relacionadas": row.get::<_, String>(7)?,
                }))
            },
        )?;
        Ok(entry)
    }

    // ── profesor ──────────────────────────────────────────────────

    pub fn listar_estudiantes(&self) -> Result<Vec<serde_json::Value>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT p.usuario, COUNT(p.curso_id) as cursos_iniciados,
                    ROUND(AVG(p.porcentaje), 1) as promedio,
                    MAX(p.ultima_vez) as ultima_actividad
             FROM progreso p GROUP BY p.usuario ORDER BY ultima_actividad DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(serde_json::json!({
                "usuario": row.get::<_, String>(0)?,
                "cursos_iniciados": row.get::<_, i64>(1)?,
                "promedio": row.get::<_, f64>(2)?,
                "ultima_actividad": row.get::<_, String>(3)?,
            }))
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn progreso_completo(&self) -> Result<Vec<serde_json::Value>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT p.id, p.usuario, p.curso_id, c.titulo, c.categoria,
                    p.porcentaje, p.ultima_vez
             FROM progreso p JOIN cursos c ON c.id = p.curso_id
             ORDER BY p.ultima_vez DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, i64>(0)?, "usuario": row.get::<_, String>(1)?,
                "curso_id": row.get::<_, i64>(2)?, "curso_titulo": row.get::<_, String>(3)?,
                "curso_categoria": row.get::<_, String>(4)?,
                "porcentaje": row.get::<_, f64>(5)?, "ultima_vez": row.get::<_, String>(6)?,
            }))
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }

    pub fn progreso_estudiante(&self, usuario: &str) -> Result<Vec<serde_json::Value>, DbError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT p.id, p.usuario, p.curso_id, c.titulo, c.categoria,
                    p.porcentaje, p.ultima_vez
             FROM progreso p JOIN cursos c ON c.id = p.curso_id
             WHERE p.usuario = ?1 ORDER BY p.porcentaje DESC",
        )?;
        let rows = stmt.query_map(params![usuario], |row| {
            Ok(serde_json::json!({
                "id": row.get::<_, i64>(0)?, "usuario": row.get::<_, String>(1)?,
                "curso_id": row.get::<_, i64>(2)?, "curso_titulo": row.get::<_, String>(3)?,
                "curso_categoria": row.get::<_, String>(4)?,
                "porcentaje": row.get::<_, f64>(5)?, "ultima_vez": row.get::<_, String>(6)?,
            }))
        })?;
        let mut results = Vec::new();
        for r in rows {
            results.push(r?);
        }
        Ok(results)
    }
    pub fn exportar_csv(&self) -> Result<String, DbError> {
        let data = self.progreso_completo()?;
        let mut csv = String::from("usuario,curso,porcentaje,ultima_vez\n");
        for row in &data {
            csv.push_str(&format!(
                "{},{},{},{}\n",
                escape_csv(row["usuario"].as_str().unwrap_or("")),
                escape_csv(row["curso_titulo"].as_str().unwrap_or("")),
                row["porcentaje"].as_f64().unwrap_or(0.0),
                escape_csv(row["ultima_vez"].as_str().unwrap_or("")),
            ));
        }
        Ok(csv)
    }

    pub fn estadisticas_docente(&self) -> Result<serde_json::Value, DbError> {
        let conn = self.conn()?;
        let total_estudiantes: i64 = conn
            .query_row("SELECT COUNT(DISTINCT usuario) FROM progreso", [], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        let total_progresos: i64 = conn
            .query_row("SELECT COUNT(*) FROM progreso", [], |r| r.get(0))
            .unwrap_or(0);
        let promedio_general: f64 = conn
            .query_row(
                "SELECT COALESCE(ROUND(AVG(porcentaje), 1), 0.0) FROM progreso",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0.0);
        let cursos_activos: i64 = conn
            .query_row(
                "SELECT COUNT(DISTINCT curso_id) FROM progreso WHERE porcentaje < 100",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let cursos_completados: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM progreso WHERE porcentaje >= 100",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let mut stmt = conn.prepare(
            "SELECT c.titulo, COUNT(DISTINCT p.usuario), ROUND(AVG(p.porcentaje), 1)
             FROM progreso p JOIN cursos c ON c.id = p.curso_id
             GROUP BY p.curso_id ORDER BY COUNT(DISTINCT p.usuario) DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(serde_json::json!({"curso": row.get::<_, String>(0)?,
                "estudiantes": row.get::<_, i64>(1)?, "promedio": row.get::<_, f64>(2)?}))
        })?;
        let mut por_curso = Vec::new();
        for r in rows {
            por_curso.push(r?);
        }
        Ok(serde_json::json!({
            "total_estudiantes": total_estudiantes, "total_progresos": total_progresos,
            "promedio_general": promedio_general, "cursos_activos": cursos_activos,
            "cursos_completados": cursos_completados, "por_curso": por_curso,
        }))
    }
}

/// Nombres de usuario que el alta no acepta (A6).
///
/// `admin` es a la vez el `usuario` del admin del dispositivo y el
/// `propietario` de los cuestionarios heredados: una cuenta educativa con ese
/// nombre heredaría esos cuestionarios por texto. Los otros tres cierran la
/// misma familia antes de que alguien la abra. La comparación es sobre el
/// usuario ya normalizado (`normalizar_usuario`), así que `Admin` o `ADMIN`
/// caen igual.
const USUARIOS_RESERVADOS: &[&str] = &["admin", "administrador", "root", "system"];

/// Mensaje único del rechazo por nombre de usuario reservado (A6).
///
/// Lo usan la regla del alta (`normalizar_usuario`) y el alta de cuestionarios,
/// que también necesita decir que el nombre no es utilizable.
pub const MENSAJE_USUARIO_RESERVADO: &str = "Ese usuario está reservado: elige otro nombre";

/// `propietario` con el que se guardaron los cuestionarios heredados (A6).
///
/// `quizzes.propietario` es texto libre y esas filas lo llevan así. El mismo
/// texto es el `sub` del token del admin del dispositivo y el `usuario` de
/// `admin_usuarios`, que es justo lo que volvía ambiguo el nombre.
pub const PROPIETARIO_ADMIN: &str = "admin";

/// Regla única de propiedad de un cuestionario (A6).
///
/// La propiedad **no** se decide comparando el texto de `propietario` con el
/// `usuario` del llamante: los cuestionarios heredados llevan `"admin"`, así
/// que una cuenta educativa llamada `admin` los heredaría todos. Por eso la
/// sesión se traduce antes a lo que puede reclamar:
///
/// - el admin del dispositivo (token sin rol, o con rol `admin`) reclama
///   `"admin"`, que es su propio `sub`: ve y administra exactamente lo mismo
///   que antes;
/// - cualquier otra cuenta reclama su propio `usuario`;
/// - una cuenta educativa llamada `"admin"` no reclama nada: ese texto es del
///   administrador y un nombre no lo transfiere.
///
/// Devuelve el texto listo para `WHERE propietario = ?1`; `None` significa "no
/// puede reclamar ninguna fila de `quizzes`". La lista, el alta y cada lectura
/// o escritura preguntan aquí, para que la regla no se duplique.
pub fn propietario_reclamable<'a>(usuario: &'a str, rol: Option<&str>) -> Option<&'a str> {
    let nombre_reservado = usuario.trim().eq_ignore_ascii_case(PROPIETARIO_ADMIN);
    if es_admin_del_dispositivo(rol) || !nombre_reservado {
        Some(usuario)
    } else {
        None
    }
}

/// Sesión del admin del dispositivo: token sin rol, o con rol `admin`.
///
/// Es el único criterio de rol que usa la propiedad (A6). Cualquier rol
/// educativo (`docente`, `estudiante`) queda fuera de los cuestionarios
/// heredados, sin importar con qué `usuario` haya entrado.
fn es_admin_del_dispositivo(rol: Option<&str>) -> bool {
    matches!(rol, None | Some("admin"))
}

/// Mensaje en español del rechazo por techo de intentos (S17). Vive aquí,
/// junto a la regla que lo produce, para que el cliente reciba exactamente el
/// mismo texto que cuando la comprobación estaba en el handler.
fn mensaje_techo_alcanzado(limite: i64) -> String {
    if limite == 1 {
        "Ya usaste tu único intento en esta actividad".to_string()
    } else {
        format!("Ya usaste los {limite} intentos de esta actividad")
    }
}

/// Escapa un campo CSV: si contiene `,`, `"` o `\n`, lo envuelve en comillas
/// y escapa las comillas internas. Previene CSV injection (campos que empiezan
/// con `=`, `+`, `-`, `@` los spreadsheet los interpretan como fórmulas).
fn escape_csv(s: &str) -> String {
    let needs_quotes = s.contains(',') || s.contains('"') || s.contains('\n');
    if needs_quotes {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_db_error_enum() {
        let e = DbError::NoEncontrado("test".into());
        assert_eq!(format!("{e}"), "test");

        let e = DbError::Validacion("bad".into());
        assert_eq!(format!("{e}"), "bad");

        let e = DbError::Sqlite(rusqlite::Error::InvalidParameterName("x".into()));
        assert!(format!("{e}").contains("Error de base de datos"));
    }

    #[test]
    fn test_search_result_serialize() {
        let sr = SearchResult {
            tipo: "curso".into(),
            id: 1,
            titulo: "Test".into(),
            descripcion: "Desc".into(),
            categoria: "matematica".into(),
            rango: Some(42),
            archivo_path: None,
        };
        let json = serde_json::to_string(&sr).unwrap();
        assert!(json.contains("\"tipo\":\"curso\""));
        assert!(json.contains("\"id\":1"));
        assert!(json.contains("\"titulo\":\"Test\""));
        assert!(!json.contains("archivo_path"));
    }

    #[test]
    fn test_search_result_with_archivo() {
        let sr = SearchResult {
            tipo: "libro".into(),
            id: 2,
            titulo: "Libro".into(),
            descripcion: "Desc".into(),
            categoria: "lectura".into(),
            rango: None,
            archivo_path: Some("/ruta/libro.pdf".into()),
        };
        let json = serde_json::to_string(&sr).unwrap();
        assert!(json.contains("\"archivo_path\":\"/ruta/libro.pdf\""));
    }

    // ── inicialización SQLite (2B): bootstrap único → pool definitivo ──

    fn temp_db(nombre: &str) -> String {
        let dir =
            std::env::temp_dir().join(format!("educonect-2b-{}-{nombre}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");
        let s = path.to_string_lossy().to_string();
        let _ = std::fs::remove_file(&s);
        let _ = std::fs::remove_file(format!("{s}-wal"));
        let _ = std::fs::remove_file(format!("{s}-shm"));
        s
    }

    fn limpiar_db(path: &str) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{path}-wal"));
        let _ = std::fs::remove_file(format!("{path}-shm"));
        if let Some(parent) = std::path::Path::new(path).parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    fn secret_test() -> String {
        "s".repeat(40)
    }

    #[test]
    fn test_journal_mode_wal_y_pragmas_por_conexion() {
        let path = temp_db("wal");
        let db =
            Database::open_internal(&path, secret_test(), Some("test-password-segura-2b".into()))
                .unwrap();
        let conn = db.pool.get().unwrap();

        let jm: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(jm, "wal", "journal_mode debe quedar en WAL");
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            fk, 1,
            "foreign_keys debe estar ON en cada conexión del pool"
        );
        let bt: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(bt, 5000, "busy_timeout debe ser 5000");
        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 1, "synchronous debe ser NORMAL (1)");

        drop(conn);
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_reabrir_db_conserva_datos_y_seeds_idempotentes() {
        let path = temp_db("reopen");
        let db1 =
            Database::open_internal(&path, secret_test(), Some("test-password-segura-2b".into()))
                .unwrap();
        let cursos1 = db1.listar_cursos().unwrap().len();
        assert!(cursos1 > 0, "los seeds deben cargar cursos");
        let admins1 = db1.total_admins().unwrap();
        drop(db1);

        // Reabrir: migraciones y seeds deben ser idempotentes.
        let db2 =
            Database::open_internal(&path, secret_test(), Some("test-password-segura-2b".into()))
                .unwrap();
        let cursos2 = db2.listar_cursos().unwrap().len();
        assert_eq!(cursos1, cursos2, "reabrir no debe duplicar seeds");
        assert_eq!(
            db2.total_admins().unwrap(),
            admins1,
            "no debe duplicarse el admin"
        );
        drop(db2);

        limpiar_db(&path);
    }

    #[test]
    fn test_pool_ocho_conexiones_sin_lock_y_escritura_concurrente() {
        let path = temp_db("pool8");
        let db =
            Database::open_internal(&path, secret_test(), Some("test-password-segura-2b".into()))
                .unwrap();

        // Tomar las 8 conexiones del pool sin "database is locked".
        let mut conns: Vec<r2d2::PooledConnection<r2d2_sqlite::SqliteConnectionManager>> =
            Vec::new();
        for _ in 0..8 {
            conns.push(db.pool.get().expect("debe haber 8 conexiones disponibles"));
        }

        // Escrituras concurrentes básicas: 4 conexiones × 10 inserts.
        let antes: i64 = conns[0]
            .query_row("SELECT COUNT(*) FROM cursos", [], |r| r.get(0))
            .unwrap();
        let handles: Vec<_> = conns
            .drain(..4)
            .map(|c| {
                std::thread::spawn(move || {
                    for i in 0..10 {
                        c.execute(
                            "INSERT INTO cursos (titulo, descripcion, categoria) \
                             VALUES (?1, ?2, ?3)",
                            params![format!("concurrente-{i}"), "d", "cat"],
                        )
                        .unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }

        let despues: i64 = db
            .pool
            .get()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM cursos", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            despues,
            antes + 40,
            "deben persistir los 40 inserts concurrentes"
        );

        drop(db);
        limpiar_db(&path);
    }

    // ── bootstrap del administrador inicial (2D) ─────────────────────

    #[test]
    fn test_sin_admin_y_sin_variable_rechaza_arranque() {
        let path = temp_db("noenv");
        let res = Database::open_internal(&path, secret_test(), None);
        assert!(
            res.is_err(),
            "debe rechazar el arranque sin ADMIN_INITIAL_PASSWORD"
        );
        let err = res.err().unwrap().to_string();
        assert!(
            err.contains("ADMIN_INITIAL_PASSWORD"),
            "el mensaje debe nombrar la variable: {err}"
        );
        limpiar_db(&path);
    }

    #[test]
    fn test_sin_admin_crea_con_password_valida() {
        let path = temp_db("crea");
        let db =
            Database::open_internal(&path, secret_test(), Some("clave-segura-de-prueba".into()))
                .unwrap();
        assert_eq!(db.total_admins().unwrap(), 1);
        let admin = db.obtener_admin("admin").unwrap();
        assert!(bcrypt::verify("clave-segura-de-prueba", &admin.password_hash).unwrap());
        assert!(!bcrypt::verify("admin123", &admin.password_hash).unwrap());
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_password_corta_rechazada() {
        let path = temp_db("corta");
        let res = Database::open_internal(&path, secret_test(), Some("corta123".into()));
        assert!(res.is_err(), "debe rechazar una contraseña de 8 caracteres");
        let err = res.err().unwrap().to_string();
        assert!(err.contains("demasiado corta"), "mensaje: {err}");
        limpiar_db(&path);
    }

    #[test]
    fn test_password_admin123_rechazada() {
        let path = temp_db("admin123");
        let res = Database::open_internal(&path, secret_test(), Some("admin123".into()));
        assert!(
            res.is_err(),
            "debe rechazar la contraseña conocida admin123"
        );
        let err = res.err().unwrap().to_string();
        assert!(err.contains("conocida"), "mensaje: {err}");
        limpiar_db(&path);
    }

    #[test]
    fn test_admin_heredado_admin123_rota_hash() {
        let path = temp_db("rotar");
        // Simular el estado legado: crear admin y reescribir su hash a admin123.
        let db0 =
            Database::open_internal(&path, secret_test(), Some("clave-segura-de-prueba".into()))
                .unwrap();
        let hash_legado = bcrypt::hash("admin123", 12).unwrap();
        db0.pool
            .get()
            .unwrap()
            .execute(
                "UPDATE admin_usuarios SET password_hash=?1 WHERE usuario='admin'",
                params![hash_legado],
            )
            .unwrap();
        drop(db0);

        // Reabrir con la nueva contraseña: debe rotar el hash heredado.
        let db1 = Database::open_internal(
            &path,
            secret_test(),
            Some("nueva-clave-2d-muy-segura".into()),
        )
        .unwrap();
        let admin = db1.obtener_admin("admin").unwrap();
        assert!(bcrypt::verify("nueva-clave-2d-muy-segura", &admin.password_hash).unwrap());
        assert!(!bcrypt::verify("admin123", &admin.password_hash).unwrap());
        drop(db1);
        limpiar_db(&path);
    }

    #[test]
    fn test_admin_seguro_no_se_modifica() {
        let path = temp_db("seguro");
        let db0 =
            Database::open_internal(&path, secret_test(), Some("primera-clave-segura".into()))
                .unwrap();
        let hash0 = db0.obtener_admin("admin").unwrap().password_hash;
        drop(db0);

        // Reabrir con OTRA variable: el admin seguro no se toca.
        let db1 =
            Database::open_internal(&path, secret_test(), Some("otra-clave-distinta-2d".into()))
                .unwrap();
        let admin = db1.obtener_admin("admin").unwrap();
        assert_eq!(
            admin.password_hash, hash0,
            "no debe modificarse el hash de un admin seguro"
        );
        assert!(bcrypt::verify("primera-clave-segura", &admin.password_hash).unwrap());
        drop(db1);
        limpiar_db(&path);
    }

    #[test]
    fn test_bootstrap_admin_idempotente() {
        let path = temp_db("idem");
        let db1 =
            Database::open_internal(&path, secret_test(), Some("clave-segura-de-prueba".into()))
                .unwrap();
        let admins1 = db1.total_admins().unwrap();
        let hash1 = db1.obtener_admin("admin").unwrap().password_hash;
        drop(db1);

        // Segunda ejecución con la misma variable: no duplica ni modifica.
        let db2 =
            Database::open_internal(&path, secret_test(), Some("clave-segura-de-prueba".into()))
                .unwrap();
        assert_eq!(
            db2.total_admins().unwrap(),
            admins1,
            "no debe duplicar admins"
        );
        assert_eq!(
            db2.obtener_admin("admin").unwrap().password_hash,
            hash1,
            "no debe rehashear un admin ya seguro"
        );
        drop(db2);
        limpiar_db(&path);
    }

    // ── usuarios y roles (T2-T3, S1-S6) ─────────────────────────────

    fn db_con_usuarios(tag: &str) -> (Database, String) {
        let path = temp_db(tag);
        let db =
            Database::open_internal(&path, secret_test(), Some("clave-segura-de-prueba".into()))
                .unwrap();
        (db, path)
    }

    fn nuevo(usuario: &str, nombre: &str, password: &str) -> NuevoUsuario {
        nuevo_con(usuario, nombre, password, None, None)
    }

    fn nuevo_con(
        usuario: &str,
        nombre: &str,
        password: &str,
        grado: Option<&str>,
        idioma: Option<&str>,
    ) -> NuevoUsuario {
        NuevoUsuario {
            usuario: usuario.into(),
            nombre: nombre.into(),
            password: password.into(),
            grado: grado.map(|g| g.to_string()),
            idioma: idioma.map(|i| i.to_string()),
        }
    }

    #[test]
    fn test_crear_usuario_normaliza_y_no_expone_hash() {
        // S3: la identidad es el usuario; el alta nunca devuelve la credencial.
        let (db, path) = db_con_usuarios("usr-alta");
        let creado = db
            .crear_usuario(
                &nuevo("  Ana.Perez_1 ", "Ana Perez", "abcd"),
                Rol::Estudiante,
                None,
            )
            .unwrap();
        assert_eq!(
            creado.usuario, "ana.perez_1",
            "el usuario se normaliza a minusculas y sin espacios"
        );
        assert_eq!(creado.nombre, "Ana Perez");
        assert_eq!(creado.rol, Rol::Estudiante);
        assert_eq!(creado.estado, "activo");
        assert!(creado.id > 0);
        assert!(!creado.creado_en.is_empty());

        let json = serde_json::to_string(&creado).unwrap();
        assert!(
            !json.contains("credencial_hash") && !json.contains("hash"),
            "la respuesta no expone el hash: {json}"
        );
        // La contrasena minima (4) se guarda verificable.
        assert_eq!(
            db.autenticar_usuario("ana.perez_1", "abcd")
                .unwrap()
                .usuario
                .id,
            creado.id
        );
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_crear_usuario_duplicado_es_validacion() {
        // S3: `usuario` es la credencial y es unica, sin distinguir mayusculas.
        let (db, path) = db_con_usuarios("usr-duplicado");
        db.crear_usuario(&nuevo("juan", "Juan", "clave1"), Rol::Estudiante, None)
            .unwrap();

        for repetido in ["juan", "JUAN", "  Juan  "] {
            let err = db
                .crear_usuario(
                    &nuevo(repetido, "Otro Juan", "clave2"),
                    Rol::Estudiante,
                    None,
                )
                .expect_err("el usuario duplicado debe rechazarse");
            assert!(
                matches!(err, DbError::Validacion(_)),
                "debe ser Validacion, no un error SQLite: {err:?}"
            );
            assert_eq!(err.to_string(), "Ya existe una cuenta con ese usuario");
        }
        assert_eq!(
            db.listar_usuarios_por_rol(Rol::Estudiante).unwrap().len(),
            1,
            "un alta rechazada no deja filas"
        );
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_crear_usuario_rechaza_credencial_y_password_invalidas() {
        // S3: la credencial tiene forma de usuario, no de nombre visible.
        let (db, path) = db_con_usuarios("usr-invalidos");
        let largo = "a".repeat(41);
        for usuario in ["ma ria", "1maria", "ab", "ma@ria", "", largo.as_str()] {
            let err =
                match db.crear_usuario(&nuevo(usuario, "Maria", "clave1"), Rol::Estudiante, None) {
                    Err(e) => e,
                    Ok(u) => panic!("'{usuario}' debe rechazarse, pero se creo {u:?}"),
                };
            assert!(
                matches!(err, DbError::Validacion(_)),
                "'{usuario}' debe rechazarse como Validacion: {err:?}"
            );
        }

        let err = db
            .crear_usuario(&nuevo("maria", "Maria", "abc"), Rol::Estudiante, None)
            .expect_err("la contrasena de 3 caracteres debe rechazarse");
        assert!(
            err.to_string().contains("contrasena") || err.to_string().contains("contraseña"),
            "mensaje: {err}"
        );

        assert!(
            db.listar_usuarios_por_rol(Rol::Estudiante)
                .unwrap()
                .is_empty(),
            "ningun alta invalida deja filas"
        );
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_crear_usuario_rechaza_los_nombres_reservados() {
        // A6: `admin` es el `usuario` del admin del dispositivo y el
        // `propietario` de los cuestionarios heredados. Un alta con ese nombre
        // crearia una cuenta educativa que hereda esa propiedad por texto, asi
        // que la regla unica del alta lo rechaza — y con el, a su familia —
        // despues de normalizar.
        let (db, path) = db_con_usuarios("usr-reservados");
        for reservado in [
            "admin",
            "Admin",
            "ADMIN",
            "  Admin  ",
            "administrador",
            "root",
            "system",
        ] {
            let err = db
                .crear_usuario(&nuevo(reservado, "Intruso", "clave1"), Rol::Docente, None)
                .expect_err(&format!("'{reservado}' debe rechazarse"));
            assert!(
                matches!(err, DbError::Validacion(_)),
                "'{reservado}' debe rechazarse como Validacion: {err:?}"
            );
            assert!(
                err.to_string().to_lowercase().contains("reservado"),
                "el mensaje dice que el nombre esta reservado: {err}"
            );
        }
        assert!(
            db.listar_usuarios_por_rol(Rol::Docente).unwrap().is_empty(),
            "ningun alta reservada deja filas"
        );

        // El parecido no es el nombre: `admin2` sigue siendo un alta valida.
        let creado = db
            .crear_usuario(&nuevo("admin2", "Admin Dos", "clave1"), Rol::Docente, None)
            .expect("admin2 no es un nombre reservado");
        assert_eq!(creado.usuario, "admin2");
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_alta_por_un_tercero_deja_la_clave_como_temporal() {
        let (db, path) = db_con_usuarios("usr-alta-tercero");
        // Quien da el alta existe de verdad: `creado_por` tiene clave foranea.
        let gestor = db
            .crear_usuario(&nuevo("gestor", "Gestor", "abcd"), Rol::Docente, None)
            .unwrap();
        let autor = Some(gestor.id);

        // admin -> docente (S1): la clave inicial no la eligio el duenio.
        db.crear_usuario_con_clave_de_tercero(
            &nuevo("docente9", "Docente Nueve", "abcd"),
            Rol::Docente,
            autor,
        )
        .unwrap();
        let docente = db.autenticar_usuario("docente9", "abcd").unwrap();
        assert!(
            docente.debe_cambiar_password,
            "la clave que pone el admin es temporal (S1)"
        );

        // docente -> alumno: mismo criterio, no dos reglas distintas.
        db.crear_usuario_con_clave_de_tercero(
            &nuevo("alumno9", "Alumno Nueve", "abcd"),
            Rol::Estudiante,
            autor,
        )
        .unwrap();
        let alumno = db.autenticar_usuario("alumno9", "abcd").unwrap();
        assert!(
            alumno.debe_cambiar_password,
            "la clave que pone el docente es temporal"
        );

        // El auto-registro no cambia: la clave la eligio el propio alumno.
        db.crear_usuario(
            &nuevo("alumno10", "Alumno Diez", "abcd"),
            Rol::Estudiante,
            None,
        )
        .unwrap();
        let propio = db.autenticar_usuario("alumno10", "abcd").unwrap();
        assert!(
            !propio.debe_cambiar_password,
            "una clave elegida por el alumno no es temporal (S12)"
        );

        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_autenticar_usuario_y_errores_que_no_filtran() {
        let (db, path) = db_con_usuarios("usr-login");
        db.crear_usuario(&nuevo("luis", "Luis", "abcd"), Rol::Estudiante, None)
            .unwrap();

        let autenticado = db.autenticar_usuario("  LUIS ", "abcd").unwrap();
        assert_eq!(autenticado.usuario.usuario, "luis");
        assert_eq!(autenticado.usuario.rol, Rol::Estudiante);
        assert_eq!(autenticado.usuario.estado, "activo");
        assert!(
            !autenticado.debe_cambiar_password,
            "una clave elegida por el alumno no es de emergencia (S12)"
        );

        let desconocido = db
            .autenticar_usuario("nadie", "abcd")
            .expect_err("un usuario inexistente no autentica");
        let mala_clave = db
            .autenticar_usuario("luis", "zzzz")
            .expect_err("una contrasena incorrecta no autentica");
        assert!(matches!(desconocido, DbError::Validacion(_)));
        assert!(matches!(mala_clave, DbError::Validacion(_)));
        assert_eq!(
            desconocido.to_string(),
            mala_clave.to_string(),
            "el login no puede decir si fallo el usuario o la contrasena"
        );
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_autenticar_cuenta_inactiva_mensaje_distinto_sin_filtrar() {
        let (db, path) = db_con_usuarios("usr-inactivo");
        let creado = db
            .crear_usuario(&nuevo("nino", "Nino", "clave1"), Rol::Estudiante, None)
            .unwrap();
        db.pool
            .get()
            .unwrap()
            .execute(
                "UPDATE usuarios SET estado='inactivo' WHERE id=?1",
                params![creado.id],
            )
            .unwrap();

        let inactiva = db
            .autenticar_usuario("nino", "clave1")
            .expect_err("una cuenta inactiva no autentica");
        assert!(matches!(inactiva, DbError::Validacion(_)));

        // Sin la contrasena correcta no se revela que la cuenta existe.
        let mala_clave = db
            .autenticar_usuario("nino", "zzzz")
            .expect_err("contrasena incorrecta");
        let desconocido = db
            .autenticar_usuario("nadie", "zzzz")
            .expect_err("usuario inexistente");
        assert_eq!(mala_clave.to_string(), desconocido.to_string());
        assert_ne!(
            inactiva.to_string(),
            mala_clave.to_string(),
            "la cuenta inactiva se anuncia solo con la contrasena correcta"
        );
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_crear_estudiante_con_grado_e_idioma() {
        // S3: el grado y la lengua de trabajo son del alumno, y son opcionales.
        let (db, path) = db_con_usuarios("usr-grado");
        let creado = db
            .crear_usuario(
                &nuevo_con("ana", "Ana", "clave1", Some(" 5° "), Some(" wayuunaiki ")),
                Rol::Estudiante,
                None,
            )
            .unwrap();
        assert_eq!(creado.grado.as_deref(), Some("5°"));
        assert_eq!(creado.idioma.as_deref(), Some("wayuunaiki"));

        // Vacío o en blanco es "sin declarar": NULL, no cadena vacía.
        let sin_declarar = db
            .crear_usuario(
                &nuevo_con("beto", "Beto", "clave2", Some("   "), Some("")),
                Rol::Estudiante,
                None,
            )
            .unwrap();
        assert_eq!(sin_declarar.grado, None);
        assert_eq!(sin_declarar.idioma, None);

        // Se leen igual al autenticar y en la lista.
        let autenticado = db.autenticar_usuario("ana", "clave1").unwrap();
        assert_eq!(autenticado.usuario.grado.as_deref(), Some("5°"));
        assert_eq!(autenticado.usuario.idioma.as_deref(), Some("wayuunaiki"));
        let estudiantes = db.listar_usuarios_por_rol(Rol::Estudiante).unwrap();
        let ana = estudiantes.iter().find(|u| u.usuario == "ana").unwrap();
        assert_eq!(ana.grado.as_deref(), Some("5°"));
        assert_eq!(ana.idioma.as_deref(), Some("wayuunaiki"));
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_crear_docente_ignora_grado_e_idioma() {
        // Un docente no cursa grado: si llega en el payload, se guarda NULL.
        let (db, path) = db_con_usuarios("usr-docente-grado");
        let docente = db
            .crear_usuario(
                &nuevo_con("profe", "Profe", "clave1", Some("5°"), Some("wayuunaiki")),
                Rol::Docente,
                None,
            )
            .unwrap();
        assert_eq!(docente.grado, None);
        assert_eq!(docente.idioma, None);

        let (grado, idioma): (Option<String>, Option<String>) = db
            .pool
            .get()
            .unwrap()
            .query_row(
                "SELECT grado, idioma FROM usuarios WHERE id=?1",
                params![docente.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(grado, None, "la columna grado quedó NULL");
        assert_eq!(idioma, None, "la columna idioma quedó NULL");

        // Un admin tampoco guarda grado, aunque llegue por la capa de datos.
        // (`root` seria un nombre reservado desde A6: se usa uno cualquiera.)
        let admin = db
            .crear_usuario(
                &nuevo_con(
                    "coordinador",
                    "Coordinador",
                    "clave2",
                    Some("3°"),
                    Some("es"),
                ),
                Rol::Admin,
                None,
            )
            .unwrap();
        assert_eq!(admin.grado, None);
        assert_eq!(admin.idioma, None);
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_listar_usuarios_por_rol_filtra_y_permite_nombres_repetidos() {
        // S3 + S6: dos "Juan Perez" conviven; el rol filtra la nomina.
        let (db, path) = db_con_usuarios("usr-listar");
        let profe = db
            .crear_usuario(&nuevo("profe", "Profe Uno", "clave1"), Rol::Docente, None)
            .unwrap();
        let juan1 = db
            .crear_usuario(
                &nuevo("juan1", "Juan Perez", "clave2"),
                Rol::Estudiante,
                None,
            )
            .unwrap();
        let juan2 = db
            .crear_usuario(
                &nuevo("juan2", "Juan Perez", "clave3"),
                Rol::Estudiante,
                Some(profe.id),
            )
            .unwrap();

        // S2: el docente que dio de alta al alumno queda registrado.
        let creado_por: Option<i64> = db
            .pool
            .get()
            .unwrap()
            .query_row(
                "SELECT creado_por FROM usuarios WHERE id=?1",
                params![juan2.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(creado_por, Some(profe.id));

        let estudiantes = db.listar_usuarios_por_rol(Rol::Estudiante).unwrap();
        assert_eq!(estudiantes.len(), 2);
        assert!(estudiantes.iter().all(|u| u.rol == Rol::Estudiante));
        assert!(estudiantes
            .iter()
            .any(|u| u.id == juan1.id && u.nombre == "Juan Perez"));
        assert!(estudiantes
            .iter()
            .any(|u| u.id == juan2.id && u.nombre == "Juan Perez"));

        let docentes = db.listar_usuarios_por_rol(Rol::Docente).unwrap();
        assert_eq!(docentes.len(), 1);
        assert_eq!(docentes[0].id, profe.id);
        assert!(db.listar_usuarios_por_rol(Rol::Admin).unwrap().is_empty());

        // El actor se resuelve por la fila real de `usuarios`; el admin del
        // dispositivo no tiene fila aquí y la sesión lo sabe por su ausencia (A3).
        assert_eq!(
            db.cuenta_de_sesion("PROFE").unwrap().map(|c| c.id),
            Some(profe.id)
        );
        assert_eq!(db.cuenta_de_sesion("admin").unwrap(), None);
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_credencial_version_sube_en_cada_escritura_de_credencial() {
        // A4: el alta nace en 0 y cada escritura de credencial suma uno: cambio
        // propio, reset del admin y emergencia del docente. Es la señal que
        // invalida los tokens ya emitidos.
        let (db, path) = db_con_usuarios("usr-version-credencial");
        let alumno = db
            .crear_usuario(&nuevo("ana", "Ana Perez", "clave1"), Rol::Estudiante, None)
            .unwrap();
        let docente = db
            .crear_usuario(&nuevo("profe", "Profe Uno", "clave1"), Rol::Docente, None)
            .unwrap();

        let version = |db: &Database| {
            db.cuenta_de_sesion("ana")
                .unwrap()
                .expect("la cuenta existe")
                .credencial_version
        };
        assert_eq!(version(&db), 0, "el alta no gasta una versión");

        // Cambio propio (S10).
        assert_eq!(
            db.cambiar_credencial_propia("ana", "clave1", "clave2")
                .unwrap(),
            CambioCredencial::Hecho
        );
        assert_eq!(version(&db), 1);

        // Reset del admin del dispositivo: el actor no tiene fila (`None`).
        db.reasignar_credencial(alumno.id, "clave3", None).unwrap();
        assert_eq!(version(&db), 2);

        // Contraseña de emergencia puesta por el docente (S11).
        db.credencial_de_emergencia(alumno.id, "clave4", Some(docente.id))
            .unwrap();
        assert_eq!(version(&db), 3);

        // Una actual incorrecta no escribe nada, así que no invalida la sesión.
        assert_eq!(
            db.cambiar_credencial_propia("ana", "no-es-la-mia", "clave5")
                .unwrap(),
            CambioCredencial::ActualIncorrecta
        );
        assert_eq!(version(&db), 3, "un intento rechazado no sube la versión");

        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_migracion_de_usuarios_agrega_credencial_version_a_una_base_vieja() {
        // A4: no hay ledger de migraciones, cada arranque re-ejecuta los
        // scripts. Una base creada con el esquema de usuarios anterior gana la
        // columna sin perder sus filas, y el segundo arranque es un no-op.
        let path = temp_db("usuarios-version-vieja");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE usuarios ( \
                     id INTEGER PRIMARY KEY AUTOINCREMENT, \
                     usuario TEXT NOT NULL UNIQUE, \
                     nombre TEXT NOT NULL, \
                     grado TEXT, \
                     idioma TEXT, \
                     rol TEXT NOT NULL CHECK (rol IN ('estudiante', 'docente', 'admin')), \
                     credencial_hash TEXT NOT NULL, \
                     estado TEXT NOT NULL DEFAULT 'activo' \
                         CHECK (estado IN ('activo', 'inactivo')), \
                     creado_por INTEGER REFERENCES usuarios(id) ON DELETE SET NULL, \
                     creado_en TEXT NOT NULL DEFAULT (datetime('now')), \
                     credencial_emergencia INTEGER NOT NULL DEFAULT 0 \
                         CHECK (credencial_emergencia IN (0, 1)), \
                     credencial_actualizada_en TEXT, \
                     credencial_actualizada_por INTEGER REFERENCES usuarios(id) \
                         ON DELETE SET NULL); \
                 INSERT INTO usuarios (usuario, nombre, rol, credencial_hash) \
                 VALUES ('profe', 'Profe Viejo', 'docente', 'hash-viejo');",
            )
            .unwrap();
        }

        for arranque in 0..2 {
            let db = Database::open_internal(
                &path,
                secret_test(),
                Some("clave-segura-de-prueba".into()),
            )
            .unwrap_or_else(|e| panic!("arranque {arranque} sobre la base vieja: {e}"));

            let columnas = {
                let conn = db.conn().unwrap();
                let mut stmt = conn.prepare("PRAGMA table_info(usuarios)").unwrap();
                let nombres = stmt
                    .query_map([], |row| row.get::<_, String>(1))
                    .unwrap()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                nombres
            };
            assert_eq!(
                columnas
                    .iter()
                    .filter(|nombre| nombre.as_str() == "credencial_version")
                    .count(),
                1,
                "arranque {arranque}: la columna existe una sola vez"
            );

            let version: i64 = {
                let conn = db.conn().unwrap();
                conn.query_row(
                    "SELECT credencial_version FROM usuarios WHERE usuario = 'profe'",
                    [],
                    |r| r.get(0),
                )
                .expect("la fila vieja sigue ahí")
            };
            assert_eq!(version, 0, "una cuenta de la base vieja arranca en 0");
            drop(db);
        }
        limpiar_db(&path);
    }

    // ── intentos persistidos y nomina derivada (T4-T5, S5, S13) ─────

    fn quiz_de_prueba(db: &Database) -> i64 {
        // Se inserta directo en SQL: la capa de datos de cuestionarios vive en
        // `quiz.rs` (fuera del alcance de esta unidad) y lo único que hace falta
        // aquí es una fila con `propietario` para la FK y la nómina.
        let conn = db.pool.get().unwrap();
        conn.execute(
            "INSERT INTO quizzes (titulo, descripcion, tema, preguntas, propietario) \
             VALUES ('Sumas', '', 'Matematicas', '[{\"type\":\"choice\"}]', 'profe')",
            [],
        )
        .expect("crear cuestionario de prueba");
        conn.last_insert_rowid()
    }

    fn estudiante(db: &Database, usuario: &str, nombre: &str, grado: &str) -> i64 {
        db.crear_usuario(
            &nuevo_con(usuario, nombre, "clave1", Some(grado), None),
            Rol::Estudiante,
            None,
        )
        .expect("crear estudiante")
        .id
    }

    fn filas_intentos(db: &Database) -> i64 {
        db.pool
            .get()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM intentos", [], |r| r.get(0))
            .unwrap()
    }

    /// Filas guardadas de un alumno en una actividad, leídas por SQL directo:
    /// el test comprueba el almacenamiento, no la API que ahora mismo lo mide.
    fn intentos_guardados(db: &Database, quiz_id: i64, usuario_id: i64) -> i64 {
        db.pool
            .get()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM intentos WHERE quiz_id = ?1 AND usuario_id = ?2",
                params![quiz_id, usuario_id],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn test_guardar_intento_numera_por_quiz_y_alumno() {
        // S13: `numero` correlaciona por (actividad, alumno), no globalmente.
        let (db, path) = db_con_usuarios("int-numera");
        let quiz_id = quiz_de_prueba(&db);
        let ana = estudiante(&db, "ana", "Ana Perez", "5°");
        let beto = estudiante(&db, "beto", "Beto Ipuana", "3°");

        let primero = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: None,
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: None,
            })
            .unwrap();
        assert_eq!(primero.numero, 1);
        assert!(!primero.reenviado, "un envío nuevo no es un reenvío");
        assert!(primero.id > 0);

        let segundo = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: None,
                respuestas_json: "[0]",
                porcentaje: 0.0,
                correctas: 0,
                total: 1,
                limite: None,
            })
            .unwrap();
        assert_eq!(segundo.numero, 2, "el segundo intento de Ana es el 2");
        assert_ne!(segundo.id, primero.id);

        // Otro alumno empieza su propia secuencia en 1.
        let de_beto = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: beto,
                clave_idempotencia: None,
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: None,
            })
            .unwrap();
        assert_eq!(de_beto.numero, 1);

        // Sin clave del cliente se compone una estable, no aleatoria.
        let claves: Vec<String> = {
            let conn = db.pool.get().unwrap();
            let mut stmt = conn
                .prepare("SELECT clave_idempotencia FROM intentos ORDER BY id")
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(claves.len(), 3);
        assert!(claves.contains(&format!("srv-{quiz_id}-{ana}-1")));
        assert!(claves.contains(&format!("srv-{quiz_id}-{ana}-2")));

        // El ledger es inmutable: nada de lo escrito se reescribe (trigger).
        assert_eq!(filas_intentos(&db), 3);
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_guardar_intento_reenvio_por_clave_no_duplica() {
        // S13: la misma clave devuelve el intento guardado, sin fila nueva.
        let (db, path) = db_con_usuarios("int-replay");
        let quiz_id = quiz_de_prueba(&db);
        let ana = estudiante(&db, "ana", "Ana Perez", "5°");

        let guardado = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: Some("clave-a"),
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: None,
            })
            .unwrap();
        assert_eq!(guardado.numero, 1);
        assert_eq!(guardado.respuestas, "[1]");

        let repetido = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: Some("  clave-a  "),
                respuestas_json: "[0]",
                porcentaje: 0.0,
                correctas: 0,
                total: 1,
                limite: None,
            })
            .unwrap();
        assert!(repetido.reenviado, "el reenvío se anuncia");
        assert_eq!(repetido.id, guardado.id);
        assert_eq!(repetido.numero, 1);
        assert_eq!(
            repetido.respuestas, "[1]",
            "el reenvío devuelve lo guardado, no el cuerpo nuevo"
        );
        assert_eq!(filas_intentos(&db), 1, "la clave evita el duplicado");

        // `UNIQUE (clave_idempotencia)` es global: otra persona no puede reusarla.
        let beto = estudiante(&db, "beto", "Beto Ipuana", "3°");
        let err = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: beto,
                clave_idempotencia: Some("clave-a"),
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: None,
            })
            .expect_err("la clave de otro alumno no se acepta");
        assert!(matches!(err, DbError::Validacion(_)), "error: {err:?}");
        assert_eq!(filas_intentos(&db), 1);
        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_guardar_intento_respeta_el_techo_dentro_de_la_transaccion() {
        // S17: el techo de intentos se cuenta DENTRO de la transacción que ya
        // serializa a los escritores (`BEGIN IMMEDIATE`) y que calcula `numero`.
        // Fuera de ella la comprobación no vale: dos envíos simultáneos la pasan
        // los dos y guardan dos filas.
        let (db, path) = db_con_usuarios("int-techo");
        let quiz_id = quiz_de_prueba(&db);
        let ana = estudiante(&db, "ana", "Ana Perez", "5°");

        // Con techo de uno el primer envío entra.
        let primero = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: Some("clave-1"),
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: Some(1),
            })
            .unwrap();
        assert_eq!(primero.numero, 1);
        assert!(!primero.reenviado);

        // El segundo envío, con clave nueva, choca con el techo.
        let err = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: Some("clave-2"),
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: Some(1),
            })
            .expect_err("el segundo intento no puede guardarse");
        assert!(matches!(err, DbError::LimiteAlcanzado(_)), "error: {err:?}");
        assert_eq!(
            err.to_string(),
            "Ya usaste tu único intento en esta actividad",
            "el mensaje es el mismo que ya ve el cliente"
        );
        // El rechazo no deja fila ni consume un número.
        assert_eq!(filas_intentos(&db), 1);
        assert_eq!(intentos_guardados(&db, quiz_id, ana), 1);

        // El reenvío de la primera clave gana sobre el techo: es el mismo
        // intento, no uno nuevo.
        let repetido = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: ana,
                clave_idempotencia: Some("clave-1"),
                respuestas_json: "[0]",
                porcentaje: 0.0,
                correctas: 0,
                total: 1,
                limite: Some(1),
            })
            .unwrap();
        assert!(repetido.reenviado, "el reenvío se anuncia");
        assert_eq!(repetido.id, primero.id);
        assert_eq!(repetido.numero, 1);
        assert_eq!(
            repetido.respuestas, "[1]",
            "el reenvío devuelve lo guardado, no el cuerpo nuevo"
        );
        assert_eq!(filas_intentos(&db), 1, "el reenvío no duplica");

        // `None` es «los que quiera»: siguen entrando, con número correlativo.
        let beto = estudiante(&db, "beto", "Beto Ipuana", "3°");
        for esperado in 1..=3 {
            let guardado = db
                .guardar_intento(&NuevoIntento {
                    quiz_id,
                    usuario_id: beto,
                    clave_idempotencia: None,
                    respuestas_json: "[1]",
                    porcentaje: 100.0,
                    correctas: 1,
                    total: 1,
                    limite: None,
                })
                .unwrap();
            assert_eq!(guardado.numero, esperado, "sin techo no hay rechazo");
        }

        // Un techo mayor a uno cuenta filas y explica el número exacto.
        let carla = estudiante(&db, "carla", "Carla Ipuana", "2°");
        db.guardar_intento(&NuevoIntento {
            quiz_id,
            usuario_id: carla,
            clave_idempotencia: None,
            respuestas_json: "[1]",
            porcentaje: 100.0,
            correctas: 1,
            total: 1,
            limite: Some(2),
        })
        .unwrap();
        db.guardar_intento(&NuevoIntento {
            quiz_id,
            usuario_id: carla,
            clave_idempotencia: None,
            respuestas_json: "[0]",
            porcentaje: 0.0,
            correctas: 0,
            total: 1,
            limite: Some(2),
        })
        .unwrap();
        let err = db
            .guardar_intento(&NuevoIntento {
                quiz_id,
                usuario_id: carla,
                clave_idempotencia: None,
                respuestas_json: "[1]",
                porcentaje: 100.0,
                correctas: 1,
                total: 1,
                limite: Some(2),
            })
            .expect_err("el tercer intento supera un techo de dos");
        assert_eq!(
            err.to_string(),
            "Ya usaste los 2 intentos de esta actividad"
        );
        assert_eq!(intentos_guardados(&db, quiz_id, carla), 2);

        drop(db);
        limpiar_db(&path);
    }

    #[test]
    fn test_migracion_de_quizzes_agrega_intentos_y_respuestas_a_una_base_vieja() {
        // S17/S18: no hay ledger de migraciones, cada arranque re-ejecuta los
        // scripts. Una base creada antes de esta tarea (esquema de 005) gana las
        // dos columnas sin perder sus filas, y el segundo arranque no rompe por
        // intentar agregarlas otra vez.
        let path = temp_db("quiz-columnas-viejas");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE quizzes ( \
                     id INTEGER PRIMARY KEY AUTOINCREMENT, \
                     titulo TEXT NOT NULL, \
                     descripcion TEXT NOT NULL DEFAULT '', \
                     tema TEXT NOT NULL DEFAULT 'General', \
                     preguntas TEXT NOT NULL, \
                     propietario TEXT NOT NULL, \
                     creado_en TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, \
                     actualizado_en TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, \
                     publicado INTEGER NOT NULL DEFAULT 1); \
                 INSERT INTO quizzes (titulo, preguntas, propietario) \
                 VALUES ('Viejo', '[]', 'profe');",
            )
            .unwrap();
        }

        for arranque in 0..2 {
            let db = Database::open_internal(
                &path,
                secret_test(),
                Some("clave-segura-de-prueba".into()),
            )
            .unwrap_or_else(|e| panic!("arranque {arranque} sobre la base vieja: {e}"));

            let fila: (String, Option<i64>, i64) = {
                let conn = db.conn().unwrap();
                conn.query_row(
                    "SELECT titulo, intentos_permitidos, mostrar_respuestas \
                     FROM quizzes WHERE id = 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .expect("la fila vieja sigue ahí")
            };
            assert_eq!(fila.0, "Viejo");
            assert_eq!(fila.1, None, "una base vieja queda en intentos ilimitados");
            assert_eq!(
                fila.2, 0,
                "sin la columna, las respuestas quedan ocultas por omisión"
            );

            if arranque == 0 {
                // El CHECK de la columna nueva no admite un 0.
                let conn = db.conn().unwrap();
                let err = conn
                    .execute(
                        "UPDATE quizzes SET intentos_permitidos = 0 WHERE id = 1",
                        [],
                    )
                    .expect_err("0 intentos no es un techo válido");
                assert!(
                    err.to_string().to_lowercase().contains("check"),
                    "el rechazo viene del CHECK: {err}"
                );
            }
            drop(db);
        }
        limpiar_db(&path);
    }

    #[test]
    fn test_listar_participantes_por_quiz_ordena_y_agrega() {
        // S5: la nomina son quienes enviaron al menos un intento en ESA actividad.
        let (db, path) = db_con_usuarios("int-nomina");
        let quiz_id = quiz_de_prueba(&db);
        let otro_quiz = quiz_de_prueba(&db);
        let zulema = estudiante(&db, "zule", "Zulema Uriana", "4°");
        let ana = estudiante(&db, "ana", "Ana Perez", "5°");
        let _carla = estudiante(&db, "carla", "Carla Ipuana", "2°");

        db.guardar_intento(&NuevoIntento {
            quiz_id,
            usuario_id: zulema,
            clave_idempotencia: None,
            respuestas_json: "[0]",
            porcentaje: 40.0,
            correctas: 0,
            total: 1,
            limite: None,
        })
        .unwrap();
        db.guardar_intento(&NuevoIntento {
            quiz_id,
            usuario_id: ana,
            clave_idempotencia: None,
            respuestas_json: "[0]",
            porcentaje: 60.0,
            correctas: 0,
            total: 1,
            limite: None,
        })
        .unwrap();
        db.guardar_intento(&NuevoIntento {
            quiz_id,
            usuario_id: ana,
            clave_idempotencia: None,
            respuestas_json: "[1]",
            porcentaje: 90.0,
            correctas: 1,
            total: 1,
            limite: None,
        })
        .unwrap();

        let participantes = db.listar_participantes_por_quiz(quiz_id).unwrap();
        assert_eq!(participantes.len(), 2, "Carla no intentó nada");
        assert_eq!(participantes[0].usuario, "ana", "ordenado por nombre");
        assert_eq!(participantes[0].nombre, "Ana Perez");
        assert_eq!(participantes[0].grado.as_deref(), Some("5°"));
        assert_eq!(participantes[0].intentos, 2);
        assert_eq!(participantes[0].mejor_porcentaje, 90.0);
        assert!(!participantes[0].ultimo_enviado_en.is_empty());
        assert_eq!(participantes[1].usuario, "zule");
        assert_eq!(participantes[1].intentos, 1);
        assert_eq!(participantes[1].mejor_porcentaje, 40.0);

        // Otra actividad sin intentos: nomina vacía, no la de todos los alumnos.
        assert!(db
            .listar_participantes_por_quiz(otro_quiz)
            .unwrap()
            .is_empty());

        // El dueño del quiz se puede consultar sin ser quien pregunta.
        assert_eq!(
            db.propietario_de_quiz(quiz_id).unwrap().as_deref(),
            Some("profe")
        );
        assert_eq!(db.propietario_de_quiz(9999).unwrap(), None);
        drop(db);
        limpiar_db(&path);
    }
}
