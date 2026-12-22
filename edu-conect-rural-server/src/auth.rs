//! Módulo de autenticación y autorización de la plataforma.
//!
//! Proporciona:
//! - `POST /admin/login` — autenticación y emisión de JWT del admin del dispositivo
//! - Middleware `AuthLayer` que protege las rutas autenticadas: valida el JWT y
//!   resuelve la cuenta real **en cada petición** (A3)
//! - `permite` y `AmbitoLayer`: la matriz única de ámbitos que decide qué rol
//!   atraviesa cada sección (A5)
//!
//! Dependencias externas: jsonwebtoken, bcrypt, chrono.

#![allow(dead_code)]

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Json, Response},
};
use chrono::Utc;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use tower::{Layer, Service};

use crate::db::{Database, ESTADO_ACTIVO};
use crate::models::{ApiError, AuthClaims, AuthUser, LoginPayload, LoginResponse, Rol};

/// Capa de autenticación JWT.
///
/// Lleva la base porque la sesión se resuelve por petición (A3): el token dice
/// quién entró, la fila `usuarios` dice si sigue pudiendo entrar.
#[derive(Clone)]
pub struct AuthLayer {
    db: Database,
}

impl AuthLayer {
    pub fn new(db: Database) -> Self {
        Self { db }
    }
}

impl<S> Layer<S> for AuthLayer {
    type Service = AuthMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthMiddleware {
            inner,
            db: self.db.clone(),
        }
    }
}

/// Middleware JWT.
#[derive(Clone)]
pub struct AuthMiddleware<S> {
    inner: S,
    db: Database,
}

/// Rechazo de una cuenta dada de baja (A3).
///
/// Es un 403 y no un 401: la sesión es válida y el token no venció; lo que no
/// está vigente es la cuenta. El panel no debe expulsar al usuario a la pantalla
/// de login como si la clave hubiera fallado.
pub const MSG_CUENTA_INACTIVA: &str =
    "Tu cuenta está inactiva: consulta con tu docente o con el administrador del nodo";

/// Rechazo de un token con rol cuya fila `usuarios` ya no existe.
///
/// Es un 401 porque la identidad ya no se puede revalidar: el usuario tiene que
/// volver a entrar, y el login (que también exige la fila) le dirá qué pasa.
pub const MSG_CUENTA_INEXISTENTE: &str = "Esta cuenta ya no existe: vuelve a iniciar sesión";

/// Rechazo del ámbito cuando el rol no lo tiene (A5).
///
/// Mismo texto que antes de unificar la autorización: el token es válido, pero
/// este rol no tiene esta sección.
pub const MSG_SIN_AMBITO: &str = "Este rol no tiene acceso a esta sección";

/// Rechazo de un token emitido con una credencial que ya no rige (A4).
///
/// Es un 401 y no un 403: el token técnicamente vive, pero la sesión ya no
/// representa a la contraseña vigente, así que el usuario tiene que volver a
/// entrar. El texto se distingue a propósito del rechazo genérico de sesión
/// vencida, para que la pantalla pueda explicar qué pasó.
pub const MSG_CREDENCIAL_CAMBIADA: &str = "Tu contraseña cambió: vuelve a entrar";

impl<S> Service<Request> for AuthMiddleware<S>
where
    S: Service<Request, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let db = self.db.clone();
        let mut inner = self.inner.clone();

        Box::pin(async move {
            let auth_header = req
                .headers()
                .get("Authorization")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());

            match auth_header {
                Some(h) if h.starts_with("Bearer ") => {
                    let token = h.trim_start_matches("Bearer ").trim();
                    let claims = match decode_token(token, &db.jwt_secret) {
                        Ok(claims) => claims,
                        Err(_) => {
                            return Ok(auth_error_response(
                                StatusCode::UNAUTHORIZED,
                                "Token inválido",
                            ))
                        }
                    };
                    let mut req = req;
                    let sesion = match resolver_sesion(&db, &claims) {
                        Ok(sesion) => sesion,
                        Err((codigo, motivo)) => return Ok(auth_error_response(codigo, motivo)),
                    };
                    req.extensions_mut().insert(sesion);
                    inner.call(req).await
                }
                Some(_) => Ok(auth_error_response(
                    StatusCode::UNAUTHORIZED,
                    "Formato inválido. Use: Bearer <token>",
                )),
                None => Ok(auth_error_response(
                    StatusCode::UNAUTHORIZED,
                    "Header Authorization requerido",
                )),
            }
        })
    }
}

