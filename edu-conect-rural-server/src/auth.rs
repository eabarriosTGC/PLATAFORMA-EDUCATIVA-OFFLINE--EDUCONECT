//! Módulo de autenticación para el panel de administración.
//!
//! Proporciona:
//! - `POST /admin/login` — autenticación y emisión de JWT
//! - Middleware `AuthLayer` que protege todas las rutas `/admin/*`
//!
//! Dependencias externas: jsonwebtoken, bcrypt, chrono.

// TODO: integrar AuthLayer en main.rs (ver CRITICO 1)
#![allow(dead_code)]

use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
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

use crate::db::Database;
use crate::models::{ApiError, AuthClaims, AuthUser, LoginPayload, LoginResponse, Rol};

/// Capa de autenticación JWT.
#[derive(Clone)]
pub struct AuthLayer {
    secret: Arc<String>,
}

impl AuthLayer {
    pub fn new(secret: String) -> Self {
        Self {
            secret: Arc::new(secret),
        }
    }
}

impl<S> Layer<S> for AuthLayer {
    type Service = AuthMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        AuthMiddleware {
            inner,
            secret: self.secret.clone(),
        }
    }
}

/// Middleware JWT.
#[derive(Clone)]
pub struct AuthMiddleware<S> {
    inner: S,
    secret: Arc<String>,
}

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
        let secret = self.secret.clone();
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
                    match decode_token(token, &secret) {
                        Ok(claims) => {
                            let mut req = req;
                            req.extensions_mut().insert(AuthUser {
                                usuario: claims.sub.clone(),
                                rol: claims.rol.clone(),
                            });
                            inner.call(req).await
                        }
                        Err(_e) => Ok(auth_error_response(
                            StatusCode::UNAUTHORIZED,
                            "Token inválido",
                        )),
                    }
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
/// después de esta unidad, para que los tokens ya emitidos sigan valiendo.
pub fn create_token(usuario: &str, secret: &str) -> Result<String, jsonwebtoken::errors::Error> {
    create_token_con_rol(usuario, None, secret)
}

/// Crea un JWT con expiración de 24 horas declarando el rol (S6).
///
/// `rol: None` produce el token del admin del dispositivo.
pub fn create_token_con_rol(
    usuario: &str,
    rol: Option<&str>,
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

// ── Guardia de rol ────────────────────────────────────────────────────

/// Ámbito protegido: qué roles pueden atravesar la guardia.
#[derive(Clone, Copy, Debug)]
pub enum Ambito {
    /// `/api/profesor/*`: cualquier token válido, salvo estudiante (S1, S2).
    Profesor,
    /// Alta de docentes: solo el admin del dispositivo (S1).
    Admin,
}

impl Ambito {
    fn permite(self, rol: Option<&str>) -> bool {
        match self {
            // Un estudiante no administra la plataforma ni la nómina.
            Ambito::Profesor => rol != Some("estudiante"),
            // `None` es el token de `/admin/login` emitido hoy y antes de esta
            // unidad: debe seguir entrando igual que siempre.
            Ambito::Admin => matches!(rol, None | Some("admin")),
        }
    }
}

/// Guardia de rol, pequeña y en un solo sitio.
///
/// Se aplica **dentro** de `AuthLayer`: cuando corre, el JWT ya está validado y
/// `AuthUser` ya está en las extensiones. `AuthLayer` solo comprueba la firma y
/// la expiración; esta guardia es la que mira el rol.
#[derive(Clone)]
pub struct RolLayer {
    ambito: Ambito,
}

impl RolLayer {
    pub fn new(ambito: Ambito) -> Self {
        Self { ambito }
    }
}

impl<S> Layer<S> for RolLayer {
    type Service = RolMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RolMiddleware {
            inner,
            ambito: self.ambito,
        }
    }
}

#[derive(Clone)]
pub struct RolMiddleware<S> {
    inner: S,
    ambito: Ambito,
}

impl<S> Service<Request> for RolMiddleware<S>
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
        let rol = req
            .extensions()
            .get::<AuthUser>()
            .and_then(|u| u.rol.clone());

        if !self.ambito.permite(rol.as_deref()) {
            // 403: el token es válido, pero este rol no tiene esta sección.
            return Box::pin(async move {
                Ok(auth_error_response(
                    StatusCode::FORBIDDEN,
                    "Este rol no tiene acceso a esta sección",
                ))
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
