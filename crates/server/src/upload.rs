use super::*;
use axum::{body::Bytes, extract::Multipart};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use tempfile::TempDir;

type Accepted = (StatusCode, Json<Value>);

fn validate(u: &Upload) -> Result<String> {
    let ext = Path::new(&u.filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let limit = match (u.file_role.as_str(), ext.as_str()) {
        ("book", "epub" | "pdf" | "md" | "markdown" | "txt") | ("audio", "mp3" | "m4b" | "m4a") => {
            8_000_000_000
        }
        ("cover", "jpg" | "jpeg" | "png") => 20_000_000,
        ("rendered", "html") => 50_000_000,
        ("manifest" | "timeline", "json") => 100_000_000,
        _ => bail!("unsupported file type"),
    };
    ensure!(
        u.filename.len() <= 512 && (1..=limit).contains(&u.total_size_bytes),
        "invalid file size or name"
    );
    Ok(if ext == "markdown" { "md".into() } else { ext })
}

fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

pub(super) fn valid_voice(voice: &str) -> bool {
    (1..=64).contains(&voice.len())
        && voice
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

fn validate_metadata(
    title: &str,
    author: &str,
    provider: &str,
    voice: &str,
    source: &str,
) -> Result<()> {
    ensure!(
        title.len() <= 512 && author.len() <= 512,
        "invalid title or author"
    );
    ensure!(
        provider.is_empty() || provider == LOCAL_KOKORO_PROVIDER,
        "Paid cloud providers were removed. Cadence uses local Kokoro."
    );
    match source {
        AUDIO_SOURCE_HUMAN => ensure!(
            voice.is_empty(),
            "do not specify a voice with companion audio"
        ),
        AUDIO_SOURCE_KOKORO => {
            ensure!(
                provider == LOCAL_KOKORO_PROVIDER,
                "expected kokoro provider"
            );
            ensure!(
                valid_voice(voice),
                "invalid Kokoro voice, expected [a-z0-9_-]{{1,64}}"
            );
        }
        _ => bail!("invalid audio source"),
    }
    Ok(())
}

fn path(a: &App, id: &str) -> PathBuf {
    a.root.join("uploads").join(id)
}
fn session(a: &App, id: &str) -> Result<Upload> {
    Ok(serde_json::from_value(a.db().one(
        "SELECT data FROM upload_sessions WHERE id=? AND expires_at>unixepoch()",
        &[id],
    )?)?)
}
pub async fn expire(a: &App) {
    let _lock = a.files.lock().await;
    let expired = a.db().run(
        "DELETE FROM upload_sessions WHERE expires_at<=unixepoch() RETURNING json_quote(id)",
        &[],
    );
    if let Ok(ids) = expired {
        for id in ids {
            let _ = fs::remove_dir_all(path(a, id.as_str().unwrap()));
        }
    }
}
pub async fn start(State(a): State<App>, Json(u): Json<Upload>) -> Api<Json<Value>> {
    validate(&u)?;
    let id = id();
    fs::create_dir(path(&a, &id))?;
    a.db().run(
        "INSERT INTO upload_sessions VALUES(?,?,unixepoch()+86400)",
        &[&id, &serde_json::to_string(&u)?],
    )?;
    Ok(Json(json!({"upload_id":id,"chunk_size_bytes":CHUNK})))
}
pub async fn chunk(
    State(a): State<App>,
    Param((id, n)): Param<(String, u64)>,
    body: Bytes,
) -> Api<StatusCode> {
    with_sessions(a, move |a| {
        let size = session(a, &id)?.total_size_bytes;
        ensure!(
            n < size.div_ceil(CHUNK) && body.len() as u64 == (size - n * CHUNK).min(CHUNK),
            "invalid chunk size or index"
        );
        let dir = path(a, &id);
        let mut part = tempfile::NamedTempFile::new_in(&dir)?;
        part.write_all(&body)?;
        part.persist(dir.join(n.to_string()))?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

struct Parts {
    upload: Upload,
    extension: String,
    paths: Vec<PathBuf>,
}

impl Parts {
    fn load(a: &App, id: &str, role: &str) -> Result<Self> {
        let upload = session(a, id)?;
        ensure!(upload.file_role == role, "expected {role} session");
        let extension = validate(&upload)?;
        let size = upload.total_size_bytes;
        let mut paths = Vec::new();
        for n in 0..size.div_ceil(CHUNK) {
            let p = path(a, id).join(n.to_string());
            let meta = p
                .symlink_metadata()
                .with_context(|| format!("missing {role} chunk {n}"))?;
            ensure!(
                meta.is_file() && meta.len() == (size - n * CHUNK).min(CHUNK),
                "invalid {role} chunk {n}"
            );
            paths.push(p);
        }
        Ok(Self {
            upload,
            extension,
            paths,
        })
    }

    fn copy_to(&self, mut out: impl Write) -> Result<()> {
        for p in &self.paths {
            std::io::copy(&mut fs::File::open(p)?, &mut out)?;
        }
        Ok(())
    }

    fn write_source(&self, dir: &Path) -> Result<String> {
        let mut file = fs::File::create(dir.join(format!("source.{}", self.extension)))?;
        let mut hash = Sha256::new();
        let mut buf = vec![0; 131072];
        for p in &self.paths {
            let mut input = fs::File::open(p)?;
            loop {
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
                file.write_all(&buf[..n])?;
            }
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    fn title(&self, title: &str) -> String {
        if title.trim().is_empty() {
            Path::new(&self.upload.filename)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            title.into()
        }
    }
}

// Keep the lock until the blocking task finishes even if the client disconnects.
async fn with_sessions<T: Send + 'static>(
    a: App,
    f: impl FnOnce(&App) -> Result<T> + Send + 'static,
) -> Api<T> {
    let guard = a.files.clone().lock_owned().await;
    Ok(tokio::task::spawn_blocking(move || {
        let _guard = guard;
        f(&a)
    })
    .await??)
}

fn consume(db: &Db, ids: &[&str]) -> Result<()> {
    for id in ids {
        db.run("DELETE FROM upload_sessions WHERE id=?", &[id])?;
    }
    Ok(())
}

fn remove_parts(a: &App, ids: &[&str]) {
    for id in ids {
        // A replay can refer to absent sessions. Never join an unchecked request path.
        if valid_id(id) {
            let _ = fs::remove_dir_all(path(a, id));
        }
    }
}

fn published(key: &str, already: bool) -> Accepted {
    let code = if already {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    (
        code,
        Json(json!({"book_id":key,"already_published":already,"events":"/api/v1/events"})),
    )
}

fn register(
    a: &App,
    temp: TempDir,
    key: &str,
    book: Value,
    ids: &[&str],
    client_job: Option<&str>,
) -> Result<Accepted> {
    let dir = a.dir(key);
    fs::rename(temp.path(), &dir)?;
    let db = a.db();
    let result = db.tx(|| {
        if let Some(job) = client_job
            && let Some(existing) = db.published_book(job)?
        {
            consume(&db, ids)?;
            return Ok(Some(existing));
        }
        db.run("INSERT INTO books(id,data) VALUES(?,?)", &[key, &book.to_string()])?;
        if let Some(job) = client_job {
            db.run(
                "INSERT INTO jobs(book_id,status,progress_pct,stage_label) VALUES(?,'READY',100,'Ready')",
                &[key],
            )?;
            db.run(
                "INSERT INTO published_imports(client_job_id,book_id) VALUES(?,?)",
                &[job, key],
            )?;
        } else {
            db.run(
                "INSERT INTO jobs(book_id,status,progress_pct,stage_label) VALUES(?,'QUEUED',0,'Queued')",
                &[key],
            )?;
        }
        db.log_book(key)?;
        consume(&db, ids)?;
        Ok(None)
    });
    drop(db);
    if !matches!(result, Ok(None)) {
        let _ = fs::remove_dir_all(dir);
    }
    let previous = result?;
    remove_parts(a, ids);
    if let Some(existing) = previous {
        return Ok(published(&existing, true));
    }
    a.notify();
    if client_job.is_some() {
        Ok(published(key, false))
    } else {
        a.wake.notify_one();
        Ok((
            StatusCode::ACCEPTED,
            Json(json!({"book_id":key,"events":"/api/v1/events"})),
        ))
    }
}

fn enqueue(
    a: &App,
    mut opts: Options,
    book: Parts,
    audio: Option<Parts>,
    ids: &[&str],
) -> Result<Accepted> {
    if opts.provider.is_empty() {
        opts.provider = LOCAL_KOKORO_PROVIDER.into();
    }
    let source = if audio.is_some() {
        AUDIO_SOURCE_HUMAN
    } else {
        if opts.voice.is_empty() {
            opts.voice = DEFAULT_VOICE.into();
        }
        AUDIO_SOURCE_KOKORO
    };
    validate_metadata(
        &opts.title,
        &opts.author,
        &opts.provider,
        &opts.voice,
        source,
    )?;
    let temp = tempfile::tempdir_in(a.root.join("books"))?;
    let hash = book.write_source(temp.path())?;
    if let Some(audio) = audio {
        audio.copy_to(fs::File::create(temp.path().join("companion"))?)?;
    }
    let key = id();
    let data = json!({
        "id":key, "title":book.title(&opts.title), "auto_title":opts.title.trim().is_empty(),
        "author":opts.author, "format":book.extension, "provider":LOCAL_KOKORO_PROVIDER,
        "voice":opts.voice, "processing_location":"server", "audio_source":source,
        "source_filename":book.upload.filename, "source_size_bytes":book.upload.total_size_bytes,
        "source_sha256":hash, "created_at":now(), "updated_at":now(), "readable":false,
        "duration_ms":0, "audio_size_bytes":0
    });
    register(a, temp, &key, data, ids, None)
}

pub async fn complete(
    State(a): State<App>,
    Param(id): Param<String>,
    Json(mut opts): Json<Options>,
) -> Api<Accepted> {
    with_sessions(a, move |a| {
        let book = Parts::load(a, &id, "book")?;
        let audio_id = opts.audio_id.take();
        let mut ids = vec![id.as_str()];
        let audio = if let Some(k) = &audio_id {
            ids.push(k);
            Some(Parts::load(a, k, "audio")?)
        } else {
            None
        };
        enqueue(a, opts, book, audio, &ids)
    })
    .await
}

pub async fn direct(State(a): State<App>, mut parts: Multipart) -> Api<Accepted> {
    let tmp = tempfile::tempdir_in(a.root.join("uploads"))?;
    let mut fields = json!({});
    let mut book = None;
    let mut audio = None;
    let mut size = 0;
    while let Some(p) = parts.next_field().await? {
        let role = p.name().unwrap_or("").to_owned();
        if matches!(role.as_str(), "book" | "audio") {
            let filename = p.file_name().context("filename")?.to_owned();
            let bytes = p.bytes().await?;
            size += bytes.len() as u64;
            ensure_api(size <= DIRECT, "use chunked upload")?;
            let upload = Upload {
                filename,
                file_role: role.clone(),
                total_size_bytes: bytes.len() as u64,
            };
            let extension = validate(&upload)?;
            let path = tmp.path().join(&role);
            tokio::fs::write(&path, bytes).await?;
            let file = Parts {
                upload,
                extension,
                paths: vec![path],
            };
            if role == "book" {
                book = Some(file)
            } else {
                audio = Some(file)
            }
        } else if matches!(role.as_str(), "title" | "author" | "provider" | "voice") {
            fields[role] = json!(p.text().await?)
        }
    }
    let opts = serde_json::from_value(fields)?;
    let book = book.context("book required")?;
    Ok(tokio::task::spawn_blocking(move || {
        let _tmp = tmp;
        enqueue(&a, opts, book, audio, &[])
    })
    .await??)
}

pub async fn publish(State(a): State<App>, Json(req): Json<PublishRequest>) -> Api<Accepted> {
    ensure_api(valid_id(&req.client_job_id), "invalid client_job_id")?;
    validate_metadata(
        &req.title,
        &req.author,
        &req.provider,
        &req.voice,
        &req.audio_source,
    )?;
    with_sessions(a, move |a| publish_bundle(a, req)).await
}

fn publish_bundle(a: &App, req: PublishRequest) -> Result<Accepted> {
    let mut ids = vec![
        req.book_upload_id.as_str(),
        &req.audio_upload_id,
        &req.manifest_upload_id,
        &req.timeline_upload_id,
    ];
    ids.extend(req.cover_upload_id.as_deref());
    ids.extend(req.rendered_upload_id.as_deref());

    // The first reply may have been lost after these sessions were consumed.
    {
        let db = a.db();
        if let Some(existing) = db.published_book(&req.client_job_id)? {
            db.tx(|| consume(&db, &ids))?;
            drop(db);
            remove_parts(a, &ids);
            return Ok(published(&existing, true));
        }
    }

    let book = Parts::load(a, &req.book_upload_id, "book")?;
    let audio = Parts::load(a, &req.audio_upload_id, "audio")?;
    ensure!(audio.extension == "m4a", "published audio must be an M4A");
    let manifest = Parts::load(a, &req.manifest_upload_id, "manifest")?;
    let timeline = Parts::load(a, &req.timeline_upload_id, "timeline")?;
    let cover = req
        .cover_upload_id
        .as_deref()
        .map(|id| Parts::load(a, id, "cover"))
        .transpose()?;
    let rendered = req
        .rendered_upload_id
        .as_deref()
        .map(|id| Parts::load(a, id, "rendered"))
        .transpose()?;
    ensure!(
        matches!(book.extension.as_str(), "md" | "txt") == rendered.is_some(),
        "rendered HTML is required only for Markdown and text"
    );

    let temp = tempfile::tempdir_in(a.root.join("books"))?;
    let dir = temp.path();
    let hash = book.write_source(dir)?;
    audio.copy_to(fs::File::create(dir.join("audio.m4a"))?)?;
    manifest.copy_to(fs::File::create(dir.join("manifest.json"))?)?;
    timeline.copy_to(fs::File::create(dir.join("timeline.json"))?)?;
    if let Some(rendered) = rendered {
        rendered.copy_to(fs::File::create(dir.join("rendered.html"))?)?;
    }
    if let Some(cover) = cover {
        let mut bytes = Vec::with_capacity(cover.upload.total_size_bytes as usize);
        cover.copy_to(&mut bytes)?;
        cadence_pipeline::cover(dir, &bytes)?;
    }
    let bundle = cadence_pipeline::validate_bundle(dir, &book.extension)?;
    let mut m = bundle.manifest;
    ensure!(
        m.audio_source == req.audio_source,
        "manifest audio source mismatch"
    );
    let key = id();
    m.book_id = key.clone();
    write_manifests(dir, &m)?;
    let data = json!({
        "id":key, "title":book.title(&req.title), "author":req.author, "format":book.extension,
        "provider":req.provider, "voice":req.voice, "audio_source":req.audio_source,
        "processing_location":"pc", "client_job_id":req.client_job_id, "readable":true,
        "source_filename":book.upload.filename, "source_size_bytes":bundle.source_size_bytes,
        "source_sha256":hash, "created_at":now(), "updated_at":now(),
        "sentence_count":m.sentences.len(), "chapter_count":m.chapters.len(),
        "duration_ms":m.duration_ms, "audio_size_bytes":bundle.audio_size_bytes
    });
    register(a, temp, &key, data, &ids, Some(&req.client_job_id))
}
