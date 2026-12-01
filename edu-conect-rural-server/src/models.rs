use serde::{Deserialize, Serialize};

// ── Dominio: Cursos ───────────────────────────────────────────────────

/// Curso disponible en la plataforma.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Curso {
    pub id: i64,
    pub titulo: String,
    pub descripcion: String,
    pub categoria: String,
    pub archivo_path: String,
}

/// Payload para crear progreso (POST /api/progreso).
#[derive(Debug, Clone, Deserialize)]
pub struct NuevoProgreso {
    pub usuario: String,
    pub curso_id: i64,
    pub porcentaje: f64,
}

/// Progreso de un estudiante en un curso (respuesta API).
#[derive(Debug, Clone, Serialize)]
pub struct Progreso {
    pub id: i64,
    pub usuario: String,
    pub curso_id: i64,
    pub porcentaje: f64,
    pub ultima_vez: String,
}

/// Respuesta de error unificada.
#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub error: String,
}

// ── Dominio: Autenticación ────────────────────────────────────────────

/// Payload para POST /admin/login
#[derive(Debug, Clone, Deserialize)]
pub struct LoginPayload {
    pub usuario: String,
    pub password: String,
}

/// Respuesta de login exitoso.
///
/// `rol` y `nombre` son aditivos: los frontends existentes los ignoran. El rol
/// va en el cuerpo además de en el token para que la pantalla sepa qué mostrar
/// sin decodificar el JWT.
#[derive(Debug, Clone, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub usuario: String,
    pub expira_en: i64,
    pub rol: String,
    pub nombre: String,
    /// `true` cuando la contraseña vigente la estableció un tercero (docente o
    /// admin) y el alumno debe cambiarla al entrar (S11, S12).
    ///
    /// Aditivo: los frontends que ya existen lo ignoran, y en el login del
    /// admin del dispositivo siempre es `false`.
    pub debe_cambiar_password: bool,
}

/// Claims del JWT (contenido del token)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthClaims {
    /// Usuario (subject)
    pub sub: String,
    /// Expiración (timestamp Unix)
    pub exp: usize,
    /// Emitido en (timestamp Unix)
    pub iat: usize,
    /// Rol del usuario (S6). `None` en los tokens del admin del dispositivo:
    /// los emitidos por `/admin/login` antes y después de esta unidad no llevan
    /// rol, y deben seguir decodificando y autenticando igual.
    #[serde(default)]
    pub rol: Option<String>,
    /// `usuarios.credencial_version` al emitir el token (A4).
    ///
    /// Un token sin el claim es de antes de esta unidad (o del admin del
    /// dispositivo) y cuenta como versión 0: una cuenta que nunca cambió su
    /// contraseña tiene la fila en 0 y sigue entrando con su token viejo.
    #[serde(default)]
    pub version: Option<i64>,
}

/// Usuario autenticado, inyectado en handlers protegidos.
///
/// Lo arma `auth::AuthLayer` en **cada** petición, con la fila `usuarios`
/// vigente (A3, A5): el rol que autoriza y el `id` que auditan las escrituras
/// salen de la base, nunca del token. El token sólo aporta `usuario`.
///
/// Un handler no vuelve a preguntar por el rol: los ámbitos de `auth::permite`
/// ya decidieron qué rol atraviesa cada ruta.
#[derive(Debug, Clone)]
pub struct AuthUser {
    /// `sub` del token: la credencial de la sesión.
    pub usuario: String,
    /// Rol vigente **en la base**. `None` sólo en la sesión del admin del
    /// dispositivo, que no tiene fila en `usuarios` y cuyo token no declara rol.
    pub rol: Option<String>,
    /// `usuarios.id` de la sesión; `None` para el admin del dispositivo.
    /// Es el actor que se audita en las escrituras (`creado_por`,
    /// `credencial_actualizada_por`) y el id con el que se guarda un intento.
    pub id: Option<i64>,
}

