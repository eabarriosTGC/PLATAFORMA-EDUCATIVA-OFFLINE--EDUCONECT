//! Read-only metadata probe. No article HTML is exposed in this phase.
use axum::{
    extract::{Path as RoutePath, State},
    http::StatusCode,
    Json,
};
use serde::Serialize;
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Semaphore;
use zim_rs::archive::Archive;

static OPEN_LIMIT: Semaphore = Semaphore::const_new(2);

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

fn inspect(root: &Path, name: &str) -> Result<Metadata, StatusCode> {
    let path = archive_path(root, name)?;
    let mut file = std::fs::File::open(&path).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut magic = [0; 4];
    file.read_exact(&mut magic)
        .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    if magic != [0x5a, 0x49, 0x4d, 0x04] {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let path = path.to_str().ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    let archive = Archive::new(path).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok(Metadata {
        articles: archive.get_articlecount(),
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
