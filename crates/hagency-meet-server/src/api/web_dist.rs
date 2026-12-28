//! Serve a read-only Makepad build. A deep link and the root share one shell.
use crate::App;
use axum::{
    body::Body,
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::Response,
};
use futures_util::stream;
use std::{
    io,
    path::{Component, Path as FsPath, PathBuf},
};
use tokio::{fs, io::AsyncReadExt};

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const SHORT_CACHE: &str = "public, max-age=300";
type FileResult<T> = Result<T, StatusCode>;

pub(super) async fn shell(State(app): State<App>, method: Method) -> FileResult<Response> {
    let root = app
        .config
        .meet_web_dist_dir
        .as_deref()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;
    let index = resolve(root, "index.html")
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    let mut response = serve(index, method, mime("html")).await?;
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("base-uri 'self'; object-src 'none'; frame-ancestors 'self'"),
    );
    Ok(response)
}

pub(super) async fn favicon(State(app): State<App>, method: Method) -> FileResult<Response> {
    root_icon(app, method, "host/icons/favicon.ico", "ico").await
}

pub(super) async fn apple_touch_icon(
    State(app): State<App>,
    method: Method,
) -> FileResult<Response> {
    root_icon(app, method, "host/icons/apple-touch-icon.png", "png").await
}

async fn root_icon(
    app: App,
    method: Method,
    rel: &'static str,
    ext: &'static str,
) -> FileResult<Response> {
    let root = app
        .config
        .meet_web_dist_dir
        .as_deref()
        .ok_or(StatusCode::NOT_FOUND)?;
    let file = resolve(root, rel).await?.ok_or(StatusCode::NOT_FOUND)?;
    let mut response = serve(file, method, mime(ext)).await?;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(SHORT_CACHE));
    Ok(response)
}

pub(super) async fn asset(
    State(app): State<App>,
    Path(path): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    method: Method,
) -> FileResult<Response> {
    let root = app
        .config
        .meet_web_dist_dir
        .as_deref()
        .ok_or(StatusCode::NOT_FOUND)?;
    // Axum already percent-decodes Path. Check the raw segments too, since
    // Path::components() normalizes interior "." and repeated separators.
    let name = FsPath::new(&path);
    if path.contains('\\')
        || path.split('/').any(|s| s.is_empty() || s.starts_with('.'))
        || name
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(StatusCode::NOT_FOUND);
    }
    let mut selected = resolve(root, &path).await?.ok_or(StatusCode::NOT_FOUND)?;
    let mut encoding = None;
    for (coding, suffix) in [("br", ".br"), ("gzip", ".gz")] {
        if accepts(&headers, coding) {
            if let Some(compressed) = resolve(root, &format!("{path}{suffix}")).await? {
                selected = compressed;
                encoding = Some(coding);
                break;
            }
        }
    }
    let extension = name
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut response = serve(selected, method, mime(&extension)).await?;
    let headers = response.headers_mut();
    if let Some(coding) = encoding {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding));
    }
    let versioned = query.as_deref().is_some_and(|q| {
        q.split('&')
            .any(|part| part.strip_prefix("v=").is_some_and(|v| !v.is_empty()))
    });
    let hashed = name
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|stem| {
            stem.split(['.', '-', '_']).any(|part| {
                (8..=64).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit())
            })
        });
    let cache = if versioned || hashed || matches!(extension.as_str(), "ttf" | "otf" | "woff2") {
        IMMUTABLE
    } else {
        SHORT_CACHE
    };
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok(response)
}

// A missing sidecar permits fallback. An escaping symlink never does.
async fn resolve(root: &FsPath, path: &str) -> FileResult<Option<PathBuf>> {
    let file = match fs::canonicalize(root.join(path)).await {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(StatusCode::NOT_FOUND),
    };
    // A public-looking symlink must not make a hidden target readable.
    let relative = file.strip_prefix(root).map_err(|_| StatusCode::NOT_FOUND)?;
    if relative
        .iter()
        .any(|segment| segment.as_encoded_bytes().starts_with(b"."))
        || !fs::metadata(&file).await.is_ok_and(|m| m.is_file())
    {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Some(file))
}

async fn serve(path: PathBuf, method: Method, mime: &'static str) -> FileResult<Response> {
    let file = fs::File::open(path)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let size = file
        .metadata()
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?
        .len();
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        // Large CJK fonts should not need a whole-file buffer per client.
        Body::from_stream(stream::try_unfold(file.take(size), |mut file| async move {
            let mut chunk = Vec::with_capacity(64 * 1024);
            let n = file.read_buf(&mut chunk).await?;
            Ok::<_, io::Error>((n > 0).then_some((chunk, file)))
        }))
    };
    let mut response = Response::new(body);
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, size.into());
    Ok(response)
}

// Prefer Brotli among accepted encodings. An explicit q=0 overrides '*'.
fn accepts(headers: &HeaderMap, coding: &str) -> bool {
    let mut wildcard = false;
    for item in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(','))
    {
        let mut parts = item.split(';');
        let token = parts.next().unwrap_or("").trim();
        let enabled = parts.all(|param| {
            let Some((key, value)) = param.split_once('=') else {
                return false;
            };
            key.trim().eq_ignore_ascii_case("q")
                && value
                    .trim()
                    .parse::<f32>()
                    .is_ok_and(|q| q > 0.0 && q <= 1.0)
        });
        if token.eq_ignore_ascii_case(coding) {
            return enabled;
        }
        if token == "*" {
            wildcard = enabled;
        }
    }
    wildcard
}

fn mime(extension: &str) -> &'static str {
    match extension {
        "wasm" => "application/wasm",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        _ => "application/octet-stream",
    }
}