/// Resuelve la cuenta real de la sesión y arma el [`AuthUser`] de los handlers.
///
/// Es el **único** punto donde se decide la identidad de una petición (A3, A5):
///
/// - token **sin rol** → admin del dispositivo. Lo emite `/admin/login` y su
///   `sub` vive en `admin_usuarios`, no en `usuarios`: no hay fila que leer, así
///   que no hay `estado` que consultar. Se reconoce por el token y no por el
///   nombre, para que una cuenta educativa llamada `admin` (A6) no ocupe su
///   lugar ni lo deje fuera del panel.
/// - token **con rol** → se ignora el rol del token y manda la fila `usuarios`:
///   cuenta inactiva → 403; cuenta inexistente → 401; token emitido con una
///   versión vieja de la credencial → 401 (A4); si está vigente, el rol del
///   `AuthUser` es el de la base.
fn resolver_sesion(
    db: &Database,
    claims: &AuthClaims,
) -> Result<AuthUser, (StatusCode, &'static str)> {
    if claims.rol.is_none() {
        return Ok(AuthUser {
            usuario: claims.sub.clone(),
            rol: None,
            id: None,
        });
    }

    let cuenta = match db.cuenta_de_sesion(&claims.sub) {
        Ok(cuenta) => cuenta,
        Err(e) => {
            tracing::error!("No se pudo resolver la cuenta de la sesión: {e}");
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "No se pudo verificar la sesión",
            ));
        }
    };
    let Some(cuenta) = cuenta else {
        return Err((StatusCode::UNAUTHORIZED, MSG_CUENTA_INEXISTENTE));
    };
    if cuenta.estado != ESTADO_ACTIVO {
        return Err((StatusCode::FORBIDDEN, MSG_CUENTA_INACTIVA));
    }
    // A4: toda escritura de credencial incrementa `credencial_version`. Un token
    // sin el claim cuenta como 0, así una cuenta que nunca cambió su contraseña
    // sigue entrando con el token que ya tenía.
    if claims.version.unwrap_or(0) != cuenta.credencial_version {
        return Err((StatusCode::UNAUTHORIZED, MSG_CREDENCIAL_CAMBIADA));
    }

    Ok(AuthUser {
        usuario: claims.sub.clone(),
        rol: Some(cuenta.rol),
        id: Some(cuenta.id),
    })
}

/// FromRequestParts para handlers protegidos.
impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = (StatusCode, Json<ApiError>);

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<AuthUser>().cloned().ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(ApiError {
                    error: "No autenticado".into(),
                }),
            )
        })
    }
}

// ── JWT ───────────────────────────────────────────────────────────────

/// Crea un JWT con expiración de 24 horas, sin rol.
///
/// Es el token del admin del dispositivo (`/admin/login`): idéntico antes y
/// después de esta unidad, para que los tokens ya emitidos sigan valiendo. No
/// lleva `version` porque esa sesión no tiene fila en `usuarios` (A4).
pub fn create_token(usuario: &str, secret: &str) -> Result<String, jsonwebtoken::errors::Error> {
    create_token_con_rol(usuario, None, None, secret)
}

/// Crea un JWT con expiración de 24 horas declarando el rol (S6) y la versión
/// de la credencial con la que se emitió (A4).
///
/// `rol: None` produce el token del admin del dispositivo; `version` sale de
/// `usuarios.credencial_version` y es lo que invalida el token en cuanto la
/// contraseña cambia.
pub fn create_token_con_rol(
    usuario: &str,
    rol: Option<&str>,
    version: Option<i64>,
    secret: &str,
) -> Result<String, jsonwebtoken::errors::Error> {
    let now = Utc::now();
    let exp = (now + chrono::Duration::hours(24)).timestamp() as usize;
    let iat = now.timestamp() as usize;

    let claims = AuthClaims {
        sub: usuario.to_string(),
        exp,
        iat,
        rol: rol.map(|r| r.to_string()),
        version,
    };

    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
}

/// Decodifica y valida un JWT.
pub fn decode_token(token: &str, secret: &str) -> Result<AuthClaims, jsonwebtoken::errors::Error> {
    let mut validation = Validation::default();
    validation.validate_exp = true;
    validation.leeway = 60;

    let token_data = decode::<AuthClaims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )?;

    Ok(token_data.claims)
}

// ── helpers HTTP ──────────────────────────────────────────────────────

fn auth_error_response(code: StatusCode, msg: &str) -> Response {
    (code, Json(ApiError { error: msg.into() })).into_response()
}