// ── Dominio: Usuarios y roles ─────────────────────────────────────────

/// Rol de una persona. Un rol por persona (S6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rol {
    Estudiante,
    Docente,
    Admin,
}

impl Rol {
    /// Texto que viaja en el JWT y en la columna `usuarios.rol`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Rol::Estudiante => "estudiante",
            Rol::Docente => "docente",
            Rol::Admin => "admin",
        }
    }
}

impl TryFrom<&str> for Rol {
    type Error = String;

    /// Rechaza cualquier valor fuera de los tres roles. La base impone el mismo
    /// `CHECK`: un rol desconocido no puede entrar por ninguna de las dos vías.
    fn try_from(valor: &str) -> Result<Self, Self::Error> {
        match valor {
            "estudiante" => Ok(Rol::Estudiante),
            "docente" => Ok(Rol::Docente),
            "admin" => Ok(Rol::Admin),
            otro => Err(format!("Rol desconocido: '{otro}'")),
        }
    }
}

impl std::str::FromStr for Rol {
    type Err = String;

    fn from_str(valor: &str) -> Result<Self, Self::Err> {
        Rol::try_from(valor)
    }
}

/// Cuenta de estudiante o docente, tal como sale de la API.
///
/// Nunca incluye `credencial_hash`: el hash no se serializa ni se devuelve.
#[derive(Debug, Clone, Serialize)]
pub struct Usuario {
    pub id: i64,
    pub usuario: String,
    pub nombre: String,
    /// Grado que cursa el alumno. `None` en docentes y admins.
    pub grado: Option<String>,
    /// Lengua de trabajo del alumno ('es', 'wayuunaiki'). `None` = sin declarar.
    pub idioma: Option<String>,
    pub rol: Rol,
    pub estado: String,
    pub creado_en: String,
}

/// Payload de alta de cuenta.
///
/// El rol no viaja en el cuerpo: lo fija la ruta (admin → docente, docente →
/// estudiante, auto-registro → estudiante), así nadie se auto-asigna otro rol.
/// `grado` e `idioma` son opcionales y solo se guardan para estudiantes: en un
/// docente o admin se ignoran.
#[derive(Debug, Clone, Deserialize)]
pub struct NuevoUsuario {
    pub usuario: String,
    pub nombre: String,
    pub password: String,
    #[serde(default)]
    pub grado: Option<String>,
    #[serde(default)]
    pub idioma: Option<String>,
}

/// Payload de `PUT /api/usuarios/me` (S8, S9): el perfil propio, todo opcional.
///
/// `usuario` **no** está en el modelo: la credencial es inmutable para todos
/// (cambiarla es cambiar de persona y los intentos pasados dejarían de
/// corresponder a quien los hizo). Si viaja en el cuerpo, serde lo descarta sin
/// error, que es lo que pide el contrato.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ActualizarPerfil {
    #[serde(default)]
    pub nombre: Option<String>,
    /// Solo estudiantes (S8). En un docente es 422: un docente no cursa grado.
    #[serde(default)]
    pub grado: Option<String>,
    /// Solo estudiantes (S8).
    #[serde(default)]
    pub idioma: Option<String>,
}

/// Payload de `PUT /api/usuarios/me/credencial` (S10).
///
/// `actual` se exige siempre: una sesión abierta en una tablet compartida no
/// alcanza para apropiarse de la cuenta.
#[derive(Debug, Clone, Deserialize)]
pub struct CambiarCredencial {
    pub actual: String,
    pub nueva: String,
}

/// Payload de las dos reasignaciones ajenas: el reset del admin (S10) y la
/// contraseña de emergencia del docente (S11).
///
/// Ninguna de las dos lleva la contraseña actual: quien la olvidó no la tiene, y
/// el docente no debe conocer la del alumno.
#[derive(Debug, Clone, Deserialize)]
pub struct NuevaCredencial {
    pub nueva: String,
}

