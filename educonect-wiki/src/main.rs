use axum::{
    extract::State,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use serde::Serialize;
#[cfg(feature = "zim")]
mod reader;
use std::{
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Serialize)]
struct Archive {
    name: String,
    bytes: u64,
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    reader: &'static str,
}

fn scan(root: &Path) -> io::Result<Vec<Archive>> {
    let mut archives = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("zim") {
            continue;
        }
        if let Some(name) = entry.file_name().to_str() {
            archives.push(Archive {
                name: name.to_owned(),
                bytes: entry.metadata()?.len(),
            });
        }
    }
    archives.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(archives)
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok",
        reader: if cfg!(feature = "zim") {
            "article_json"
        } else {
            "not_implemented"
        },
    })
}

async fn library(State(root): State<Arc<PathBuf>>) -> Result<Json<Vec<Archive>>, StatusCode> {
    tokio::task::spawn_blocking(move || scan(&root))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map(Json)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

#[derive(Serialize)]
struct Storage {
    total_bytes: u64,
    free_bytes: u64,
    available_bytes: u64,
}

async fn storage(State(root): State<Arc<PathBuf>>) -> Result<impl IntoResponse, StatusCode> {
    let stats = tokio::task::spawn_blocking(move || fs2::statvfs(root.as_path()))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Storage {
            total_bytes: stats.total_space(),
            free_bytes: stats.free_space(),
            available_bytes: stats.available_space(),
        }),
    ))
}

async fn home() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
        ],
        include_str!("../static/index.html"),
    )
}

async fn script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../static/wiki.js"),
    )
}

async fn stylesheet() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/wiki.css"),
    )
}

fn app(root: PathBuf) -> Router {
    let router = Router::new()
        .route("/", get(home))
        .route("/assets/wiki.js", get(script))
        .route("/assets/wiki.css", get(stylesheet))
        .route("/health", get(health))
        .route("/api/library", get(library))
        .route("/api/storage", get(storage));
    #[cfg(feature = "zim")]
    let router = router
        .route("/api/library/{name}/metadata", get(reader::metadata))
        .route("/api/library/{name}/article", get(reader::article))
        .route("/api/library/{name}/resource", get(reader::resource))
        .route("/content/{name}/{*path}", get(reader::document));
    router.with_state(Arc::new(root))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr: SocketAddr = std::env::var("WIKI_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:8090".into())
        .parse()?;
    let root = PathBuf::from(std::env::var("WIKI_ZIM_DIR").unwrap_or_else(|_| "./zim".into()))
        .canonicalize()?;
    if !root.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "WIKI_ZIM_DIR must be a directory",
        )
        .into());
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("EduConect Wiki listening on {}", listener.local_addr()?);
    axum::serve(listener, app(root))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn storage_reports_capacity_without_paths() {
        let response = app(std::env::temp_dir())
            .oneshot(
                Request::builder()
                    .uri("/api/storage")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let total = json["total_bytes"].as_u64().unwrap();
        let free = json["free_bytes"].as_u64().unwrap();
        let available = json["available_bytes"].as_u64().unwrap();
        assert!(total > 0 && available <= free && free <= total);
        assert_eq!(json.as_object().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn home_serves_local_assets_and_csp() {
        let response = app(PathBuf::from("missing"))
            .oneshot(Request::new(Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("script-src 'self'"));
        let body = to_bytes(response.into_body(), 65536).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("/assets/wiki.js"));
    }

    #[tokio::test]
    async fn health_does_not_claim_reader_is_ready() {
        let response = app(PathBuf::from("missing"))
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            json["reader"],
            if cfg!(feature = "zim") {
                "article_json"
            } else {
                "not_implemented"
            }
        );
    }

    #[tokio::test]
    async fn missing_library_returns_503() {
        let response = app(PathBuf::from("/nonexistent-educonect-wiki-test"))
            .oneshot(
                Request::builder()
                    .uri("/api/library")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[test]
    fn scan_only_regular_zim_files() {
        let root = std::env::temp_dir().join(format!("educonect-wiki-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("b.zim"), b"fixture").unwrap();
        std::fs::write(root.join("a.txt"), b"ignore").unwrap();
        std::fs::create_dir(root.join("directory.zim")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("b.zim"), root.join("link.zim")).unwrap();
        let result = scan(&root).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].name, "b.zim");
        assert_eq!(result[0].bytes, 7);
    }
}