// ── Matriz de ámbitos ────────────────────────────────────────────────

/// Ámbitos de la aplicación (A5).
///
/// Cada nest o ruta declara el suyo en el router (`AmbitoLayer`) y el handler no
/// vuelve a preguntar por el rol. Una ruta nueva hereda el ámbito de su nest, y
/// con él la regla: nadie gana permisos por olvidarse de una comprobación.
#[derive(Clone, Copy, Debug)]
pub enum Ambito {
    /// `/api/usuarios/me*`: el perfil y la credencial propios (S8-S10).
    CuentaPropia,
    /// Nómina, progreso, reporte, exportar, alta de alumno y clave de
    /// emergencia: el panel del docente.
    PerfilDocente,
    /// `/api/profesor/quizzes*` y la nómina derivada de los intentos (S5).
    BancoDeQuizzes,
    /// `/admin/*`: el panel del dispositivo (S1, T10).
    Administracion,
    /// `POST /api/quizzes/{id}/responder` (S13).
    ResponderActividad,
}

/// La matriz de autorización, en un solo sitio (A5).
///
/// | Ámbito | admin del dispositivo | docente | estudiante |
/// |---|---|---|---|
/// | `CuentaPropia` | sí | sí | sí |
/// | `PerfilDocente` | sí | sí | no |
/// | `BancoDeQuizzes` | sí | sí | no |
/// | `Administracion` | sí | no | no |
/// | `ResponderActividad` | sí (califica sin persistir) | no | sí |
///
/// `rol` es **siempre** el de la base (`AuthUser::rol`, resuelto en
/// `AuthLayer`), nunca el del token. `None` es el admin del dispositivo, que no
/// tiene fila en `usuarios`: es el único rol que no se puede leer de la base.
///
/// `admin` es el rol de una fila `usuarios`, que la API no crea (el alta sólo
/// produce docentes y estudiantes) pero que el esquema admite; se trata como el
/// administrador mientras la sesión siga siendo una cuenta.
pub fn permite(rol: Option<&str>, ambito: Ambito) -> bool {
    match ambito {
        // El perfil propio es de quien tiene la sesión, sea cual sea su rol.
        Ambito::CuentaPropia => true,
        // El panel docente: la nómina no es del alumno.
        Ambito::PerfilDocente | Ambito::BancoDeQuizzes => {
            matches!(rol, None | Some("docente") | Some("admin"))
        }
        // La administración del nodo es sólo del admin del dispositivo.
        Ambito::Administracion => matches!(rol, None | Some("admin")),
        // Un intento persistido es evidencia de que **ese estudiante** lo hizo:
        // un docente no responde y una cuenta `admin` tampoco. El admin del
        // dispositivo califica la prueba de humo, pero no persiste nada.
        Ambito::ResponderActividad => matches!(rol, None | Some("estudiante")),
    }
}

/// Guardia de ámbito: aplica la matriz de `permite` antes de llegar al handler.
///
/// Se aplica **dentro** de `AuthLayer`: cuando corre, el JWT ya está validado y
/// `AuthUser` ya lleva el rol de la base. `AuthLayer` decide la identidad; esta
/// guardia decide el paso por la sección.
#[derive(Clone)]
pub struct AmbitoLayer {
    ambito: Ambito,
}

impl AmbitoLayer {
    pub fn new(ambito: Ambito) -> Self {
        Self { ambito }
    }
}

impl<S> Layer<S> for AmbitoLayer {
    type Service = AmbitoMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AmbitoMiddleware {
            inner,
            ambito: self.ambito,
        }
    }
}

#[derive(Clone)]
pub struct AmbitoMiddleware<S> {
    inner: S,
    ambito: Ambito,
}

impl<S> Service<Request> for AmbitoMiddleware<S>
where
    S: Service<Request, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let mut inner = self.inner.clone();
        let Some(user) = req.extensions().get::<AuthUser>() else {
            return Box::pin(async {
                Ok(auth_error_response(
                    StatusCode::UNAUTHORIZED,
                    "No autenticado",
                ))
            });
        };

        if !permite(user.rol.as_deref(), self.ambito) {
            // 403: el token es válido, pero este rol no tiene esta sección.
            return Box::pin(async move {
                Ok(auth_error_response(StatusCode::FORBIDDEN, MSG_SIN_AMBITO))
            });
        }
        Box::pin(async move { inner.call(req).await })
    }
}

// ── Handlers ──────────────────────────────────────────────────────────

