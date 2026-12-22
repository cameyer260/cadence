mod auth;
mod db;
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
use cadence_pipeline::{ModelConfig, make_timeline};
use db::Db;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufWriter, Write},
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
    files: Arc<tokio::sync::Mutex<()>>,
    models: ModelConfig,
    #[cfg(test)]
    engines: Option<tests::Engines>,
}
type App = Arc<Service>;
fn atomic_json(path: &Path, data: &impl serde::Serialize) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().context("directory")?)?;
    {
        let mut writer = BufWriter::new(&mut f);
        serde_json::to_writer(&mut writer, data)?;
        writer.flush()?;
    }
    f.persist(path)?;
    Ok(())
}
fn write_manifests(dir: &Path, m: &Manifest) -> Result<()> {
    atomic_json(&dir.join("timeline.json"), &make_timeline(m))?;
    atomic_json(&dir.join("manifest.json"), m)
}
impl Service {
    fn new(root: PathBuf, web: PathBuf, local: bool, models: ModelConfig) -> Result<App> {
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
            models,
            #[cfg(test)]
            engines: None,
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
        self.db().one(
            "UPDATE jobs SET stage_label=?,progress_pct=? WHERE book_id=? AND status!='DELETED' RETURNING 1",
            &[label, &pct.to_string(), id],
        )?;
        self.notify();
        Ok(())
    }
    async fn process(self: &Arc<Self>, id: &str) -> Result<()> {
        let app = self.clone();
        let key = id.to_owned();
        tokio::task::spawn_blocking(move || {
            let result = app.process_book(&key);
            // A checkpoint directory can be recreated just after a concurrent deletion.
            if result.is_err()
                && app
                    .db()
                    .one(
                        "SELECT 1 FROM books WHERE id=? AND deleted_at IS NOT NULL",
                        &[&key],
                    )
                    .is_ok()
            {
                let _ = fs::remove_dir_all(app.dir(&key));
            }
            result
        })
        .await
        .context("job interrupted")?
    }

    fn process_book(&self, id: &str) -> Result<()> {
        let book = self.db().book(id)?;
        ensure!(book["status"] != "READY", "book already processed");
        let dir = self.dir(id);
        let format = book["format"].as_str().context("missing format")?;
        let companion = dir.join("companion").try_exists()?;
        let human = companion || book["audio_source"] == AUDIO_SOURCE_HUMAN;
        let source = if human {
            AUDIO_SOURCE_HUMAN
        } else {
            AUDIO_SOURCE_KOKORO
        };
        let mut voice = book["voice"].as_str().unwrap_or_default();
        if book["provider"] != LOCAL_KOKORO_PROVIDER {
            // Nothing in a hosted job's scratch directory is a local checkpoint.
            // Discard it before changing the provider so an interrupted migration retries safely.
            let scratch = dir.join("scratch");
            if scratch.try_exists()? {
                fs::remove_dir_all(scratch)?;
            }
            if book["provider"] != "deepinfra-kokoro" || !upload::valid_voice(voice) {
                voice = DEFAULT_VOICE;
            }
            let patch = json!({
                "provider": LOCAL_KOKORO_PROVIDER, "voice": voice, "audio_source": source,
                "processing_location": "server", "requested_provider": null, "fallback_provider": null,
                "fallback_from_sentence": null, "provider_reason": null, "updated_at": now()
            });
            self.db().one(
                "UPDATE books SET data=json_patch(data,?) WHERE id=? AND deleted_at IS NULL RETURNING 1",
                &[&patch.to_string(), id],
            )?;
        }
        ensure!(!human || companion, "missing companion audio");
        let doc = cadence_pipeline::extract(&dir, format)?;
        let mut m = doc.manifest;
        m.book_id = id.into();
        m.audio_source = source.into();
        self.active(id)?;
        atomic_json(&dir.join("manifest.json"), &m)?;
        {
            let db = self.db();
            let current = db.book(id)?;
            let mut patch = json!({
                "sentence_count": m.sentences.len(), "chapter_count": m.chapters.len(),
                "readable": true, "updated_at": now()
            });
            if current["auto_title"] == true && !doc.title.is_empty() {
                patch["title"] = json!(doc.title)
            }
            if current["author"] == "" && !doc.author.is_empty() {
                patch["author"] = json!(doc.author)
            }
            db.run(
                "UPDATE books SET data=json_patch(data,?) WHERE id=?",
                &[&patch.to_string(), id],
            )?;
        }
        self.stage(id, "Extracted", 8)?;
        self.build_audio(&dir, &mut m, voice)?;
        self.active(id)?;
        write_manifests(&dir, &m)?;
        let patch = json!({
            "duration_ms": m.duration_ms, "audio_size_bytes": dir.join("audio.m4a").metadata()?.len(),
            "updated_at": now()
        });
        let db = self.db();
        db.tx(|| {
            db.one(
                "UPDATE books SET data=json_patch(data,?) WHERE id=? AND deleted_at IS NULL RETURNING 1",
                &[&patch.to_string(), id],
            )?;
            db.one(
                "UPDATE jobs SET status='READY',stage_label='Ready',progress_pct=100 WHERE book_id=? RETURNING 1",
                &[id],
            )?;
            db.log_book(id)
        })?;
        drop(db);
        let _ = fs::remove_dir_all(dir.join("scratch"));
        let _ = fs::remove_file(dir.join("companion"));
        Ok(())
    }

    fn build_audio(&self, dir: &Path, m: &mut Manifest, voice: &str) -> Result<()> {
        let id = m.book_id.clone();
        let mut stage = |label: &str, pct| self.stage(&id, label, pct);
        #[cfg(test)]
        if let Some(engines) = &self.engines {
            return cadence_pipeline::build_audio(
                dir,
                m,
                voice,
                &self.models.kokoro_model,
                &self.models.whisper_model,
                engines.synth.as_ref(),
                engines.transcriber.as_ref(),
                &mut stage,
            );
        }
        self.models.build_audio(dir, m, voice, &mut stage)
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
                if let Err(err) = self.process(&id).await {
                    let _ = self.db().run(
                        "UPDATE jobs SET status='FAILED',stage_label='Failed',last_error=?
                         WHERE book_id=? AND status='PROCESSING'",
                        &[&err.to_string(), &id],
                    );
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
    let models = a.models.clone();
    let status = tokio::task::spawn_blocking(move || models.status()).await?;
    Ok(Json(json!({
        "database": "ok", "active_jobs": jobs, "free_bytes": free, "total_bytes": total,
        "processing": {
            "location": "server", "narration_engine": "kokoro-82m", "narration_voice": DEFAULT_VOICE,
            "kokoro_model": status.kokoro_model, "kokoro_ready": status.kokoro_ready,
            "whisper_model": status.whisper_model, "whisper_ready": status.whisper_ready,
            "whisper_cli_ready": status.whisper_cli_ready, "models_dir": status.models_dir,
            "missing": status.missing, "corrupt": status.corrupt
        }
    })))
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
        tokio::task::spawn_blocking(move || cadence_pipeline::cover(&dir, &bytes)).await??;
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
    if let Err(error) = fs::remove_dir_all(a.dir(&id))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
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
        .route("/books/publish", post(upload::publish))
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
    let app = Service::new(
        path("CADENCE_DATA", "data"),
        path("CADENCE_WEB", "web/dist"),
        local,
        ModelConfig::from_env()?,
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
