use super::*;
use axum::{body::Bytes, extract::Multipart};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
type Accepted = (StatusCode, Json<Value>);
fn validate(u: &Upload) -> Result<String> {
    let ext = u
        .filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    ensure!(
        u.filename.len() <= 512 && u.total_size_bytes > 0 && u.total_size_bytes <= 8_000_000_000,
        "invalid file size or name"
    );
    match (u.file_role.as_str(), ext.as_str()) {
        ("book", "epub" | "pdf" | "md" | "txt") | ("audio", "mp3" | "m4b" | "m4a") => Ok(ext),
        ("book", "markdown") => Ok("md".into()),
        _ => bail!("unsupported file type"),
    }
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
    let _lock = a.files.lock().await;
    let size = session(&a, &id)?.total_size_bytes;
    ensure_api(
        n < size.div_ceil(CHUNK) && body.len() as u64 == (size - n * CHUNK).min(CHUNK),
        "invalid chunk size or index",
    )?;
    atomic(&path(&a, &id).join(n.to_string()), &body)?;
    Ok(StatusCode::NO_CONTENT)
}
fn enqueue(
    a: &App,
    opts: Options,
    book: Upload,
    parts: &[PathBuf],
    audio: &[PathBuf],
) -> Result<Accepted> {
    let format = validate(&book)?;
    let provider = if opts.provider.is_empty() {
        a.tts.default_provider.clone()
    } else {
        opts.provider
    };
    let voice = opts.voice.trim();
    ensure!(
        (provider == AUTO_PROVIDER || PROVIDERS.contains(&provider.as_str()))
            && voice.len() < 200
            && opts.title.len() < 512
            && opts.author.len() < 512,
        "invalid provider or metadata"
    );
    // Voice names are provider-specific. Automatic routing could switch providers.
    ensure!(
        !audio.is_empty() || provider != AUTO_PROVIDER || voice.is_empty(),
        "choose google-chirp3, deepinfra-kokoro or deepinfra-orpheus to use a custom voice"
    );
    ensure!(
        !audio.is_empty()
            || provider != crate::tts::GOOGLE
            || crate::tts::google_voice(voice).is_ok(),
        "Google voices must be an en-US-Chirp3-HD voice such as en-US-Chirp3-HD-Charon"
    );
    let key = id();
    let auto = opts.title.trim().is_empty();
    let title = if auto {
        Path::new(&book.filename)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    } else {
        opts.title
    };
    let source = if audio.is_empty() {
        format!("tts:{provider}")
    } else {
        "human".into()
    };
    let temp = tempfile::tempdir_in(a.root.join("books"))?;
    let mut file = fs::File::create(temp.path().join(format!("source.{format}")))?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 131072];
    for p in parts {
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
    if !audio.is_empty() {
        let mut out = fs::File::create(temp.path().join("companion"))?;
        for p in audio {
            std::io::copy(&mut fs::File::open(p)?, &mut out)?;
        }
    }
    let book = json!({"id":key,"title":title,"auto_title":auto,"author":opts.author,"format":format,"provider":provider,"requested_provider":provider,"voice":voice,
 "source_filename":book.filename,"source_size_bytes":book.total_size_bytes,"source_sha256":format!("{:x}",hash.finalize()),"audio_source":source,"created_at":now(),"updated_at":now(),"readable":false,"duration_ms":0,"audio_size_bytes":0});
    fs::rename(temp.path(), a.dir(&key))?;
    let db = a.db();
    let result=db.tx(||{
 db.run("INSERT INTO books(id,data) VALUES(?,?)",&[&key,&book.to_string()])?;
 db.run("INSERT INTO jobs(book_id,status,progress_pct,stage_label) VALUES(?,'QUEUED',0,'Queued')",&[&key])?;
 db.log_book(&key)
 });
    if let Err(e) = result {
        let _ = fs::remove_dir_all(a.dir(&key));
        return Err(e);
    }
    a.notify();
    a.wake.notify_one();
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"book_id":key,"events":"/api/v1/events"})),
    ))
}
pub async fn complete(
    State(a): State<App>,
    Param(id): Param<String>,
    Json(opts): Json<Options>,
) -> Api<Accepted> {
    let _lock = a.files.lock().await;
    let book = session(&a, &id)?;
    ensure_api(book.file_role == "book", "complete the book session")?;
    let parts = |key: &str, u: &Upload| -> Result<Vec<PathBuf>> {
        (0..u.total_size_bytes.div_ceil(CHUNK))
            .map(|n| {
                let p = path(&a, key).join(n.to_string());
                ensure!(p.is_file(), "missing chunk {n}");
                Ok(p)
            })
            .collect()
    };
    let files = parts(&id, &book)?;
    let mut ids = vec![id];
    let mut audio = vec![];
    if let Some(k) = &opts.audio_id {
        let u = session(&a, k)?;
        ensure_api(u.file_role == "audio", "expected audio session")?;
        audio = parts(k, &u)?;
        ids.push(k.clone());
    }
    let app = a.clone();
    let result =
        tokio::task::spawn_blocking(move || enqueue(&app, opts, book, &files, &audio)).await??;
    for k in ids {
        a.db()
            .run("DELETE FROM upload_sessions WHERE id=?", &[&k])?;
        let _ = fs::remove_dir_all(path(&a, &k));
    }
    Ok(result)
}
pub async fn direct(State(a): State<App>, mut parts: Multipart) -> Api<Accepted> {
    let tmp = tempfile::tempdir_in(a.root.join("uploads"))?;
    let mut fields = json!({});
    let mut book = None;
    let mut audio = vec![];
    let mut size = 0;
    while let Some(p) = parts.next_field().await? {
        let role = p.name().unwrap_or("").to_owned();
        if matches!(role.as_str(), "book" | "audio") {
            let filename = p.file_name().context("filename")?.to_owned();
            let bytes = p.bytes().await?;
            size += bytes.len() as u64;
            ensure_api(size <= DIRECT, "use chunked upload")?;
            let u = Upload {
                filename,
                file_role: role.clone(),
                total_size_bytes: bytes.len() as u64,
            };
            validate(&u)?;
            let path = tmp.path().join(&role);
            fs::write(&path, bytes)?;
            if role == "book" {
                book = Some(u)
            } else {
                audio = vec![path]
            }
        } else if matches!(role.as_str(), "title" | "author" | "provider" | "voice") {
            fields[role] = json!(p.text().await?)
        }
    }
    Ok(enqueue(
        &a,
        serde_json::from_value(fields)?,
        book.context("book required")?,
        &[tmp.path().join("book")],
        &audio,
    )?)
}
