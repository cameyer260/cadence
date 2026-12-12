mod audio;
mod auth;
mod db;
mod extract;
mod tts;
mod upload;
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path as Param, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event as Message, KeepAlive},
    },
    routing::{get, post, put},
};
use cadence_core::*;
use db::Db;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tower_http::compression::{
    CompressionLayer,
    predicate::{DefaultPredicate, NotForContentType, Predicate},
};

struct Error(anyhow::Error);
type Api<T> = Result<T, Error>;
impl<E: Into<anyhow::Error>> From<E> for Error {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let msg = self.0.to_string();
        let status = if msg == "not found" {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, Json(json!({"error":msg}))).into_response()
    }
}
struct Service {
    db: Mutex<Db>,
    root: PathBuf,
    web: PathBuf,
    client: reqwest::Client,
    access: Option<auth::Access>,
    wake: tokio::sync::Notify,
    changes: tokio::sync::watch::Sender<u64>,
    files: tokio::sync::Mutex<()>,
    tts: tts::Tts,
}
type App = Arc<Service>;
fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let f = tempfile::NamedTempFile::new_in(path.parent().context("directory")?)?;
    fs::write(f.path(), data)?;
    f.persist(path)?;
    Ok(())
}
impl Service {
    fn new(root: PathBuf, web: PathBuf, local: bool, tts: tts::Tts) -> Result<App> {
        for name in ["books", "uploads", "db", "backups"] {
            fs::create_dir_all(root.join(name))?;
        }
        let db = Db::open(&root.join("db/cadence.db"))?;
        db.run(
            "UPDATE jobs SET status='QUEUED' WHERE status='PROCESSING'",
            &[],
        )?;
        Ok(Arc::new(Self {
            db: Mutex::new(db),
            root,
            web,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(180))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            access: auth::Access::configure(local)?,
            wake: Default::default(),
            changes: tokio::sync::watch::channel(0).0,
            files: Default::default(),
            tts,
        }))
    }
    fn db(&self) -> MutexGuard<'_, Db> {
        self.db.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn dir(&self, id: &str) -> PathBuf {
        self.root.join("books").join(id)
    }
    fn notify(&self) {
        self.changes.send_modify(|n| *n += 1)
    }
    fn active(&self, id: &str) -> Result<()> {
        self.db().one(
            "SELECT 1 FROM books WHERE id=? AND deleted_at IS NULL",
            &[id],
        )?;
        Ok(())
    }
    fn stage(&self, id: &str, label: &str, pct: i64) -> Result<()> {
        self.active(id)?;
        self.db().run(
            "UPDATE jobs SET stage_label=?,progress_pct=? WHERE book_id=?",
            &[label, &pct.to_string(), id],
        )?;
        self.notify();
        Ok(())
    }
    async fn process(self: &Arc<Self>, id: &str) -> Result<()> {
        let book = self.db().book(id)?;
        let dir = self.dir(id);
        let source = dir.clone();
        let format = book["format"].as_str().unwrap().to_owned();
        let doc = tokio::task::spawn_blocking(move || extract::extract(&source, &format)).await??;
        let mut m = doc.manifest;
        m.book_id = id.into();
        m.audio_source = book["audio_source"].as_str().unwrap().into();
        self.active(id)?;
        atomic(&dir.join("manifest.json"), &serde_json::to_vec(&m)?)?;
        let mut patch = json!({"sentence_count":m.sentences.len(),"chapter_count":m.chapters.len(),"readable":true,"updated_at":now()});
        let current = self.db().book(id)?;
        if current["auto_title"] == true && !doc.title.is_empty() {
            patch["title"] = json!(doc.title)
        }
        if current["author"] == "" && !doc.author.is_empty() {
            patch["author"] = json!(doc.author)
        }
        self.db().run(
            "UPDATE books SET data=json_patch(data,?) WHERE id=?",
            &[&patch.to_string(), id],
        )?;
        self.stage(id, "Extracted", 8)?;
        audio::build(self, &mut m).await?;
        let timings = m
            .sentences
            .iter()
            .map(|s| {
                json!({
                    "id":s.id, "chapter_index":s.chapter_index, "paragraph_index":s.paragraph_index,
                    "start_ms":s.start_ms, "end_ms":s.end_ms, "text":""
                })
            })
            .collect::<Vec<_>>();
        let timeline = json!({"book_id":m.book_id,"chapters":m.chapters,
                              "duration_ms":m.duration_ms,"sentences":timings});
        atomic(&dir.join("timeline.json"), &serde_json::to_vec(&timeline)?)?;
        atomic(&dir.join("manifest.json"), &serde_json::to_vec(&m)?)?;
        let patch = json!({"duration_ms":m.duration_ms,"audio_size_bytes":dir.join("audio.m4a").metadata()?.len(),"updated_at":now()});
        let db = self.db();
        db.tx(|| {
            db.book(id)?;
            db.run("UPDATE books SET data=json_patch(data,?) WHERE id=?", &[&patch.to_string(),id])?;
            db.run("UPDATE jobs SET status='READY',stage_label='Ready',progress_pct=100 WHERE book_id=?",&[id])?;
            db.log_book(id)
        })?;
        drop(db);
        let _ = fs::remove_dir_all(dir.join("scratch"));
        let _ = fs::remove_file(dir.join("companion"));
        Ok(())
    }
    async fn worker(self: Arc<Self>) {
        loop {
            let next = self.db().one(
                "UPDATE jobs SET status='PROCESSING',stage_label='Extracting',
                attempts=attempts+1,last_error=NULL WHERE book_id=(
                    SELECT j.book_id FROM jobs j JOIN books b ON j.book_id=b.id
                    WHERE status='QUEUED' AND b.deleted_at IS NULL ORDER BY j.rowid LIMIT 1
                ) RETURNING json_quote(book_id)",
                &[],
            );
            if let Ok(Value::String(id)) = next {
                self.notify();
                let app = self.clone();
                let key = id.clone();
                let result = tokio::spawn(async move { app.process(&key).await })
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("job interrupted")));
                if let Err(err) = result {
                    let _=self.db().run("UPDATE jobs SET status='FAILED',stage_label='Failed',last_error=? WHERE book_id=? AND status!='DELETED'",&[&err.to_string(),&id]);
                }
                self.notify();
            } else {
                upload::expire(&self).await;
                let _ = tokio::time::timeout(Duration::from_secs(600), self.wake.notified()).await;
            }
        }
    }
}
async fn health(State(a): State<App>) -> Api<Json<Value>> {
    let jobs = a.db().one(
        "SELECT count(*) FROM jobs WHERE status IN ('PROCESSING','QUEUED')",
        &[],
    )?;
    let name = std::ffi::CString::new(a.root.as_os_str().as_encoded_bytes())?;
    // SAFETY: statvfs writes one initialized structure on success.
    let (free, total) = unsafe {
        let mut s = std::mem::zeroed();
        ensure_api(
            libc::statvfs(name.as_ptr(), &mut s) == 0,
            "disk unavailable",
        )?;
        (s.f_bavail * s.f_frsize, s.f_blocks * s.f_frsize)
    };
    Ok(Json(
        json!({"database":"ok","active_jobs":jobs,"free_bytes":free,"total_bytes":total,
               "tts":tts::status(&a)?}),
    ))
}
fn ensure_api(ok: bool, msg: &str) -> Result<()> {
    ensure!(ok, "{msg}");
    Ok(())
}
async fn list(State(a): State<App>) -> Api<Json<Vec<Value>>> {
    Ok(Json(a.db().books("")?))
}
async fn details(State(a): State<App>, Param(id): Param<String>) -> Api<Json<Value>> {
    let mut b = a.db().book(&id)?;
    b["bookmarks"] = json!(a.db().run(
        "SELECT data FROM bookmarks WHERE book_id=? AND json_extract(data,'$.deleted_at') IS NULL",
        &[&id]
    )?);
    if let Ok(data) = fs::read(a.dir(&id).join("manifest.json")) {
        let mut m: Manifest = serde_json::from_slice(&data)?;
        b["chapters"] = json!(std::mem::take(&mut m.chapters))
    }
    Ok(Json(b))
}
async fn edit(
    State(a): State<App>,
    Param(id): Param<String>,
    Json(data): Json<Value>,
) -> Api<Json<Value>> {
    use base64::Engine;
    a.active(&id)?;
    let mut patch = json!({"updated_at":now()});
    if let Some(s) = data["cover"].as_str() {
        let bytes = base64::engine::general_purpose::STANDARD.decode(s)?;
        let dir = a.dir(&id);
        tokio::task::spawn_blocking(move || extract::cover(&dir, &bytes)).await??;
    }
    for k in ["title", "author"] {
        if let Some(v) = data[k].as_str() {
            ensure_api(
                v.len() <= 500 && (k != "title" || !v.trim().is_empty()),
                "invalid metadata",
            )?;
            patch[k] = json!(v);
            if k == "title" {
                patch["auto_title"] = json!(false)
            }
        }
    }
    let db = a.db();
    db.tx(|| {
        db.run(
            "UPDATE books SET data=json_patch(data,?) WHERE id=?",
            &[&patch.to_string(), &id],
        )?;
        db.log_book(&id)
    })?;
    a.notify();
    Ok(Json(db.book(&id)?))
}
async fn delete(State(a): State<App>, Param(id): Param<String>) -> Api<StatusCode> {
    let db = a.db();
    db.book(&id)?;
    db.tx(|| {
        db.run("UPDATE books SET deleted_at=? WHERE id=?", &[&now(), &id])?;
        db.run("UPDATE jobs SET status='DELETED' WHERE book_id=?", &[&id])?;
        db.log_book(&id)
    })?;
    a.notify();
    drop(db);
    if a.dir(&id).exists() {
        fs::remove_dir_all(a.dir(&id))?;
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn retry(State(a): State<App>, Param(id): Param<String>) -> Api<StatusCode> {
    a.active(&id)?;
    a.db().one("UPDATE jobs SET status='QUEUED',stage_label='Queued',progress_pct=0,last_error=NULL WHERE book_id=? AND status='FAILED' RETURNING 1",&[&id])?;
    a.wake.notify_one();
    a.notify();
    Ok(StatusCode::ACCEPTED)
}
async fn sync(State(a): State<App>, Json(batch): Json<Sync>) -> Api<Json<Value>> {
    Ok(Json(a.db().sync(batch)?))
}
async fn events(State(a): State<App>) -> Response {
    let stream = futures::stream::unfold(
        (a.changes.subscribe(), true),
        |(mut rx, first)| async move {
            if !first {
                rx.changed().await.ok()?;
            }
            let val = *rx.borrow_and_update();
            Some((
                Ok::<_, std::convert::Infallible>(Message::default().data(val.to_string())),
                (rx, false),
            ))
        },
    );
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}
fn range(header: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = header.strip_prefix("bytes=")?.split_once('-')?;
    let (start, end) = if a.is_empty() {
        (size.saturating_sub(b.parse().ok()?), size)
    } else {
        (
            a.parse().ok()?,
            if b.is_empty() {
                size
            } else {
                b.parse::<u64>().ok()?.saturating_add(1).min(size)
            },
        )
    };
    (start < end).then_some((start, end))
}
async fn serve(file: PathBuf, mime: &str, h: &HeaderMap) -> Api<Response> {
    let mut f = tokio::fs::File::open(file).await.context("not found")?;
    let meta = f.metadata().await?;
    let size = meta.len();
    let etag = format!(
        "\"{}-{}\"",
        size,
        meta.modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    if h.get("if-none-match").is_some_and(|v| v == etag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    let mut builder = Response::builder()
        .header("content-type", mime)
        .header("accept-ranges", "bytes")
        .header("etag", &etag);
    let mut len = size;
    if let Some(r) = h
        .get("range")
        .filter(|_| h.get("if-range").is_none_or(|v| v == etag.as_str()))
    {
        let Some((start, end)) = range(r.to_str()?, size) else {
            return Ok(Response::builder()
                .status(416)
                .header("content-range", format!("bytes */{size}"))
                .body(Body::empty())?);
        };
        f.seek(std::io::SeekFrom::Start(start)).await?;
        len = end - start;
        builder = builder
            .status(206)
            .header("content-range", format!("bytes {start}-{}/{size}", end - 1));
    }
    Ok(builder
        .header("content-length", len)
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(
            f.take(len),
        )))?)
}
async fn asset(
    State(a): State<App>,
    Param((id, item)): Param<(String, String)>,
    h: HeaderMap,
) -> Api<Response> {
    let b = a.db().book(&id)?;
    let src = format!("source.{}", b["format"].as_str().unwrap());
    let (name, mime) = match item.as_str() {
        "source" => (src.as_str(), "application/octet-stream"),
        "cover" => ("cover.jpg", "image/jpeg"),
        "audio" if b["status"] == "READY" => ("audio.m4a", "audio/mp4"),
        "manifest" => ("manifest.json", "application/json"),
        "timeline" if b["status"] == "READY" => ("timeline.json", "application/json"),
        "rendered" => ("rendered.html", "text/plain; charset=utf-8"),
        _ => return Ok(StatusCode::NOT_FOUND.into_response()),
    };
    serve(a.dir(&id).join(name), mime, &h).await
}
async fn web(State(a): State<App>, uri: axum::http::Uri, h: HeaderMap) -> Api<Response> {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    ensure_api(
        !path.contains("..") && !path.starts_with("api/"),
        "not found",
    )?;
    let mime = match path.rsplit('.').next().unwrap() {
        "js" | "mjs" => "application/javascript",
        "css" => "text/css",
        "html" => "text/html",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    serve(a.web.join(path), mime, &h).await
}
fn router(a: App) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/books", get(list).post(upload::direct))
        .route("/books/:id", get(details).patch(edit).delete(delete))
        .route("/books/:id/:item", get(asset))
        .route("/events", get(events))
        .route("/sync", post(sync))
        .route("/uploads", post(upload::start))
        .route("/uploads/:id/chunks/:n", put(upload::chunk))
        .route("/uploads/:id/complete", post(upload::complete))
        .route("/jobs/:id/retry", post(retry));
    Router::new()
        .nest("/api/v1", api)
        .fallback(get(web))
        .layer(DefaultBodyLimit::max(DIRECT as usize + 100000))
        .layer(
            CompressionLayer::new().compress_when(
                DefaultPredicate::new()
                    .and(NotForContentType::new("audio/"))
                    .and(NotForContentType::new("application/octet-stream")),
            ),
        )
        .layer(axum::middleware::from_fn_with_state(a.clone(), auth::guard))
        .with_state(a)
}
#[tokio::main]
async fn main() -> Result<()> {
    let local = std::env::var("CADENCE_LOCAL").as_deref() == Ok("1");
    let bind = if local {
        let port = std::env::var("CADENCE_LOCAL_PORT")
            .unwrap_or_else(|_| "3100".into())
            .parse::<u16>()?;
        format!("127.0.0.1:{port}")
    } else {
        std::env::var("CADENCE_BIND").unwrap_or("127.0.0.1:3100".into())
    };
    let path = |k: &str, d: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| d.into()));
    let tts = tts::Tts::from_env()?;
    eprintln!("Cadence {}", tts.summary());
    let app = Service::new(
        path("CADENCE_DATA", "data"),
        path("CADENCE_WEB", "web/dist"),
        local,
        tts,
    )?;
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    eprintln!(
        "Cadence on {}, Cloudflare verification: {}",
        listener.local_addr()?,
        !local
    );
    tokio::spawn(app.clone().worker());
    axum::serve(listener, router(app)).await?;
    Ok(())
}
#[cfg(test)]
mod tests;
