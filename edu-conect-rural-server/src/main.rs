mod auth;
mod config;
mod content;
mod db;
mod models;
mod network;
mod quiz;
mod rate_limit;
#[cfg(feature = "zim")]
mod zim_proxy;

use axum::{
    extract::{ConnectInfo, Multipart, Path, Query, State},
    http::StatusCode,
    http::{header, HeaderMap, HeaderValue},
    response::{Html, IntoResponse, Json, Response},
    routing::{delete, get, post, put},
    Router,
};
use chrono::Utc;
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use tower_http::services::ServeDir;
use tracing_subscriber::EnvFilter;

use db::{Database, DbError, NuevoIntento, SearchResult};
use models::{
    ActualizarPerfil, ApiError, ArchivoResponse, CambiarCredencial, Curso, LoginPayload,
    LoginResponse, NuevaCredencial, NuevoProgreso, NuevoUsuario, Progreso, Rol, Usuario,
};
use quiz::{
    EntregaQuiz, PublicacionQuiz, Quiz, QuizPayload, QuizPublico, QuizResumen, ResultadoQuiz,
};
use rate_limit::RateLimiter;
#[cfg(feature = "zim")]
use zim_proxy::{buscar_articulos, listar_zims, obtener_articulo, zim_inyectar_estilos, SharedZim};

#[derive(Clone)]
struct AppState {
    db: Database,
    frontend_path: String,
    /// Raíz de aplicación (D-03): directorio del ejecutable. `modulos/`,
    /// `static/` y `frontend/` se sirven desde aquí, nunca desde el CWD.
    app_root: PathBuf,
    paths: RuntimePaths,
    #[cfg(feature = "zim")]
    zim: SharedZim,
    h264_encoder: &'static str,
    /// `/admin/login`: 5 intentos por minuto y por IP. **Sin cambios** (S16):
    /// no comparte presupuesto con los dos ejes de `/api/login`.
    admin_login_limiter: std::sync::Arc<RateLimiter>,
    /// `/api/login`, eje **cuenta** (T18/S16): `MAX_INTENTOS_CUENTA` por ventana
    /// y por `usuario` normalizado.
    login_limiter_cuenta: std::sync::Arc<RateLimiter>,
    /// `/api/login`, eje **dispositivo** (T18/S16): `MAX_INTENTOS_DISPOSITIVO`
    /// por ventana y por IP.
    login_limiter_dispositivo: std::sync::Arc<RateLimiter>,
    /// `POST /api/usuarios`, auto-registro (A7.3): `MAX_REGISTROS_POR_IP` altas
    /// por ventana y por IP. Eje **propio**: no comparte presupuesto con
    /// `/api/login` ni con `/admin/login`.
    registro_limiter_ip: std::sync::Arc<RateLimiter>,
    /// Dirección LAN normalizada (`PUBLIC_BASE_URL`) o `None`.
    public_base_url: Option<String>,
    /// Dirección de escucha configurada (p. ej. `0.0.0.0:8080`).
    listen_addr: String,
}

/// Rutas de almacenamiento mutable. Todo deriva de `DATA_DIR`
/// (en Docker: /data; en dev local: ./data).
#[derive(Clone, Debug)]
struct RuntimePaths {
    data_dir: PathBuf,
    videos: PathBuf,
    biblioteca: PathBuf,
    /// Biblioteca incluida en la imagen (solo lectura, `/app/default-content/biblioteca`)
    biblioteca_bundled: PathBuf,
    contenido: PathBuf,
    contenido_zim: PathBuf,
}

impl RuntimePaths {
    fn nuevo(data_dir: &str, biblioteca_bundled: &std::path::Path) -> Self {
        let data_dir = PathBuf::from(data_dir);
        Self {
            videos: data_dir.join("videos"),
            biblioteca: data_dir.join("biblioteca"),
            biblioteca_bundled: biblioteca_bundled.to_path_buf(),
            contenido: data_dir.join("contenido"),
            contenido_zim: data_dir.join("contenido").join("zim"),
            data_dir,
        }
    }

    /// Crea los directorios mutables al arrancar (idempotente).
    fn ensure_dirs(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.videos)?;
        std::fs::create_dir_all(&self.biblioteca)?;
        std::fs::create_dir_all(&self.contenido_zim)?;
        Ok(())
    }
}

// ── helpers ──────────────────────────────────────────────────────────

#[allow(dead_code)]
fn err_400(m: &str) -> (StatusCode, Json<ApiError>) {
    (StatusCode::BAD_REQUEST, Json(ApiError { error: m.into() }))
}
fn err_422(m: &str) -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(ApiError { error: m.into() }),
    )
}
fn err_404(m: &str) -> (StatusCode, Json<ApiError>) {
    (StatusCode::NOT_FOUND, Json(ApiError { error: m.into() }))
}
fn err_429(m: &str) -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(ApiError { error: m.into() }),
    )
}
fn err_500(m: &str) -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError { error: m.into() }),
    )
}
fn error_response(code: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (code, Json(ApiError { error: msg.into() }))
}
/// Mensaje del limitador de login.
///
/// El mismo texto para `/admin/login` y `/api/login`: el motivo del 429 no
/// cambia según quién esté intentando entrar (T11). En `/api/login` tampoco
/// cambia según cuál de los dos ejes deniegue —cuenta o dispositivo— (T18).
/// El auto-registro (A7.3) también lo reutiliza: la acción que pide el texto es
/// la misma —esperar un minuto y volver— y la ventana también es de un minuto,
/// así que no hay motivo para tener dos frases para el mismo 429.
const MSG_DEMASIADOS_INTENTOS: &str = "Demasiados intentos. Espera 1 minuto y vuelve a intentar.";

/// Ventana de los limitadores de intentos —login (T18/S16) y auto-registro
/// (A7.3)—, en segundos.
const VENTANA_LIMITE_SEGS: u64 = 60;
/// Eje **cuenta** de `/api/login` (T18/S16): 5 intentos por ventana y por
/// `usuario` normalizado. Es la regla del humano: un alumno que se equivoca
/// bloquea su propia cuenta un minuto.
const MAX_INTENTOS_CUENTA: usize = 5;
/// Eje **dispositivo** de `/api/login` (T18/S16): 20 intentos por ventana y por
/// IP. En este producto una IP es un dispositivo, no una persona: el techo es
/// más alto para que un aula que comparte una tablet pueda entrar completa, y
/// sigue protegiendo al servidor de la fuerza bruta repartida entre cuentas.
const MAX_INTENTOS_DISPOSITIVO: usize = 20;

/// Auto-registro (`POST /api/usuarios`, A7.3): `MAX_REGISTROS_POR_IP` altas por
/// ventana y por IP.
///
/// Un aula rural comparte una sola tablet: el primer día treinta alumnos se
/// registran seguidos con el docente al lado. Veinte altas por minuto dejan
/// entrar al grupo sin bloquearlo —las que sobran esperan a que corra la
/// ventana— y a la vez cortan el alta en masa de un script.
const MAX_REGISTROS_POR_IP: usize = 20;

fn map_db_error(err: DbError) -> (StatusCode, Json<ApiError>) {
    match &err {
        DbError::NoEncontrado(msg) => error_response(StatusCode::NOT_FOUND, msg),
        DbError::Validacion(msg) => error_response(StatusCode::UNPROCESSABLE_ENTITY, msg),
        // S17: el techo de intentos vive en la capa de datos, pero el contrato
        // HTTP no cambia: el cliente sigue viendo 409 con el mismo mensaje.
        DbError::LimiteAlcanzado(msg) => error_response(StatusCode::CONFLICT, msg),
        DbError::Sqlite(e) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Error de base de datos: {e}"),
        ),
        DbError::Pool(e) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Error de pool de conexiones: {e}"),
        ),
    }
}
fn auth_401() -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::UNAUTHORIZED,
        Json(ApiError {
            error: "Credenciales inválidas".into(),
        }),
    )
}

// ── inicio ──────────────────────────────────────────────────────────

/// Detecta el encoder H.264 soportado por el sistema.
/// En Raspberry Pi prefiere `h264_v4l2m2m` (aceleración por hardware).
/// En otros Linux con OpenMAX usa `h264_omx`. Como fallback seguro usa `libx264` (CPU).
fn detect_h264_encoder() -> &'static str {
    let out = std::process::Command::new("ffmpeg")
        .args(["-encoders", "-v", "quiet"])
        .output();
    let stdout = match out {
        Ok(o) => o.stdout,
        Err(_) => return "libx264",
    };
    let s = String::from_utf8_lossy(&stdout);
    if s.contains("h264_v4l2m2m") {
        "h264_v4l2m2m"
    } else if s.contains("h264_omx") {
        "h264_omx"
    } else {
        "libx264"
    }
}

/// Genera un thumbnail para un video usando ffmpeg.
/// Extrae un frame en el segundo 3 y lo guarda como {path}.thumb.jpg
fn generar_thumbnail(video_path: &str) -> Option<String> {
    let thumbnail_path = format!("{video_path}.thumb.jpg");
    let result = std::process::Command::new("ffmpeg")
        .args([
            "-i",
            video_path,
            "-ss",
            "00:00:03",
            "-vframes",
            "1",
            "-q:v",
            "2",
            "-y",
            &thumbnail_path,
        ])
        .output();
    match result {
        Ok(output) if output.status.success() => {
            tracing::info!("🖼️  Thumbnail generado: {}", thumbnail_path);
            Some(thumbnail_path)
        }
        _ => {
            tracing::warn!("⚠️  No se pudo generar thumbnail para: {}", video_path);
            None
        }
    }
}

/// Landing page personalizada
async fn landing_page() -> impl IntoResponse {
    let html = include_str!("../static/index.html");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
}

/// GET /app/ — Dashboard vanilla HTML
async fn dashboard_pagina() -> impl IntoResponse {
    let html = include_str!("../static/dashboard.html");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
}

/// GET /api/network — dirección LAN que otros dispositivos usan para
/// conectarse. Prefiere `PUBLIC_BASE_URL`; sin ella deriva del `Host`.
/// Nunca descubre IPs desde el contenedor ni expone la IP Docker.
async fn network_info(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Json<network::NetworkResponse> {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    Json(network::construir_respuesta(
        state.public_base_url.as_deref(),
        host.as_deref(),
        &state.listen_addr,
    ))
}

/// GET /api/network/qr.svg — QR offline con la dirección LAN.
/// SVG generado localmente (sin CDN); codifica exclusivamente `access_url`.
/// `503` si no hay dirección disponible. `no-store`: un QR obsoleto
/// escaneado es un usuario perdido.
async fn network_qr(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let resp = network::construir_respuesta(
        state.public_base_url.as_deref(),
        host.as_deref(),
        &state.listen_addr,
    );
    match network::svg_qr_para(&resp) {
        Ok(svg) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/svg+xml"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            svg,
        )
            .into_response(),
        Err(_) => (
            StatusCode::SERVICE_UNAVAILABLE,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Json(ApiError {
                error: "Sin dirección de red disponible".into(),
            }),
        )
            .into_response(),
    }
}

#[tokio::main]
async fn main() {
    // `--check` se resuelve antes de cualquier efecto y sin inicializar el log:
    // es una herramienta de diagnóstico, y su salida va a stdout.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--check") {
        let verbose = args.iter().any(|a| a == "--verbose");
        std::process::exit(config::check(verbose));
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    // Toda la configuración se lee y se valida antes de cualquier efecto.
    // Si algo falla, no se crea ningún directorio ni se toca la base de datos.
    let conf = match config::cargar() {
        Ok(c) => c,
        Err(hallazgos) => {
            config::informar(&hallazgos);
            std::process::exit(1);
        }
    };
    config::informar(&conf.avisos);

    // Prevalidación del entorno (D-03): `APP_ROOT` debe existir y `DATA_DIR`
    // debe ser escribible. Corre **antes** de crear un solo directorio, así un
    // `DATA_DIR` de solo lectura no deja una instalación a medio armar.
    let entorno = config::verificar(&conf);
    config::informar(&entorno);
    if config::hay_error(&entorno) {
        std::process::exit(1);
    }

    // ── Recién acá empiezan los efectos ──
    let paths = RuntimePaths::nuevo(
        &conf.data_dir.to_string_lossy(),
        &conf.default_biblioteca_dir,
    );
    paths
        .ensure_dirs()
        .expect("Error creando directorios de datos");
    tracing::info!("📁 Directorio de datos: {}", paths.data_dir.display());

    let frontend_path = conf.frontend_path.to_string_lossy().into_owned();
    let listen_addr = conf.listen_addr;
    let listen_addr_text = listen_addr.to_string();
    let public_base_url = conf.public_base_url.clone();

    let database = Database::open(
        &conf.db_path.to_string_lossy(),
        &conf.jwt_secret,
        conf.admin_initial_password.as_deref(),
    )
    .expect("Error al abrir la base de datos");

    // Inicializar lector ZIM (Wikipedia offline puro Rust) — dos zonas:
    // bundled (imagen, solo lectura) + persistente (/data, pisa duplicados).
    // Solo cuando la capacidad está compilada (feature `zim`).
    #[cfg(feature = "zim")]
    let zim = {
        let zim_bundled = conf.default_zim_dir.to_string_lossy().into_owned();
        zim_proxy::inicializar(&zim_bundled, &paths.contenido_zim.to_string_lossy()).await
    };

    // Detectar encoder H.264 soportado por el hardware (Raspberry Pi → h264_v4l2m2m, x86 → libx264)
    let h264_encoder = detect_h264_encoder();
    tracing::info!("🎥 Encoder H.264 seleccionado: {h264_encoder}");

    let state = AppState {
        db: database.clone(),
        frontend_path: frontend_path.clone(),
        app_root: conf.app_root.clone(),
        paths: paths.clone(),
        #[cfg(feature = "zim")]
        zim: zim.clone(),
        h264_encoder,
        // `/admin/login` conserva su único limitador de 5 por minuto por IP (S16).
        admin_login_limiter: std::sync::Arc::new(RateLimiter::new(5, 60)),
        login_limiter_cuenta: std::sync::Arc::new(RateLimiter::new(
            MAX_INTENTOS_CUENTA,
            VENTANA_LIMITE_SEGS,
        )),
        login_limiter_dispositivo: std::sync::Arc::new(RateLimiter::new(
            MAX_INTENTOS_DISPOSITIVO,
            VENTANA_LIMITE_SEGS,
        )),
        registro_limiter_ip: std::sync::Arc::new(RateLimiter::new(
            MAX_REGISTROS_POR_IP,
            VENTANA_LIMITE_SEGS,
        )),
        public_base_url,
        listen_addr: listen_addr_text,
    };

    let router = app(state);

    tracing::info!("🚀 Servidor EduConect Rural escuchando en http://{listen_addr}");
    tracing::info!("📁 Frontend estático servido desde: {frontend_path}");

    let listener = tokio::net::TcpListener::bind(listen_addr).await.unwrap();
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        tokio::signal::ctrl_c().await.ok();
        tracing::info!("Señal recibida — apagando EduConect Rural...");
    })
    .await
    .unwrap();
}

/// Construye el router completo a partir del estado ya resuelto.
///
/// Extraído de `main()` sin cambios de lógica: no hace E/S, no lanza
/// procesos externos y no lee variables de entorno. Todo eso ocurre al
/// construir el `AppState`, que se recibe ya resuelto.
fn app(state: AppState) -> Router {
    // ── Rutas ZIM: siempre registradas, implementación según la compilación ──
    // Sin la feature responden 503 explicando que la capacidad no está incluida.
    // No se eliminan del router: un 404 del fallback sería indistinguible de una
    // ruta mal escrita.
    #[cfg(feature = "zim")]
    let zim_routes: Router<AppState> = Router::new()
        .route("/zim/", get(handler_zim_raiz))
        .route("/zim", get(handler_zim_raiz))
        .route("/zim/{*path}", get(handler_zim_articulo))
        .route("/api/wikipedia/search", get(wikipedia_search))
        .route("/api/wikipedia/article", get(wikipedia_article))
        .route("/api/wikipedia/zims", get(wikipedia_zims));

    #[cfg(not(feature = "zim"))]
    let zim_routes: Router<AppState> = Router::new()
        .route("/zim/", get(zim_no_disponible_html))
        .route("/zim", get(zim_no_disponible_html))
        .route("/zim/{*path}", get(zim_no_disponible_html))
        .route("/api/wikipedia/search", get(zim_no_disponible_api))
        .route("/api/wikipedia/article", get(zim_no_disponible_api))
        .route("/api/wikipedia/zims", get(zim_no_disponible_api));

    // El envío de un intento es el **único** endpoint de cuestionarios con
    // sesión obligatoria (S13). Un router de una sola ruta con su propia capa
    // deja el catálogo y el juego (`/api/quizzes`, `/jugar`) público como hoy.
    //
    // A5: el ámbito lo declara la ruta. `ResponderActividad` deja pasar al
    // alumno (persiste su intento) y al admin del dispositivo (califica sin
    // guardar); un docente no responde actividades.
    let responder_con_sesion: Router<AppState> = Router::new()
        .route(
            "/api/quizzes/{id}/responder",
            post(quiz_estudiante_responder),
        )
        .layer(auth::AmbitoLayer::new(auth::Ambito::ResponderActividad))
        .layer(auth::AuthLayer::new(state.db.clone()));

    // El perfil y la credencial propios son de **cualquier** cuenta
    // autenticada (S8-S10): `CuentaPropia` es la única fila de la matriz que
    // abre a los tres roles. Una cuenta inactiva ya la rechaza `AuthLayer`
    // antes de llegar aquí.
    let perfil_con_sesion: Router<AppState> = Router::new()
        .route("/api/usuarios/me/intentos", get(historial_estudiante))
        .route(
            "/api/usuarios/me",
            get(usuario_perfil).put(usuario_actualizar_perfil),
        )
        .route(
            "/api/usuarios/me/credencial",
            put(usuario_cambiar_credencial),
        )
        .layer(auth::AmbitoLayer::new(auth::Ambito::CuentaPropia))
        .layer(auth::AuthLayer::new(state.db.clone()));

    // A5: el panel docente son dos ámbitos hermanos, cada uno con su guardia.
    // Se declaran en routers separados y se unen en el nest para que cada ruta
    // herede la suya y ninguna quede sin guardia por olvido.
    let banco_de_quizzes: Router<AppState> = Router::new()
        .route("/quizzes", get(quiz_listar).post(quiz_crear))
        .route("/quizzes/importar", post(quiz_importar))
        .route(
            "/quizzes/{id}",
            get(quiz_obtener).put(quiz_actualizar).delete(quiz_eliminar),
        )
        .route("/quizzes/{id}/publicacion", put(quiz_publicar))
        .route("/quizzes/{id}/duplicar", post(quiz_duplicar))
        // Nómina derivada de los intentos (S5). La propiedad de *ese* quiz la
        // sigue comprobando el handler; el ámbito dice quién puede consultar.
        .route(
            "/quizzes/{id}/participantes",
            get(profesor_participantes_quiz),
        )
        .layer(auth::AmbitoLayer::new(auth::Ambito::BancoDeQuizzes))
        .layer(auth::AuthLayer::new(state.db.clone()));

    let perfil_docente: Router<AppState> = Router::new()
        .route("/estudiantes", get(profesor_listar_estudiantes))
        // T8: nómina de estudiantes y búsqueda por usuario o nombre (S11).
        .route(
            "/usuarios",
            get(profesor_listar_usuarios_estudiantes).post(profesor_crear_estudiante),
        )
        // T9: contraseña de emergencia. Es sólo un POST: no abre sesión
        // como el alumno ni emite token (S11).
        .route(
            "/usuarios/{id}/credencial-emergencia",
            post(profesor_credencial_emergencia),
        )
        .route("/progreso", get(profesor_progreso_completo))
        .route("/progreso/{usuario}", get(profesor_progreso_estudiante))
        .route("/reporte", get(profesor_reporte))
        .route("/exportar", get(profesor_exportar_csv))
        .layer(auth::AmbitoLayer::new(auth::Ambito::PerfilDocente))
        .layer(auth::AuthLayer::new(state.db.clone()));

    Router::new()
        // ── Health check (sin auth) ──
        .route("/health", get(|| async {
            Json(serde_json::json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")}))
        }))
        .route("/api/network", get(network_info))
        .route("/api/network/qr.svg", get(network_qr))
        .route("/", get(landing_page))
        .route("/app", get(|| async { axum::response::Redirect::to("/app/") }))
        .route("/app/", get(dashboard_pagina))
        .route("/api/cursos", get(listar_cursos))
        .route("/api/cursos/{id}", get(obtener_curso))
        .route("/api/progreso", post(guardar_progreso))
        .route("/api/progreso/{usuario}", get(obtener_progreso_usuario))
        // ── Cuentas (S1-S3): el estudiante se auto-registra y todos entran por aquí ──
        .route("/api/usuarios", post(registrar_estudiante))
        // El perfil propio exige sesión (S8, S9, S10). Va en un router aparte,
        // como `responder`, para que la capa de autenticación no alcance al
        // auto-registro público de `/api/usuarios`.
        .merge(perfil_con_sesion)
        .route("/api/login", post(login_usuario))
        .route("/api/buscar", get(buscar))
        .route("/api/biblioteca", get(listar_biblioteca))
        // ── API módulos (filesystem scan) ──
        .route("/api/modulos", get(listar_modulos))
        .route("/api/multimedia", get(listar_phet))
        // ── Cuestionarios para estudiantes (sin revelar soluciones) ──
        .route("/api/quizzes", get(quiz_estudiante_listar))
        .route("/api/quizzes/{id}/jugar", get(quiz_estudiante_obtener))
        // `responder` exige sesión (S13) y viaja en su propio router de una sola
        // ruta: la capa de autenticación no toca el resto de `/api/quizzes`,
        // que sigue siendo público para el alumno sin cuenta.
        .merge(responder_con_sesion)
        .route("/api/youtube", get(|| async {
            Json(serde_json::json!({"videos": [], "total": 0, "status": "offline_content_coming_soon"}))
        }))
        // ── Diccionario offline ──
        .route("/api/diccionario/buscar", get(diccionario_buscar))
        .route("/api/diccionario/sugerir", get(diccionario_sugerir))
        .route("/api/diccionario/palabra-dia", get(diccionario_palabra_dia))
        .route("/diccionario/", get(diccionario_pagina))
        .route("/diccionario", get(|| async { axum::response::Redirect::to("/diccionario/") }))
        // ── TTS offline (sin Python) ──
        .route("/api/tts", get(handler_tts))
        // ── Profesor ──
        .route("/profesor/", get(profesor_pagina))
        .route("/profesor", get(|| async { axum::response::Redirect::to("/profesor/") }))
        .route("/profesor/quizzes/", get(profesor_quizzes_pagina))
        .route("/profesor/quizzes", get(|| async { axum::response::Redirect::to("/profesor/quizzes/") }))
        .nest(
            "/api/profesor",
            // Cada mitad ya trae su `AuthLayer` y su `AmbitoLayer`; el nest sólo
            // compone los caminos. Un docente y el admin del dispositivo pasan
            // a los dos; un estudiante, a ninguno.
            perfil_docente.merge(banco_de_quizzes),
        )
        // ── Admin: `/admin/login` es PÚBLICO; el resto va DENTRO del nest ──
        // `/admin/login` es una ruta **hermana** del nest, registrada en este
        // router externo: las capas del nest no la alcanzan, así que sigue
        // siendo la puerta pública que emite el token del admin.
        .route("/admin/login", post(admin_login))
        .nest(
            "/admin",
            Router::new()
                .route("/dashboard", get(admin_dashboard))
                .route("/estadisticas", get(admin_estadisticas))
                // S1: el admin del dispositivo crea las cuentas de docente.
                .nest(
                    "/usuarios",
                    Router::new()
                        .route("/", get(admin_listar_docentes).post(admin_crear_docente))
                        // S10: el admin reasigna la contraseña que se olvidó. La
                        // guardia de admin del nest cubre esta ruta también.
                        .route("/{id}/credencial", put(admin_reasignar_credencial)),
                )
                .nest(
                    "/contenido",
                    Router::new()
                        .route("/status", get(contenido_status))
                        .route("/cursos", post(contenido_crear_curso))
                        .route("/cursos/{id}", put(contenido_editar_curso).delete(contenido_eliminar_curso))
                        .route("/videos", post(contenido_crear_video))
                        .route("/videos/{id}", delete(contenido_eliminar_video))
                        .route("/archivos", get(contenido_listar_archivos))
                        // Límite de 100MB para uploads (ajustar si la SD lo permite)
                        .layer(axum::extract::DefaultBodyLimit::max(100 * 1024 * 1024)),
                )
                // T10: TODO `/admin/*` es del admin del dispositivo. La guardia
                // de ámbito va en la cabeza del nest, así que cubre también las
                // secciones que se añadan después: un docente no hereda poderes
                // de admin por olvidarse de una capa.
                .layer(auth::AmbitoLayer::new(auth::Ambito::Administracion))
                .layer(auth::AuthLayer::new(state.db.clone())),
        )        // ── Wikipedia offline: rutas siempre presentes, handler según feature ──
        .merge(zim_routes)
        // ── PhET simulaciones (coming soon) ──
        .route("/phet/", get(|| async {
            axum::response::Html(r#"<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8"><title>PhET — EduConect Rural</title><style>body{font-family:system-ui,sans-serif;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0;background:#1a1a2e;color:#e0e0e0;}div{text-align:center;padding:2rem;}h1{color:#f4a261;}p{color:#aaa;}</style></head><body><div><h1>🧪 PhET Simulaciones</h1><p>Simulaciones interactivas offline próximamente</p><p style="font-size:0.8rem;">EduConect Rural — La Guajira 🌵</p></div></body></html>"#)
        }))
        .route("/phet", get(|| async { axum::response::Redirect::to("/phet/") }))
        .nest_service("/modulos", ServeDir::new(state.app_root.join("modulos")).append_index_html_on_directories(true))
        .route("/biblioteca/{*path}", get(servir_biblioteca))
        .nest_service("/videos", ServeDir::new(&state.paths.videos))
        .route("/api/videos", get(listar_videos))
        .route("/api/videos/thumbnail/{id}", get(servir_thumbnail))
        .route("/api/videos/descargar", post(handler_descargar_video))
        .route("/api/videos/convertir", post(handler_convertir_video))
        .route("/api/videos/generar-thumbnails", post(generar_thumbnails_lote))
        .route("/videos-page/", get(videos_pagina))
        .route("/videos-page", get(|| async { axum::response::Redirect::to("/videos-page/") }))
        // ── Static assets (CSS, JS) ──
        .nest_service("/static", ServeDir::new(state.app_root.join("static")))
        // ── PWA ──
        .route("/sw.js", get(handler_sw_js))
        .route("/manifest.json", get(handler_manifest))
        .route("/app-icon.svg", get(handler_app_icon))
        .fallback_service(ServeDir::new(&state.frontend_path).append_index_html_on_directories(true))
        .with_state(state)
}

// ── handlers API pública ──────────────────────────────────────────────

async fn listar_cursos(
    State(state): State<AppState>,
) -> Result<Json<Vec<Curso>>, (StatusCode, Json<ApiError>)> {
    state.db.listar_cursos().map(Json).map_err(map_db_error)
}
async fn obtener_curso(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Curso>, (StatusCode, Json<ApiError>)> {
    state.db.obtener_curso(id).map(Json).map_err(map_db_error)
}
async fn guardar_progreso(
    State(state): State<AppState>,
    Json(payload): Json<NuevoProgreso>,
) -> Result<(StatusCode, Json<Progreso>), (StatusCode, Json<ApiError>)> {
    state
        .db
        .guardar_progreso(&payload)
        .map(|p| (StatusCode::CREATED, Json(p)))
        .map_err(map_db_error)
}
async fn obtener_progreso_usuario(
    State(state): State<AppState>,
    Path(usuario): Path<String>,
) -> Result<Json<Vec<Progreso>>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .progreso_por_usuario(&usuario)
        .map(Json)
        .map_err(map_db_error)
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    limite: Option<i64>,
}

/// GET /api/buscar?q=... — búsqueda full-text
async fn buscar(
    State(state): State<AppState>,
    Query(params): Query<SearchQuery>,
) -> Result<Json<Vec<SearchResult>>, (StatusCode, Json<ApiError>)> {
    if params.q.trim().is_empty() {
        return Ok(Json(vec![]));
    }
    state
        .db
        .buscar(&params.q, params.limite.unwrap_or(10))
        .map(Json)
        .map_err(map_db_error)
}

/// GET /api/biblioteca — catálogo con disponibilidad real de archivos.
/// `source`: "bundled" (imagen) | "persistent" (/data) | "" (sin archivo).
/// `disponible`: false cuando el archivo no existe en ninguna zona — el
/// frontend no debe ofrecerlo. No se exponen rutas internas absolutas.
async fn listar_biblioteca(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let libros_db = state.db.listar_biblioteca().map_err(map_db_error)?;
    let mut libros: Vec<serde_json::Value> = Vec::with_capacity(libros_db.len());
    for libro in libros_db {
        let rel = libro
            .archivo_path
            .clone()
            .map(|p| p.replace("data/biblioteca/", ""))
            .unwrap_or_default();
        let en_persistente = !rel.is_empty() && state.paths.biblioteca.join(&rel).is_file();
        let en_bundled = !rel.is_empty() && state.paths.biblioteca_bundled.join(&rel).is_file();
        let (source, disponible) = if en_persistente {
            ("persistent", true)
        } else if en_bundled {
            ("bundled", true)
        } else {
            ("", false)
        };
        libros.push(serde_json::json!({
            "id": libro.id,
            "titulo": libro.titulo,
            "descripcion": libro.descripcion,
            "categoria": libro.categoria,
            "rango": libro.rango,
            "tipo": libro.tipo,
            "archivo_path": libro.archivo_path,
            "source": source,
            "disponible": disponible,
        }));
    }
    let total = libros.len();
    let disponibles = libros.iter().filter(|l| l["disponible"] == true).count();
    Ok(Json(serde_json::json!({
        "libros": libros,
        "total": total,
        "disponibles": disponibles,
    })))
}

/// GET /biblioteca/{*path} — sirve un PDF resolviendo DOS zonas:
/// `/data/biblioteca` (docente, prevalece) → `/app/default-content/biblioteca`
/// (incluida en la imagen). Soporta Range simple (`bytes=a-b` / `bytes=a-`),
/// que PDF.js usa para cargar páginas sin descargar el archivo completo.
async fn servir_biblioteca(
    State(state): State<AppState>,
    Path(path): Path<String>,
    headers: HeaderMap,
) -> Response {
    // Higiene de ruta: sin traversal ni rutas absolutas.
    if path.contains("..") || path.starts_with('/') || path.is_empty() {
        return (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "ruta inválida".to_string(),
        )
            .into_response();
    }
    let persistente = state.paths.biblioteca.join(&path);
    let bundled = state.paths.biblioteca_bundled.join(&path);
    let archivo = if persistente.is_file() {
        persistente
    } else if bundled.is_file() {
        bundled
    } else {
        return (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "archivo no encontrado".to_string(),
        )
            .into_response();
    };

    let datos = match std::fs::read(&archivo) {
        Ok(d) => d,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                "no se pudo leer".to_string(),
            )
                .into_response()
        }
    };
    let len = datos.len();
    let mime = if archivo.extension().map(|e| e == "pdf").unwrap_or(false) {
        "application/pdf"
    } else {
        "application/octet-stream"
    };

    // ── Range simple (bytes=start-end | bytes=start-) ──
    if let Some(range) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        if let Some(spec) = range.strip_prefix("bytes=") {
            let (start, end) = if let Some((a, b)) = spec.split_once('-') {
                let a: usize = a.trim().parse().unwrap_or(0);
                let b: Option<usize> = b.trim().parse().ok();
                match b {
                    Some(e) => (a, e.min(len.saturating_sub(1))),
                    None => (a, len.saturating_sub(1)),
                }
            } else {
                (0, len.saturating_sub(1))
            };
            if start < len && start <= end {
                let slice = &datos[start..=end];
                let cl = slice.len().to_string();
                let cr = format!("bytes {start}-{end}/{len}");
                return (
                    StatusCode::PARTIAL_CONTENT,
                    [
                        (header::CONTENT_TYPE, HeaderValue::from_str(mime).unwrap()),
                        (header::CONTENT_LENGTH, HeaderValue::from_str(&cl).unwrap()),
                        (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
                        (header::CONTENT_RANGE, HeaderValue::from_str(&cr).unwrap()),
                    ],
                    slice.to_vec(),
                )
                    .into_response();
            }
        }
    }

    let cl = len.to_string();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, HeaderValue::from_str(mime).unwrap()),
            (header::CONTENT_LENGTH, HeaderValue::from_str(&cl).unwrap()),
            (header::ACCEPT_RANGES, HeaderValue::from_static("bytes")),
        ],
        datos,
    )
        .into_response()
}