/// Perfil propio (`GET /api/usuarios/me`), con la marca de emergencia (S12).
///
/// Forma propia y fija: la pantalla del alumno necesita lo vigente de `grado` e
/// `idioma` (para no arrancar el formulario vacío) y la marca de emergencia, y
/// no necesita `creado_en`. Nunca incluye `credencial_hash`.
#[derive(Debug, Clone, Serialize)]
pub struct PerfilUsuario {
    pub id: i64,
    pub usuario: String,
    pub nombre: String,
    pub grado: Option<String>,
    pub idioma: Option<String>,
    pub rol: Rol,
    pub estado: String,
    /// `0` = clave elegida por el alumno; `1` = la puso un tercero (S11, S12).
    pub credencial_emergencia: i64,
}

/// Fila del listado de estudiantes para el docente (`GET /api/profesor/usuarios`, S11).
///
/// Es una forma propia y fija, no `Usuario`: la pantalla del docente necesita
/// `usuario` (para distinguir dos «Juan Pérez») y la marca de emergencia, y no
/// necesita nada más. Nunca incluye `credencial_hash`.
#[derive(Debug, Clone, Serialize)]
pub struct EstudianteListado {
    pub id: i64,
    pub usuario: String,
    pub nombre: String,
    pub grado: Option<String>,
    pub idioma: Option<String>,
    pub estado: String,
    /// `0` = clave elegida por el alumno; `1` = la puso un tercero (S11, S12).
    pub credencial_emergencia: i64,
}

/// Administrador almacenado en BD
#[derive(Debug, Clone)]
pub struct AdminUsuario {
    #[allow(dead_code)]
    pub id: i64,
    #[allow(dead_code)]
    pub usuario: String,
    pub password_hash: String,
}

/// Archivo subido por el gestor de contenido
#[derive(Debug, Clone, Serialize)]
pub struct ArchivoResponse {
    pub id: i64,
    pub tipo: String,
    pub nombre_original: String,
    pub ruta_archivo: String,
    pub tamano: i64,
    pub mime_type: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rol_serializa_en_minusculas_y_rechaza_desconocidos() {
        // S6: el rol es uno de tres y viaja en minusculas (JWT y columna `rol`).
        for (rol, texto) in [
            (Rol::Estudiante, "estudiante"),
            (Rol::Docente, "docente"),
            (Rol::Admin, "admin"),
        ] {
            assert_eq!(serde_json::to_string(&rol).unwrap(), format!("\"{texto}\""));
            assert_eq!(rol.as_str(), texto);
            assert_eq!(texto.parse::<Rol>().unwrap(), rol);
            assert_eq!(Rol::try_from(texto).unwrap(), rol);
        }

        assert!("alumno".parse::<Rol>().is_err());
        assert!(serde_json::from_str::<Rol>("\"alumno\"").is_err());
        assert!(serde_json::from_str::<Rol>("\"Docente\"").is_err());
    }

    #[test]
    fn claims_sin_rol_decodifican_como_none() {
        // Un token emitido antes de esta unidad no trae `rol`: debe seguir
        // decodificando (todos los tokens de /admin/login).
        let claims: AuthClaims =
            serde_json::from_str(r#"{"sub":"admin","exp":1,"iat":0}"#).unwrap();
        assert_eq!(claims.sub, "admin");
        assert_eq!(claims.rol, None);
        assert_eq!(
            claims.version, None,
            "sin claim, la version es la 0 implicita"
        );
    }

    #[test]
    fn claims_con_version_decodifican_el_entero() {
        // A4: el login emite la version de la fila y la capa de auth la compara.
        let claims: AuthClaims =
            serde_json::from_str(r#"{"sub":"ana","exp":1,"iat":0,"rol":"estudiante","version":3}"#)
                .unwrap();
        assert_eq!(claims.version, Some(3));
    }
}