/// POST /admin/login — autentica y devuelve JWT.
pub async fn login_handler(
    State(db): State<Database>,
    Json(payload): Json<LoginPayload>,
) -> Result<Json<LoginResponse>, (StatusCode, Json<ApiError>)> {
    if payload.usuario.trim().is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ApiError {
                error: "El campo 'usuario' no puede estar vacío".into(),
            }),
        ));
    }
    if payload.password.is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(ApiError {
                error: "El campo 'password' no puede estar vacío".into(),
            }),
        ));
    }

    // Buscar admin por usuario (error mapeado a 401 genérico)
    let admin = db.obtener_admin(&payload.usuario).map_err(|_| auth_401())?;

    // Verificar password con bcrypt
    let valida = bcrypt::verify(&payload.password, &admin.password_hash).unwrap_or(false);
    if !valida {
        return Err(auth_401());
    }

    // Generar JWT usando el secret de la DB
    let token = create_token(&payload.usuario, &db.jwt_secret).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError {
                error: format!("Error al generar token: {e}"),
            }),
        )
    })?;

    let exp = (Utc::now() + chrono::Duration::hours(24)).timestamp();

    Ok(Json(LoginResponse {
        token,
        usuario: payload.usuario.clone(),
        expira_en: exp,
        // El admin del dispositivo no vive en `usuarios`: no tiene nombre propio.
        nombre: payload.usuario,
        rol: Rol::Admin.as_str().to_string(),
        // El admin del dispositivo no tiene credencial de emergencia (S12).
        debe_cambiar_password: false,
    }))
}

fn auth_401() -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(ApiError {
            error: "Credenciales inválidas".into(),
        }),
    )
}

/// GET /admin/dashboard — protegido.
pub async fn dashboard_handler(
    user: AuthUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    Ok(Json(serde_json::json!({
        "mensaje": format!("Bienvenido al panel administrativo, {}", user.usuario),
        "usuario": user.usuario,
    })))
}

/// GET /admin/estadisticas — protegido.
pub async fn estadisticas_handler(
    _user: AuthUser,
    State(db): State<Database>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let total_cursos = db
        .listar_cursos()
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ApiError {
                    error: format!("Error al obtener estadísticas: {e}"),
                }),
            )
        })?
        .len();

    let progreso_count = db.total_registros_progreso().unwrap_or(0);
    let admin_count = db.total_admins().unwrap_or(1);

    Ok(Json(serde_json::json!({
        "total_cursos": total_cursos,
        "total_progresos": progreso_count,
        "total_administradores": admin_count,
        "version": env!("CARGO_PKG_VERSION"),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ambito_sin_identidad_rechaza_todos_los_ambitos() {
        use axum::{body::Body, routing::get, Router};
        use tower::ServiceExt;

        for ambito in [
            Ambito::CuentaPropia,
            Ambito::PerfilDocente,
            Ambito::BancoDeQuizzes,
            Ambito::Administracion,
            Ambito::ResponderActividad,
        ] {
            let app = Router::new()
                .route("/", get(|| async { StatusCode::OK }))
                .layer(AmbitoLayer::new(ambito));
            let response = app
                .oneshot(Request::new(Body::empty()))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{ambito:?}");
        }
    }

    #[test]
    fn test_create_and_decode_token() {
        let secret = "test-secret-key";
        let token = create_token("admin_test", secret).unwrap();
        let claims = decode_token(&token, secret).unwrap();
        assert_eq!(claims.sub, "admin_test");
        assert!(claims.exp > claims.iat);
    }

    #[test]
    fn test_decode_invalid_token() {
        assert!(decode_token("token-invalido", "secreto").is_err());
    }

    #[test]
    fn test_decode_token_wrong_secret() {
        let token = create_token("admin", "secreto-real").unwrap();
        assert!(decode_token(&token, "secreto-distinto").is_err());
    }

    #[test]
    fn test_decode_malformed_token() {
        assert!(decode_token("no.es.jwt", "secreto").is_err());
    }

    #[test]
    fn test_bcrypt_hash_and_verify() {
        let password = "admin123";
        let hash = bcrypt::hash(password, 4).unwrap();
        assert!(bcrypt::verify(password, &hash).unwrap());
        assert!(!bcrypt::verify("wrong", &hash).unwrap());
    }

    #[test]
    fn test_login_payload_deserialize() {
        let payload: LoginPayload =
            serde_json::from_str(r#"{"usuario":"admin","password":"admin123"}"#).unwrap();
        assert_eq!(payload.usuario, "admin");
        assert_eq!(payload.password, "admin123");
    }
}