// ── Diccionario offline ─────────────────────────────────────────────

#[derive(Deserialize)]
struct DiccionarioQuery {
    q: Option<String>,
    limite: Option<i64>,
}

/// GET /api/diccionario/buscar?q=palabra — busca en el diccionario
async fn diccionario_buscar(
    State(state): State<AppState>,
    Query(params): Query<DiccionarioQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let q = params.q.unwrap_or_default();
    if q.trim().is_empty() {
        return Ok(Json(serde_json::json!({ "resultados": [] })));
    }
    let resultados = state
        .db
        .buscar_en_diccionario(&q, params.limite.unwrap_or(10))
        .map_err(map_db_error)?;
    Ok(Json(serde_json::json!({ "resultados": resultados })))
}

/// GET /api/diccionario/sugerir?q=pre — autocompletado
async fn diccionario_sugerir(
    State(state): State<AppState>,
    Query(params): Query<DiccionarioQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let q = params.q.unwrap_or_default();
    if q.trim().is_empty() {
        return Ok(Json(serde_json::json!({ "sugerencias": [] })));
    }
    let sugerencias = state
        .db
        .sugerir_palabras(&q, params.limite.unwrap_or(8))
        .map_err(map_db_error)?;
    Ok(Json(serde_json::json!({ "sugerencias": sugerencias })))
}

/// GET /api/diccionario/palabra-dia — palabra aleatoria del día
async fn diccionario_palabra_dia(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let palabra = state.db.palabra_del_dia().map_err(map_db_error)?;
    Ok(Json(palabra))
}

/// GET /diccionario/ — página HTML del diccionario offline
async fn diccionario_pagina() -> impl IntoResponse {
    let html = include_str!("../static/diccionario.html");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
}

// ── listar videos locales ─────────────────────────────────────────────

async fn listar_videos(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let videos_dir = state.paths.videos.clone();
    // std::fs::read_dir es bloqueante; lo movemos a un hilo para no saturar el reactor de Tokio
    let videos: Vec<serde_json::Value> = tokio::task::spawn_blocking(move || -> Result<Vec<serde_json::Value>, String> {
        let mut videos = Vec::new();
        let dir = videos_dir.as_path();
        if dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                        if matches!(ext.to_lowercase().as_str(), "mp4" | "webm" | "ogg" | "mov") {
                            let name = path.file_stem()
                                .and_then(|n| n.to_str())
                                .unwrap_or("video")
                                .replace(['_', '-'], " ");
                            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                            let thumb_path = format!("{}.thumb.jpg", path.display());
                            let thumbnail = std::path::Path::new(&thumb_path).exists()
                                .then(|| format!("/videos/{}.thumb.jpg", path.file_name().unwrap_or_default().to_string_lossy()));
                            let mut entry = serde_json::json!({
                                "id": name.clone(),
                                "title": name,
                                "file": path.file_name().unwrap_or_default().to_string_lossy(),
                                "url": format!("/videos/{}", path.file_name().unwrap_or_default().to_string_lossy()),
                                "size": size,
                                "type": ext.to_lowercase(),
                            });
                            if let Some(thumb_url) = thumbnail {
                                entry["thumbnail"] = serde_json::json!(thumb_url);
                                entry["thumbnail_api"] = serde_json::json!(format!("/api/videos/thumbnail/{}", name));
                            }
                            videos.push(entry);
                        }
                    }
                }
            }
        }
        Ok(videos)
    }).await.map_err(|e| err_500(&format!("Error: {e}")))?
      .map_err(|e| err_500(&e))?;
    Ok(Json(serde_json::json!({ "videos": videos })))
}

/// GET /api/videos/thumbnail/{id} — sirve la miniatura de un video por ID (nombre)
async fn servir_thumbnail(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, (StatusCode, Json<ApiError>)> {
    let id = id.replace(['"', '\''], "").replace("..", "");
    // Buscar archivo .thumb.jpg con ese nombre base en el directorio de videos
    let videos_dir = state.paths.videos.clone();
    if !videos_dir.is_dir() {
        return Err(err_404("No hay directorio de videos"));
    }
    let entries = std::fs::read_dir(videos_dir).map_err(|_| err_500("Error leyendo directorio"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        // Buscar coincidencia por nombre base (sin extensión) o nombre completo
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if (stem == id || file_name == id) && file_name.ends_with(".thumb.jpg") {
            let data = tokio::fs::read(&path)
                .await
                .map_err(|_| err_500("Error leyendo thumbnail"))?;
            return Ok((
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=86400"),
                ],
                data,
            ));
        }
        // También buscar coincidencia parcial: si el id forma parte del nombre
        if file_name.contains(&id) && file_name.ends_with(".thumb.jpg") {
            let data = tokio::fs::read(&path)
                .await
                .map_err(|_| err_500("Error leyendo thumbnail"))?;
            return Ok((
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "public, max-age=86400"),
                ],
                data,
            ));
        }
    }
    Err(err_404(&format!("Thumbnail no encontrado para: {id}")))
}

// ── videos page ────────────────────────────────────────────────────

/// GET /videos-page/ — página HTML de galería de videos offline
async fn videos_pagina() -> impl IntoResponse {
    let html = include_str!("../static/videos.html");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
}

// ── PWA handlers ────────────────────────────────────────────────────

/// GET /sw.js — Service Worker para caché offline
async fn handler_sw_js() -> impl IntoResponse {
    let js = include_str!("../static/sw.js");
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        Html(js),
    )
}

/// GET /manifest.json — PWA manifest
async fn handler_manifest() -> impl IntoResponse {
    let manifest = include_str!("../static/manifest.json");
    (
        StatusCode::OK,
        [(
            header::CONTENT_TYPE,
            "application/manifest+json; charset=utf-8",
        )],
        Html(manifest),
    )
}

/// GET /app-icon.svg — Icono SVG de la aplicación
async fn handler_app_icon() -> impl IntoResponse {
    let svg = include_str!("../static/app-icon.svg");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        Html(svg),
    )
}

// ── TTS offline (espeak-ng nativo, sin Python) ──────────────────────

#[derive(Deserialize)]
struct TtsQuery {
    text: String,
    rate: Option<i64>,
}

/// GET /api/tts?text=hola&rate=150 — genera audio WAV con espeak-ng
async fn handler_tts(Query(params): Query<TtsQuery>) -> Response {
    if params.text.trim().is_empty() {
        return err_422("El parámetro 'text' no puede estar vacío").into_response();
    }

    let rate = params.rate.unwrap_or(150).clamp(80, 350);
    let text = params.text.trim().to_string();

    // spawn_blocking porque espeak-ng es síncrono
    match tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let child = std::process::Command::new("espeak-ng")
            .arg("-v")
            .arg("es-es+mbrola-3")
            .arg("-s")
            .arg(rate.to_string())
            .arg("-p")
            .arg("40")
            .arg("-w")
            .arg("/dev/stdout")
            .arg("--")
            .arg(&text)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("Error al ejecutar espeak-ng: {e}"))?;

        let output = child
            .wait_with_output()
            .map_err(|e| format!("Error al leer espeak-ng: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("espeak-ng falló: {stderr}"));
        }

        Ok(output.stdout)
    })
    .await
    {
        Ok(Ok(audio_data)) => {
            if audio_data.is_empty() {
                return err_500("espeak-ng no generó audio").into_response();
            }
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "audio/wav"),
                    (header::CACHE_CONTROL, "public, max-age=86400"),
                    (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                ],
                audio_data,
            )
                .into_response()
        }
        Ok(Err(e)) => err_500(&e).into_response(),
        Err(e) => err_500(&format!("Error interno: {e}")).into_response(),
    }
}

// ── profesor handlers ──────────────────────────────────────────────

async fn profesor_pagina() -> impl IntoResponse {
    let html = include_str!("../static/profesor.html");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
}

async fn profesor_quizzes_pagina() -> impl IntoResponse {
    let html = include_str!("../static/profesor-quizzes.html");
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
}

async fn quiz_estudiante_listar(
    State(state): State<AppState>,
) -> Result<Json<Vec<QuizResumen>>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .listar_quizzes_estudiante()
        .map(Json)
        .map_err(map_db_error)
}

async fn quiz_estudiante_obtener(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<QuizPublico>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .obtener_quiz_estudiante(id)
        .map(|q| Json(q.para_estudiante()))
        .map_err(map_db_error)
}

/// Respuesta de `POST /api/quizzes/{id}/responder` (S13).
///
/// Aditiva sobre `ResultadoQuiz`: `correctas`, `total`, `porcentaje` y `detalle`
/// se aplanan igual que antes (el frontend no cambia de forma) y se añade la
/// identidad del intento guardado.
#[derive(Debug, serde::Serialize)]
struct RespuestaIntentoQuiz {
    #[serde(flatten)]
    resultado: ResultadoQuiz,
    /// Fila de `intentos`. `None` cuando no se guardó nada.
    intento_id: Option<i64>,
    /// Secuencia del intento para (actividad, alumno). `None` si no se guardó.
    numero: Option<i64>,
    persistido: bool,
    /// Por qué no se guardó, cuando `persistido` es `false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    motivo: Option<String>,
}

/// Entrega del alumno: el `EntregaQuiz` de siempre más la clave opcional.
///
/// `clave_idempotencia` es opcional; si no llega, la capa de datos compone una
/// estable. Es la que evita que un envío repetido (o reintentado sin red) cree
/// un segundo intento (S13).
#[derive(Debug, serde::Deserialize)]
struct EntregaConClave {
    respuestas: Vec<serde_json::Value>,
    #[serde(default)]
    clave_idempotencia: Option<String>,
}

/// Motivo cuando el token no tiene fila en `usuarios` (admin del dispositivo).
const SIN_CUENTA_DE_ALUMNO: &str =
    "Esta sesión no es de un estudiante: el intento se calificó pero no se guardó";

/// Techo de respuestas por intento (S15, R1-001).
///
/// El número y el contenido de `respuestas` los elige el cliente, así que un
/// alumno autenticado podría crecer la base a voluntad. Ojo: **no** se compara
/// con la cantidad de preguntas del cuestionario; una entrega más corta sigue
/// calificando las preguntas faltantes como incorrectas.
const MAX_RESPUESTAS: usize = 200;

/// Techo de bytes UTF-8 del JSON serializado de `respuestas` (S15, R1-001).
///
/// Es el techo de lo que llega a la base, no del cuerpo HTTP: axum ya limita
/// la petición (2 MB por defecto).
const MAX_BYTES_RESPUESTAS: usize = 16 * 1024;

fn respuesta_sin_persistir(resultado: ResultadoQuiz, motivo: &str) -> RespuestaIntentoQuiz {
    RespuestaIntentoQuiz {
        resultado,
        intento_id: None,
        numero: None,
        persistido: false,
        motivo: Some(motivo.to_string()),
    }
}

/// Resultado de un intento ya guardado, reconstruido desde la fila.
///
/// El puntaje sale de la fila guardada, que es inmutable: si el docente editó el
/// cuestionario entre el envío original y un reenvío, el alumno sigue viendo el
/// porcentaje y el número de correctas que quedaron registrados, no una
/// recalificación contra el cuestionario actual (R1-001).
///
/// `detalle` (los colores por pregunta) se recalcula como mejor esfuerzo, porque
/// la tabla no guarda el detalle por pregunta. Si el cuestionario cambió, el
/// color puede no coincidir con el puntaje; el puntaje es el dato confiable.
fn resultado_del_intento(
    quiz: &Quiz,
    guardado: &db::IntentoGuardado,
    calculado: ResultadoQuiz,
) -> ResultadoQuiz {
    let detalle = match serde_json::from_str::<Vec<serde_json::Value>>(&guardado.respuestas) {
        Ok(respuestas) => quiz.calificar(&EntregaQuiz { respuestas }).detalle,
        Err(_) => calculado.detalle,
    };
    ResultadoQuiz {
        correctas: guardado.correctas.max(0) as usize,
        total: guardado.total.max(0) as usize,
        porcentaje: guardado.porcentaje.round().clamp(0.0, 100.0) as u32,
        detalle,
    }
}

fn resultado_segun_visibilidad(quiz: &Quiz, resultado: ResultadoQuiz) -> ResultadoQuiz {
    // S18: si el docente no habilitó «mostrar respuestas correctas», el servidor
    // no manda `detalle`. Ocultarlo en el navegador no sirve: el arreglo viaja
    // en el cuerpo y se lee desde la consola. El puntaje sí se manda siempre.
    if quiz.mostrar_respuestas {
        return resultado;
    }
    ResultadoQuiz {
        detalle: Vec::new(),
        ..resultado
    }
}

async fn quiz_estudiante_responder(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(entrega): Json<EntregaConClave>,
) -> Result<Json<RespuestaIntentoQuiz>, (StatusCode, Json<ApiError>)> {
    let quiz = state.db.obtener_quiz_estudiante(id).map_err(map_db_error)?;
    let respuestas = EntregaQuiz {
        respuestas: entrega.respuestas,
    };
    // Calificar no cambia: es el mismo `Quiz::calificar` de siempre.
    let resultado = quiz.calificar(&respuestas);

    // El admin del dispositivo no vive en `usuarios`: califica (prueba de humo)
    // pero no se le atribuye un intento a nadie. Por eso tampoco le aplica el
    // techo de intentos: no persiste, no gasta nada.
    //
    // A5: `Ambito::ResponderActividad` ya dejó pasar sólo a un estudiante o al
    // admin del dispositivo, así que aquí no se vuelve a preguntar el rol: `id`
    // es la fila del alumno (`Some`) o no hay fila (`None`, admin).
    let Some(usuario_id) = user.id else {
        return Ok(Json(respuesta_sin_persistir(
            resultado_segun_visibilidad(&quiz, resultado),
            SIN_CUENTA_DE_ALUMNO,
        )));
    };

    // `intentos.total` exige `> 0`: un cuestionario sin preguntas se califica
    // pero no produce un intento guardable.
    if resultado.total == 0 {
        return Ok(Json(respuesta_sin_persistir(
            resultado_segun_visibilidad(&quiz, resultado),
            "El cuestionario no tiene preguntas: no hay intento que guardar",
        )));
    }

    // S17: el techo de intentos y el reenvío idempotente los decide
    // `guardar_intento` dentro de su transacción `IMMEDIATE`, que es la única
    // que serializa a los escritores. Comprobarlo aquí, antes de abrirla, dejaba
    // pasar dos envíos simultáneos del mismo alumno y guardaba dos filas.

    // S15 (R1-001): el techo de tamaño se comprueba antes de tocar la tabla. La
    // entrega ya se calificó arriba y el rechazo no reescribe el resultado.
    if respuestas.respuestas.len() > MAX_RESPUESTAS {
        return Err(error_response(
            StatusCode::BAD_REQUEST,
            format!(
                "La entrega trae {} respuestas; el máximo permitido es {MAX_RESPUESTAS}",
                respuestas.respuestas.len()
            ),
        ));
    }

    let respuestas_json = serde_json::to_string(&respuestas.respuestas)
        .map_err(|e| err_500(&format!("No se pudieron guardar las respuestas: {e}")))?;

    // `String::len` es el largo en bytes UTF-8, que es lo que se guarda.
    if respuestas_json.len() > MAX_BYTES_RESPUESTAS {
        return Err(error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "La entrega ocupa {} bytes; el máximo permitido es {MAX_BYTES_RESPUESTAS}",
                respuestas_json.len()
            ),
        ));
    }

    let guardado = state
        .db
        .guardar_intento(&NuevoIntento {
            quiz_id: id,
            usuario_id,
            clave_idempotencia: entrega.clave_idempotencia.as_deref(),
            respuestas_json: &respuestas_json,
            porcentaje: f64::from(resultado.porcentaje),
            correctas: resultado.correctas as i64,
            total: resultado.total as i64,
            // El docente decide el techo por quiz (S17): `None` = los que quiera.
            limite: quiz.intentos_permitidos,
        })
        .map_err(map_db_error)?;

    let resultado = if guardado.reenviado {
        resultado_del_intento(&quiz, &guardado, resultado)
    } else {
        resultado
    };

    Ok(Json(RespuestaIntentoQuiz {
        resultado: resultado_segun_visibilidad(&quiz, resultado),
        intento_id: Some(guardado.id),
        numero: Some(guardado.numero),
        persistido: true,
        motivo: None,
    }))
}

#[derive(Deserialize)]
struct ConsultaHistorial {
    antes_de: Option<i64>,
}

async fn historial_estudiante(
    user: models::AuthUser,
    State(state): State<AppState>,
    Query(consulta): Query<ConsultaHistorial>,
) -> Result<impl IntoResponse, (StatusCode, Json<ApiError>)> {
    let Some(id) = user
        .id
        .filter(|_| user.rol.as_deref() == Some("estudiante"))
    else {
        return Err(error_response(
            StatusCode::FORBIDDEN,
            "Historial exclusivo del estudiante",
        ));
    };
    let mut filas = state
        .db
        .historial_estudiante(id, consulta.antes_de.unwrap_or(i64::MAX))
        .map_err(|e| {
            tracing::error!("Error leyendo historial: {e}");
            err_500("No se pudo leer el historial")
        })?;
    let hay_mas = filas.len() > 50;
    filas.truncate(50);
    let siguiente = if hay_mas {
        filas.last().and_then(|f| f["id"].as_i64())
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"intentos": filas, "siguiente": siguiente})),
    ))
}

async fn quiz_listar(
    user: models::AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<QuizResumen>>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .listar_quizzes(&user.usuario, user.rol.as_deref())
        .map(Json)
        .map_err(map_db_error)
}
async fn quiz_obtener(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<Quiz>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .obtener_quiz(id, &user.usuario, user.rol.as_deref())
        .map(Json)
        .map_err(map_db_error)
}
async fn quiz_crear(
    user: models::AuthUser,
    State(state): State<AppState>,
    Json(p): Json<QuizPayload>,
) -> Result<(StatusCode, Json<Quiz>), (StatusCode, Json<ApiError>)> {
    state
        .db
        .crear_quiz(&user.usuario, user.rol.as_deref(), &p)
        .map(|q| (StatusCode::CREATED, Json(q)))
        .map_err(map_db_error)
}
async fn quiz_importar(
    user: models::AuthUser,
    State(state): State<AppState>,
    Json(p): Json<QuizPayload>,
) -> Result<(StatusCode, Json<Quiz>), (StatusCode, Json<ApiError>)> {
    quiz_crear(user, State(state), Json(p)).await
}
async fn quiz_actualizar(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(p): Json<QuizPayload>,
) -> Result<Json<Quiz>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .actualizar_quiz(id, &user.usuario, user.rol.as_deref(), &p)
        .map(Json)
        .map_err(map_db_error)
}
async fn quiz_eliminar(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .eliminar_quiz(id, &user.usuario, user.rol.as_deref())
        .map(|_| Json(serde_json::json!({"ok":true})))
        .map_err(map_db_error)
}
async fn quiz_publicar(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(p): Json<PublicacionQuiz>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .publicar_quiz(id, &user.usuario, user.rol.as_deref(), p.publicado)
        .map(|_| Json(serde_json::json!({"ok": true, "publicado": p.publicado})))
        .map_err(map_db_error)
}
async fn quiz_duplicar(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<(StatusCode, Json<Quiz>), (StatusCode, Json<ApiError>)> {
    state
        .db
        .duplicar_quiz(id, &user.usuario, user.rol.as_deref())
        .map(|q| (StatusCode::CREATED, Json(q)))
        .map_err(map_db_error)
}

async fn profesor_participantes_quiz(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    // Propiedad del dato: `quizzes.propietario` es texto y los cuestionarios
    // legados lo llevan en `"admin"`. Se consulta aparte de `obtener_quiz` para
    // poder distinguir un 403 (quiz de otro docente) de un 404 (quiz
    // inexistente).
    //
    // A6: el texto no decide por sí solo. `propietario_reclamable` traduce la
    // sesión al propietario que puede reclamar, y una cuenta educativa llamada
    // `admin` no reclama el texto `"admin"`: ese cuestionario es del admin del
    // dispositivo y un nombre no lo hereda.
    let propietario = state
        .db
        .propietario_de_quiz(id)
        .map_err(map_db_error)?
        .ok_or_else(|| error_response(StatusCode::NOT_FOUND, "Cuestionario no encontrado"))?;

    // A5: el rol lo decidió `Ambito::BancoDeQuizzes` (admin o docente); aquí sólo
    // queda la propiedad de **este** cuestionario, que no es una regla de rol.
    // El admin del dispositivo no tiene fila en `usuarios` ni cuestionarios
    // propios: ve la nómina de cualquiera, como antes.
    let es_admin = user.rol.is_none();

    let reclama = db::propietario_reclamable(&user.usuario, user.rol.as_deref())
        == Some(propietario.as_str());
    if !es_admin && !reclama {
        return Err(error_response(
            StatusCode::FORBIDDEN,
            "Este cuestionario pertenece a otro docente",
        ));
    }

    let participantes = state
        .db
        .listar_participantes_por_quiz(id)
        .map_err(map_db_error)?;

    Ok(Json(serde_json::json!({
        "quiz_id": id,
        "total": participantes.len(),
        "participantes": participantes,
    })))
}

async fn profesor_listar_estudiantes(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let estudiantes = state.db.listar_estudiantes().map_err(map_db_error)?;
    Ok(Json(serde_json::json!({ "estudiantes": estudiantes })))
}

async fn profesor_progreso_completo(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let progreso = state.db.progreso_completo().map_err(map_db_error)?;
    Ok(Json(serde_json::json!({ "progreso": progreso })))
}

async fn profesor_progreso_estudiante(
    State(state): State<AppState>,
    Path(usuario): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let progreso = state
        .db
        .progreso_estudiante(&usuario)
        .map_err(map_db_error)?;
    Ok(Json(
        serde_json::json!({ "usuario": usuario, "progreso": progreso }),
    ))
}

async fn profesor_reporte(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let stats = state.db.estadisticas_docente().map_err(map_db_error)?;
    Ok(Json(stats))
}

async fn profesor_exportar_csv(
    State(state): State<AppState>,
) -> Result<impl IntoResponse, (StatusCode, Json<ApiError>)> {
    let csv = state.db.exportar_csv().map_err(map_db_error)?;
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"progreso-educonect.csv\"",
            ),
        ],
        csv,
    ))
}

// ── descargar video con yt-dlp ──────────────────────────────────────

#[derive(Deserialize)]
struct DescargarPayload {
    url: String,
    quality: Option<String>,
}

