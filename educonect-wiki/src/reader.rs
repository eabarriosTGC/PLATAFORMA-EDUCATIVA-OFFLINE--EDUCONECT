//! Read-only metadata and article extraction. HTML is returned as JSON.
use axum::{
    extract::{Path as RoutePath, Query, State},
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::Semaphore;
use zim_rs::archive::Archive;

static OPEN_LIMIT: Semaphore = Semaphore::const_new(2);

// Each slot owns at most one native archive. Never evict a busy slot.
type Slot = Mutex<Option<(PathBuf, Archive)>>;
static SLOTS: [Slot; 2] = [Mutex::new(None), Mutex::new(None)];

fn with_reader<T>(
    root: &Path,
    name: &str,
    persistent: bool,
    f: impl FnOnce(&Archive) -> Result<T, StatusCode>,
) -> Result<T, StatusCode> {
    if !persistent {
        return f(&open(root, name)?);
    }
    let key = archive_path(root, name)?;
    // Prefer a matching idle reader, then an idle slot. No unbounded queue.
    for slot in &SLOTS {
        if let Ok(guard) = slot.try_lock() {
            if let Some((cached, archive)) = guard.as_ref() {
                if cached == &key {
                    return f(archive);
                }
            }
        }
    }
    for slot in &SLOTS {
        if let Ok(mut guard) = slot.try_lock() {
            // Drop before opening so replacement cannot exceed the slot budget.
            *guard = None;
            *guard = Some((key, open(root, name)?));
            return f(&guard.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)?.1);
        }
    }
    Err(StatusCode::SERVICE_UNAVAILABLE)
}

fn persistent_mode() -> bool {
    std::env::var("WIKI_READER_MODE").as_deref() == Ok("persistent")
}

#[derive(Serialize)]
pub struct Metadata {
    articles: u32,
}

fn archive_path(root: &Path, name: &str) -> Result<PathBuf, StatusCode> {
    if name.contains(['/', '\\', ':']) || !name.ends_with(".zim") {
        return Err(StatusCode::BAD_REQUEST);
    }
    let path = root.join(name);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| StatusCode::NOT_FOUND)?;
    if !meta.is_file() {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(path)
}

fn open(root: &Path, name: &str) -> Result<Archive, StatusCode> {
    let path = archive_path(root, name)?;
    let mut file = std::fs::File::open(&path).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if magic != [0x5a, 0x49, 0x4d, 0x04] {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let path = path.to_str().ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Archive::new(path).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)
}

fn inspect(root: &Path, name: &str) -> Result<Metadata, StatusCode> {
    with_reader(root, name, persistent_mode(), |archive| {
        Ok(Metadata {
            articles: archive.get_articlecount(),
        })
    })
}

pub async fn metadata(
    State(root): State<Arc<PathBuf>>,
    RoutePath(name): RoutePath<String>,
) -> Result<Json<Metadata>, StatusCode> {
    let permit = OPEN_LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    // Keep the permit until the blocking operation finishes, even on disconnect.
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        inspect(&root, &name).map(Json)
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
}

#[derive(Deserialize)]
pub struct ArticleQuery {
    path: String,
}

#[derive(Serialize)]
pub struct Article {
    title: String,
    path: String,
    html: String,
}

fn read_article(root: &Path, name: &str, path: &str) -> Result<Article, StatusCode> {
    if path.is_empty() || path.len() > 2048 {
        return Err(StatusCode::BAD_REQUEST);
    }
    with_reader(root, name, persistent_mode(), |archive| {
        read_from(archive, path)
    })
}