/// POST /api/videos/descargar — descarga un video de YouTube con yt-dlp
async fn handler_descargar_video(
    State(state): State<AppState>,
    Json(payload): Json<DescargarPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    if payload.url.trim().is_empty() {
        return Err(err_422("La URL no puede estar vacía"));
    }
    let quality = payload.quality.unwrap_or_else(|| "720".into());
    let format_arg = match quality.as_str() {
        "best" => "bestvideo[ext=mp4]+bestaudio[ext=m4a]/best[ext=mp4]/best",
        "480" => {
            "bestvideo[height<=480][ext=mp4]+bestaudio[ext=m4a]/best[height<=480][ext=mp4]/best"
        }
        "720" => {
            "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/best[height<=720][ext=mp4]/best"
        }
        _ => "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/best[height<=720][ext=mp4]/best",
    };
    let videos_dir = state.paths.videos.clone();
    tokio::fs::create_dir_all(&videos_dir)
        .await
        .map_err(|e| err_500(&e.to_string()))?;
    let output = tokio::task::spawn_blocking(move || -> Result<String, String> {
        let result = std::process::Command::new("yt-dlp")
            .arg("--output")
            .arg(format!("{}/%(title)s.%(ext)s", videos_dir.display()))
            .arg("--format")
            .arg(format_arg)
            .arg("--restrict-filenames")
            .arg("--no-playlist")
            .arg("--embed-metadata")
            .arg("--embed-thumbnail")
            .arg("--merge-output-format")
            .arg("mp4")
            .arg("--no-warnings")
            .arg("--print")
            .arg("filename")
            .arg(&payload.url)
            .output()
            .map_err(|e| format!("Error ejecutando yt-dlp: {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "yt-dlp falló: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        let filename = String::from_utf8_lossy(&result.stdout).trim().to_string();
        if filename.is_empty() {
            return Err("yt-dlp no devolvió nombre de archivo".into());
        }
        Ok(filename)
    })
    .await
    .map_err(|e| err_500(&format!("Error: {e}")))?
    .map_err(|e| err_500(&e))?;
    let file_stem = std::path::Path::new(&output)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video")
        .to_string();
    let file_path = std::path::Path::new(&output);
    let metadata = tokio::fs::metadata(&file_path).await.ok();
    let size = metadata.map(|m| m.len()).unwrap_or(0);
    tracing::info!("🎬 Video descargado: {} ({} bytes)", output, size);
    // Generar thumbnail automáticamente después de la descarga
    let thumbnail = generar_thumbnail(&output);
    let thumb_url: Option<String> = thumbnail.as_ref().map(|t| {
        let p = std::path::Path::new(t);
        format!(
            "/videos/{}",
            p.file_name().unwrap_or_default().to_string_lossy()
        )
    });
    let mut resp = serde_json::json!({
        "ok": true, "file": output, "title": file_stem.replace(['_', '-'], " "),
        "size": size, "url": format!("/videos/{}", file_path.file_name().unwrap_or_default().to_string_lossy())
    });
    if let Some(ref t) = thumb_url {
        resp["thumbnail"] = serde_json::json!(t);
    }
    Ok(Json(resp))
}

// ── convertir / optimizar video ────────────────────────────────────

#[derive(Deserialize)]
struct ConvertirPayload {
    filename: String,
}

/// POST /api/videos/convertir — transcodifica un video a H.264 optimizado
async fn handler_convertir_video(
    State(state): State<AppState>,
    Json(payload): Json<ConvertirPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let videos_dir = &state.paths.videos;
    let input_path = videos_dir.join(&payload.filename);
    if !input_path.exists() {
        return Err(err_404(&format!(
            "Archivo no encontrado: {}",
            payload.filename
        )));
    }
    let output_name = format!(
        "{}_opt.mp4",
        input_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video")
    );
    let output_path = videos_dir.join(&output_name);
    let input = input_path.to_string_lossy().to_string();
    let output = output_path.to_string_lossy().to_string();
    let encoder = state.h264_encoder;
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let result = std::process::Command::new("ffmpeg")
            .args([
                "-i",
                &input,
                "-c:v",
                encoder,
                "-preset",
                "medium",
                "-crf",
                "20",
                "-c:a",
                "aac",
                "-b:a",
                "64k",
                "-ac",
                "1",
                "-vf",
                "scale='min(1280,iw)':'min(720,ih)':force_original_aspect_ratio=decrease",
                "-movflags",
                "+faststart",
                "-threads",
                "2",
                "-y",
                &output,
            ])
            .output()
            .map_err(|e| format!("ffmpeg falló: {e}"))?;
        if !result.status.success() {
            return Err(format!(
                "ffmpeg: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(())
    })
    .await
    .map_err(|e| err_500(&format!("Error: {e}")))?
    .map_err(|e| err_500(&e))?;
    // Generar thumbnail para el video convertido
    let thumbnail = generar_thumbnail(&output_path.to_string_lossy());
    let thumb_url: Option<String> = thumbnail.as_ref().map(|t| {
        let p = std::path::Path::new(t);
        format!(
            "/videos/{}",
            p.file_name().unwrap_or_default().to_string_lossy()
        )
    });
    let size = tokio::fs::metadata(&output_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let mut resp = serde_json::json!({
        "ok": true, "file": output_name, "size": size,
        "encoder": encoder, "url": format!("/videos/{}", output_name)
    });
    if let Some(ref t) = thumb_url {
        resp["thumbnail"] = serde_json::json!(t);
    }
    Ok(Json(resp))
}

// ── generar thumbnails en lote ──────────────────────────────────────

/// POST /api/videos/generar-thumbnails — genera thumbnails para todos los videos que no tengan uno
async fn generar_thumbnails_lote(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let videos_dir = state.paths.videos.clone();
    let resultado = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, String> {
        let dir = videos_dir.as_path();
        if !dir.is_dir() {
            return Ok(serde_json::json!({"generados": 0, "total": 0, "errores": []}));
        }
        let mut total = 0u64;
        let mut generados = 0u64;
        let mut errores: Vec<String> = Vec::new();
        let entries =
            std::fs::read_dir(dir).map_err(|e| format!("Error leyendo directorio: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("Error en entrada: {e}"))?;
            let path = entry.path();
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if matches!(ext.to_lowercase().as_str(), "mp4" | "webm" | "ogg" | "mov") {
                    let video_path = path.to_string_lossy().to_string();
                    let thumb_path_str = format!("{video_path}.thumb.jpg");
                    if !std::path::Path::new(&thumb_path_str).exists() {
                        total += 1;
                        match generar_thumbnail(&video_path) {
                            Some(_) => {
                                generados += 1;
                            }
                            None => {
                                errores.push(video_path.clone());
                            }
                        }
                    }
                }
            }
        }
        Ok(serde_json::json!({
            "generados": generados,
            "total": total,
            "errores": errores
        }))
    })
    .await
    .map_err(|e| err_500(&format!("Error: {e}")))?;
    Ok(Json(resultado.map_err(|e| err_500(&e))?))
}

// ── handlers de cuentas (S1-S3) ───────────────────────────────────────

/// POST /api/usuarios — auto-registro del estudiante (S3).
///
/// El rol lo fija la ruta, nunca el cuerpo: `estudiante` y `creado_por = NULL`
/// (se registró solo). Un docente crea estudiantes por la ruta del profesor.
///
/// A7.3 — limitador propio por IP: `MAX_REGISTROS_POR_IP` altas por ventana.
/// Es un eje **separado** de los dos de `/api/login` y del de `/admin/login`:
/// el aula que se registra no gasta cupo de login, ni al revés. Cada alta
/// consume cupo aunque la validación después la rechace —igual que un intento
/// fallido de login—, y el 429 llega antes de tocar la base, así que el alta
/// denegada no crea ninguna fila.
async fn registrar_estudiante(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(payload): Json<NuevoUsuario>,
) -> Result<(StatusCode, Json<Usuario>), (StatusCode, Json<ApiError>)> {
    let ip = addr.ip().to_string();
    if !state.registro_limiter_ip.check(&ip).await {
        tracing::warn!(
            "Rate limit de auto-registro excedido para IP {} en /api/usuarios",
            ip
        );
        return Err(err_429(MSG_DEMASIADOS_INTENTOS));
    }

    state
        .db
        .crear_usuario(&payload, Rol::Estudiante, None)
        .map(|u| (StatusCode::CREATED, Json(u)))
        .map_err(map_db_error)
}

/// Motivo del 400 en las rutas de `/api/usuarios/me*` cuando la sesión es la del
/// admin del dispositivo: no tiene fila en `usuarios`, así que no hay perfil que
/// leer ni editar.
///
/// **No** es un 401 a propósito: el panel docente interpreta 401 como sesión
/// vencida y expulsa al usuario. La sesión es válida; lo que no existe es el
/// perfil de cuenta, y eso es un 400 con su motivo.
const MSG_SIN_PERFIL_PROPIO: &str =
    "Esta sesión es del administrador del dispositivo y no tiene perfil editable";

/// Guardia de las tres rutas de `/api/usuarios/me*`: exige que la sesión tenga
/// fila en `usuarios`.
///
/// No consulta la base: `AuthLayer` ya resolvió la cuenta en esta petición (A3) y
/// el único caso sin fila es el admin del dispositivo.
fn exigir_perfil(user: &models::AuthUser) -> Result<(), (StatusCode, Json<ApiError>)> {
    match user.id {
        Some(_) => Ok(()),
        None => Err(error_response(
            StatusCode::BAD_REQUEST,
            MSG_SIN_PERFIL_PROPIO,
        )),
    }
}

/// GET /api/usuarios/me — el perfil propio, para que el formulario arranque con
/// los valores vigentes de `grado` e `idioma` (S8). Incluye la marca de
/// emergencia (S12) y nunca el hash.
async fn usuario_perfil(
    user: models::AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    exigir_perfil(&user)?;
    let perfil = state
        .db
        .perfil_propio(&user.usuario)
        .map_err(map_db_error)?
        .ok_or_else(|| error_response(StatusCode::BAD_REQUEST, MSG_SIN_PERFIL_PROPIO))?;
    Ok(Json(serde_json::json!({ "usuario": perfil })))
}

/// PUT /api/usuarios/me — el perfil propio (S8, S9).
///
/// Cualquier cuenta autenticada. `nombre` lo edita todo el mundo; `grado` e
/// `idioma` son del alumno, y en un docente son 422. `usuario` nunca se edita:
/// si viaja en el cuerpo se descarta sin error (cambiarlo es cambiar de
/// persona, y los intentos pasados dejarían de corresponder a quien los hizo).
///
/// El token del admin del dispositivo también pasa la guardia de sesión, pero no
/// tiene fila en `usuarios`: recibe 400 (`MSG_SIN_PERFIL_PROPIO`), no un 401.
async fn usuario_actualizar_perfil(
    user: models::AuthUser,
    State(state): State<AppState>,
    Json(cambios): Json<ActualizarPerfil>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    exigir_perfil(&user)?;
    let usuario = state
        .db
        .actualizar_perfil(&user.usuario, &cambios)
        .map_err(map_db_error)?;
    Ok(Json(serde_json::json!({ "usuario": usuario })))
}

/// Mensaje del cambio de contraseña propio cuando `actual` no coincide.
const MSG_CONTRASENA_ACTUAL_INCORRECTA: &str = "La contraseña actual no es correcta";

/// PUT /api/usuarios/me/credencial — cambio de contraseña propio (S10).
///
/// Exige la actual: sin eso, una sesión abierta en una tablet compartida alcanza
/// para apropiarse de la cuenta. Una actual incorrecta es 401 y **no** cuenta
/// como intento de login: esta ruta no toca los limitadores de `/api/login`.
async fn usuario_cambiar_credencial(
    user: models::AuthUser,
    State(state): State<AppState>,
    Json(payload): Json<CambiarCredencial>,
) -> Result<StatusCode, (StatusCode, Json<ApiError>)> {
    exigir_perfil(&user)?;
    match state
        .db
        .cambiar_credencial_propia(&user.usuario, &payload.actual, &payload.nueva)
    {
        Ok(db::CambioCredencial::Hecho) => Ok(StatusCode::NO_CONTENT),
        Ok(db::CambioCredencial::ActualIncorrecta) => Err(error_response(
            StatusCode::UNAUTHORIZED,
            MSG_CONTRASENA_ACTUAL_INCORRECTA,
        )),
        Err(e) => Err(map_db_error(e)),
    }
}

/// POST /api/login — autentica a un docente o estudiante contra `usuarios` (S3).
///
/// Emite un JWT con `sub = usuario` y `rol`. El token del admin del dispositivo
/// sale de `/admin/login`, que no cambia.
///
/// T18/S16 — dos ejes independientes, porque en este producto una IP es un
/// **dispositivo**, no una persona:
/// - **cuenta** (`usuario` normalizado): `MAX_INTENTOS_CUENTA` por ventana. Un
///   alumno que se equivoca bloquea su propia cuenta un minuto, nunca el
///   dispositivo de la clase.
/// - **dispositivo** (IP): `MAX_INTENTOS_DISPOSITIVO` por ventana, más alto para
///   que un aula que comparte una tablet pueda entrar completa.
///
/// Un `usuario` vacío no tiene cuenta a la que descontarle cupo: solo gasta
/// presupuesto del dispositivo. Cualquiera de los dos ejes que deniegue devuelve
/// el mismo 429 con `MSG_DEMASIADOS_INTENTOS`.
async fn login_usuario(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(payload): Json<LoginPayload>,
) -> Result<Json<LoginResponse>, (StatusCode, Json<ApiError>)> {
    let ip = addr.ip().to_string();
    // La misma normalización que `Database::autenticar_usuario` (trim +
    // minúsculas): la clave del eje cuenta es la cuenta, no la grafía del intento.
    let cuenta = payload.usuario.trim().to_lowercase();

    // Eje 1 — la cuenta (S16). Sin `usuario` no hay cuenta que bloquear.
    if !cuenta.is_empty() && !state.login_limiter_cuenta.check(&cuenta).await {
        tracing::warn!("Rate limit de cuenta excedido en /api/login");
        return Err(err_429(MSG_DEMASIADOS_INTENTOS));
    }

    // Eje 2 — el dispositivo (S16).
    if !state.login_limiter_dispositivo.check(&ip).await {
        tracing::warn!(
            "Rate limit de dispositivo excedido para IP {} en /api/login",
            ip
        );
        return Err(err_429(MSG_DEMASIADOS_INTENTOS));
    }

    let cuenta = state
        .db
        .autenticar_usuario(&payload.usuario, &payload.password)
        .map_err(|e| match e {
            // Credencial inválida o cuenta inactiva: 401. El mensaje ya no
            // distingue usuario de contraseña (lo garantiza la capa de datos).
            DbError::Validacion(msg) => error_response(StatusCode::UNAUTHORIZED, msg),
            otro => map_db_error(otro),
        })?;

    let token = auth::create_token_con_rol(
        &cuenta.usuario.usuario,
        Some(cuenta.usuario.rol.as_str()),
        // A4: la versión de la fila viaja en el token; cambiarla invalida las
        // sesiones anteriores de esta cuenta.
        Some(cuenta.credencial_version),
        &state.db.jwt_secret,
    )
    .map_err(|e| err_500(&format!("Error al generar token: {e}")))?;

    Ok(Json(LoginResponse {
        token,
        usuario: cuenta.usuario.usuario,
        expira_en: (Utc::now() + chrono::Duration::hours(24)).timestamp(),
        rol: cuenta.usuario.rol.as_str().to_string(),
        nombre: cuenta.usuario.nombre,
        // S12: mientras la clave vigente la puso un tercero, la pantalla tiene
        // que pedir el cambio. El cambio propio apaga la marca.
        debe_cambiar_password: cuenta.debe_cambiar_password,
    }))
}

/// POST /admin/usuarios — el admin del dispositivo crea un docente (S1).
///
/// El rol es siempre `docente`: no se toma del cuerpo, así el admin no crea
/// estudiantes ni admins por esta vía.
async fn admin_crear_docente(
    user: models::AuthUser,
    State(state): State<AppState>,
    Json(payload): Json<NuevoUsuario>,
) -> Result<(StatusCode, Json<Usuario>), (StatusCode, Json<ApiError>)> {
    // `creado_por` solo si la sesión tiene fila en `usuarios`; el token del admin
    // del dispositivo no la tiene y queda NULL (no se inventa un id).
    let creado_por = user.id;
    state
        .db
        .crear_usuario_con_clave_de_tercero(&payload, Rol::Docente, creado_por)
        .map(|u| (StatusCode::CREATED, Json(u)))
        .map_err(map_db_error)
}

/// GET /admin/usuarios — los docentes del dispositivo (S1).
async fn admin_listar_docentes(
    _user: models::AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let docentes = state
        .db
        .listar_usuarios_por_rol(Rol::Docente)
        .map_err(map_db_error)?;
    Ok(Json(serde_json::json!({ "usuarios": docentes })))
}

/// PUT /admin/usuarios/{id}/credencial — el admin reasigna una contraseña
/// olvidada (S10).
///
/// La cuenta queda marcada (`credencial_emergencia = 1`): el admin conoce la
/// clave nueva, así que el dueño tiene que cambiarla al entrar (S12). El actor
/// se resuelve por la fila del token; el admin del dispositivo no tiene fila y
/// queda NULL, igual que `creado_por` (no se inventa un id).
async fn admin_reasignar_credencial(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(payload): Json<NuevaCredencial>,
) -> Result<StatusCode, (StatusCode, Json<ApiError>)> {
    let actor = user.id;
    state
        .db
        .reasignar_credencial(id, &payload.nueva, actor)
        .map_err(map_db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/profesor/usuarios — el docente crea un estudiante (S2).
///
/// Es la **excepción**: el niño que no puede registrarse por sus propios
/// medios. El rol es siempre `estudiante` y la contraseña la elige el docente
/// si el niño no puede (S3). `creado_por` es la fila del docente autenticado si
/// existe; si no (token de admin), NULL.
async fn profesor_crear_estudiante(
    user: models::AuthUser,
    State(state): State<AppState>,
    Json(payload): Json<NuevoUsuario>,
) -> Result<(StatusCode, Json<Usuario>), (StatusCode, Json<ApiError>)> {
    let creado_por = user.id;
    state
        .db
        .crear_usuario_con_clave_de_tercero(&payload, Rol::Estudiante, creado_por)
        .map(|u| (StatusCode::CREATED, Json(u)))
        .map_err(map_db_error)
}

/// Filtro de `GET /api/profesor/usuarios`: ausente, vacío o de espacios = todos.
#[derive(Debug, Deserialize)]
struct FiltroUsuarios {
    #[serde(default)]
    q: Option<String>,
}

/// GET /api/profesor/usuarios?q= — nómina de estudiantes del nodo (S11).
///
/// Sólo estudiantes (S4: un alumno es alumno de todos los docentes, así que la
/// lista no se filtra por docente). `q` busca una subcadena sin distinguir
/// mayúsculas en `usuario` o en `nombre`. Nunca devuelve el hash.
///
/// El rol lo decidió `Ambito::PerfilDocente` (A5); el handler sólo lee.
async fn profesor_listar_usuarios_estudiantes(
    _user: models::AuthUser,
    State(state): State<AppState>,
    Query(filtro): Query<FiltroUsuarios>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let estudiantes = state
        .db
        .buscar_estudiantes(filtro.q.as_deref())
        .map_err(map_db_error)?;
    Ok(Json(serde_json::json!({
        "total": estudiantes.len(),
        "estudiantes": estudiantes,
    })))
}

/// POST /api/profesor/usuarios/{id}/credencial-emergencia — S11.
///
/// Sólo un POST: escribe la clave, enciende la marca de emergencia y audita al
/// docente. Devuelve 204 **sin cuerpo**: no crea sesión para el alumno ni emite
/// token. El alumno entra por su cuenta con esa clave y la cambia (S12).
async fn profesor_credencial_emergencia(
    user: models::AuthUser,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(payload): Json<NuevaCredencial>,
) -> Result<StatusCode, (StatusCode, Json<ApiError>)> {
    // `Ambito::PerfilDocente` ya decidió el rol (A5); `id` es la fila del actor,
    // o `None` para el admin del dispositivo, que queda auditado como tal.
    state
        .db
        .credencial_de_emergencia(id, &payload.nueva, user.id)
        .map_err(map_db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ── handlers admin ────────────────────────────────────────────────────

async fn admin_login(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(payload): Json<LoginPayload>,
) -> Result<Json<LoginResponse>, (StatusCode, Json<ApiError>)> {
    // Rate limiting: maximo 5 intentos por IP por minuto. Limitador propio,
    // ajeno a los dos ejes de `/api/login` (T18/S16): esta ruta no cambia.
    let ip = addr.ip().to_string();
    if !state.admin_login_limiter.check(&ip).await {
        tracing::warn!("Rate limit excedido para IP {}", ip);
        return Err(err_429(MSG_DEMASIADOS_INTENTOS));
    }

    if payload.usuario.trim().is_empty() {
        return Err(err_422("El campo 'usuario' no puede estar vacío"));
    }
    if payload.password.is_empty() {
        return Err(err_422("El campo 'password' no puede estar vacío"));
    }
    let admin = state
        .db
        .obtener_admin(&payload.usuario)
        .map_err(|_| auth_401())?;
    if !bcrypt::verify(&payload.password, &admin.password_hash).unwrap_or(false) {
        return Err(auth_401());
    }
    let token = auth::create_token(&payload.usuario, &state.db.jwt_secret).map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError {
                error: format!("Error: {e}"),
            }),
        )
    })?;
    Ok(Json(LoginResponse {
        token,
        usuario: payload.usuario.clone(),
        expira_en: (Utc::now() + chrono::Duration::hours(24)).timestamp(),
        // El admin del dispositivo no vive en `usuarios`: no tiene nombre propio.
        nombre: payload.usuario,
        rol: Rol::Admin.as_str().to_string(),
        // El admin del dispositivo no tiene credencial de emergencia.
        debe_cambiar_password: false,
    }))
}

async fn admin_dashboard(
    user: models::AuthUser,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    Ok(Json(
        serde_json::json!({"mensaje": format!("Bienvenido, {}", user.usuario), "usuario": user.usuario}),
    ))
}

async fn admin_estadisticas(
    _user: models::AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let n = state
        .db
        .listar_cursos()
        .map_err(|e| err_500(&e.to_string()))?
        .len();
    Ok(Json(
        serde_json::json!({"total_cursos": n, "total_progresos": state.db.total_registros_progreso().unwrap_or(0), "version": env!("CARGO_PKG_VERSION")}),
    ))
}

// ── handlers content management ───────────────────────────────────────

#[derive(Deserialize)]
struct CursoPayload {
    titulo: String,
    descripcion: Option<String>,
    categoria: String,
    archivo_path: Option<String>,
}
#[derive(Deserialize)]
struct VideoPayload {
    titulo: String,
    canal: Option<String>,
    duracion: Option<String>,
    thumbnail: Option<String>,
    categoria: Option<String>,
    archivo: Option<String>,
}

async fn contenido_status(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let n = state
        .db
        .listar_cursos()
        .map_err(|e| err_500(&e.to_string()))?
        .len();
    Ok(Json(
        serde_json::json!({"total_cursos": n, "total_videos": state.db.total_videos().unwrap_or(0), "total_archivos": state.db.total_archivos().unwrap_or(0), "espacio_usado_kb": content::dir_size_kb(&state.paths.contenido)}),
    ))
}

#[allow(dead_code)]
async fn contenido_upload(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let mut items = vec![];
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| err_400(&e.to_string()))?
    {
        let name = field.file_name().unwrap_or("archivo").to_string();
        let mime = field
            .content_type()
            .unwrap_or("application/octet-stream")
            .to_string();
        let data = field.bytes().await.map_err(|e| err_400(&e.to_string()))?;
        let ext = name.rsplit('.').next().unwrap_or("bin").to_lowercase();
        let tipo = match ext.as_str() {
            "pdf" => "pdf",
            "mp4" | "webm" | "avi" | "mov" => "video",
            "jpg" | "jpeg" | "png" | "gif" | "svg" | "webp" => "imagen",
            "md" | "txt" | "html" => "nota",
            _ => "otro",
        };
        let dir = state.paths.contenido.clone();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| err_500(&e.to_string()))?;
        let safe = format!("{}_{}", Utc::now().timestamp(), name.replace(' ', "_"));
        tokio::fs::write(dir.join(&safe), &data)
            .await
            .map_err(|e| err_500(&e.to_string()))?;
        let ruta = format!("{}/{}", dir.display(), safe);
        state
            .db
            .insertar_archivo(tipo, &name, &ruta, data.len() as i64, &mime)
            .map_err(|e| err_500(&e.to_string()))?;
        items.push(
            serde_json::json!({"nombre": name, "ruta": ruta, "tipo": tipo, "tamano": data.len()}),
        );
    }
    Ok(Json(serde_json::json!({"archivos": items})))
}

async fn contenido_crear_curso(
    State(state): State<AppState>,
    Json(p): Json<CursoPayload>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<ApiError>)> {
    if p.titulo.trim().is_empty() {
        return Err(err_422("El título no puede estar vacío"));
    }
    state
        .db
        .insertar_curso(
            &p.titulo,
            &p.descripcion.unwrap_or_default(),
            &p.categoria,
            &p.archivo_path.unwrap_or_default(),
        )
        .map_err(|e| err_500(&e.to_string()))?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({"ok": true}))))
}

async fn contenido_editar_curso(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(p): Json<CursoPayload>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .actualizar_curso(
            id,
            &p.titulo,
            &p.descripcion.unwrap_or_default(),
            &p.categoria,
            &p.archivo_path.unwrap_or_default(),
        )
        .map_err(|e| err_500(&e.to_string()))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

async fn contenido_eliminar_curso(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .eliminar_curso(id)
        .map_err(|e| err_500(&e.to_string()))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

async fn contenido_crear_video(
    State(state): State<AppState>,
    Json(p): Json<VideoPayload>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, Json<ApiError>)> {
    if p.titulo.trim().is_empty() {
        return Err(err_422("El título del video no puede estar vacío"));
    }
    state
        .db
        .insertar_video(
            &p.titulo,
            &p.canal.unwrap_or_default(),
            &p.duracion.unwrap_or_default(),
            &p.thumbnail.unwrap_or_default(),
            &p.categoria.unwrap_or_default(),
            &p.archivo.unwrap_or_default(),
        )
        .map_err(|e| err_500(&e.to_string()))?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({"ok": true}))))
}

async fn contenido_eliminar_video(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .eliminar_video(id)
        .map_err(|e| err_500(&e.to_string()))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

async fn contenido_listar_archivos(
    State(state): State<AppState>,
) -> Result<Json<Vec<ArchivoResponse>>, (StatusCode, Json<ApiError>)> {
    state
        .db
        .listar_archivos()
        .map_err(|e| err_500(&e.to_string()))
        .map(Json)
}

// ══════════════════════════════════════════════
//  ZIM desactivado en esta compilación (feature `zim` ausente)
//  Las rutas están registradas y responden 503 de forma explícita.
// ══════════════════════════════════════════════

#[cfg(not(feature = "zim"))]
const ZIM_NO_DISPONIBLE: &str = "capacidad zim no incluida en esta compilación";

/// Página de `/zim/*` cuando la capacidad no está compilada. El mensaje canónico
/// se inyecta desde `ZIM_NO_DISPONIBLE`: JSON y HTML no pueden divergir porque
/// no existen dos copias del texto.
#[cfg(not(feature = "zim"))]
const ZIM_HTML_SIN_CAPACIDAD: &str = r#"<!DOCTYPE html>
<html lang="es"><head><meta charset="utf-8"><title>Wikipedia Offline no disponible</title>
<style>
body{font-family:sans-serif;padding:2rem;background:#1a1a2e;color:#e0e0e0;max-width:800px;margin:auto;}
h1{color:#e94560;}pre{background:#16213e;padding:1rem;border-radius:8px;overflow-x:auto;}
a{color:#e94560;}
.btn{background:#e94560;color:#fff;padding:.5rem 1rem;border-radius:8px;text-decoration:none;display:inline-block;margin-top:1rem;}
</style></head><body>
<h1>📖 Wikipedia Offline</h1>
<p>Esta instalación de EduConect se compiló <strong>sin</strong> la capacidad ZIM.</p>
<p>No es un error de configuración: la funcionalidad no está incluida en este binario.</p>
<p><code>__MENSAJE_CANONICO__</code></p>
<h2>Si necesitás esta funcionalidad:</h2>
<pre><code>cargo build --features zim</code></pre>
<p>Requiere <code>libzim-dev</code>, <code>libxapian-dev</code> e <code>libicu-dev</code> al compilar.</p>
<a class="btn" href="/">← Volver al inicio</a>
</body></html>"#;

#[cfg(not(feature = "zim"))]
async fn zim_no_disponible_api() -> (StatusCode, Json<serde_json::Value>) {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "error": ZIM_NO_DISPONIBLE,
            "capacidad": "zim",
        })),
    )
}

#[cfg(not(feature = "zim"))]
async fn zim_no_disponible_html() -> Response {
    let html = ZIM_HTML_SIN_CAPACIDAD.replace("__MENSAJE_CANONICO__", ZIM_NO_DISPONIBLE);
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
        .into_response()
}

// ══════════════════════════════════════════════
//  ZIM — Wikipedia + Wikilibros offline (vía libzim)
// ══════════════════════════════════════════════

/// GET /zim/ — redirige a la página principal del ZIM por defecto
#[cfg(feature = "zim")]
async fn handler_zim_raiz(State(state): State<AppState>) -> axum::response::Response {
    let guard = state.zim.read().await;
    if guard.zims.is_empty() {
        return zim_pagina_no_zims();
    }
    let reader = guard.zims.get(&guard.default_key);
    match reader {
        Some(r) => {
            let url = format!("/zim/{}", r.main_page_url.trim_start_matches('/'));
            axum::response::Redirect::temporary(&url).into_response()
        }
        None => zim_pagina_no_zims(),
    }
}

/// GET /zim/{*path} — sirve un artículo del ZIM por defecto
#[cfg(feature = "zim")]
async fn handler_zim_articulo(State(state): State<AppState>, Path(path): Path<String>) -> Response {
    let guard = state.zim.read().await;
    let reader = match guard.zims.get(&guard.default_key) {
        Some(r) => r,
        None => return zim_pagina_no_zims(),
    };

    servir_entrada_zim(reader, &path)
}

// ── Wikipedia API endpoints ────────────────

#[cfg(feature = "zim")]
#[derive(serde::Deserialize)]
struct WikiSearchQuery {
    q: String,
    #[serde(default)]
    zim: Option<String>,
}

/// GET /api/wikipedia/search?q=colombia[&zim=wikipedia_es_top]
#[cfg(feature = "zim")]
async fn wikipedia_search(
    State(state): State<AppState>,
    Query(params): Query<WikiSearchQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let guard = state.zim.read().await;
    if guard.zims.is_empty() {
        return Ok(Json(serde_json::json!({"results": [], "zims": []})));
    }

    let results = buscar_articulos(&guard, &params.q, params.zim.as_deref(), 20);
    let zims = listar_zims(&guard);

    Ok(Json(serde_json::json!({
        "results": results,
        "zims": zims,
        "query": params.q,
    })))
}

#[cfg(feature = "zim")]
#[derive(serde::Deserialize)]
struct WikiArticleQuery {
    path: String,
    #[serde(default)]
    zim: Option<String>,
}

/// GET /api/wikipedia/article?path=A/Colombia[&zim=wikipedia_es_top]
#[cfg(feature = "zim")]
async fn wikipedia_article(
    State(state): State<AppState>,
    Query(params): Query<WikiArticleQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<ApiError>)> {
    let guard = state.zim.read().await;
    if guard.zims.is_empty() {
        return Err(err_404("No hay archivos ZIM cargados"));
    }

    match obtener_articulo(&guard, &params.path, params.zim.as_deref()) {
        Some(article) => Ok(Json(serde_json::json!({
            "title": article.title,
            "path": article.path,
            "html": article.html,
            "mime": article.mime,
            "zim_slug": article.zim_slug,
            "zim_name": article.zim_name,
        }))),
        None => Err(err_404("Artículo no encontrado")),
    }
}

/// GET /api/wikipedia/zims — lista los ZIMs disponibles
#[cfg(feature = "zim")]
async fn wikipedia_zims(State(state): State<AppState>) -> Json<serde_json::Value> {
    let guard = state.zim.read().await;
    Json(serde_json::json!({
        "zims": listar_zims(&guard),
        "default": guard.default_key,
    }))
}

/// Helper: sirve una entrada ZIM como HTML
#[cfg(feature = "zim")]
fn servir_entrada_zim(reader: &zim_proxy::ZimReader, path: &str) -> Response {
    let url = if path.trim().is_empty() || path == "A" {
        &reader.main_page_url
    } else {
        path
    };

    let entry = reader
        .archive
        .get_entry_bypath_str(url)
        .or_else(|_| reader.archive.get_entry_bypath_str(&format!("A/{url}")));

    let entry = match entry {
        Ok(e) => e,
        Err(_) => return zim_pagina_no_encontrado(url),
    };

    let item = match entry.get_item(true) {
        Ok(i) => i,
        Err(_) => return zim_pagina_no_encontrado(url),
    };

    let mime = item
        .get_mimetype()
        .unwrap_or_else(|_| "text/html; charset=utf-8".into());
    let blob = match item.get_data() {
        Ok(b) => b,
        Err(_) => return zim_pagina_no_encontrado(url),
    };
    let data = blob.data().to_vec();

    if mime.starts_with("text/html") {
        let html = String::from_utf8_lossy(&data);
        let styled = zim_inyectar_estilos(&html);
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            styled.into_bytes(),
        )
            .into_response()
    } else {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, mime.as_str())],
            data,
        )
            .into_response()
    }
}

// ── Páginas de error ───────────────────────

#[cfg(feature = "zim")]
fn zim_pagina_no_zims() -> Response {
    let html = r#"<!DOCTYPE html>
<html lang="es"><head><meta charset="utf-8"><title>Wikipedia Offline</title>
<style>
body{font-family:sans-serif;padding:2rem;background:#1a1a2e;color:#e0e0e0;max-width:800px;margin:auto;}
h1{color:#e94560;}h2{color:#0f3460;}
pre{background:#16213e;padding:1rem;border-radius:8px;overflow-x:auto;}
a{color:#e94560;}
.btn{background:#e94560;color:#fff;padding:.5rem 1rem;border-radius:8px;text-decoration:none;display:inline-block;margin-top:1rem;}
</style></head><body>
<h1>📖 Wikipedia Offline</h1>
<p>No hay archivos ZIM cargados.</p>
<h2>Cómo instalar:</h2>
<pre><code>mkdir -p /data/contenido/zim
wget -P /data/contenido/zim/ \
  https://download.kiwix.org/zim/wikibooks/wikibooks_es_all_nopic_2025-10.zim
# Luego reinicia el servidor</code></pre>
<a class="btn" href="/">← Volver al inicio</a>
</body></html>"#;
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
        .into_response()
}

#[cfg(feature = "zim")]
fn zim_pagina_no_encontrado(url: &str) -> Response {
    let html = format!(
        r#"<!DOCTYPE html>
<html lang="es"><head><meta charset="utf-8"><title>No encontrado</title>
<style>body{{font-family:sans-serif;padding:2rem;background:#1a1a2e;color:#e0e0e0;}}
h1{{color:#e94560;}}a{{color:#e94560;}}
.btn{{background:#e94560;color:#fff;padding:.5rem 1rem;border-radius:8px;text-decoration:none;display:inline-block;margin-top:1rem;}}
</style></head><body>
<h1>📖 Artículo no encontrado</h1>
<p>No se encontró: <code>{url}</code></p>
<a class="btn" href="/zim/">← Página principal</a>
</body></html>"#
    );
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
        .into_response()
}

// ══════════════════════════════════════════════
//  API Módulos Educativos — filesystem scan
// ══════════════════════════════════════════════

#[derive(serde::Serialize)]
struct ModuloInfo {
    id: String,
    titulo: String,
    descripcion: String,
    path: String,
    icono: String,
    categoria: String,
    etiqueta: String,
}

/// GET /api/modulos — devuelve todas las experiencias educativas ejecutables
///
/// El árbol se escanea bajo `APP_ROOT` (D-03): antes era `"modulos"` relativo al
/// CWD, y desde un servicio o un acceso directo la lista salía vacía.
async fn listar_modulos(State(state): State<AppState>) -> Json<serde_json::Value> {
    let raiz = state.app_root.join("modulos");
    let mut modulos = scan_modulos_dir(&raiz, false);

    // PhET contiene simulaciones individuales, no representa un módulo por sí mismo.
    modulos.retain(|modulo| modulo.id != "phet");
    modulos.extend(scan_modulos_dir(&raiz.join("phet"), true));

    modulos.sort_by(|a, b| {
        a.categoria
            .cmp(&b.categoria)
            .then_with(|| a.titulo.cmp(&b.titulo))
    });

    Json(serde_json::json!({
        "total": modulos.len(),
        "modulos": modulos,
    }))
}

/// GET /api/multimedia — solo módulos PhET (simulaciones interactivas)
async fn listar_phet(State(state): State<AppState>) -> Json<serde_json::Value> {
    let phet_dir = state.app_root.join("modulos").join("phet");
    let phet = scan_modulos_dir(&phet_dir, true);
    Json(serde_json::json!({
        "multimedia": phet,
        "total": phet.len(),
    }))
}

fn scan_modulos_dir(dir_path: &std::path::Path, is_phet: bool) -> Vec<ModuloInfo> {
    let mut modulos = Vec::new();
    let dir = match std::fs::read_dir(dir_path) {
        Ok(d) => d,
        Err(_) => return modulos,
    };

    for entry in dir.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }

        let dir_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        if dir_name == "comun" {
            continue;
        }
        if is_phet && dir_name == "menu.html" {
            continue;
        }

        // ServeDir resuelve la URL del catálogo mediante index.html.
        // Un HTML auxiliar no convierte al directorio en un módulo navegable.
        let index_path = path.join("index.html");
        if !index_path.is_file() {
            continue;
        }

        let html_content = match std::fs::read_to_string(&index_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        // Extraer título del HTML
        let titulo = extract_html_title(&html_content, &dir_name);
        let icono = guess_icon(&dir_name, &titulo);
        let categoria = guess_category(&dir_name);
        let descripcion = extract_meta_desc(&html_content);
        let etiqueta = if is_phet { "PhET".into() } else { "DBA".into() };

        modulos.push(ModuloInfo {
            id: dir_name.clone(),
            titulo,
            descripcion,
            path: if is_phet {
                format!("/modulos/phet/{dir_name}/")
            } else {
                format!("/modulos/{dir_name}/")
            },
            icono,
            categoria,
            etiqueta,
        });
    }

    modulos
}

fn extract_html_title(html: &str, fallback: &str) -> String {
    // Buscar <title>...</title>
    if let Some(start) = html.find("<title>") {
        let after = &html[start + 7..];
        if let Some(end) = after.find("</title>") {
            return after[..end].trim().to_string();
        }
    }
    // Buscar <h1>...</h1>
    if let Some(start) = html.find("<h1>") {
        let after = &html[start + 4..];
        let end = after.find("</h1>").unwrap_or(after.len());
        let title = after[..end].trim().to_string();
        // Limpiar tags HTML dentro del h1
        let clean = title.replace(['<', '>'], "");
        if !clean.is_empty() {
            return clean;
        }
    }
    // Fallback: nombre del directorio
    fallback.replace(['-', '_'], " ")
}

fn extract_meta_desc(html: &str) -> String {
    // Buscar <meta name="description" content="...">
    for line in html.lines() {
        if line.contains("description") && line.contains("content=") {
            if let Some(start) = line.find("content=\"") {
                let after = &line[start + 9..];
                if let Some(end) = after.find('"') {
                    return after[..end].to_string();
                }
            }
        }
    }
    String::new()
}

fn guess_icon(dir_name: &str, titulo: &str) -> String {
    let combined = format!("{dir_name} {titulo}").to_lowercase();
    if combined.contains("mate") || combined.contains("lógica") {
        return "🧮".into();
    }
    if combined.contains("leng") || combined.contains("lectura") || combined.contains("vocal") {
        return "🔤".into();
    }
    if combined.contains("sistema solar") || combined.contains("planeta") {
        return "🪐".into();
    }
    if combined.contains("célula") || combined.contains("celula") || combined.contains("orgánulo")
    {
        return "🧫".into();
    }
    if combined.contains("anatomía")
        || combined.contains("cuerpo humano")
        || combined.contains("órgano")
    {
        return "🫀".into();
    }
    if combined.contains("cien") || combined.contains("natura") || combined.contains("tabla") {
        return "🔬".into();
    }
    if combined.contains("arte") || combined.contains("música") {
        return "🎨".into();
    }
    if combined.contains("geometría") || combined.contains("cubo") || combined.contains("esfera") {
        return "📐".into();
    }
    if combined.contains("química") || combined.contains("molécula") || combined.contains("átomo")
    {
        return "⚗️".into();
    }
    if dir_name.starts_with("qui-") {
        return "⚗️".into();
    }
    if combined.contains("gráfica") || combined.contains("funciones") || combined.contains("onda")
    {
        return "📈".into();
    }
    if combined.contains("magn") || combined.contains("imán") || combined.contains("iman") {
        return "🧲".into();
    }
    if combined.contains("parab") || combined.contains("proyectil") {
        return "🚀".into();
    }
    if combined.contains("adn") || combined.contains("genética") {
        return "🧬".into();
    }
    if combined.contains("geo") || combined.contains("mapa") {
        return "🌍".into();
    }
    if combined.contains("nutri") || combined.contains("alimen") {
        return "🥗".into();
    }
    if combined.contains("salud") || combined.contains("higiene") {
        return "🧼".into();
    }
    if combined.contains("clima") || combined.contains("agua") {
        return "💨".into();
    }
    if combined.contains("emo") || combined.contains("siento") {
        return "❤️".into();
    }
    if combined.contains("finan") || combined.contains("ahorro") {
        return "💰".into();
    }
    if combined.contains("ciuda") || combined.contains("palabrero") {
        return "🕊️".into();
    }
    if combined.contains("digi") || combined.contains("tecno") {
        return "💻".into();
    }
    if combined.contains("ingl") {
        return "🇬🇧".into();
    }
    if combined.contains("habi") || combined.contains("crítico") {
        return "🧠".into();
    }
    if combined.contains("depor") || combined.contains("cuerpo") {
        return "🏃".into();
    }
    if combined.contains("puzzle") || combined.contains("quiz") {
        return "🎮".into();
    }
    if combined.contains("3d") || combined.contains("mundo") {
        return "🌐".into();
    }
    if combined.contains("phet") {
        return "🧪".into();
    }
    "📚".into()
}

fn guess_category(dir_name: &str) -> String {
    let d = dir_name.to_lowercase();
    if d.starts_with("leng") {
        return "Lenguaje".into();
    }
    if d.starts_with("mate") {
        return "Matemáticas".into();
    }
    if d.starts_with("cien") || d.starts_with("cie-") {
        return "Ciencias".into();
    }
    if d.starts_with("qui-") {
        return "Química".into();
    }
    if d.starts_with("art") {
        return "Arte".into();
    }
    if d.starts_with("geo") {
        return "Geografía".into();
    }
    if d.starts_with("nut") {
        return "Nutrición".into();
    }
    if d.starts_with("sal") {
        return "Salud".into();
    }
    if d.starts_with("cli") {
        return "Clima".into();
    }
    if d.starts_with("emo") {
        return "Emociones".into();
    }
    if d.starts_with("fin") {
        return "Finanzas".into();
    }
    if d.starts_with("ciu") {
        return "Ciudadanía".into();
    }
    if d.starts_with("dig") {
        return "Digital".into();
    }
    if d.starts_with("ing") {
        return "Inglés".into();
    }
    if d.starts_with("hab") {
        return "Habilidades".into();
    }
    if d.starts_with("dep") {
        return "Deporte".into();
    }
    if d.starts_with("puzzle") || d.starts_with("quiz") {
        return "Juegos".into();
    }
    if d.starts_with("mundo") {
        return "3D".into();
    }
    "General".into()
}

// ══════════════════════════════════════════════
//  Tests del contrato de degradación (feature `zim` apagada)
// ══════════════════════════════════════════════

#[cfg(test)]
impl AppState {
    /// `AppState` utilizable en tests, sin efectos fuera de un directorio temporal.
    ///
    /// - No lee `JWT_SECRET`: el secreto se pasa literal a `Database::open`.
    /// - No lanza `ffmpeg`: `h264_encoder` se fija.
    /// - Exige `ADMIN_INITIAL_PASSWORD` porque el bootstrap del administrador lo
    ///   valida y `open_internal` no es accesible desde un test.
    ///
    /// Devuelve también el directorio para que el test lo borre.
    fn for_test(tag: &str) -> (Self, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("educonect-http-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("crear directorio temporal de test");

        std::env::set_var("ADMIN_INITIAL_PASSWORD", "test-password-segura-1234");

        let paths = RuntimePaths::nuevo(
            dir.to_string_lossy().as_ref(),
            &dir.join("biblioteca-bundled"),
        );
        paths.ensure_dirs().expect("crear directorios de test");

        let db_path = dir.join("educonect.db");
        let db = Database::open(
            &db_path.to_string_lossy(),
            &"t".repeat(40),
            Some("test-password-segura-1234"),
        )
        .expect("abrir BD de test");

        let state = AppState {
            db,
            frontend_path: dir.join("frontend").to_string_lossy().into_owned(),
            app_root: dir.clone(),
            paths,
            // En Full no hay archivos ZIM que cargar en un test: la biblioteca
            // vacía alcanza porque las pruebas de identidad, permisos y
            // evaluaciones no tocan /zim (S3).
            #[cfg(feature = "zim")]
            zim: SharedZim::new(tokio::sync::RwLock::new(zim_proxy::ZimLibrary::vacia())),
            h264_encoder: "libx264",
            admin_login_limiter: std::sync::Arc::new(RateLimiter::new(5, 60)),
            login_limiter_cuenta: std::sync::Arc::new(RateLimiter::new(
                MAX_INTENTOS_CUENTA,
                VENTANA_LIMITE_SEGS,
            )),
            login_limiter_dispositivo: std::sync::Arc::new(RateLimiter::new(
                MAX_INTENTOS_DISPOSITIVO,
                VENTANA_LIMITE_SEGS,
            )),
            registro_limiter_ip: std::sync::Arc::new(RateLimiter::new(
                MAX_REGISTROS_POR_IP,
                VENTANA_LIMITE_SEGS,
            )),
            public_base_url: None,
            listen_addr: "127.0.0.1:0".to_string(),
        };
        (state, dir)
    }
}

/// Dirección de cliente distinta en cada petición de test.
///
/// `/api/login` limita por IP (T11, eje dispositivo de T18) y `/admin/login`
/// también, con 5 por minuto. Si todas las peticiones de los tests salieran de
/// la misma IP, un test con varias altas agotaría el techo del dispositivo y
/// fallaría por un motivo ajeno a lo que prueba. Cada petición de los helpers
/// sale de una IP única; los tests del límite usan una IP fija a propósito para
/// agotarlo.
#[cfg(test)]
fn ip_de_prueba() -> SocketAddr {
    static SIGUIENTE: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1);
    let n = SIGUIENTE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    SocketAddr::from(([10, 77, (n >> 8) as u8, n as u8], 40000))
}

#[cfg(all(test, not(feature = "zim")))]
mod http_degradacion {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    const MENSAJE: &str = "capacidad zim no incluida en esta compilación";

    /// Ejercita el router real: (estado, content-type, cuerpo).
    async fn pedir(router: &Router, uri: &str) -> (StatusCode, String, String) {
        let respuesta = router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .expect("el router debe responder");

        let estado = respuesta.status();
        let tipo = respuesta
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let cuerpo = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, tipo, String::from_utf8_lossy(&cuerpo).into_owned())
    }

    #[tokio::test]
    async fn rutas_zim_html_responden_503() {
        let (state, dir) = AppState::for_test("html");
        let router = app(state);

        for uri in ["/zim/", "/zim", "/zim/A/Colombia"] {
            let (estado, tipo, cuerpo) = pedir(&router, uri).await;
            assert_eq!(
                estado,
                StatusCode::SERVICE_UNAVAILABLE,
                "{uri} debe responder 503"
            );
            assert!(
                tipo.starts_with("text/html"),
                "{uri}: Content-Type inesperado {tipo}"
            );
            assert!(
                cuerpo.contains(MENSAJE),
                "{uri} debe explicar que la capacidad no está incluida"
            );
            assert!(
                cuerpo.contains("--features zim"),
                "{uri} debe indicar cómo recompilar con la capacidad"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn rutas_wikipedia_api_responden_503_con_json() {
        let (state, dir) = AppState::for_test("api");
        let router = app(state);

        for uri in [
            "/api/wikipedia/search?q=agua",
            "/api/wikipedia/article?path=A/Colombia",
            "/api/wikipedia/zims",
        ] {
            let (estado, tipo, cuerpo) = pedir(&router, uri).await;
            assert_eq!(
                estado,
                StatusCode::SERVICE_UNAVAILABLE,
                "{uri} debe responder 503"
            );
            assert_eq!(tipo, "application/json", "{uri}: Content-Type inesperado");

            let json: serde_json::Value = serde_json::from_str(&cuerpo)
                .unwrap_or_else(|e| panic!("{uri}: JSON inválido ({e})"));
            assert_eq!(
                json["error"].as_str(),
                Some(MENSAJE),
                "{uri}: campo `error` ausente o con valor inesperado"
            );
            assert_eq!(
                json["capacidad"].as_str(),
                Some("zim"),
                "{uri}: campo `capacidad` ausente o con valor inesperado"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn health_responde_200_y_las_rutas_desconocidas_conservan_404() {
        let (state, dir) = AppState::for_test("control");
        let router = app(state);

        let (estado, tipo, cuerpo) = pedir(&router, "/health").await;
        assert_eq!(estado, StatusCode::OK, "/health debe seguir operativo");
        assert_eq!(tipo, "application/json");
        let json: serde_json::Value =
            serde_json::from_str(&cuerpo).expect("JSON válido en /health");
        assert_eq!(json["status"].as_str(), Some("ok"));

        // El handler de degradación no debe comportarse como comodín.
        for uri in ["/ruta-que-no-existe", "/api/noexiste"] {
            let (estado, _, _) = pedir(&router, uri).await;
            assert_eq!(
                estado,
                StatusCode::NOT_FOUND,
                "{uri} debe conservar su 404, no heredar el 503"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }
}

// ══════════════════════════════════╡═══════════
//  Tests HTTP de cuentas y roles (T3, S1-S6)
// ══════════════════════════════════╡═══════════

#[cfg(test)]
mod http_usuarios {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    const PASSWORD_INICIAL: &str = "test-password-segura-1234";

    /// Ejercita el router real: (estado, cuerpo crudo).
    async fn pedir(
        router: &Router,
        metodo: &str,
        uri: &str,
        token: Option<&str>,
        cuerpo: Option<serde_json::Value>,
    ) -> (StatusCode, String) {
        let mut builder = Request::builder()
            .method(metodo)
            .uri(uri)
            // `/api/login` limita por IP (T11): cada petición de test sale de una
            // IP distinta para no agotar el límite por accidente.
            .extension(ConnectInfo(ip_de_prueba()))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let request = match cuerpo {
            Some(json) => builder.body(Body::from(json.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("peticion HTTP construible");

        let respuesta = router
            .clone()
            .oneshot(request)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn como_json(cuerpo: &str) -> serde_json::Value {
        serde_json::from_str(cuerpo).unwrap_or_else(|e| panic!("JSON invalido: {cuerpo} ({e})"))
    }

    /// Token del admin del dispositivo, exactamente como lo emite `/admin/login`.
    fn token_admin(state: &AppState) -> String {
        auth::create_token("admin", &state.db.jwt_secret).expect("token de admin")
    }

    fn es_rechazo(estado: StatusCode) -> bool {
        estado == StatusCode::UNAUTHORIZED || estado == StatusCode::FORBIDDEN
    }

    /// Filas de `usuarios` en el nodo: un alta rechazada no puede dejar ninguna.
    fn filas_usuarios(db: &Database) -> i64 {
        db.conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM usuarios", [], |r| r.get(0))
            .unwrap()
    }

    /// Alta por auto-registro seguida de login: devuelve el token emitido.
    async fn registrarse_y_entrar(
        router: &Router,
        usuario: &str,
        nombre: &str,
        password: &str,
    ) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": usuario, "nombre": nombre, "password": password
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");

        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": usuario, "password": password })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "login de {usuario}: {cuerpo}");
        como_json(&cuerpo)["token"]
            .as_str()
            .expect("la respuesta de login debe traer token")
            .to_string()
    }

    #[tokio::test]
    async fn auto_registro_crea_estudiante_con_grado_sin_hash() {
        // S3: el estudiante se auto-registra; la identidad es el usuario.
        // S6: el rol no puede venir del cuerpo.
        let (state, dir) = AppState::for_test("usr-autoregistro");
        let db = state.db.clone();
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "Ana.Perez",
                "nombre": "Ana Perez",
                "password": "clave1",
                "grado": "5°",
                "idioma": "wayuunaiki"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");
        let json = como_json(&cuerpo);
        assert_eq!(json["usuario"], "ana.perez");
        assert_eq!(json["nombre"], "Ana Perez");
        assert_eq!(json["rol"], "estudiante");
        assert_eq!(json["estado"], "activo");
        assert_eq!(json["grado"], "5°");
        assert_eq!(json["idioma"], "wayuunaiki");
        assert!(
            !cuerpo.contains("credencial_hash") && !cuerpo.contains("hash"),
            "la respuesta no debe exponer el hash: {cuerpo}"
        );

        // Un `rol` en el cuerpo se ignora: la ruta siempre crea estudiantes.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "listillo", "nombre": "Listillo", "password": "clave2",
                "rol": "docente"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["rol"], "estudiante");
        assert!(
            db.listar_usuarios_por_rol(Rol::Docente).unwrap().is_empty(),
            "nadie se auto-asigna docente"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn auto_registro_duplicado_devuelve_error_sin_crear_filas() {
        // S3: `usuario` es la credencial unica, sin distinguir mayusculas.
        let (state, dir) = AppState::for_test("usr-duplicado");
        let db = state.db.clone();
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "juan", "nombre": "Juan Perez", "password": "clave1"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "JUAN", "nombre": "Otro Juan", "password": "clave2"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::UNPROCESSABLE_ENTITY, "cuerpo: {cuerpo}");
        assert_eq!(
            como_json(&cuerpo)["error"],
            "Ya existe una cuenta con ese usuario"
        );
        assert_eq!(
            db.listar_usuarios_por_rol(Rol::Estudiante).unwrap().len(),
            1,
            "el alta rechazada no deja filas"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn alta_rechaza_los_usuarios_reservados_en_las_tres_vias() {
        // A6: `admin` es a la vez el `usuario` del admin del dispositivo y el
        // `propietario` de los cuestionarios heredados. Un alta con ese nombre
        // crearia una cuenta educativa que hereda datos ajenos por texto, asi
        // que la regla unica del alta (`Database::crear_usuario`) lo rechaza en
        // las tres vias: auto-registro, admin -> docente y docente -> estudiante.
        let (state, dir) = AppState::for_test("usr-reservados-http");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = crear_docente_y_entrar(&router, &admin, "profe", "Profe Uno", "clave1").await;
        let filas_antes = filas_usuarios(&db);

        for reservado in ["admin", "Admin", "ADMIN", "administrador", "root", "system"] {
            for (ruta, token) in [
                ("/api/usuarios", None),
                ("/admin/usuarios", Some(admin.as_str())),
                ("/api/profesor/usuarios", Some(profe.as_str())),
            ] {
                let (estado, cuerpo) = pedir(
                    &router,
                    "POST",
                    ruta,
                    token,
                    Some(serde_json::json!({
                        "usuario": reservado, "nombre": "Reservado", "password": "clave1"
                    })),
                )
                .await;
                assert_eq!(
                    estado,
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "'{reservado}' debe rechazarse en {ruta}: {cuerpo}"
                );
                let mensaje = como_json(&cuerpo)["error"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                assert!(
                    mensaje.contains("reservado"),
                    "el mensaje dice que el nombre esta reservado: {cuerpo}"
                );
                assert_eq!(
                    filas_usuarios(&db),
                    filas_antes,
                    "el alta rechazada no deja filas"
                );
            }
        }

        // El parecido no es el nombre: `admin2` sigue siendo un alta valida y el
        // camino feliz del auto-registro no se toca.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "admin2", "nombre": "Admin Dos", "password": "clave2"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "admin2 es valido: {cuerpo}");
        assert_eq!(
            filas_usuarios(&db),
            filas_antes + 1,
            "el alta valida si deja fila"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn login_devuelve_token_con_rol_y_errores_no_filtrados() {
        // S3: la autenticacion del estudiante es por usuario y contrasena.
        let (state, dir) = AppState::for_test("usr-login");
        let secret = state.db.jwt_secret.clone();
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "luis", "nombre": "Luis Wayuu", "password": "abcd"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": "  LUIS ", "password": "abcd" })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let json = como_json(&cuerpo);
        assert_eq!(json["usuario"], "luis");
        assert_eq!(json["nombre"], "Luis Wayuu");
        assert_eq!(json["rol"], "estudiante");
        assert!(json["expira_en"].as_i64().unwrap_or(0) > 0);

        let claims = auth::decode_token(json["token"].as_str().unwrap(), &secret)
            .expect("el token emitido debe decodificar");
        assert_eq!(claims.sub, "luis");
        assert_eq!(claims.rol.as_deref(), Some("estudiante"));

        // Contrasena incorrecta y usuario inexistente: mismo 401 y mismo mensaje.
        let (estado_malo, cuerpo_malo) = pedir(
            &router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": "luis", "password": "zzzz" })),
        )
        .await;
        let (estado_otro, cuerpo_otro) = pedir(
            &router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": "nadie", "password": "zzzz" })),
        )
        .await;
        assert_eq!(estado_malo, StatusCode::UNAUTHORIZED);
        assert_eq!(estado_otro, StatusCode::UNAUTHORIZED);
        assert_eq!(
            como_json(&cuerpo_malo)["error"],
            como_json(&cuerpo_otro)["error"],
            "el login no puede decir si fallo el usuario o la contrasena"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn token_de_estudiante_rechazado_en_rutas_de_profesor() {
        // S1/S6: el rol viaja en el token y el estudiante no entra al panel docente.
        let (state, dir) = AppState::for_test("usr-guardia-estudiante");
        let router = app(state);

        let token = registrarse_y_entrar(&router, "nino", "Nino", "clave1").await;

        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/estudiantes",
            Some(&token),
            None,
        )
        .await;
        assert!(
            es_rechazo(estado),
            "/api/profesor/estudiantes debe rechazar al estudiante (recibido {estado}): {cuerpo}"
        );

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/profesor/usuarios",
            Some(&token),
            Some(serde_json::json!({
                "usuario": "otro", "nombre": "Otro", "password": "clave2"
            })),
        )
        .await;
        assert!(
            es_rechazo(estado),
            "un estudiante no da de alta cuentas (recibido {estado}): {cuerpo}"
        );

        // Sin token sigue siendo 401, como siempre.
        let (estado, _) = pedir(&router, "GET", "/api/profesor/estudiantes", None, None).await;
        assert_eq!(estado, StatusCode::UNAUTHORIZED);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn token_de_admin_sigue_entrando_igual_que_antes() {
        // Diferencial: los tokens de /admin/login (sin rol) no cambian de comportamiento.
        let (state, dir) = AppState::for_test("usr-admin-viejo");
        let secret = state.db.jwt_secret.clone();
        let token = token_admin(&state);
        let router = app(state);

        let claims = auth::decode_token(&token, &secret).unwrap();
        assert_eq!(claims.rol, None, "el token del admin no lleva rol");

        for uri in [
            "/admin/dashboard",
            "/admin/estadisticas",
            "/api/profesor/estudiantes",
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", uri, Some(&token), None).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "{uri} debe seguir abierta: {cuerpo}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn admin_login_conserva_forma_y_mensajes() {
        // Diferencial: /admin/login no cambia (exito, 401 y rate limit intactos).
        let (state, dir) = AppState::for_test("usr-admin-login");
        let secret = state.db.jwt_secret.clone();
        let router = app(state);
        let addr: SocketAddr = "127.0.0.1:5599".parse().unwrap();

        // Tres peticiones desde la misma IP: el limite es 5 por minuto.
        let conectar = |cuerpo: serde_json::Value| {
            Request::builder()
                .method("POST")
                .uri("/admin/login")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo(addr))
                .body(Body::from(cuerpo.to_string()))
                .expect("peticion construible")
        };

        let respuesta = router
            .clone()
            .oneshot(conectar(serde_json::json!({
                "usuario": "admin", "password": PASSWORD_INICIAL
            })))
            .await
            .expect("el router debe responder");
        assert_eq!(respuesta.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .unwrap();
        let cuerpo = String::from_utf8_lossy(&bytes).into_owned();
        let json = como_json(&cuerpo);
        assert_eq!(json["usuario"], "admin");
        assert_eq!(json["rol"], "admin");
        assert_eq!(json["nombre"], "admin");
        assert!(json["expira_en"].as_i64().unwrap_or(0) > 0);
        let claims = auth::decode_token(json["token"].as_str().unwrap(), &secret).unwrap();
        assert_eq!(claims.sub, "admin");
        assert_eq!(claims.rol, None, "el token del admin sigue sin rol");

        // Mismo 401 para contrasena incorrecta y usuario inexistente.
        let respuesta = router
            .clone()
            .oneshot(conectar(serde_json::json!({
                "usuario": "admin", "password": "incorrecta"
            })))
            .await
            .unwrap();
        assert_eq!(respuesta.status(), StatusCode::UNAUTHORIZED);
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .unwrap();
        let mala_clave = como_json(&String::from_utf8_lossy(&bytes));

        let respuesta = router
            .clone()
            .oneshot(conectar(serde_json::json!({
                "usuario": "nadie", "password": "incorrecta"
            })))
            .await
            .unwrap();
        assert_eq!(respuesta.status(), StatusCode::UNAUTHORIZED);
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .unwrap();
        let desconocido = como_json(&String::from_utf8_lossy(&bytes));

        assert_eq!(mala_clave["error"], "Credenciales inválidas");
        assert_eq!(desconocido["error"], "Credenciales inválidas");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn admin_crea_docente_y_un_estudiante_no_puede() {
        // S1: el admin del dispositivo crea los docentes; nadie mas.
        let (state, dir) = AppState::for_test("usr-admin-alta");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        // `grado` en el cuerpo se ignora: un docente no cursa grado.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&admin),
            Some(serde_json::json!({
                "usuario": "profe",
                "nombre": "Profe Uno",
                "password": "clave1",
                "grado": "5°",
                "idioma": "es"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");
        let creado = como_json(&cuerpo);
        assert_eq!(creado["rol"], "docente");
        assert_eq!(creado["grado"], serde_json::Value::Null);
        assert_eq!(creado["idioma"], serde_json::Value::Null);
        assert!(!cuerpo.contains("credencial_hash"), "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(&router, "GET", "/admin/usuarios", Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let listado = como_json(&cuerpo);
        let docentes = listado["usuarios"].as_array().expect("lista de usuarios");
        assert_eq!(docentes.len(), 1);
        assert_eq!(docentes[0]["usuario"], "profe");

        // Un estudiante no puede dar de alta docentes.
        let token_estudiante = registrarse_y_entrar(&router, "curioso", "Curioso", "clave2").await;
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&token_estudiante),
            Some(serde_json::json!({
                "usuario": "colado", "nombre": "Colado", "password": "clave3"
            })),
        )
        .await;
        assert!(
            es_rechazo(estado),
            "un estudiante no crea docentes (recibido {estado}): {cuerpo}"
        );
        assert_eq!(
            db.listar_usuarios_por_rol(Rol::Docente).unwrap().len(),
            1,
            "el rechazo no crea filas"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn docente_crea_estudiante_y_registra_quien_lo_dio_de_alta() {
        // S2: el docente crea al alumno que no puede registrarse solo.
        let (state, dir) = AppState::for_test("usr-docente-alta");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&admin),
            Some(serde_json::json!({
                "usuario": "profe", "nombre": "Profe Uno", "password": "clave1"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": "profe", "password": "clave1" })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let json = como_json(&cuerpo);
        assert_eq!(json["rol"], "docente");
        let token_profe = json["token"].as_str().unwrap().to_string();

        // El docente sigue entrando a su panel (no es estudiante).
        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/estudiantes",
            Some(&token_profe),
            None,
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/profesor/usuarios",
            Some(&token_profe),
            Some(serde_json::json!({
                "usuario": "nino",
                "nombre": "Nino Wayuu",
                "password": "abcd",
                "grado": "3°",
                "idioma": "wayuunaiki"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");
        let creado = como_json(&cuerpo);
        assert_eq!(creado["rol"], "estudiante");
        assert_eq!(creado["grado"], "3°");
        assert_eq!(creado["idioma"], "wayuunaiki");

        let id_profe = db
            .cuenta_de_sesion("profe")
            .unwrap()
            .expect("fila del docente")
            .id;
        let creado_por: Option<i64> = {
            let conn = db.conn().unwrap();
            conn.query_row(
                "SELECT creado_por FROM usuarios WHERE usuario='nino'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(
            creado_por,
            Some(id_profe),
            "el alta por docente guarda quien la hizo"
        );

        // El alumno recien creado puede entrar por su cuenta.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": "nino", "password": "abcd" })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["rol"], "estudiante");

        let _ = std::fs::remove_dir_all(dir);
    }

    // ── helpers de perfil y credenciales (T7-T9, S8-S12) ──────────────

    /// Login por `/api/login` sin exigir exito: (estado, cuerpo en JSON).
    async fn intentar_login(
        router: &Router,
        usuario: &str,
        password: &str,
    ) -> (StatusCode, serde_json::Value) {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": usuario, "password": password })),
        )
        .await;
        (estado, como_json(&cuerpo))
    }

    /// Login que se espera exitoso: devuelve el token emitido.
    async fn entrar(router: &Router, usuario: &str, password: &str) -> String {
        let (estado, cuerpo) = intentar_login(router, usuario, password).await;
        assert_eq!(estado, StatusCode::OK, "login de {usuario}: {cuerpo}");
        cuerpo["token"]
            .as_str()
            .expect("la respuesta de login debe traer token")
            .to_string()
    }

    /// El admin del dispositivo da de alta un docente y devuelve su token.
    async fn crear_docente_y_entrar(
        router: &Router,
        admin: &str,
        usuario: &str,
        nombre: &str,
        password: &str,
    ) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/admin/usuarios",
            Some(admin),
            Some(serde_json::json!({
                "usuario": usuario, "nombre": nombre, "password": password
            })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::CREATED,
            "alta de docente {usuario}: {cuerpo}"
        );
        entrar(router, usuario, password).await
    }

    /// Columnas de credencial de una cuenta, leidas de la fila:
    /// (id, `credencial_emergencia`, `credencial_actualizada_en`, `credencial_actualizada_por`).
    ///
    /// El hash no se lee nunca: la spec prohibe exponerlo y aqui no hace falta.
    fn estado_credencial(db: &Database, usuario: &str) -> (i64, i64, Option<String>, Option<i64>) {
        let conn = db.conn().expect("conexion de test");
        conn.query_row(
            "SELECT id, credencial_emergencia, credencial_actualizada_en, \
             credencial_actualizada_por FROM usuarios WHERE usuario = ?1",
            [usuario],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap_or_else(|e| panic!("fila de {usuario}: {e}"))
    }

    // ── T7: perfil propio y cambio de credencial (S8-S10) ─────────────

    #[tokio::test]
    async fn estudiante_edita_grado_e_idioma_y_no_su_usuario() {
        // S8: el alumno modifica grado e idioma cuando quiera, desde su perfil.
        // S9: `usuario` es lo unico que nadie edita.
        let (state, dir) = AppState::for_test("usr-perfil-estudiante");
        let db = state.db.clone();
        let router = app(state);
        let token = registrarse_y_entrar(&router, "ana", "Ana Perez", "clave1").await;

        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me",
            Some(&token),
            Some(serde_json::json!({
                "nombre": "Ana Pérez",
                "grado": "6°",
                "idioma": "wayuunaiki",
                // Viaja a proposito: se ignora, no se cambia ni da error.
                "usuario": "ana.robada"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let actualizado = como_json(&cuerpo)["usuario"].clone();
        assert_eq!(
            actualizado["usuario"], "ana",
            "`usuario` es inmutable para todos"
        );
        assert_eq!(actualizado["nombre"], "Ana Pérez");
        assert_eq!(actualizado["grado"], "6°");
        assert_eq!(actualizado["idioma"], "wayuunaiki");
        assert_eq!(actualizado["rol"], "estudiante");
        assert!(!cuerpo.contains("credencial_hash"), "cuerpo: {cuerpo}");

        // Persistio en la fila, y el `usuario` enviado no creo ni renombro nada.
        let (usuario_guardado, grado, idioma): (String, Option<String>, Option<String>) = {
            let conn = db.conn().unwrap();
            conn.query_row(
                "SELECT usuario, grado, idioma FROM usuarios WHERE id = ?1",
                [actualizado["id"].as_i64().unwrap()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap()
        };
        assert_eq!(usuario_guardado, "ana");
        assert_eq!(grado.as_deref(), Some("6°"));
        assert_eq!(idioma.as_deref(), Some("wayuunaiki"));
        assert!(
            db.cuenta_de_sesion("ana.robada").unwrap().is_none(),
            "el `usuario` del cuerpo no crea ni renombra cuentas"
        );

        // PRESERVE: la respuesta de login conserva sus campos y solo gana el aviso.
        let (estado, cuerpo) = intentar_login(&router, "ana", "clave1").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        for campo in ["token", "usuario", "expira_en", "rol", "nombre"] {
            assert!(
                cuerpo.get(campo).is_some(),
                "el login conserva `{campo}`: {cuerpo}"
            );
        }
        assert_eq!(cuerpo["usuario"], "ana");
        assert_eq!(cuerpo["rol"], "estudiante");
        assert_eq!(
            cuerpo["nombre"], "Ana Pérez",
            "el login lee el nombre nuevo"
        );
        assert_eq!(
            cuerpo["debe_cambiar_password"], false,
            "una cuenta recien registrada no debe cambiar nada"
        );

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn docente_edita_su_nombre_pero_no_cursa_grado() {
        // S9: el docente modifica todo su perfil menos `usuario`.
        // S7/S8: grado e idioma son del alumno; el docente no los tiene.
        let (state, dir) = AppState::for_test("usr-perfil-docente");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let token = crear_docente_y_entrar(&router, &admin, "profe", "Profe Uno", "clave1").await;

        for (campo, valor) in [("grado", "5°"), ("idioma", "wayuunaiki")] {
            let (estado, cuerpo) = pedir(
                &router,
                "PUT",
                "/api/usuarios/me",
                Some(&token),
                Some(serde_json::json!({ campo: valor })),
            )
            .await;
            assert_eq!(
                estado,
                StatusCode::UNPROCESSABLE_ENTITY,
                "un docente no envia `{campo}`: {cuerpo}"
            );
            assert_eq!(
                como_json(&cuerpo)["error"],
                "Un docente no cursa grado",
                "mensaje en espanol para `{campo}`"
            );
        }

        // El rechazo no escribio nada.
        let (grado, idioma): (Option<String>, Option<String>) = {
            let conn = db.conn().unwrap();
            conn.query_row(
                "SELECT grado, idioma FROM usuarios WHERE usuario = 'profe'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(grado, None);
        assert_eq!(idioma, None);

        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me",
            Some(&token),
            Some(serde_json::json!({ "nombre": "Profe Renombrado", "usuario": "profe.roto" })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let actualizado = como_json(&cuerpo)["usuario"].clone();
        assert_eq!(actualizado["nombre"], "Profe Renombrado");
        assert_eq!(actualizado["usuario"], "profe");
        assert_eq!(actualizado["rol"], "docente");

        // Persiste: el login devuelve el nombre nuevo.
        let (estado, cuerpo) = intentar_login(&router, "profe", "clave1").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(cuerpo["nombre"], "Profe Renombrado");

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn cambio_de_credencial_propia_exige_la_actual() {
        // S10: cada uno cambia su propia contrasena cuando quiera, pero sabiendo la actual.
        // S12: el cambio propio apaga la marca de emergencia.
        let (state, dir) = AppState::for_test("usr-credencial-propia");
        let db = state.db.clone();
        let router = app(state);
        let token = registrarse_y_entrar(&router, "beto", "Beto", "clave-vieja").await;

        // La actual incorrecta no cambia nada y **no** gasta el presupuesto de login:
        // seis fallos seguidos siguen siendo 401, y el login posterior sigue entrando.
        for intento in 0..6 {
            let (estado, cuerpo) = pedir(
                &router,
                "PUT",
                "/api/usuarios/me/credencial",
                Some(&token),
                Some(serde_json::json!({ "actual": "no-es-la-mia", "nueva": "clave-nueva" })),
            )
            .await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "intento {intento}: {cuerpo}"
            );
            let mensaje = como_json(&cuerpo)["error"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            assert!(
                mensaje.contains("actual"),
                "mensaje en espanol sobre la contrasena actual: {cuerpo}"
            );
        }
        let (id, emergencia, actualizada_en, _) = estado_credencial(&db, "beto");
        assert_eq!(emergencia, 0, "un fallo no enciende la marca de emergencia");
        assert_eq!(actualizada_en, None, "un fallo no deja auditoria");

        // La contrasena sigue sirviendo despues del fallo.
        assert_eq!(
            intentar_login(&router, "beto", "clave-vieja").await.0,
            StatusCode::OK,
            "un fallo de contrasena actual no invalida la vigente"
        );

        // La actual correcta cambia el hash y audita al propio dueno.
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&token),
            Some(serde_json::json!({ "actual": "clave-vieja", "nueva": "clave-nueva" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cuerpo: {cuerpo}");
        assert!(cuerpo.is_empty(), "204 no lleva cuerpo: {cuerpo}");

        assert_eq!(
            intentar_login(&router, "beto", "clave-vieja").await.0,
            StatusCode::UNAUTHORIZED,
            "la contrasena vieja deja de servir"
        );
        let (estado, cuerpo) = intentar_login(&router, "beto", "clave-nueva").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(
            cuerpo["debe_cambiar_password"], false,
            "el cambio propio apaga la marca (S12)"
        );

        let (id_tras, emergencia_tras, actualizada_en, actualizada_por) =
            estado_credencial(&db, "beto");
        assert_eq!(id_tras, id);
        assert_eq!(emergencia_tras, 0);
        assert!(
            actualizada_en.is_some(),
            "el cambio deja la fecha de auditoria"
        );
        assert_eq!(actualizada_por, Some(id_tras), "se audita al propio dueno");

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn alta_del_admin_deja_la_clave_como_temporal() {
        // S1: la clave que elige el admin al dar el alta es ajena al docente y
        // se trata igual que la que se reasigna despues. S12: el aviso del
        // primer login es la mitad visible de esa marca.
        let (state, dir) = AppState::for_test("usr-admin-alta-temporal");
        let admin = token_admin(&state);
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&admin),
            Some(serde_json::json!({
                "usuario": "docnuevo", "nombre": "Docente Nuevo", "password": "clave-del-admin"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = intentar_login(&router, "docnuevo", "clave-del-admin").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(
            cuerpo["debe_cambiar_password"], true,
            "la clave la puso el admin: el docente debe cambiarla (S1)"
        );

        // En cuanto elige la suya, el aviso se apaga.
        let token = cuerpo["token"].as_str().expect("token").to_string();
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&token),
            Some(serde_json::json!({
                "actual": "clave-del-admin", "nueva": "clave-propia-nueva"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = intentar_login(&router, "docnuevo", "clave-propia-nueva").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(
            cuerpo["debe_cambiar_password"], false,
            "ya eligio su propia clave: deja de ser temporal"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn admin_reasigna_credencial_y_queda_auditada() {
        // S10: el admin reasigna la contrasena de quien la olvido.
        // S12: mientras la clave sea ajena, el login avisa que hay que cambiarla.
        let (state, dir) = AppState::for_test("usr-admin-credencial");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        registrarse_y_entrar(&router, "carla", "Carla", "clave-vieja").await;
        let (id, _, _, _) = estado_credencial(&db, "carla");

        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &format!("/admin/usuarios/{id}/credencial"),
            Some(&admin),
            Some(serde_json::json!({ "nueva": "clave-del-admin" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cuerpo: {cuerpo}");
        assert!(cuerpo.is_empty(), "204 no lleva cuerpo: {cuerpo}");

        assert_eq!(
            intentar_login(&router, "carla", "clave-vieja").await.0,
            StatusCode::UNAUTHORIZED,
            "la contrasena olvidada deja de servir"
        );
        let (estado, cuerpo) = intentar_login(&router, "carla", "clave-del-admin").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(
            cuerpo["debe_cambiar_password"], true,
            "el admin conoce la clave: hay que cambiarla (S12)"
        );
        assert_eq!(cuerpo["rol"], "estudiante");

        let (id_tras, emergencia, actualizada_en, actualizada_por) =
            estado_credencial(&db, "carla");
        assert_eq!(id_tras, id);
        assert_eq!(emergencia, 1, "la marca de emergencia queda encendida");
        assert!(
            actualizada_en.is_some(),
            "la reasignacion se fecha en credencial_actualizada_en"
        );
        assert_eq!(
            actualizada_por, None,
            "el admin del dispositivo no tiene fila en `usuarios`: el actor queda NULL, \
             igual que `creado_por`, en vez de inventar un id"
        );

        // Un objetivo inexistente es 404, no un exito silencioso.
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/admin/usuarios/987654/credencial",
            Some(&admin),
            Some(serde_json::json!({ "nueva": "otra-clave" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NOT_FOUND, "cuerpo: {cuerpo}");

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_alumno_lee_su_perfil_con_grado_y_marca() {
        // S8: el formulario del alumno arranca con lo que esta vigente en la fila.
        // El hash no sale nunca.
        let (state, dir) = AppState::for_test("usr-perfil-lectura");
        let router = app(state);
        let token = registrarse_y_entrar(&router, "ana", "Ana Pérez", "clave1").await;

        let (estado, cuerpo) = pedir(&router, "GET", "/api/usuarios/me", Some(&token), None).await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let perfil = como_json(&cuerpo)["usuario"].clone();
        assert_eq!(perfil["usuario"], "ana");
        assert_eq!(perfil["nombre"], "Ana Pérez");
        assert_eq!(perfil["rol"], "estudiante");
        assert_eq!(perfil["estado"], "activo");
        assert_eq!(perfil["grado"], serde_json::Value::Null, "sin declarar");
        assert_eq!(perfil["idioma"], serde_json::Value::Null, "sin declarar");
        assert_eq!(perfil["credencial_emergencia"], 0);
        assert!(!cuerpo.contains("credencial_hash"), "cuerpo: {cuerpo}");

        // Forma documentada, exacta: sin `creado_en` y sin el hash.
        let mut claves: Vec<String> = perfil
            .as_object()
            .expect("el perfil es un objeto")
            .keys()
            .cloned()
            .collect();
        claves.sort();
        assert_eq!(
            claves,
            [
                "credencial_emergencia",
                "estado",
                "grado",
                "id",
                "idioma",
                "nombre",
                "rol",
                "usuario"
            ]
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<String>>(),
            "la forma del perfil es la del contrato: {cuerpo}"
        );

        // Lo que el alumno acaba de guardar es lo que la pantalla lee despues.
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me",
            Some(&token),
            Some(serde_json::json!({ "grado": "6°", "idioma": "wayuunaiki" })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(&router, "GET", "/api/usuarios/me", Some(&token), None).await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let perfil = como_json(&cuerpo)["usuario"].clone();
        assert_eq!(perfil["grado"], "6°");
        assert_eq!(perfil["idioma"], "wayuunaiki");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn sesion_del_admin_del_dispositivo_no_tiene_perfil() {
        // El admin del dispositivo no tiene fila en `usuarios`. Las tres rutas del
        // perfil propio responden 400 con el motivo: 401 haria que el panel
        // docente lo expulsara como si la sesion estuviera vencida.
        let (state, dir) = AppState::for_test("usr-perfil-admin");
        let admin = token_admin(&state);
        let router = app(state);

        for (metodo, uri, cuerpo) in [
            ("GET", "/api/usuarios/me", None),
            (
                "PUT",
                "/api/usuarios/me",
                Some(serde_json::json!({ "nombre": "Admin" })),
            ),
            (
                "PUT",
                "/api/usuarios/me/credencial",
                Some(serde_json::json!({ "actual": "x", "nueva": "clave-larga" })),
            ),
        ] {
            let (estado, respuesta) = pedir(&router, metodo, uri, Some(&admin), cuerpo).await;
            assert_eq!(
                estado,
                StatusCode::BAD_REQUEST,
                "{metodo} {uri} debe ser 400, no 401 ni 500: {respuesta}"
            );
            assert_eq!(
                como_json(&respuesta)["error"],
                "Esta sesión es del administrador del dispositivo y no tiene perfil editable",
                "{metodo} {uri}: {respuesta}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    // ── T8-T9: nomina, busqueda y contrasena de emergencia (S11-S12) ──

    #[tokio::test]
    async fn profesor_lista_y_busca_estudiantes_sin_hash() {
        // S11: el docente consulta la lista de todos los estudiantes y busca por usuario.
        // S3: dos alumnos pueden llamarse igual; la pantalla muestra usuario y nombre.
        let (state, dir) = AppState::for_test("usr-profesor-listado");
        let admin = token_admin(&state);
        let router = app(state);
        let token_profe =
            crear_docente_y_entrar(&router, &admin, "profe", "Profe Uno", "clave1").await;
        crear_docente_y_entrar(&router, &admin, "profe2", "Profe Dos", "clave2").await;

        // Se crean desordenados a proposito: el orden de la respuesta es del servidor.
        for (usuario, nombre) in [
            ("bruno", "Bruno Wayuu"),
            ("ana", "Ana Pérez"),
            ("ana2", "Ana Pérez"),
        ] {
            let (estado, cuerpo) = pedir(
                &router,
                "POST",
                "/api/usuarios",
                None,
                Some(serde_json::json!({
                    "usuario": usuario, "nombre": nombre, "password": "clave-alumno"
                })),
            )
            .await;
            assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        }

        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/usuarios",
            Some(&token_profe),
            None,
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        let listado = como_json(&cuerpo);
        assert_eq!(listado["total"], 3, "solo estudiantes: {cuerpo}");
        let estudiantes = listado["estudiantes"]
            .as_array()
            .expect("lista de estudiantes");
        let usuarios: Vec<&str> = estudiantes
            .iter()
            .map(|e| e["usuario"].as_str().unwrap())
            .collect();
        assert_eq!(
            usuarios,
            ["ana", "ana2", "bruno"],
            "ordenado por nombre COLLATE NOCASE y desempata el usuario"
        );

        // Forma documentada, exacta: sin `rol`, sin `creado_en`, sin hash.
        let mut claves: Vec<String> = estudiantes[0]
            .as_object()
            .expect("cada estudiante es un objeto")
            .keys()
            .cloned()
            .collect();
        claves.sort();
        assert_eq!(
            claves,
            [
                "credencial_emergencia",
                "estado",
                "grado",
                "id",
                "idioma",
                "nombre",
                "usuario"
            ]
            .iter()
            .map(|c| c.to_string())
            .collect::<Vec<String>>(),
            "la forma del listado es la del contrato: {cuerpo}"
        );
        assert_eq!(estudiantes[0]["nombre"], "Ana Pérez");
        assert_eq!(estudiantes[0]["estado"], "activo");
        assert_eq!(estudiantes[0]["credencial_emergencia"], 0);
        assert!(
            !cuerpo.contains("credencial_hash") && !cuerpo.contains("$2b$"),
            "el listado nunca devuelve el hash: {cuerpo}"
        );

        // `q` es subcadena sin distinguir mayusculas, sobre usuario o sobre nombre.
        for (consulta, esperados) in [
            ("?q=BRU", vec!["bruno"]),
            ("?q=Wayuu", vec!["bruno"]),
            // Con tilde y en mayusculas: el nombre guardado es "Ana Pérez",
            // asi que la busqueda tiene que plegar tambien los acentos.
            ("?q=P%C3%89REZ", vec!["ana", "ana2"]),
            ("?q=ana2", vec!["ana2"]),
            ("?q=zzz", vec![]),
        ] {
            let (estado, cuerpo) = pedir(
                &router,
                "GET",
                &format!("/api/profesor/usuarios{consulta}"),
                Some(&token_profe),
                None,
            )
            .await;
            assert_eq!(estado, StatusCode::OK, "{consulta}: {cuerpo}");
            let encontrados = como_json(&cuerpo);
            let vistos: Vec<String> = encontrados["estudiantes"]
                .as_array()
                .expect("lista")
                .iter()
                .map(|e| e["usuario"].as_str().unwrap().to_string())
                .collect();
            assert_eq!(vistos, esperados, "busqueda {consulta}: {cuerpo}");
            assert_eq!(
                encontrados["total"],
                esperados.len(),
                "el total acompana al filtro {consulta}: {cuerpo}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn docente_establece_credencial_de_emergencia_sin_abrir_sesion() {
        // S11: el docente deja una clave de emergencia. Es solo un POST: no abre sesion.
        // S12: el alumno entra con ella, se le avisa y el cambio propio la apaga.
        let (state, dir) = AppState::for_test("usr-emergencia");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let token_profe =
            crear_docente_y_entrar(&router, &admin, "profe", "Profe Uno", "clave1").await;
        let (id_profe, _, _, _) = estado_credencial(&db, "profe");

        // Alta del alumno sin abrir sesion con el.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": "nino", "nombre": "Nino Wayuu", "password": "la-que-eligio"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");
        let id_nino = como_json(&cuerpo)["id"].as_i64().unwrap();

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/profesor/usuarios/{id_nino}/credencial-emergencia"),
            Some(&token_profe),
            Some(serde_json::json!({ "nueva": "clave-de-emergencia" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cuerpo: {cuerpo}");
        assert!(
            cuerpo.is_empty(),
            "la respuesta no lleva cuerpo ni token: {cuerpo}"
        );
        assert!(
            !cuerpo.contains("token") && !cuerpo.contains("expira_en"),
            "establecer la clave no abre sesion como el alumno (S11): {cuerpo}"
        );

        let (_, emergencia, actualizada_en, actualizada_por) = estado_credencial(&db, "nino");
        assert_eq!(emergencia, 1);
        assert!(actualizada_en.is_some());
        assert_eq!(
            actualizada_por,
            Some(id_profe),
            "la clave de emergencia se audita con el docente que la puso"
        );

        // La clave vieja deja de servir; la de emergencia entra avisando.
        assert_eq!(
            intentar_login(&router, "nino", "la-que-eligio").await.0,
            StatusCode::UNAUTHORIZED
        );
        let (estado, cuerpo) = intentar_login(&router, "nino", "clave-de-emergencia").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(cuerpo["debe_cambiar_password"], true);
        let token_nino = cuerpo["token"].as_str().unwrap().to_string();

        // El alumno la cambia como le parezca y la marca se apaga.
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&token_nino),
            Some(serde_json::json!({
                "actual": "clave-de-emergencia", "nueva": "la-mia-de-siempre"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cuerpo: {cuerpo}");
        let (estado, cuerpo) = intentar_login(&router, "nino", "la-mia-de-siempre").await;
        assert_eq!(estado, StatusCode::OK, "cuerpo: {cuerpo}");
        assert_eq!(
            cuerpo["debe_cambiar_password"], false,
            "el cambio propio apaga la marca (S12)"
        );
        let (id_nino_tras, emergencia, _, actualizada_por) = estado_credencial(&db, "nino");
        assert_eq!(emergencia, 0);
        assert_eq!(
            actualizada_por,
            Some(id_nino_tras),
            "el cambio propio se audita al propio alumno"
        );

        // Objetivo inexistente: 404. Objetivo que no es alumno: 422 con mensaje.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/profesor/usuarios/987654/credencial-emergencia",
            Some(&token_profe),
            Some(serde_json::json!({ "nueva": "otra-clave" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NOT_FOUND, "cuerpo: {cuerpo}");
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/profesor/usuarios/{id_profe}/credencial-emergencia"),
            Some(&token_profe),
            Some(serde_json::json!({ "nueva": "otra-clave" })),
        )
        .await;
        assert_eq!(estado, StatusCode::UNPROCESSABLE_ENTITY, "cuerpo: {cuerpo}");
        assert!(
            como_json(&cuerpo)["error"]
                .as_str()
                .unwrap_or_default()
                .contains("estudiante"),
            "mensaje en espanol: {cuerpo}"
        );
        // El docente sigue entrando con su propia clave: no se toco.
        assert_eq!(
            intentar_login(&router, "profe", "clave1").await.0,
            StatusCode::OK
        );

        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn nomina_y_reset_rechazan_roles_ajenos() {
        // S1/S6/S11: el estudiante no entra al panel docente ni toca la nomina;
        // el docente no hereda los poderes del admin.
        let (state, dir) = AppState::for_test("usr-perfil-guardias");
        let admin = token_admin(&state);
        let router = app(state);
        let token_estudiante = registrarse_y_entrar(&router, "nino", "Nino", "clave1").await;
        let token_profe = crear_docente_y_entrar(&router, &admin, "profe", "Profe", "clave2").await;

        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/usuarios",
            Some(&token_estudiante),
            None,
        )
        .await;
        assert_eq!(estado, StatusCode::FORBIDDEN, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/profesor/usuarios/1/credencial-emergencia",
            Some(&token_estudiante),
            Some(serde_json::json!({ "nueva": "clave3" })),
        )
        .await;
        assert_eq!(estado, StatusCode::FORBIDDEN, "cuerpo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/admin/usuarios/1/credencial",
            Some(&token_profe),
            Some(serde_json::json!({ "nueva": "clave4" })),
        )
        .await;
        assert_eq!(estado, StatusCode::FORBIDDEN, "cuerpo: {cuerpo}");

        // Sin token, el perfil propio sigue siendo 401 (no 403).
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me",
            None,
            Some(serde_json::json!({ "nombre": "Nadie" })),
        )
        .await;
        assert_eq!(estado, StatusCode::UNAUTHORIZED, "cuerpo: {cuerpo}");

        // ningun rechazo aplico la clave de emergencia: el alumno sigue entrando.
        assert_eq!(
            intentar_login(&router, "nino", "clave1").await.0,
            StatusCode::OK
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}

// ══════════════════════════════════╡═══════════
//  Tests HTTP de intentos persistidos y nómina (T4-T5, S5, S13)
// ══════════════════════════════════╡═══════════

#[cfg(test)]
mod http_intentos {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    const CLAVE: &str = "clave-de-prueba";

    /// Ejercita el router real: (estado, cuerpo crudo).
    async fn pedir(
        router: &Router,
        metodo: &str,
        uri: &str,
        token: Option<&str>,
        cuerpo: Option<serde_json::Value>,
    ) -> (StatusCode, String) {
        let mut builder = Request::builder()
            .method(metodo)
            .uri(uri)
            // `/api/login` limita por IP (T11): cada petición de test sale de una
            // IP distinta para no agotar el límite por accidente.
            .extension(ConnectInfo(ip_de_prueba()))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let request = match cuerpo {
            Some(json) => builder.body(Body::from(json.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("peticion HTTP construible");

        let respuesta = router
            .clone()
            .oneshot(request)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn como_json(cuerpo: &str) -> serde_json::Value {
        serde_json::from_str(cuerpo).unwrap_or_else(|e| panic!("JSON invalido: {cuerpo} ({e})"))
    }

    /// Token del admin del dispositivo, como lo emite `/admin/login` (sin rol).
    fn token_admin(state: &AppState) -> String {
        auth::create_token("admin", &state.db.jwt_secret).expect("token de admin")
    }

    /// Autentica una cuenta existente y devuelve su token.
    async fn entrar(router: &Router, usuario: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": usuario, "password": CLAVE })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "login de {usuario}: {cuerpo}");
        como_json(&cuerpo)["token"]
            .as_str()
            .expect("token en la respuesta de login")
            .to_string()
    }

    /// Auto-registro de un estudiante (S3) seguido de login.
    async fn alta_estudiante(router: &Router, usuario: &str, nombre: &str, grado: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": usuario, "nombre": nombre, "password": CLAVE, "grado": grado
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        entrar(router, usuario).await
    }

    /// Alta de un docente por el admin (S1) y su token.
    async fn alta_docente(router: &Router, admin: &str, usuario: &str, nombre: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/admin/usuarios",
            Some(admin),
            Some(serde_json::json!({
                "usuario": usuario, "nombre": nombre, "password": CLAVE
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        entrar(router, usuario).await
    }

    /// Cuestionario de una pregunta cuya respuesta correcta es la opcion 1.
    ///
    /// `mostrar_respuestas: true` conserva las aserciones sobre `detalle` que ya
    /// existian antes de S18: con el interruptor apagado el servidor manda la
    /// lista vacia, y ese es el caso que prueban los tests de S18 aparte.
    fn cuerpo_quiz(titulo: &str) -> serde_json::Value {
        cuerpo_quiz_decisiones(titulo, None, true)
    }

    /// El mismo cuestionario con las dos decisiones del docente (S17, S18).
    /// `intentos: None` es «los que quiera»; `Some(1)`, «un solo intento».
    fn cuerpo_quiz_decisiones(
        titulo: &str,
        intentos: Option<i64>,
        mostrar_respuestas: bool,
    ) -> serde_json::Value {
        serde_json::json!({
            "titulo": titulo,
            "descripcion": "Practica de sumas",
            "tema": "Matematicas",
            "intentos_permitidos": intentos,
            "mostrar_respuestas": mostrar_respuestas,
            "preguntas": [{
                "type": "choice",
                "text": "2 + 2",
                "options": ["3", "4"],
                "answer": 1,
                "time": 20
            }]
        })
    }

    /// Crea y publica un cuestionario; devuelve su id.
    async fn quiz_publicado(router: &Router, token: &str, titulo: &str) -> i64 {
        crear_y_publicar(router, token, cuerpo_quiz(titulo)).await
    }

    /// Crea un cuestionario ya armado, lo publica y devuelve su id.
    async fn crear_y_publicar(router: &Router, token: &str, cuerpo: serde_json::Value) -> i64 {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/profesor/quizzes",
            Some(token),
            Some(cuerpo),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "crear quiz: {cuerpo}");
        let id = como_json(&cuerpo)["id"].as_i64().expect("id del quiz");

        let (estado, cuerpo) = pedir(
            router,
            "PUT",
            &format!("/api/profesor/quizzes/{id}/publicacion"),
            Some(token),
            Some(serde_json::json!({ "publicado": true })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "publicar quiz: {cuerpo}");
        id
    }

    /// Entrega con la respuesta correcta de `cuerpo_quiz`.
    fn entrega(clave: Option<&str>) -> serde_json::Value {
        match clave {
            Some(clave) => serde_json::json!({ "respuestas": [1], "clave_idempotencia": clave }),
            None => serde_json::json!({ "respuestas": [1] }),
        }
    }

    fn filas_intentos(db: &Database) -> i64 {
        db.conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM intentos", [], |r| r.get(0))
            .unwrap()
    }

    /// Intentos guardados de un alumno concreto: un rechazo no puede moverlo.
    fn intentos_del_estudiante(db: &Database, usuario: &str) -> i64 {
        db.conn()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM intentos i JOIN usuarios u ON u.id = i.usuario_id \
                 WHERE u.usuario = ?1",
                [usuario],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// Inserta un cuestionario directamente, con el `propietario` que se pida.
    ///
    /// Es la forma de reproducir una fila heredada: los cuestionarios viejos
    /// llevan `propietario = 'admin'` y el alta normal nunca lo escribe asi.
    fn quiz_de_propietario(db: &Database, titulo: &str, propietario: &str) -> i64 {
        let conn = db.conn().unwrap();
        conn.execute(
            "INSERT INTO quizzes (titulo, descripcion, tema, preguntas, propietario) \
             VALUES (?1, '', 'Matematicas', ?2, ?3)",
            rusqlite::params![
                titulo,
                r#"[{"type":"choice","text":"2 + 2","options":["3","4"],"answer":1,"time":20}]"#,
                propietario
            ],
        )
        .expect("insertar cuestionario heredado");
        conn.last_insert_rowid()
    }

    /// Inserta una cuenta como existiria antes de A6 (usuario ya reservado).
    ///
    /// La credencial es bcrypt de verdad para poder entrar por `/api/login`: lo
    /// que se prueba no es el alta (que ahora lo rechaza) sino lo que esa cuenta
    /// ya creada puede o no heredar.
    fn cuenta_heredada(db: &Database, usuario: &str, rol: &str, nombre: &str) {
        let hash = bcrypt::hash(CLAVE, 10).expect("hash de prueba");
        db.conn()
            .unwrap()
            .execute(
                "INSERT INTO usuarios (usuario, nombre, rol, credencial_hash) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![usuario, nombre, rol, hash],
            )
            .expect("insertar cuenta heredada");
    }

    /// Titulos de una lista de cuestionarios del panel docente.
    fn titulos(lista: &serde_json::Value) -> Vec<String> {
        lista
            .as_array()
            .unwrap_or_else(|| panic!("la lista de quizzes debe ser una lista: {lista}"))
            .iter()
            .map(|q| q["titulo"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    #[tokio::test]
    async fn responder_sin_token_es_401_y_las_rutas_publicas_siguen_sin_token() {
        // S13: el intento exige sesion. Sin token no se califica ni se guarda.
        let (state, dir) = AppState::for_test("int-sin-token");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = quiz_publicado(&router, &admin, "Sumas ocultas").await;

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            None,
            Some(entrega(None)),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::UNAUTHORIZED,
            "responder sin token debe ser 401: {cuerpo}"
        );
        assert_eq!(filas_intentos(&db), 0, "un rechazo no deja intentos");

        // Diferencial: las rutas publicas del mismo bloque de cuestionarios se
        // quedan como estaban (solo cambia `responder`).
        for uri in [
            "/api/quizzes".to_string(),
            format!("/api/quizzes/{id}/jugar"),
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", &uri, None, None).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "{uri} debe seguir siendo publica: {cuerpo}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn intento_de_estudiante_se_persiste_y_el_numero_correlaciona() {
        // S13: con token de estudiante el intento se guarda, y el segundo es el 2.
        let (state, dir) = AppState::for_test("int-estudiante");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = quiz_publicado(&router, &admin, "Sumas del aula").await;
        let token = alta_estudiante(&router, "ana", "Ana Perez", "5°").await;

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            Some(&token),
            Some(entrega(None)),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "primer intento: {cuerpo}");
        let primero = como_json(&cuerpo);
        assert_eq!(primero["porcentaje"], 100);
        assert_eq!(primero["correctas"], 1);
        assert_eq!(primero["total"], 1);
        assert_eq!(primero["detalle"], serde_json::json!([true]));
        assert_eq!(primero["persistido"], true);
        assert_eq!(primero["numero"], 1);
        assert!(primero["intento_id"].as_i64().unwrap_or(0) > 0);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            Some(&token),
            Some(entrega(None)),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "segundo intento: {cuerpo}");
        let segundo = como_json(&cuerpo);
        assert_eq!(segundo["persistido"], true);
        assert_eq!(
            segundo["numero"], 2,
            "el numero correlaciona por (quiz, alumno)"
        );
        assert_ne!(segundo["intento_id"], primero["intento_id"]);

        assert_eq!(filas_intentos(&db), 2, "dos envios, dos intentos");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn reenviar_la_misma_clave_devuelve_el_intento_guardado_y_no_duplica() {
        // S13: mismo idempotency key = mismo intento, sin error y sin fila nueva.
        let (state, dir) = AppState::for_test("int-replay");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = quiz_publicado(&router, &admin, "Sumas sin red").await;
        let token = alta_estudiante(&router, "beto", "Beto Ipuana", "3°").await;

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            Some(&token),
            Some(entrega(Some("clave-1"))),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "primer envio: {cuerpo}");
        let guardado = como_json(&cuerpo);
        assert_eq!(guardado["persistido"], true);
        assert_eq!(guardado["numero"], 1);

        for _ in 0..2 {
            let (estado, cuerpo) = pedir(
                &router,
                "POST",
                &format!("/api/quizzes/{id}/responder"),
                Some(&token),
                Some(entrega(Some("clave-1"))),
            )
            .await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "el reenvio no puede fallar: {cuerpo}"
            );
            let repetido = como_json(&cuerpo);
            assert_eq!(repetido["persistido"], true);
            assert_eq!(repetido["numero"], 1);
            assert_eq!(
                repetido["intento_id"], guardado["intento_id"],
                "el reenvio devuelve el mismo intento"
            );
            assert_eq!(repetido["porcentaje"], guardado["porcentaje"]);
            assert_eq!(repetido["detalle"], guardado["detalle"]);
        }
        assert_eq!(
            filas_intentos(&db),
            1,
            "la clave evita el intento duplicado"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn un_solo_intento_rechaza_el_segundo_envio_y_el_reenvio_sigue_funcionando() {
        // S17: el docente puede dejar la actividad en «un solo intento». Se
        // cuenta por filas guardadas, asi que el segundo envio con clave nueva
        // es 409 y no deja fila, mientras el reenvio de la primera clave sigue
        // devolviendo su intento y no gasta uno nuevo.
        let (state, dir) = AppState::for_test("int-unico");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = crear_y_publicar(
            &router,
            &admin,
            cuerpo_quiz_decisiones("Sumas de un intento", Some(1), true),
        )
        .await;
        let token = alta_estudiante(&router, "ana", "Ana Perez", "5°").await;
        let ruta = format!("/api/quizzes/{id}/responder");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(entrega(Some("clave-1"))),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el primer intento se guarda: {cuerpo}"
        );
        let primero = como_json(&cuerpo);
        assert_eq!(primero["persistido"], true);
        assert_eq!(primero["numero"], 1);
        assert_eq!(intentos_del_estudiante(&db, "ana"), 1);

        // Clave nueva: es un intento distinto, y ya no le queda ninguno.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(entrega(Some("clave-2"))),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::CONFLICT,
            "el segundo intento se rechaza: {cuerpo}"
        );
        let rechazo = como_json(&cuerpo);
        let mensaje = rechazo["error"].as_str().unwrap_or("");
        assert!(
            mensaje.contains("intento"),
            "el rechazo explica el motivo en espanol: {cuerpo}"
        );
        assert_eq!(
            intentos_del_estudiante(&db, "ana"),
            1,
            "el rechazo no deja un intento nuevo"
        );
        assert_eq!(filas_intentos(&db), 1, "la tabla entera queda igual");

        // La misma clave de la primera vez: es el mismo intento, no un 409.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(entrega(Some("clave-1"))),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el reenvio no puede chocar con el techo: {cuerpo}"
        );
        let repetido = como_json(&cuerpo);
        assert_eq!(repetido["intento_id"], primero["intento_id"]);
        assert_eq!(repetido["numero"], 1);
        assert_eq!(filas_intentos(&db), 1, "el reenvio no duplica");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn intentos_ilimitados_guardan_varios_con_numero_correlativo() {
        // S17: «los que quiera» se guarda como NULL en la columna. Varios
        // envios del mismo alumno persisten y el numero correlaciona.
        let (state, dir) = AppState::for_test("int-ilimitado");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = crear_y_publicar(
            &router,
            &admin,
            cuerpo_quiz_decisiones("Sumas ilimitadas", None, true),
        )
        .await;
        let token = alta_estudiante(&router, "beto", "Beto Ipuana", "3°").await;
        let ruta = format!("/api/quizzes/{id}/responder");

        for (posicion, clave) in ["ilim-1", "ilim-2", "ilim-3"].into_iter().enumerate() {
            let (estado, cuerpo) = pedir(
                &router,
                "POST",
                &ruta,
                Some(&token),
                Some(entrega(Some(clave))),
            )
            .await;
            assert_eq!(estado, StatusCode::OK, "envio {clave}: {cuerpo}");
            let intento = como_json(&cuerpo);
            assert_eq!(intento["persistido"], true);
            assert_eq!(
                intento["numero"],
                serde_json::json!(posicion + 1),
                "el numero correlaciona por (quiz, alumno): {cuerpo}"
            );
        }
        assert_eq!(
            intentos_del_estudiante(&db, "beto"),
            3,
            "sin techo, los tres envios se guardan"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn sin_mostrar_respuestas_el_servidor_no_manda_el_detalle() {
        // S18: con el interruptor apagado el detalle viaja vacio -en el envio y
        // en el reenvio- pero el puntaje sigue siendo el real. Ocultarlo solo en
        // el navegador dejaria el arreglo legible desde la consola.
        let (state, dir) = AppState::for_test("int-sin-detalle");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let oculto = crear_y_publicar(
            &router,
            &admin,
            cuerpo_quiz_decisiones("Sumas sin respuestas", None, false),
        )
        .await;
        let token = alta_estudiante(&router, "carla", "Carla Uriana", "4°").await;
        let ruta = format!("/api/quizzes/{oculto}/responder");

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(entrega(Some("oculto-1"))),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el envio normal sigue guardando: {cuerpo}"
        );
        let guardado = como_json(&cuerpo);
        assert_eq!(
            guardado["detalle"],
            serde_json::json!([]),
            "detalle vacio: {cuerpo}"
        );
        assert_eq!(
            guardado["porcentaje"], 100,
            "el puntaje no se toca: {cuerpo}"
        );
        assert_eq!(
            guardado["correctas"], 1,
            "las correctas no se tocan: {cuerpo}"
        );
        assert_eq!(guardado["total"], 1);
        assert_eq!(guardado["persistido"], true);

        // Tambien en la ruta idempotente, que recalcula el detalle.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(entrega(Some("oculto-1"))),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el reenvio responde igual: {cuerpo}"
        );
        let repetido = como_json(&cuerpo);
        assert_eq!(
            repetido["detalle"],
            serde_json::json!([]),
            "detalle vacio: {cuerpo}"
        );
        assert_eq!(repetido["numero"], 1);
        assert_eq!(repetido["porcentaje"], 100);
        assert_eq!(filas_intentos(&db), 1, "el reenvio no duplica");

        // Encendido: un booleano por pregunta, como siempre.
        let mut visible = cuerpo_quiz_decisiones("Sumas con respuestas", None, true);
        visible["preguntas"]
            .as_array_mut()
            .expect("preguntas")
            .push(serde_json::json!({
                "type": "truefalse",
                "text": "El sol es una estrella",
                "options": ["Verdadero", "Falso"],
                "answer": 0,
                "time": 20
            }));
        let visible = crear_y_publicar(&router, &admin, visible).await;

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{visible}/responder"),
            Some(&token),
            Some(serde_json::json!({ "respuestas": [1, 0], "clave_idempotencia": "visible-1" })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "envio con detalle: {cuerpo}");
        let con_detalle = como_json(&cuerpo);
        let detalle = con_detalle["detalle"]
            .as_array()
            .unwrap_or_else(|| panic!("detalle debe ser lista: {cuerpo}"));
        assert_eq!(detalle.len(), 2, "un booleano por pregunta: {cuerpo}");
        assert_eq!(con_detalle["detalle"], serde_json::json!([true, true]));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn crear_y_actualizar_quiz_persiste_las_decisiones_del_docente() {
        // S17/S18: el modo de intentos y el interruptor de respuestas viajan en
        // el payload y se leen igual al volver a abrir el cuestionario. Un valor
        // fuera de rango se rechaza sin reescribir lo guardado.
        let (state, dir) = AppState::for_test("int-config-quiz");
        let admin = token_admin(&state);
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/api/profesor/quizzes",
            Some(&admin),
            Some(cuerpo_quiz_decisiones("Sumas configuradas", Some(1), false)),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "crear: {cuerpo}");
        let creado = como_json(&cuerpo);
        assert_eq!(creado["intentos_permitidos"], 1, "crear: {cuerpo}");
        assert_eq!(creado["mostrar_respuestas"], false, "crear: {cuerpo}");
        let id = creado["id"].as_i64().expect("id del quiz");
        let ruta = format!("/api/profesor/quizzes/{id}");

        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "leer: {cuerpo}");
        let leido = como_json(&cuerpo);
        assert_eq!(leido["intentos_permitidos"], 1, "leer: {cuerpo}");
        assert_eq!(leido["mostrar_respuestas"], false, "leer: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &ruta,
            Some(&admin),
            Some(cuerpo_quiz_decisiones("Sumas configuradas", None, true)),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "actualizar: {cuerpo}");
        let actualizado = como_json(&cuerpo);
        assert!(
            actualizado["intentos_permitidos"].is_null(),
            "ilimitado se lee como null: {cuerpo}"
        );
        assert_eq!(actualizado["mostrar_respuestas"], true, "{cuerpo}");

        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "releer: {cuerpo}");
        let leido = como_json(&cuerpo);
        assert!(
            leido["intentos_permitidos"].is_null(),
            "el cambio se persiste: {cuerpo}"
        );
        assert_eq!(leido["mostrar_respuestas"], true, "{cuerpo}");

        // 0, -1 y 101 no son conteos validos: 422 y nada se reescribe.
        for invalido in [0_i64, -1, 101] {
            let (estado, cuerpo) = pedir(
                &router,
                "PUT",
                &ruta,
                Some(&admin),
                Some(cuerpo_quiz_decisiones(
                    "Sumas configuradas",
                    Some(invalido),
                    false,
                )),
            )
            .await;
            assert_eq!(
                estado,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{invalido} intentos deben rechazarse: {cuerpo}"
            );
            let mensaje = como_json(&cuerpo)["error"]
                .as_str()
                .unwrap_or("")
                .to_string();
            assert!(
                mensaje.contains("intentos"),
                "el mensaje habla de intentos en espanol: {cuerpo}"
            );

            let (_, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
            let guardado = como_json(&cuerpo);
            assert!(
                guardado["intentos_permitidos"].is_null(),
                "el rechazo no reescribe el modo guardado: {cuerpo}"
            );
            assert_eq!(
                guardado["mostrar_respuestas"], true,
                "el rechazo no reescribe el interruptor: {cuerpo}"
            );
        }

        // Frontera aceptada: 100.
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &ruta,
            Some(&admin),
            Some(cuerpo_quiz_decisiones(
                "Sumas configuradas",
                Some(100),
                false,
            )),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "100 intentos es valido: {cuerpo}");
        let (_, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        let leido = como_json(&cuerpo);
        assert_eq!(leido["intentos_permitidos"], 100, "{cuerpo}");
        assert_eq!(leido["mostrar_respuestas"], false, "{cuerpo}");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn token_de_admin_califica_sin_persistir() {
        // S13: el admin califica (prueba de humo) pero no tiene fila en `usuarios`.
        let (state, dir) = AppState::for_test("int-admin");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = quiz_publicado(&router, &admin, "Sumas de prueba").await;

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            Some(&admin),
            Some(entrega(None)),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el admin debe poder calificar: {cuerpo}"
        );
        let resultado = como_json(&cuerpo);
        assert_eq!(resultado["porcentaje"], 100);
        assert_eq!(resultado["correctas"], 1);
        assert_eq!(resultado["detalle"], serde_json::json!([true]));
        assert_eq!(resultado["persistido"], false);
        assert_eq!(resultado["intento_id"], serde_json::Value::Null);
        assert_eq!(resultado["numero"], serde_json::Value::Null);
        assert!(
            resultado["motivo"].as_str().is_some_and(|m| !m.is_empty()),
            "el motivo explica por que no se guardo: {cuerpo}"
        );
        assert_eq!(filas_intentos(&db), 0, "el admin no deja intentos");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn participantes_se_derivan_de_los_intentos_y_respetan_al_dueno() {
        // S5: la nomina es quien envio al menos un intento en ESA actividad.
        let (state, dir) = AppState::for_test("part-nomina");
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe", "Profe Uno").await;
        let otro = alta_docente(&router, &admin, "profe2", "Profe Dos").await;
        let id = quiz_publicado(&router, &profe, "Sumas de la nomina").await;
        let ruta = format!("/api/profesor/quizzes/{id}/participantes");

        let ana = alta_estudiante(&router, "ana", "Ana Perez", "5°").await;
        let beto = alta_estudiante(&router, "beto", "Beto Ipuana", "3°").await;
        let _carla = alta_estudiante(&router, "carla", "Carla Uriana", "4°").await;

        for token in [&ana, &ana, &beto] {
            let (estado, cuerpo) = pedir(
                &router,
                "POST",
                &format!("/api/quizzes/{id}/responder"),
                Some(token),
                Some(entrega(None)),
            )
            .await;
            assert_eq!(estado, StatusCode::OK, "intento: {cuerpo}");
        }

        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&profe), None).await;
        assert_eq!(estado, StatusCode::OK, "nomina del dueno: {cuerpo}");
        let nomina = como_json(&cuerpo);
        assert_eq!(nomina["quiz_id"], id);
        let participantes = nomina["participantes"]
            .as_array()
            .unwrap_or_else(|| panic!("participantes debe ser lista: {cuerpo}"));
        assert_eq!(participantes.len(), 2, "solo quien intento: {cuerpo}");
        assert_eq!(participantes[0]["usuario"], "ana");
        assert_eq!(participantes[0]["nombre"], "Ana Perez");
        assert_eq!(participantes[0]["grado"], "5°");
        assert_eq!(participantes[0]["intentos"], 2);
        assert_eq!(participantes[0]["mejor_porcentaje"], 100.0);
        assert!(
            participantes[0]["ultimo_enviado_en"]
                .as_str()
                .is_some_and(|v| !v.is_empty()),
            "la nomina dice cuando fue el ultimo envio: {cuerpo}"
        );
        assert_eq!(participantes[1]["usuario"], "beto");
        assert_eq!(participantes[1]["intentos"], 1);
        assert_eq!(nomina["total"], 2);

        // El dueno de otro cuestionario no ve esta nomina.
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&otro), None).await;
        assert_eq!(
            estado,
            StatusCode::FORBIDDEN,
            "otro docente no ve la nomina ajena: {cuerpo}"
        );

        // El admin del dispositivo ve cualquiera.
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "el admin ve la nomina: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["total"], 2);

        // Un estudiante no entra al panel docente (guardia de rol existente).
        let (estado, _) = pedir(&router, "GET", &ruta, Some(&ana), None).await;
        assert_eq!(estado, StatusCode::FORBIDDEN, "el alumno no ve la nomina");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn participantes_revalidan_el_rol_en_la_base_no_en_el_jwt() {
        // S15 / R1-002: el token es una foto; la fila `usuarios` es la verdad.
        // Un docente cuyo rol se revocó en la base no puede seguir leyendo la
        // nómina con el token viejo, que todavía dice `docente`.
        let (state, dir) = AppState::for_test("part-rol-base");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe", "Profe Uno").await;
        let otro = alta_docente(&router, &admin, "profe2", "Profe Dos").await;
        let id = quiz_publicado(&router, &profe, "Sumas del dueno").await;
        let ruta = format!("/api/profesor/quizzes/{id}/participantes");

        // Un participante real, para que la nómina tenga algo que filtrar.
        let ana = alta_estudiante(&router, "ana", "Ana Perez", "5°").await;
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            Some(&ana),
            Some(entrega(None)),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "intento de ana: {cuerpo}");

        // El dueño del cuestionario sigue leyendo su nómina.
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&profe), None).await;
        assert_eq!(estado, StatusCode::OK, "el dueno ve su nomina: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["total"], 1);

        // Un segundo docente no.
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&otro), None).await;
        assert_eq!(
            estado,
            StatusCode::FORBIDDEN,
            "otro docente no ve la nomina ajena: {cuerpo}"
        );

        // El admin del dispositivo (sin fila en `usuarios`) sigue viendo cualquiera.
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "el admin ve la nomina: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["total"], 1);

        // El hallazgo: se revoca el rol en la base y el token ya emitido sigue
        // diciendo `docente`. La nómina debe cerrarse igual.
        db.conn()
            .unwrap()
            .execute(
                "UPDATE usuarios SET rol = 'estudiante' WHERE usuario = 'profe'",
                [],
            )
            .unwrap();
        let claims =
            auth::decode_token(&profe, &db.jwt_secret).expect("el token de docente se decodifica");
        assert_eq!(
            claims.rol.as_deref(),
            Some("docente"),
            "el token emitido sigue declarando docente"
        );
        assert_eq!(
            db.id_y_rol_usuario("profe")
                .unwrap()
                .map(|(_, rol)| rol)
                .as_deref(),
            Some("estudiante"),
            "la base ya lo tiene como estudiante"
        );

        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&profe), None).await;
        assert_eq!(
            estado,
            StatusCode::FORBIDDEN,
            "un rol revocado en la base no lee la nomina: {cuerpo}"
        );
        assert!(
            cuerpo.contains("error"),
            "el rechazo explica el motivo: {cuerpo}"
        );
        assert!(
            !cuerpo.contains("Ana Perez") && !cuerpo.contains("ana"),
            "el rechazo no filtra nombres ni usuarios de la nomina: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn responder_rechaza_mas_de_200_respuestas_y_no_persiste_nada() {
        // S15 / R1-001: la cantidad de respuestas tiene techo y el rechazo no
        // deja fila. Una entrega más corta que el cuestionario sigue calificando
        // las preguntas faltantes como incorrectas: el techo cuenta, no compara.
        let (state, dir) = AppState::for_test("int-techo-cantidad");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = quiz_publicado(&router, &admin, "Sumas con techo").await;
        let token = alta_estudiante(&router, "ana", "Ana Perez", "5°").await;
        let ruta = format!("/api/quizzes/{id}/responder");

        // Exactamente 200 respuestas: el techo se acepta.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(serde_json::json!({ "respuestas": vec![serde_json::json!(1); 200] })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "200 respuestas se aceptan: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["persistido"], true);
        assert_eq!(intentos_del_estudiante(&db, "ana"), 1);

        // 201: 400 y el contador del alumno no se mueve.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(serde_json::json!({ "respuestas": vec![serde_json::json!(1); 201] })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::BAD_REQUEST,
            "201 respuestas deben rechazarse: {cuerpo}"
        );
        assert!(
            cuerpo.contains("200"),
            "el mensaje dice el máximo de respuestas: {cuerpo}"
        );
        assert_eq!(
            intentos_del_estudiante(&db, "ana"),
            1,
            "el rechazo no deja un intento nuevo"
        );
        assert_eq!(filas_intentos(&db), 1, "la tabla entera queda igual");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn responder_rechaza_una_entrega_de_mas_de_16_kib_y_no_persiste_nada() {
        // S15 / R1-001: el techo son los bytes UTF-8 del JSON serializado de
        // `respuestas`. Una sola respuesta de texto largo alcanza; el envío
        // normal sigue guardando igual.
        let (state, dir) = AppState::for_test("int-techo-bytes");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);
        let id = quiz_publicado(&router, &admin, "Sumas de texto").await;
        let token = alta_estudiante(&router, "beto", "Beto Ipuana", "3°").await;
        let ruta = format!("/api/quizzes/{id}/responder");

        // Envío normal: sigue guardando (PRESERVE de S13).
        let (estado, cuerpo) =
            pedir(&router, "POST", &ruta, Some(&token), Some(entrega(None))).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "un envio normal sigue guardando: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["persistido"], true);
        assert_eq!(intentos_del_estudiante(&db, "beto"), 1);

        // Frontera exacta: `["..."]` ocupa 4 bytes más que el texto.
        // 16384 bytes se aceptan; 16385 se rechazan.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(serde_json::json!({ "respuestas": ["x".repeat(16384 - 4)] })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "16 KiB exactos se aceptan: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["persistido"], true);
        assert_eq!(intentos_del_estudiante(&db, "beto"), 2);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &ruta,
            Some(&token),
            Some(serde_json::json!({ "respuestas": ["x".repeat(16384 - 3)] })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::PAYLOAD_TOO_LARGE,
            "16385 bytes deben rechazarse: {cuerpo}"
        );
        assert!(
            cuerpo.contains("16384"),
            "el mensaje dice el máximo en bytes: {cuerpo}"
        );
        assert_eq!(
            intentos_del_estudiante(&db, "beto"),
            2,
            "el rechazo no deja un intento nuevo"
        );
        assert_eq!(filas_intentos(&db), 2, "la tabla entera queda igual");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn quiz_heredado_con_propietario_admin_no_se_hereda_por_nombre() {
        // A6: `quizzes.propietario` es texto libre y los cuestionarios heredados
        // lo llevan en `"admin"`, que es tambien el `usuario` del admin del
        // dispositivo. Una cuenta educativa llamada `admin` (creada antes de que
        // el nombre fuera reservado) no hereda esa propiedad: la sesion del
        // administrador se reconoce por su rol, no por el nombre.
        let (state, dir) = AppState::for_test("quiz-propietario-admin");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe", "Profe Uno").await;
        let otro = alta_docente(&router, &admin, "profe2", "Profe Dos").await;
        // Fila anterior a A6: un docente con el usuario que hoy es reservado.
        cuenta_heredada(&db, "admin", "docente", "Docente Heredado");
        let heredado = entrar(&router, "admin").await;

        let ajeno = quiz_de_propietario(&db, "Cuestionario heredado", "admin");
        let propio = quiz_publicado(&router, &profe, "Sumas del docente").await;

        // 1. La lista del docente trae solo lo suyo: el texto `"admin"` no se hereda.
        let (estado, cuerpo) =
            pedir(&router, "GET", "/api/profesor/quizzes", Some(&profe), None).await;
        assert_eq!(estado, StatusCode::OK, "lista del docente: {cuerpo}");
        assert_eq!(
            titulos(&como_json(&cuerpo)),
            vec!["Sumas del docente".to_string()],
            "el docente ve sus quizzes y no los heredados: {cuerpo}"
        );

        // La cuenta educativa que se llama `admin` tampoco lo hereda.
        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/quizzes",
            Some(&heredado),
            None,
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "lista de la cuenta heredada: {cuerpo}"
        );
        assert!(
            titulos(&como_json(&cuerpo)).is_empty(),
            "un nombre no transfiere la propiedad: {cuerpo}"
        );

        // El admin del dispositivo si lo ve: lo que el admin puede hacer no cambia.
        let (estado, cuerpo) =
            pedir(&router, "GET", "/api/profesor/quizzes", Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "lista del admin: {cuerpo}");
        assert!(
            titulos(&como_json(&cuerpo)).contains(&"Cuestionario heredado".to_string()),
            "el admin sigue viendo el cuestionario heredado: {cuerpo}"
        );

        // 2. La nomina del cuestionario heredado: 403 para toda cuenta educativa.
        let ruta = format!("/api/profesor/quizzes/{ajeno}/participantes");
        for token in [&profe, &heredado] {
            let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(token), None).await;
            assert_eq!(
                estado,
                StatusCode::FORBIDDEN,
                "ninguna cuenta educativa lee la nomina ajena: {cuerpo}"
            );
        }
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el admin sigue viendo la nomina: {cuerpo}"
        );

        // 3. Leer y escribir el cuestionario heredado tampoco se hereda: 404 y la
        //    fila queda intacta (el admin la sigue operando igual).
        let ruta = format!("/api/profesor/quizzes/{ajeno}");
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&heredado), None).await;
        assert_eq!(estado, StatusCode::NOT_FOUND, "leer ajeno: {cuerpo}");
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &ruta,
            Some(&heredado),
            Some(cuerpo_quiz("Secuestrado")),
        )
        .await;
        assert_eq!(estado, StatusCode::NOT_FOUND, "reescribir ajeno: {cuerpo}");
        let (estado, cuerpo) = pedir(&router, "DELETE", &ruta, Some(&heredado), None).await;
        assert_eq!(estado, StatusCode::NOT_FOUND, "borrar ajeno: {cuerpo}");
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&admin), None).await;
        assert_eq!(estado, StatusCode::OK, "la fila sigue ahi: {cuerpo}");
        assert_eq!(
            como_json(&cuerpo)["titulo"],
            "Cuestionario heredado",
            "ni el titulo ni la propiedad cambiaron: {cuerpo}"
        );

        // 4. PRESERVE: los cuestionarios propios del docente siguen siendo suyos.
        let ruta = format!("/api/profesor/quizzes/{propio}/participantes");
        let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(&profe), None).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el dueno sigue leyendo su nomina: {cuerpo}"
        );
        for token in [&otro, &heredado] {
            let (estado, cuerpo) = pedir(&router, "GET", &ruta, Some(token), None).await;
            assert_eq!(
                estado,
                StatusCode::FORBIDDEN,
                "el quiz de un docente no es de otro: {cuerpo}"
            );
        }
        let ruta = format!("/api/profesor/quizzes/{propio}");
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &ruta,
            Some(&profe),
            Some(cuerpo_quiz("Sumas del docente (editado)")),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el dueno sigue editando lo suyo: {cuerpo}"
        );
        assert_eq!(
            como_json(&cuerpo)["titulo"],
            "Sumas del docente (editado)",
            "la edicion del dueno se guarda: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}

// ══════════════════════════════════════════════
//  Tests HTTP del alcance de `/admin` (T10)
// ══════════════════════════════════════════════

#[cfg(test)]
mod http_admin_alcance {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    /// Texto exacto de la guardia de rol (`auth::RolMiddleware`).
    const MENSAJE_403: &str = "Este rol no tiene acceso a esta sección";
    /// Contraseña del admin del dispositivo que siembra `AppState::for_test`.
    const PASSWORD_ADMIN: &str = "test-password-segura-1234";

    /// Ejercita el router real: (estado, cuerpo crudo).
    async fn pedir(
        router: &Router,
        metodo: &str,
        uri: &str,
        token: Option<&str>,
        cuerpo: Option<serde_json::Value>,
    ) -> (StatusCode, String) {
        let mut builder = Request::builder()
            .method(metodo)
            .uri(uri)
            .extension(ConnectInfo(ip_de_prueba()))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let request = match cuerpo {
            Some(json) => builder.body(Body::from(json.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("peticion HTTP construible");

        let respuesta = router
            .clone()
            .oneshot(request)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn como_json(cuerpo: &str) -> serde_json::Value {
        serde_json::from_str(cuerpo).unwrap_or_else(|e| panic!("JSON invalido: {cuerpo} ({e})"))
    }

    /// Token del admin del dispositivo, como lo emite `/admin/login` (sin rol).
    fn token_admin(state: &AppState) -> String {
        auth::create_token("admin", &state.db.jwt_secret).expect("token de admin")
    }

    /// Login contra `usuarios` (`/api/login`): devuelve el token emitido.
    async fn entrar(router: &Router, usuario: &str, password: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": usuario, "password": password })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "login de {usuario}: {cuerpo}");
        como_json(&cuerpo)["token"]
            .as_str()
            .expect("token en la respuesta de login")
            .to_string()
    }

    /// Alta de docente por el admin (S1) y su token de `/api/login`.
    async fn alta_docente(router: &Router, admin: &str, usuario: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/admin/usuarios",
            Some(admin),
            Some(serde_json::json!({
                "usuario": usuario, "nombre": "Profe Uno", "password": "clave-docente"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        entrar(router, usuario, "clave-docente").await
    }

    /// Auto-registro de un estudiante (S3) y su token de `/api/login`.
    async fn alta_estudiante(router: &Router, usuario: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": usuario, "nombre": "Ana Perez", "password": "clave-nino"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        entrar(router, usuario, "clave-nino").await
    }

    #[tokio::test]
    async fn docente_y_estudiante_no_entran_a_ninguna_ruta_admin() {
        // T10: la guardia cubre TODO `/admin/*`, no solo `/admin/usuarios`.
        // S1: el admin del dispositivo es el único que administra el panel.
        let (state, dir) = AppState::for_test("admin-alcance-403");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let docente = alta_docente(&router, &admin, "profe").await;
        let estudiante = alta_estudiante(&router, "ana").await;

        // Lectura: ninguna sección del panel queda abierta a otro rol.
        for token in [&docente, &estudiante] {
            for uri in [
                "/admin/estadisticas",
                "/admin/dashboard",
                "/admin/usuarios",
                "/admin/contenido/status",
            ] {
                let (estado, cuerpo) = pedir(&router, "GET", uri, Some(token), None).await;
                assert_eq!(
                    estado,
                    StatusCode::FORBIDDEN,
                    "{uri} debe cerrarse a este rol (recibido {estado}): {cuerpo}"
                );
                assert_eq!(como_json(&cuerpo)["error"], MENSAJE_403, "{uri}: {cuerpo}");
            }
        }

        // Escritura: un docente tampoco da de alta docentes, y no deja filas.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&docente),
            Some(serde_json::json!({
                "usuario": "colado", "nombre": "Colado", "password": "clave3"
            })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::FORBIDDEN,
            "un docente no crea docentes: {cuerpo}"
        );
        assert_eq!(
            db.listar_usuarios_por_rol(Rol::Docente).unwrap().len(),
            1,
            "el rechazo no crea filas"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_token_de_admin_sin_rol_sigue_entrando_a_todo_admin() {
        // T10 diferencial: los tokens que emite `/admin/login` (`rol = None`) no
        // pierden ni una ruta. Una regresión aquí deja al admin fuera del panel.
        let (state, dir) = AppState::for_test("admin-alcance-preserva");
        let db = state.db.clone();
        let secret = state.db.jwt_secret.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let claims = auth::decode_token(&admin, &secret).expect("el token del admin se decodifica");
        assert_eq!(claims.rol, None, "el token del admin no lleva rol");

        for uri in [
            "/admin/dashboard",
            "/admin/estadisticas",
            "/admin/usuarios",
            "/admin/contenido/status",
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", uri, Some(&admin), None).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "{uri} debe seguir abierta al admin: {cuerpo}"
            );
        }

        // Y sigue pudiendo crear docentes (escritura del panel).
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&admin),
            Some(serde_json::json!({
                "usuario": "profe", "nombre": "Profe Uno", "password": "clave1"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "cuerpo: {cuerpo}");
        assert_eq!(db.listar_usuarios_por_rol(Rol::Docente).unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn admin_login_sigue_siendo_publico_y_su_token_abre_admin() {
        // T10: la guardia nueva no cubre `/admin/login`. Es la puerta que emite
        // el token del admin, así que no puede exigir token.
        let (state, dir) = AppState::for_test("admin-login-publico");
        let secret = state.db.jwt_secret.clone();
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/login",
            None,
            Some(serde_json::json!({ "usuario": "admin", "password": PASSWORD_ADMIN })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "sin token: {cuerpo}");
        let json = como_json(&cuerpo);
        assert_eq!(json["rol"], "admin");
        let token = json["token"].as_str().expect("token").to_string();

        let claims = auth::decode_token(&token, &secret).expect("el token emitido se decodifica");
        assert_eq!(claims.sub, "admin");
        assert_eq!(claims.rol, None, "el token del admin sigue sin rol");

        // Ese token atraviesa la guardia del nest.
        let (estado, cuerpo) =
            pedir(&router, "GET", "/admin/estadisticas", Some(&token), None).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el token emitido abre /admin/estadisticas: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}

// ══════════════════════════════════════════════
//  Tests HTTP del límite de `POST /api/login` (T11 y T18)
//
//  T18/S16: `/api/login` se limita en dos ejes independientes —la cuenta y el
//  dispositivo— y `/admin/login` conserva su limitador único de 5 por minuto
//  por IP.
// ══════════════════════════════════════════════

#[cfg(test)]
mod http_login_limite {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    /// Mismo texto que devuelve `/admin/login` al exceder el límite.
    const MSG_LIMITE: &str = "Demasiados intentos. Espera 1 minuto y vuelve a intentar.";
    /// Contraseña de la cuenta que crea el auto-registro de prueba.
    const CLAVE: &str = "clave-nino";
    /// Contraseña inicial del admin del dispositivo (`AppState::for_test`).
    const CLAVE_ADMIN: &str = "test-password-segura-1234";
    /// Eje cuenta (S16): 5 intentos por minuto y por usuario normalizado.
    const LIMITE_CUENTA: usize = 5;
    /// Eje dispositivo (S16): 20 por minuto y por IP, para que un aula que
    /// comparte una tablet no se bloquee a sí misma.
    const LIMITE_DISPOSITIVO: usize = 20;

    /// Una petición de login a `uri` desde una IP concreta: (estado, cuerpo crudo).
    async fn login_en(
        router: &Router,
        uri: &str,
        ip: &str,
        usuario: &str,
        password: &str,
    ) -> (StatusCode, String) {
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .extension(ConnectInfo(ip.parse::<SocketAddr>().expect("IP de test")))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({ "usuario": usuario, "password": password }).to_string(),
            ))
            .expect("peticion HTTP construible");

        let respuesta = router
            .clone()
            .oneshot(request)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Login de alumno/docente contra `/api/login` desde una IP concreta.
    async fn login(
        router: &Router,
        ip: &str,
        usuario: &str,
        password: &str,
    ) -> (StatusCode, String) {
        login_en(router, "/api/login", ip, usuario, password).await
    }

    /// Login del admin del dispositivo contra `/admin/login` desde una IP concreta.
    async fn login_admin(
        router: &Router,
        ip: &str,
        usuario: &str,
        password: &str,
    ) -> (StatusCode, String) {
        login_en(router, "/admin/login", ip, usuario, password).await
    }

    fn como_json(cuerpo: &str) -> serde_json::Value {
        serde_json::from_str(cuerpo).unwrap_or_else(|e| panic!("JSON invalido: {cuerpo} ({e})"))
    }

    /// Auto-registro de un alumno (S3) sin entrar.
    ///
    /// Sale de una IP única: el alta tiene su propio limitador por IP (A7.3) y
    /// este helper lo usa como máximo una vez por test.
    async fn registrar(router: &Router, usuario: &str, nombre: &str, clave: &str) {
        let peticion = Request::builder()
            .method("POST")
            .uri("/api/usuarios")
            .extension(ConnectInfo(ip_de_prueba()))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({
                    "usuario": usuario, "nombre": nombre, "password": clave
                })
                .to_string(),
            ))
            .expect("peticion HTTP construible");
        let respuesta = router
            .clone()
            .oneshot(peticion)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        assert_eq!(
            estado,
            StatusCode::CREATED,
            "alta de {usuario}: {}",
            String::from_utf8_lossy(&bytes)
        );
    }

    /// Router con un alumno ya registrado.
    ///
    /// Devuelve también el secreto JWT para decodificar los tokens emitidos.
    async fn con_alumno(tag: &str) -> (Router, String, PathBuf) {
        let (state, dir) = AppState::for_test(tag);
        let secret = state.db.jwt_secret.clone();
        let router = app(state);
        registrar(&router, "ana", "Ana Perez", CLAVE).await;
        (router, secret, dir)
    }

    #[tokio::test]
    async fn un_login_correcto_sigue_funcionando() {
        // T11: el limitador no puede cerrar la puerta normal del alumno.
        let (router, secret, dir) = con_alumno("login-limite-normal").await;

        let (estado, cuerpo) = login(&router, "10.42.0.1:5555", "ana", CLAVE).await;
        assert_eq!(estado, StatusCode::OK, "un login normal entra: {cuerpo}");
        let json = como_json(&cuerpo);
        assert_eq!(json["usuario"], "ana");
        assert_eq!(json["rol"], "estudiante");
        let token = json["token"].as_str().expect("token en la respuesta");
        assert_eq!(
            auth::decode_token(token, &secret)
                .expect("el token se decodifica")
                .rol
                .as_deref(),
            Some("estudiante")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn un_alumno_que_se_equivoca_bloquea_su_cuenta_y_no_el_dispositivo() {
        // T18/S16, la regla del humano: «un chico que se equivoca bloquea su
        // propia cuenta un minuto, nunca el dispositivo de la clase».
        //
        // Reemplaza a `se_bloquea_la_ip_tras_exceder_el_limite_y_no_a_las_demas`:
        // el bloqueo ya no es del dispositivo a los 5 intentos, es de la cuenta.
        let (router, _secret, dir) = con_alumno("login-limite-cuenta").await;
        registrar(&router, "beto", "Beto Ruiz", CLAVE).await;
        const IP: &str = "10.42.1.7:5555";

        // Los 5 intentos dentro del techo de la cuenta pasan.
        for intento in 1..=LIMITE_CUENTA {
            let (estado, cuerpo) = login(&router, IP, "ana", CLAVE).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "intento {intento} de ana dentro de su cupo: {cuerpo}"
            );
        }

        // El sexto, con la contraseña correcta, es 429: la cuenta de `ana` queda
        // bloqueada un minuto aunque el dispositivo solo gastó 5 de sus 20.
        let (estado, cuerpo) = login(&router, IP, "ana", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "el sexto intento de la misma cuenta debe ser 429: {cuerpo}"
        );
        assert_eq!(
            como_json(&cuerpo)["error"],
            MSG_LIMITE,
            "mismo mensaje que /admin/login: {cuerpo}"
        );
        assert!(!cuerpo.contains("token"), "el 429 no emite token: {cuerpo}");

        // Desde la MISMA IP y acto seguido, otro alumno entra: la clase no queda
        // castigada por el error de un compañero.
        let (estado, cuerpo) = login(&router, IP, "beto", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "otra cuenta desde la misma IP entra en el acto: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["usuario"], "beto");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_aula_entra_completa_desde_una_sola_ip() {
        // T18/S16: una tablet por aula. Veinte alumnos distintos entran desde la
        // misma IP sin bloquearse; el techo del dispositivo protege el servidor
        // a partir del intento 21.
        let (state, dir) = AppState::for_test("login-limite-aula");
        let router = app(state);
        const IP: &str = "10.42.4.1:5555";
        const OTRA_IP: &str = "10.42.4.2:5555";

        let alumnos: Vec<String> = (1..=LIMITE_DISPOSITIVO)
            .map(|n| format!("aula{n:02}"))
            .collect();
        for alumno in &alumnos {
            registrar(&router, alumno, "Alumno del aula", CLAVE).await;
        }
        // El alumno 21: su cuenta está intacta, pero el dispositivo ya no tiene cupo.
        registrar(&router, "aula21", "Alumno del aula", CLAVE).await;

        for (indice, alumno) in alumnos.iter().enumerate() {
            let (estado, cuerpo) = login(&router, IP, alumno, CLAVE).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "alumno {} de {} dentro del techo del dispositivo: {cuerpo}",
                indice + 1,
                LIMITE_DISPOSITIVO
            );
            assert_eq!(como_json(&cuerpo)["usuario"], *alumno);
        }

        // Intento 21 desde la misma IP: 429 con el mensaje de siempre.
        let (estado, cuerpo) = login(&router, IP, "aula21", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "el intento 21 desde el mismo dispositivo debe ser 429: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_LIMITE, "{cuerpo}");

        // El 429 es del dispositivo, no de la cuenta: `aula21` entra desde otra IP.
        let (estado, cuerpo) = login(&router, OTRA_IP, "aula21", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "la misma cuenta desde otra IP entra: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn las_claves_equivocadas_tambien_cuentan_para_el_limite() {
        // T11/T18: el riesgo real es adivinar la clave de un niño por fuerza
        // bruta. Un intento fallido consume cupo de la CUENTA igual que uno
        // correcto: 5 fallos bloquean el sexto, aunque llegue con la clave buena.
        let (router, _secret, dir) = con_alumno("login-limite-fallidos").await;
        const IP: &str = "10.42.2.9:5555";

        for intento in 1..=LIMITE_CUENTA {
            let (estado, cuerpo) = login(&router, IP, "ana", "clave-equivocada").await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "intento fallido {intento}: {cuerpo}"
            );
        }

        // Con el cupo de la cuenta agotado, ni la contraseña correcta pasa.
        let (estado, cuerpo) = login(&router, IP, "ana", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "el cupo agotado bloquea incluso la clave correcta: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_LIMITE);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_presupuesto_de_la_cuenta_usa_el_usuario_normalizado_y_no_la_ip() {
        // T18/S16: la clave del eje cuenta es el `usuario` ya normalizado —el
        // mismo `trim` + minúsculas que usa el login para buscar la fila—, así
        // que la grafía y la IP no abren un cupo nuevo.
        let (router, _secret, dir) = con_alumno("login-limite-normalizado").await;
        const IP: &str = "10.42.3.5:5555";
        const OTRA_IP: &str = "10.42.3.6:5555";

        for intento in 1..=LIMITE_CUENTA {
            let (estado, cuerpo) = login(&router, IP, "ana", "clave-equivocada").await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "intento fallido {intento}: {cuerpo}"
            );
        }

        // Otra grafía del mismo usuario y desde otra IP: la cuenta sigue bloqueada.
        let (estado, cuerpo) = login(&router, OTRA_IP, "  ANA  ", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "la cuenta se normaliza y el cupo no depende de la IP: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_LIMITE);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn un_usuario_vacio_no_gasta_presupuesto_de_cuenta() {
        // T18/S16: solo se cuenta cuando se envió un `usuario` no vacío. Sin
        // cuenta a la que descontar, los envíos vacíos siguen siendo 401 y el
        // aula conserva intacto el cupo de sus cuentas.
        let (router, _secret, dir) = con_alumno("login-limite-vacio").await;
        const IP: &str = "10.42.5.1:5555";

        for intento in 1..=LIMITE_CUENTA + 1 {
            let (estado, cuerpo) = login(&router, IP, "", "lo-que-sea").await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "envío vacío {intento} no debe ser 429: {cuerpo}"
            );
        }

        // La cuenta real, desde la misma IP, conserva su presupuesto completo.
        for intento in 1..=LIMITE_CUENTA {
            let (estado, cuerpo) = login(&router, IP, "ana", CLAVE).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "ana, intento {intento} tras los envíos vacíos: {cuerpo}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn admin_login_conserva_su_limite_de_5_por_ip() {
        // T18/S16 diferencial: `/admin/login` no cambia. Sigue siendo un solo
        // limitador de 5 intentos por minuto por IP.
        let (state, dir) = AppState::for_test("login-limite-admin");
        let router = app(state);
        const IP: &str = "10.42.6.1:5555";
        const OTRA_IP: &str = "10.42.6.2:5555";

        for intento in 1..=5 {
            let (estado, cuerpo) = login_admin(&router, IP, "admin", "clave-equivocada").await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "intento fallido {intento} del admin: {cuerpo}"
            );
        }

        // El sexto desde la misma IP es 429, incluso con la clave correcta.
        let (estado, cuerpo) = login_admin(&router, IP, "admin", CLAVE_ADMIN).await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "el sexto intento del admin debe ser 429: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_LIMITE);

        // Sigue siendo el mismo ámbito de antes: 5 por minuto y por IP.
        let (estado, cuerpo) = login_admin(&router, OTRA_IP, "admin", CLAVE_ADMIN).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "otra IP no queda bloqueada en /admin/login: {cuerpo}"
        );

        // Consecuencia obligada de tener limitadores distintos: agotar
        // `/admin/login` no arrastra cupo de `/api/login` desde la misma IP.
        registrar(&router, "ana", "Ana Perez", CLAVE).await;
        let (estado, cuerpo) = login(&router, IP, "ana", CLAVE).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el limitador de /admin/login no consume el del eje dispositivo: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }
}

// ══════════════════════════════════════════════
//  Tests HTTP del límite de `POST /api/usuarios` (A7.3)
//
//  El auto-registro tiene un limitador propio, por IP (20 altas por minuto),
//  independiente de los dos ejes de `/api/login` y del de `/admin/login`.
// ══════════════════════════════════════════════

#[cfg(test)]
mod http_registro_limite {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    /// Mismo texto que devuelven `/api/login` y `/admin/login` al exceder el límite.
    const MSG_LIMITE: &str = "Demasiados intentos. Espera 1 minuto y vuelve a intentar.";
    /// Contraseña de todos los alumnos que da de alta este módulo.
    const CLAVE: &str = "clave-nino";
    /// A7.3: 20 altas por minuto y por IP.
    const LIMITE_REGISTRO: usize = 20;

    async fn responder(router: &Router, peticion: Request<Body>) -> (StatusCode, String) {
        let respuesta = router
            .clone()
            .oneshot(peticion)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Auto-registro de un alumno desde una IP concreta: (estado, cuerpo crudo).
    async fn registrar_en(router: &Router, ip: &str, usuario: &str) -> (StatusCode, String) {
        let peticion = Request::builder()
            .method("POST")
            .uri("/api/usuarios")
            .extension(ConnectInfo(ip.parse::<SocketAddr>().expect("IP de test")))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({
                    "usuario": usuario, "nombre": "Alumno del aula", "password": CLAVE
                })
                .to_string(),
            ))
            .expect("peticion HTTP construible");
        responder(router, peticion).await
    }

    /// Login de alumno contra `/api/login` desde una IP concreta.
    async fn login_en(router: &Router, ip: &str, usuario: &str) -> (StatusCode, String) {
        let peticion = Request::builder()
            .method("POST")
            .uri("/api/login")
            .extension(ConnectInfo(ip.parse::<SocketAddr>().expect("IP de test")))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::json!({ "usuario": usuario, "password": CLAVE }).to_string(),
            ))
            .expect("peticion HTTP construible");
        responder(router, peticion).await
    }

    fn como_json(cuerpo: &str) -> serde_json::Value {
        serde_json::from_str(cuerpo).unwrap_or_else(|e| panic!("JSON invalido: {cuerpo} ({e})"))
    }

    /// Filas de `usuarios` en el nodo: un alta rechazada no puede dejar ninguna.
    fn filas_usuarios(db: &Database) -> i64 {
        db.conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM usuarios", [], |r| r.get(0))
            .unwrap()
    }

    /// Gasta el resto del cupo de `ip` hasta dejarlo en el techo.
    ///
    /// `ya_gastadas` son las altas que el test hizo antes desde la misma IP.
    async fn agotar_cupo(router: &Router, ip: &str, ya_gastadas: usize) {
        let restantes = LIMITE_REGISTRO - ya_gastadas;
        for n in 1..=restantes {
            let (estado, cuerpo) = registrar_en(router, ip, &format!("alumno{n:02}")).await;
            assert_eq!(
                estado,
                StatusCode::CREATED,
                "alta {n} de {restantes} dentro del techo: {cuerpo}"
            );
        }
    }

    #[tokio::test]
    async fn el_registro_21_desde_la_misma_ip_es_429_y_no_crea_cuenta() {
        // A7.3: un aula entera se registra desde una tablet (una IP). Las 20
        // primeras altas pasan; la 21 no crea fila, y la cuenta rechazada no
        // existe: el límite corta el alta, no sólo la respuesta.
        let (state, dir) = AppState::for_test("registro-limite-ip");
        let db = state.db.clone();
        let router = app(state);
        const IP: &str = "10.43.0.1:5555";

        agotar_cupo(&router, IP, 0).await;
        assert_eq!(filas_usuarios(&db), LIMITE_REGISTRO as i64);

        let (estado, cuerpo) = registrar_en(&router, IP, "alumno21").await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "el alta 21 desde la misma IP debe ser 429: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_LIMITE, "{cuerpo}");
        assert_eq!(
            filas_usuarios(&db),
            LIMITE_REGISTRO as i64,
            "el 429 no puede dejar una fila en usuarios"
        );

        // La cuenta rechazada no existe: no puede entrar ni con su clave.
        let (estado, cuerpo) = login_en(&router, IP, "alumno21").await;
        assert_eq!(
            estado,
            StatusCode::UNAUTHORIZED,
            "alumno21 nunca se creó, así que no puede entrar: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_registro_21_desde_otra_ip_sigue_entrando() {
        // A7.3: el 429 es de la IP, no del nodo. Una segunda tablet registra a
        // su propio grupo sin heredar el bloqueo de la primera.
        let (state, dir) = AppState::for_test("registro-limite-otra-ip");
        let db = state.db.clone();
        let router = app(state);
        const IP: &str = "10.43.1.1:5555";
        const OTRA_IP: &str = "10.43.1.2:5555";

        agotar_cupo(&router, IP, 0).await;
        let (estado, cuerpo) = registrar_en(&router, IP, "alumno21").await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "la IP agotada sigue bloqueada: {cuerpo}"
        );

        let (estado, cuerpo) = registrar_en(&router, OTRA_IP, "alumno21").await;
        assert_eq!(
            estado,
            StatusCode::CREATED,
            "la misma alta desde otra IP debe entrar: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["usuario"], "alumno21");
        assert_eq!(filas_usuarios(&db), LIMITE_REGISTRO as i64 + 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_login_sigue_funcionando_con_el_registro_bloqueado() {
        // A7.3: el cupo del auto-registro es un eje propio. Agotarlo no le
        // quita a la misma IP el presupuesto de `/api/login`: el alumno que ya
        // tiene cuenta entra con la tablet que acaba de quedar bloqueada.
        let (state, dir) = AppState::for_test("registro-limite-login");
        let router = app(state);
        const IP: &str = "10.43.2.1:5555";

        let (estado, cuerpo) = registrar_en(&router, IP, "ana").await;
        assert_eq!(estado, StatusCode::CREATED, "alta de ana: {cuerpo}");

        // 1 alta (ana) + 19 = el techo del aula agotado.
        agotar_cupo(&router, IP, 1).await;
        let (estado, cuerpo) = registrar_en(&router, IP, "alumno21").await;
        assert_eq!(
            estado,
            StatusCode::TOO_MANY_REQUESTS,
            "el registro está bloqueado antes de probar el login: {cuerpo}"
        );

        let (estado, cuerpo) = login_en(&router, IP, "ana").await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "el login desde la IP con el registro bloqueado sigue entrando: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["usuario"], "ana");

        let _ = std::fs::remove_dir_all(dir);
    }
}

// ══════════════════════════════════════════════
//  Tests HTTP de autorización por petición (A3, A5)
//
//  El token es una foto del momento del login; la fila `usuarios` es la verdad.
//  Una cuenta desactivada o degradada pierde el acceso con el token que ya
//  tiene, y el rol que autoriza es siempre el de la base.
// ══════════════════════════════════════════════

#[cfg(test)]
mod http_autorizacion {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use tower::ServiceExt;

    /// Contraseña de todas las cuentas educativas del módulo.
    const CLAVE: &str = "clave-de-prueba";
    /// Texto exacto del rechazo por cuenta inactiva (A3).
    const MSG_INACTIVA: &str =
        "Tu cuenta está inactiva: consulta con tu docente o con el administrador del nodo";
    /// Texto exacto del rechazo por credencial cambiada (A4).
    const MSG_CAMBIADA: &str = "Tu contraseña cambió: vuelve a entrar";
    /// Texto exacto de la guardia de ámbitos (A5).
    const MSG_403: &str = "Este rol no tiene acceso a esta sección";

    /// Ejercita el router real: (estado, cuerpo crudo).
    async fn pedir(
        router: &Router,
        metodo: &str,
        uri: &str,
        token: Option<&str>,
        cuerpo: Option<serde_json::Value>,
    ) -> (StatusCode, String) {
        let mut builder = Request::builder()
            .method(metodo)
            .uri(uri)
            // Cada petición sale de una IP distinta: los límites de login no
            // deben intervenir en lo que prueba este módulo.
            .extension(ConnectInfo(ip_de_prueba()))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        let request = match cuerpo {
            Some(json) => builder.body(Body::from(json.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("peticion HTTP construible");

        let respuesta = router
            .clone()
            .oneshot(request)
            .await
            .expect("el router debe responder");
        let estado = respuesta.status();
        let bytes = axum::body::to_bytes(respuesta.into_body(), usize::MAX)
            .await
            .expect("cuerpo legible");
        (estado, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn como_json(cuerpo: &str) -> serde_json::Value {
        serde_json::from_str(cuerpo).unwrap_or_else(|e| panic!("JSON invalido: {cuerpo} ({e})"))
    }

    /// Token del admin del dispositivo, como lo emite `/admin/login` (sin rol).
    fn token_admin(state: &AppState) -> String {
        auth::create_token("admin", &state.db.jwt_secret).expect("token de admin")
    }

    /// Autentica una cuenta existente y devuelve su token.
    async fn entrar(router: &Router, usuario: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": usuario, "password": CLAVE })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "login de {usuario}: {cuerpo}");
        como_json(&cuerpo)["token"]
            .as_str()
            .expect("token en la respuesta de login")
            .to_string()
    }

    /// Alta de un docente por el admin (S1) y su token.
    async fn alta_docente(router: &Router, admin: &str, usuario: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/admin/usuarios",
            Some(admin),
            Some(serde_json::json!({
                "usuario": usuario, "nombre": "Profe Uno", "password": CLAVE
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        entrar(router, usuario).await
    }

    /// Auto-registro de un estudiante (S3) y su token.
    async fn alta_estudiante(router: &Router, usuario: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/usuarios",
            None,
            Some(serde_json::json!({
                "usuario": usuario, "nombre": "Ana Perez", "password": CLAVE, "grado": "5°"
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta de {usuario}: {cuerpo}");
        entrar(router, usuario).await
    }

    /// Crea y publica un cuestionario; devuelve su id.
    async fn quiz_publicado(router: &Router, token: &str, titulo: &str) -> i64 {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/profesor/quizzes",
            Some(token),
            Some(serde_json::json!({
                "titulo": titulo,
                "descripcion": "Practica de sumas",
                "tema": "Matematicas",
                "intentos_permitidos": null,
                "mostrar_respuestas": true,
                "preguntas": [{
                    "type": "choice",
                    "text": "2 + 2",
                    "options": ["3", "4"],
                    "answer": 1,
                    "time": 20
                }]
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "crear quiz: {cuerpo}");
        let id = como_json(&cuerpo)["id"].as_i64().expect("id del quiz");

        let (estado, cuerpo) = pedir(
            router,
            "PUT",
            &format!("/api/profesor/quizzes/{id}/publicacion"),
            Some(token),
            Some(serde_json::json!({ "publicado": true })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "publicar quiz: {cuerpo}");
        id
    }

    /// Entrega correcta de `quiz_publicado`.
    fn entrega() -> serde_json::Value {
        serde_json::json!({ "respuestas": [1] })
    }

    fn filas_intentos(db: &Database) -> i64 {
        db.conn()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM intentos", [], |r| r.get(0))
            .unwrap()
    }

    /// Baja (o alta) de una cuenta directamente en la base: el escenario del
    /// defecto es que la cuenta cambia **después** de emitido el token.
    fn cambiar_estado(db: &Database, usuario: &str, estado: &str) {
        let filas = db
            .conn()
            .unwrap()
            .execute(
                "UPDATE usuarios SET estado = ?1 WHERE usuario = ?2",
                rusqlite::params![estado, usuario],
            )
            .unwrap();
        assert_eq!(filas, 1, "la cuenta {usuario} debe existir para cambiarla");
    }

    fn cambiar_rol(db: &Database, usuario: &str, rol: &str) {
        let filas = db
            .conn()
            .unwrap()
            .execute(
                "UPDATE usuarios SET rol = ?1 WHERE usuario = ?2",
                rusqlite::params![rol, usuario],
            )
            .unwrap();
        assert_eq!(filas, 1, "la cuenta {usuario} debe existir para cambiarla");
    }

    #[tokio::test]
    async fn docente_desactivado_pierde_el_acceso_con_el_token_vigente() {
        // A3, el defecto reportado: el estado se miraba solo en el login, así
        // que una cuenta dada de baja conservaba el panel durante las 24 h del
        // token. Ahora se resuelve en cada petición.
        let (state, dir) = AppState::for_test("auth-desactivado-docente");
        let db = state.db.clone();
        let secret = state.db.jwt_secret.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe").await;
        // Con la cuenta activa el docente trabaja con normalidad.
        let id = quiz_publicado(&router, &profe, "Sumas del docente").await;
        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/estudiantes",
            Some(&profe),
            None,
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "docente activo: {cuerpo}");

        cambiar_estado(&db, "profe", "inactivo");

        // El token sigue diciendo `docente` y sigue siendo válido: lo que cambió
        // es la fila `usuarios`. Por eso el rechazo tiene que venir de la base.
        let claims = auth::decode_token(&profe, &secret).expect("el token se decodifica");
        assert_eq!(claims.rol.as_deref(), Some("docente"));

        let rutas = [
            ("GET", "/api/profesor/estudiantes".to_string(), None),
            ("GET", "/api/usuarios/me".to_string(), None),
            ("GET", "/api/profesor/quizzes".to_string(), None),
            (
                "GET",
                format!("/api/profesor/quizzes/{id}/participantes"),
                None,
            ),
            (
                "PUT",
                "/api/usuarios/me/credencial".to_string(),
                Some(serde_json::json!({
                    "actual": CLAVE, "nueva": "otra-clave-larga-1234"
                })),
            ),
        ];
        for (metodo, uri, cuerpo_enviado) in rutas {
            let (estado, cuerpo) = pedir(&router, metodo, &uri, Some(&profe), cuerpo_enviado).await;
            assert_eq!(
                estado,
                StatusCode::FORBIDDEN,
                "{metodo} {uri} debe cerrarse a una cuenta inactiva: {cuerpo}"
            );
            assert_eq!(como_json(&cuerpo)["error"], MSG_INACTIVA, "{uri}: {cuerpo}");
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn estudiante_desactivado_no_entrega_intentos() {
        // A3 en el ámbito `ResponderActividad`: el intento es evidencia de que
        // ese alumno lo hizo, así que una cuenta inactiva no produce ninguno.
        let (state, dir) = AppState::for_test("auth-desactivado-estudiante");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let id = quiz_publicado(&router, &admin, "Sumas de prueba").await;
        let ana = alta_estudiante(&router, "ana").await;
        let ruta = format!("/api/quizzes/{id}/responder");

        let (estado, cuerpo) = pedir(&router, "POST", &ruta, Some(&ana), Some(entrega())).await;
        assert_eq!(estado, StatusCode::OK, "alumna activa: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["persistido"], true);
        assert_eq!(filas_intentos(&db), 1);

        cambiar_estado(&db, "ana", "inactivo");

        let (estado, cuerpo) = pedir(&router, "POST", &ruta, Some(&ana), Some(entrega())).await;
        assert_eq!(
            estado,
            StatusCode::FORBIDDEN,
            "una cuenta inactiva no entrega: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_INACTIVA);
        assert_eq!(filas_intentos(&db), 1, "el rechazo no deja intentos");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_rol_de_la_base_manda_sobre_el_rol_del_token() {
        // A5: el rol que autoriza es el de la base. Un docente degradado a
        // estudiante pierde el panel en el acto, con el token que ya tiene, y
        // pasa a poder responder como estudiante.
        let (state, dir) = AppState::for_test("auth-rol-cambiado");
        let db = state.db.clone();
        let secret = state.db.jwt_secret.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe").await;
        let id = quiz_publicado(&router, &profe, "Sumas del docente").await;

        cambiar_rol(&db, "profe", "estudiante");

        let claims = auth::decode_token(&profe, &secret).expect("el token se decodifica");
        assert_eq!(
            claims.rol.as_deref(),
            Some("docente"),
            "el token emitido sigue diciendo docente"
        );

        for uri in [
            "/api/profesor/estudiantes".to_string(),
            "/api/profesor/quizzes".to_string(),
            "/api/profesor/usuarios".to_string(),
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", &uri, Some(&profe), None).await;
            assert_eq!(
                estado,
                StatusCode::FORBIDDEN,
                "{uri} debe cerrarse al rol degradado: {cuerpo}"
            );
            assert_eq!(como_json(&cuerpo)["error"], MSG_403, "{uri}: {cuerpo}");
        }

        // El perfil propio sigue abierto (ámbito `CuentaPropia`) y ya informa el
        // rol de la base, no el del token.
        let (estado, cuerpo) = pedir(&router, "GET", "/api/usuarios/me", Some(&profe), None).await;
        assert_eq!(estado, StatusCode::OK, "perfil propio: {cuerpo}");
        assert_eq!(como_json(&cuerpo)["usuario"]["rol"], "estudiante");

        // Y ahora sí responde actividades: el mismo token, otro rol.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            &format!("/api/quizzes/{id}/responder"),
            Some(&profe),
            Some(entrega()),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "la cuenta degradada responde como estudiante: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["persistido"], true);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_admin_del_dispositivo_no_tiene_estado_y_conserva_su_panel() {
        // El admin del dispositivo no vive en `usuarios`: no hay `estado` que
        // mirar y ninguna cuenta educativa ocupa su lugar, ni la que se llama
        // `admin` (A6) ni una dada de baja.
        let (state, dir) = AppState::for_test("auth-admin-sin-estado");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        // Una cuenta educativa con el mismo `usuario` que el admin y, encima,
        // inactiva: si la sesión se resolviera por nombre, el admin perdería todo.
        db.conn()
            .unwrap()
            .execute(
                "INSERT INTO usuarios (usuario, nombre, rol, credencial_hash, estado) \
                 VALUES ('admin', 'Docente heredado', 'docente', ?1, 'inactivo')",
                rusqlite::params![bcrypt::hash(CLAVE, 10).expect("hash de prueba")],
            )
            .expect("insertar cuenta heredada");
        let profe = alta_docente(&router, &admin, "profe").await;
        cambiar_estado(&db, "profe", "inactivo");

        for uri in [
            "/admin/dashboard".to_string(),
            "/admin/usuarios".to_string(),
            "/api/profesor/quizzes".to_string(),
            "/api/profesor/estudiantes".to_string(),
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", &uri, Some(&admin), None).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "{uri} debe seguir abierta al admin del dispositivo: {cuerpo}"
            );
        }

        // La escritura del panel tampoco cambia: el admin sigue dando de alta
        // docentes aunque exista una fila `usuarios` inactiva llamada `admin`.
        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&admin),
            Some(serde_json::json!({
                "usuario": "profe2", "nombre": "Profe Dos", "password": CLAVE
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta del admin: {cuerpo}");
        assert!(
            !profe.is_empty(),
            "el docente dado de baja conserva su token: ese es el escenario"
        );

        // Sin fila en `usuarios` no hay perfil propio: 400 con su motivo, no 403
        // (la sesión es válida, lo que no existe es el perfil).
        let (estado, cuerpo) = pedir(&router, "GET", "/api/usuarios/me", Some(&admin), None).await;
        assert_eq!(
            estado,
            StatusCode::BAD_REQUEST,
            "el admin no tiene perfil propio: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn la_matriz_de_ambitos_responde_una_celda_por_rol() {
        // A5: una sola tabla decide. Una aserción por celda relevante.
        let (state, dir) = AppState::for_test("auth-matriz");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe").await;
        let ana = alta_estudiante(&router, "ana").await;
        let id = quiz_publicado(&router, &admin, "Sumas de la matriz").await;
        let responder = format!("/api/quizzes/{id}/responder");

        // Ámbito `CuentaPropia` (`/api/usuarios/me*`): las tres sesiones entran.
        // El admin del dispositivo entra pero no tiene perfil: 400, no 403.
        let (estado, cuerpo) = pedir(&router, "GET", "/api/usuarios/me", Some(&admin), None).await;
        assert_eq!(
            estado,
            StatusCode::BAD_REQUEST,
            "CuentaPropia / admin del dispositivo: {cuerpo}"
        );
        for (rol, token) in [("docente", &profe), ("estudiante", &ana)] {
            let (estado, cuerpo) =
                pedir(&router, "GET", "/api/usuarios/me", Some(token), None).await;
            assert_eq!(estado, StatusCode::OK, "CuentaPropia / {rol}: {cuerpo}");
        }

        // Ámbito `PerfilDocente`: admin y docente sí, estudiante no.
        for (rol, token, esperado) in [
            ("admin del dispositivo", &admin, StatusCode::OK),
            ("docente", &profe, StatusCode::OK),
            ("estudiante", &ana, StatusCode::FORBIDDEN),
        ] {
            let (estado, cuerpo) = pedir(
                &router,
                "GET",
                "/api/profesor/estudiantes",
                Some(token),
                None,
            )
            .await;
            assert_eq!(estado, esperado, "PerfilDocente / {rol}: {cuerpo}");
        }

        // Ámbito `BancoDeQuizzes`: admin y docente sí, estudiante no.
        for (rol, token, esperado) in [
            ("admin del dispositivo", &admin, StatusCode::OK),
            ("docente", &profe, StatusCode::OK),
            ("estudiante", &ana, StatusCode::FORBIDDEN),
        ] {
            let (estado, cuerpo) =
                pedir(&router, "GET", "/api/profesor/quizzes", Some(token), None).await;
            assert_eq!(estado, esperado, "BancoDeQuizzes / {rol}: {cuerpo}");
        }

        // Ámbito `Administracion`: solo el admin del dispositivo.
        for (rol, token, esperado) in [
            ("admin del dispositivo", &admin, StatusCode::OK),
            ("docente", &profe, StatusCode::FORBIDDEN),
            ("estudiante", &ana, StatusCode::FORBIDDEN),
        ] {
            let (estado, cuerpo) =
                pedir(&router, "GET", "/admin/dashboard", Some(token), None).await;
            assert_eq!(estado, esperado, "Administracion / {rol}: {cuerpo}");
            if esperado == StatusCode::FORBIDDEN {
                assert_eq!(como_json(&cuerpo)["error"], MSG_403, "{rol}: {cuerpo}");
            }
        }

        // Ámbito `ResponderActividad`: el admin califica sin persistir, el
        // docente no responde y el estudiante sí persiste su intento.
        let (estado, cuerpo) =
            pedir(&router, "POST", &responder, Some(&admin), Some(entrega())).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "ResponderActividad / admin del dispositivo: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["persistido"], false);
        assert_eq!(filas_intentos(&db), 0, "el admin no deja intentos");

        let (estado, cuerpo) =
            pedir(&router, "POST", &responder, Some(&profe), Some(entrega())).await;
        assert_eq!(
            estado,
            StatusCode::FORBIDDEN,
            "ResponderActividad / docente: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_403);
        assert_eq!(
            filas_intentos(&db),
            0,
            "el docente rechazado no deja intentos"
        );

        let (estado, cuerpo) =
            pedir(&router, "POST", &responder, Some(&ana), Some(entrega())).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "ResponderActividad / estudiante: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["persistido"], true);
        assert_eq!(filas_intentos(&db), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn un_token_con_rol_de_cuenta_inexistente_no_hereda_el_panel_del_admin() {
        // El admin del dispositivo se reconoce por no llevar rol (solo lo emite
        // `/admin/login`), no por no tener fila. Un token con rol cuya cuenta ya
        // no existe no puede degradar a «admin del dispositivo»: se cierra.
        let (state, dir) = AppState::for_test("auth-cuenta-borrada");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let profe = alta_docente(&router, &admin, "profe").await;
        db.conn()
            .unwrap()
            .execute("DELETE FROM usuarios WHERE usuario = 'profe'", [])
            .expect("borrar la cuenta");

        for uri in [
            "/admin/dashboard".to_string(),
            "/api/profesor/quizzes".to_string(),
            "/api/usuarios/me".to_string(),
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", &uri, Some(&profe), None).await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "{uri} debe cerrarse a una cuenta que ya no existe: {cuerpo}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    /// Login por `/api/login` con una clave concreta; devuelve el token emitido.
    async fn entrar_con(router: &Router, usuario: &str, password: &str) -> String {
        let (estado, cuerpo) = pedir(
            router,
            "POST",
            "/api/login",
            None,
            Some(serde_json::json!({ "usuario": usuario, "password": password })),
        )
        .await;
        assert_eq!(estado, StatusCode::OK, "login de {usuario}: {cuerpo}");
        como_json(&cuerpo)["token"]
            .as_str()
            .expect("token en la respuesta de login")
            .to_string()
    }

    /// Token emitido antes de A4: lleva rol pero no el claim `version`.
    fn token_legacy(secret: &str, usuario: &str, rol: &str) -> String {
        let ahora = Utc::now().timestamp() as usize;
        let claims = serde_json::json!({
            "sub": usuario,
            "exp": ahora + 3600,
            "iat": ahora,
            "rol": rol,
        });
        jsonwebtoken::encode(
            &jsonwebtoken::Header::default(),
            &claims,
            &jsonwebtoken::EncodingKey::from_secret(secret.as_bytes()),
        )
        .expect("token legado")
    }

    #[tokio::test]
    async fn cambiar_la_clave_propia_invalida_el_token_con_el_que_se_cambio() {
        // A4: los JWT viven 24 h. El token con el que se cambia la contraseña
        // tiene que morir en el acto; si no, una sesión robada sobrevive al
        // cambio que pretendía expulsarla.
        let (state, dir) = AppState::for_test("auth-version-propia");
        let admin = token_admin(&state);
        let router = app(state);
        let viejo = alta_docente(&router, &admin, "profe").await;

        let (estado, cuerpo) =
            pedir(&router, "GET", "/api/profesor/quizzes", Some(&viejo), None).await;
        assert_eq!(estado, StatusCode::OK, "docente activo: {cuerpo}");

        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&viejo),
            Some(serde_json::json!({ "actual": CLAVE, "nueva": "clave-nueva-1234" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cambio propio: {cuerpo}");

        for uri in ["/api/profesor/quizzes", "/api/usuarios/me"] {
            let (estado, cuerpo) = pedir(&router, "GET", uri, Some(&viejo), None).await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "{uri} debe cerrarse al cambiar la clave: {cuerpo}"
            );
            assert_eq!(como_json(&cuerpo)["error"], MSG_CAMBIADA, "{uri}: {cuerpo}");
        }

        let nuevo = entrar_con(&router, "profe", "clave-nueva-1234").await;
        let (estado, cuerpo) =
            pedir(&router, "GET", "/api/profesor/quizzes", Some(&nuevo), None).await;
        assert_eq!(estado, StatusCode::OK, "el login nuevo sí entra: {cuerpo}");

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_reset_del_admin_mata_todas_las_sesiones_abiertas_de_la_cuenta() {
        // A4: el reset no elige una sesión, cambia la credencial: todas las que
        // se emitieron antes —incluida la que el docente abrió después de su
        // propio cambio de clave— quedan fuera.
        let (state, dir) = AppState::for_test("auth-version-reset");
        let db = state.db.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let primera = alta_docente(&router, &admin, "profe").await;
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&primera),
            Some(serde_json::json!({ "actual": CLAVE, "nueva": "clave-propia-1234" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "cambio propio: {cuerpo}");
        let segunda = entrar_con(&router, "profe", "clave-propia-1234").await;

        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/quizzes",
            Some(&segunda),
            None,
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "la sesión posterior al cambio propio funciona: {cuerpo}"
        );

        let id = db
            .cuenta_de_sesion("profe")
            .unwrap()
            .expect("la cuenta existe")
            .id;
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &format!("/admin/usuarios/{id}/credencial"),
            Some(&admin),
            Some(serde_json::json!({ "nueva": "clave-del-admin" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "reset del admin: {cuerpo}");

        for (nombre, token) in [("primera", &primera), ("segunda", &segunda)] {
            let (estado, cuerpo) =
                pedir(&router, "GET", "/api/profesor/quizzes", Some(token), None).await;
            assert_eq!(
                estado,
                StatusCode::UNAUTHORIZED,
                "sesión {nombre} tras el reset: {cuerpo}"
            );
            assert_eq!(
                como_json(&cuerpo)["error"],
                MSG_CAMBIADA,
                "sesión {nombre}: {cuerpo}"
            );
        }

        let tercera = entrar_con(&router, "profe", "clave-del-admin").await;
        let (estado, cuerpo) = pedir(
            &router,
            "GET",
            "/api/profesor/quizzes",
            Some(&tercera),
            None,
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "la clave nueva abre una sesión que sí funciona: {cuerpo}"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn el_admin_del_dispositivo_no_lleva_version_y_conserva_su_panel() {
        // A4: el admin del dispositivo no tiene fila ni versión. Un cambio de
        // clave en una cuenta educativa no puede tocarlo.
        let (state, dir) = AppState::for_test("auth-version-admin");
        let db = state.db.clone();
        let secret = state.db.jwt_secret.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let claims = auth::decode_token(&admin, &secret).expect("token del admin");
        assert_eq!(claims.rol, None, "el admin no lleva rol");
        assert_eq!(claims.version, None, "el admin no lleva versión");

        let profe = alta_docente(&router, &admin, "profe").await;
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&profe),
            Some(serde_json::json!({ "actual": CLAVE, "nueva": "otra-clave-larga-1234" })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::NO_CONTENT,
            "cambio del docente: {cuerpo}"
        );

        let id = db
            .cuenta_de_sesion("profe")
            .unwrap()
            .expect("la cuenta existe")
            .id;
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            &format!("/admin/usuarios/{id}/credencial"),
            Some(&admin),
            Some(serde_json::json!({ "nueva": "reset-del-admin-1234" })),
        )
        .await;
        assert_eq!(estado, StatusCode::NO_CONTENT, "reset: {cuerpo}");

        for uri in [
            "/admin/dashboard".to_string(),
            "/admin/usuarios".to_string(),
            "/api/profesor/quizzes".to_string(),
            "/api/profesor/estudiantes".to_string(),
        ] {
            let (estado, cuerpo) = pedir(&router, "GET", &uri, Some(&admin), None).await;
            assert_eq!(
                estado,
                StatusCode::OK,
                "{uri} debe seguir abierta al admin del dispositivo: {cuerpo}"
            );
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn un_token_legacy_sin_version_vale_hasta_que_esa_cuenta_cambia_su_clave() {
        // A4 compatibilidad: los tokens emitidos antes de esta unidad no traen
        // `version` y cuentan como 0. Una cuenta que nunca cambió su clave sigue
        // entrando con ellos; en cuanto la cambia, dejan de servir.
        let (state, dir) = AppState::for_test("auth-version-legacy");
        let secret = state.db.jwt_secret.clone();
        let admin = token_admin(&state);
        let router = app(state);

        let (estado, cuerpo) = pedir(
            &router,
            "POST",
            "/admin/usuarios",
            Some(&admin),
            Some(serde_json::json!({
                "usuario": "profe", "nombre": "Profe Uno", "password": CLAVE
            })),
        )
        .await;
        assert_eq!(estado, StatusCode::CREATED, "alta del docente: {cuerpo}");

        let legacy = token_legacy(&secret, "profe", "docente");
        let (estado, cuerpo) =
            pedir(&router, "GET", "/api/profesor/quizzes", Some(&legacy), None).await;
        assert_eq!(
            estado,
            StatusCode::OK,
            "sin claim y con la fila en 0, el token legacy entra: {cuerpo}"
        );

        // El propio token legacy alcanza para cambiar la clave (versión 0 → 1).
        let (estado, cuerpo) = pedir(
            &router,
            "PUT",
            "/api/usuarios/me/credencial",
            Some(&legacy),
            Some(serde_json::json!({ "actual": CLAVE, "nueva": "clave-nueva-1234" })),
        )
        .await;
        assert_eq!(
            estado,
            StatusCode::NO_CONTENT,
            "cambio con token legacy: {cuerpo}"
        );

        let (estado, cuerpo) =
            pedir(&router, "GET", "/api/profesor/quizzes", Some(&legacy), None).await;
        assert_eq!(
            estado,
            StatusCode::UNAUTHORIZED,
            "tras el cambio, el token legacy deja de servir: {cuerpo}"
        );
        assert_eq!(como_json(&cuerpo)["error"], MSG_CAMBIADA);

        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod dev5_catalogo_tests {
    use super::*;

    #[test]
    fn catalogo_exige_index_servible() {
        let raiz = std::env::temp_dir().join(format!(
            "educonect-dev5-catalogo-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        for nombre in ["valido", "auxiliar", "index-directorio"] {
            std::fs::create_dir_all(raiz.join(nombre)).unwrap();
        }
        std::fs::write(
            raiz.join("valido/index.html"),
            "<title>Recurso válido</title>",
        )
        .unwrap();
        std::fs::write(raiz.join("auxiliar/ayuda.html"), "<title>Ayuda</title>").unwrap();
        std::fs::create_dir(raiz.join("index-directorio/index.html")).unwrap();

        for phet in [false, true] {
            let modulos = scan_modulos_dir(&raiz, phet);
            assert_eq!(modulos.len(), 1);
            assert_eq!(modulos[0].id, "valido");
        }
        std::fs::remove_dir_all(raiz).unwrap();
    }
}