fn read_from(archive: &Archive, path: &str) -> Result<Article, StatusCode> {
    let entry = archive
        .get_entry_bypath_str(path)
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let item = entry
        .get_item(true)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let mime = item
        .get_mimetype()
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if !mime.starts_with("text/html") {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let blob = item
        .get_data()
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let data = blob.data();
    if data.len() > 2 * 1024 * 1024 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(Article {
        title: entry.get_title(),
        path: entry.get_path(),
        html: String::from_utf8_lossy(data).into_owned(),
    })
}

pub async fn article(
    State(root): State<Arc<PathBuf>>,
    RoutePath(name): RoutePath<String>,
    Query(query): Query<ArticleQuery>,
) -> Result<Json<Article>, StatusCode> {
    let permit = OPEN_LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        read_article(&root, &name, &query.path).map(Json)
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
}

// Only inert raster formats are served; HTML, SVG and scripts are excluded.
fn raster_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

fn read_raster(archive: &Archive, path: &str) -> Result<(String, Vec<u8>), StatusCode> {
    let entry = archive
        .get_entry_bypath_str(path)
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let item = entry
        .get_item(true)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let mime = item
        .get_mimetype()
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if !raster_mime(&mime) {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let blob = item
        .get_data()
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    let data = blob.data();
    if data.len() > 4 * 1024 * 1024 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok((mime, data.to_vec()))
}

pub async fn resource(
    State(root): State<Arc<PathBuf>>,
    RoutePath(name): RoutePath<String>,
    Query(query): Query<ArticleQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    if query.path.is_empty() || query.path.len() > 2048 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let permit = OPEN_LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let (mime, bytes) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        with_reader(&root, &name, persistent_mode(), |archive| {
            read_raster(archive, &query.path)
        })
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)??;
    Ok((
        [
            (header::CONTENT_TYPE, mime.as_str()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

// A separate document URL preserves relative ZIM links. The sandbox prevents
// scripts and same-origin access; this is not a complete browser isolation audit.
pub async fn document(
    State(root): State<Arc<PathBuf>>,
    RoutePath((name, path)): RoutePath<(String, String)>,
) -> Result<impl IntoResponse, StatusCode> {
    if path.is_empty() || path.len() > 2048 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let permit = OPEN_LIMIT
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let (mime, bytes) = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        with_reader(&root, &name, persistent_mode(), |archive| {
            match read_from(archive, &path) {
                Ok(article) => Ok((
                    "text/html; charset=utf-8".to_owned(),
                    article.html.into_bytes(),
                )),
                Err(StatusCode::UNSUPPORTED_MEDIA_TYPE) => read_raster(archive, &path),
                Err(status) => Err(status),
            }
        })
    })
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)??;
    Ok((
        [
            (header::CONTENT_TYPE, mime.as_str()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
            (
                header::CONTENT_SECURITY_POLICY,
                "sandbox; default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            ),
        ],
        bytes,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn valid_fixture_returns_four_articles() {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/zim");
        let response = crate::app(root)
            .oneshot(
                Request::builder()
                    .uri("/api/library/fixture_d05b.zim/metadata")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 4096).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["articles"], 4);
    }

    #[test]
    fn reads_fixture_articles_and_rejects_missing_entry() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/zim");
        for (path, marker) in [
            ("A/Portada", "FIXTURE-D05B-PORTADA"),
            ("A/Observatorio_del_Río", "FIXTURE-D05B-OBSERVATORIO"),
            ("A/Estación_La_Esperanza", "FIXTURE-D05B-ESTACION"),
            ("A/Glosario", "FIXTURE-D05B-GLOSARIO"),
        ] {
            let article = read_article(&root, "fixture_d05b.zim", path).unwrap();
            assert!(article.html.contains(marker));
        }
        assert!(matches!(
            read_article(&root, "fixture_d05b.zim", "A/nonexistent"),
            Err(StatusCode::NOT_FOUND)
        ));
    }

    #[test]
    fn persistent_reader_returns_fixture_content() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/zim");
        for _ in 0..3 {
            let article = with_reader(&root, "fixture_d05b.zim", true, |archive| {
                read_from(archive, "A/Portada")
            })
            .unwrap();
            assert!(article.html.contains("FIXTURE-D05B-PORTADA"));
        }
    }

    #[tokio::test]
    async fn document_navigation_has_sandbox_and_relative_links() {
        use axum::{
            body::{to_bytes, Body},
            http::Request,
        };
        use tower::ServiceExt;

        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/zim");
        for (path, marker) in [
            ("Portada", "FIXTURE-D05B-PORTADA"),
            ("Glosario", "FIXTURE-D05B-GLOSARIO"),
            ("Estaci%C3%B3n_La_Esperanza", "FIXTURE-D05B-ESTACION"),
        ] {
            let response = crate::app(root.clone())
                .oneshot(
                    Request::builder()
                        .uri(format!("/content/fixture_d05b.zim/A/{path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(response.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .starts_with("sandbox;"));
            let body = to_bytes(response.into_body(), 2 * 1024 * 1024)
                .await
                .unwrap();
            assert!(String::from_utf8_lossy(&body).contains(marker));
        }
    }

    #[test]
    fn resource_rejects_active_content() {
        assert!(raster_mime("image/png"));
        assert!(!raster_mime("image/svg+xml"));
        assert!(!raster_mime("text/html"));
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/zim");
        let archive = open(&root, "fixture_d05b.zim").unwrap();
        assert!(matches!(
            read_raster(&archive, "A/Portada"),
            Err(StatusCode::UNSUPPORTED_MEDIA_TYPE)
        ));
    }

    #[test]
    fn rejects_paths_outside_library() {
        for name in ["../a.zim", "a/b.zim", "a\\b.zim", "C:a.zim", "a.txt"] {
            assert_eq!(
                archive_path(Path::new("."), name).unwrap_err(),
                StatusCode::BAD_REQUEST
            );
        }
    }

    #[test]
    fn rejects_invalid_header() {
        let root = std::env::temp_dir().join(format!("wiki-invalid-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("bad.zim"), b"invalid").unwrap();
        let result = inspect(&root, "bad.zim");
        std::fs::remove_dir_all(root).unwrap();
        assert!(matches!(result, Err(StatusCode::UNPROCESSABLE_ENTITY)));
    }
}
