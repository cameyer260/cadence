use anyhow::{Context, Result, anyhow, bail, ensure};
use cadence_core::*;
use reqwest::{Client, RequestBuilder, StatusCode, Url, header::HeaderMap};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fmt, fs,
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub url: String,
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug)]
pub enum ConfigError {
    Missing,
    Permissions,
    Invalid(anyhow::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(f, "run cadence login"),
            Self::Permissions => write!(f, "set config permissions to 0600"),
            Self::Invalid(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug)]
pub enum ApiError {
    Transport(anyhow::Error),
    Http { status: StatusCode, message: String },
    Protocol(anyhow::Error),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "{e}"),
            Self::Http { status, message } => write!(f, "HTTP {status} {message}"),
            Self::Protocol(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ApiError {}

impl Config {
    pub fn settings(&self) -> Result<(Url, HeaderMap)> {
        let url = Url::parse(&self.url)?;
        ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1")),
            "use HTTPS or loopback"
        );
        ensure!(
            url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            "enter only the server origin"
        );
        let mut headers = HeaderMap::new();
        headers.insert("X-Device-Name", "cli".parse()?);
        if url.scheme() == "https" {
            for (key, value) in [
                ("CF-Access-Client-Id", &self.client_id),
                ("CF-Access-Client-Secret", &self.client_secret),
            ] {
                ensure!(!value.is_empty(), "missing service token");
                let mut v = reqwest::header::HeaderValue::from_str(value)?;
                v.set_sensitive(true);
                headers.insert(key, v);
            }
        }
        Ok((url, headers))
    }

    pub fn client(&self) -> Result<Api> {
        let (url, headers) = self.settings()?;
        let mut builder = Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15));
        if url.scheme() == "http" {
            builder = builder.no_proxy();
        }
        Ok(Api {
            client: builder.build()?,
            base: format!("{url}api/v1"),
        })
    }
}

pub fn config_path() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .context("HOME is not set")?;
    Ok(PathBuf::from(home).join(".config/cadence/config.toml"))
}

pub fn load_config(path: &Path) -> std::result::Result<Config, ConfigError> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ConfigError::Missing),
        Err(e) => return Err(ConfigError::Invalid(e.into())),
    };
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(ConfigError::Permissions);
    }
    let raw = fs::read_to_string(path).map_err(|e| ConfigError::Invalid(e.into()))?;
    toml::from_str::<Config>(&raw).map_err(|e| ConfigError::Invalid(e.into()))
}

pub fn try_read_server_url(path: &Path) -> Option<String> {
    load_config(path).ok().map(|c| c.url)
}

pub fn save_config(path: &Path, config: &Config) -> Result<()> {
    let parent = path.parent().context("missing config directory")?;
    fs::create_dir_all(parent)?;
    let tmp = path.with_extension(id());
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let write_res = file
        .write_all(toml::to_string(config)?.as_bytes())
        .and_then(|()| file.sync_all());
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    drop(file);
    fs::rename(&tmp, path)?;
    Ok(())
}

pub struct Api {
    pub client: Client,
    pub base: String,
}

pub async fn send_typed(r: RequestBuilder) -> std::result::Result<Value, ApiError> {
    let res = r
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .map_err(|e| ApiError::Transport(e.into()))?;
    let status = res.status();
    let bytes = res
        .bytes()
        .await
        .map_err(|e| ApiError::Transport(e.into()))?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
        let fallback = if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            "check Access credentials"
        } else {
            status.canonical_reason().unwrap_or("request failed")
        };
        let message = err["error"].as_str().unwrap_or(fallback).to_string();
        return Err(ApiError::Http { status, message });
    }
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes)
        .context("expected JSON from Cadence")
        .map_err(ApiError::Protocol)
}

pub async fn send(r: RequestBuilder) -> Result<Value> {
    send_typed(r).await.map_err(Into::into)
}

pub fn filename_str(p: &Path) -> Result<&str> {
    p.file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .context("invalid filename")
}

pub fn valid_id(value: &str) -> Result<()> {
    ensure!(
        value.len() == 32 && value.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid id (expected 32 hex characters)"
    );
    Ok(())
}

pub fn validate_voice(voice: &str, has_audio: bool) -> Result<String> {
    if has_audio {
        ensure!(
            voice.is_empty(),
            "--voice cannot be used together with --audio"
        );
        return Ok(String::new());
    }
    if voice.is_empty() {
        return Ok(String::new());
    }
    ensure!(
        voice.len() <= 64
            && voice.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
            }),
        "invalid --voice '{voice}': expected [a-z0-9_-]{{1,64}}"
    );
    Ok(voice.to_string())
}

pub fn validate_book_file(path: &Path) -> Result<String> {
    let meta =
        fs::metadata(path).with_context(|| format!("cannot access ebook '{}'", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() > 0 && meta.len() <= 8_000_000_000,
        "ebook '{}' must be a non-empty file",
        path.display()
    );
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "epub" | "pdf" | "md" | "txt" => Ok(ext),
        "markdown" => Ok("md".to_string()),
        _ => bail!(
            "unsupported ebook format '{}' (supported: epub, pdf, md, markdown, txt)",
            path.display()
        ),
    }
}

pub fn validate_audio_file(path: &Path) -> Result<String> {
    let meta =
        fs::metadata(path).with_context(|| format!("cannot access audio '{}'", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() > 0 && meta.len() <= 8_000_000_000,
        "audio '{}' must be a non-empty file",
        path.display()
    );
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" | "m4b" | "m4a" => Ok(ext),
        _ => bail!(
            "unsupported audio format '{}' (supported: mp3, m4b, m4a)",
            path.display()
        ),
    }
}

impl Api {
    pub fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }

    pub async fn health(&self) -> Result<Value> {
        send(self.client.get(self.url("health"))).await
    }

    pub async fn list_books(&self) -> Result<Vec<Value>> {
        let value = send(self.client.get(self.url("books"))).await?;
        value
            .as_array()
            .cloned()
            .context("expected array from /api/v1/books")
    }

    pub async fn book_details(&self, id: &str) -> Result<Value> {
        send(self.client.get(self.url(&format!("books/{id}")))).await
    }

    pub async fn delete_book(&self, id: &str) -> Result<()> {
        send(self.client.delete(self.url(&format!("books/{id}")))).await?;
        Ok(())
    }

    pub async fn retry_job(&self, id: &str) -> Result<()> {
        send(
            self.client
                .post(self.url(&format!("jobs/{id}/retry")))
                .json(&json!({})),
        )
        .await?;
        Ok(())
    }

    pub async fn start_upload(&self, req: &Upload) -> std::result::Result<(String, u64), ApiError> {
        let v = send_typed(self.client.post(self.url("uploads")).json(req)).await?;
        let upload_id = v["upload_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::Protocol(anyhow!("missing upload_id in server response")))?
            .to_string();
        let chunk_size = v["chunk_size_bytes"]
            .as_u64()
            .filter(|&n| n > 0 && n <= DIRECT)
            .ok_or_else(|| {
                ApiError::Protocol(anyhow!("invalid chunk_size_bytes in server response"))
            })?;
        Ok((upload_id, chunk_size))
    }

    pub async fn put_chunk(
        &self,
        upload_id: &str,
        chunk_index: u64,
        data: Vec<u8>,
    ) -> std::result::Result<(), ApiError> {
        send_typed(
            self.client
                .put(self.url(&format!("uploads/{upload_id}/chunks/{chunk_index}")))
                .body(data),
        )
        .await?;
        Ok(())
    }

    pub async fn publish_bundle(
        &self,
        req: &PublishRequest,
    ) -> std::result::Result<String, ApiError> {
        let v = send_typed(self.client.post(self.url("books/publish")).json(req)).await?;
        let book_id = v["book_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::Protocol(anyhow!("missing book_id in publish response")))?;
        valid_id(book_id).map_err(ApiError::Protocol)?;
        Ok(book_id.to_string())
    }

    async fn upload_file(&self, path: &Path, role: &str) -> Result<String> {
        let mut input = fs::File::open(path)?;
        let size = input.metadata()?.len();
        let (key, limit) = self
            .start_upload(&Upload {
                filename: filename_str(path)?.into(),
                file_role: role.into(),
                total_size_bytes: size,
            })
            .await?;
        for n in 0..size.div_ceil(limit) {
            let mut data = vec![0; limit.min(size - n * limit) as usize];
            input.read_exact(&mut data)?;
            for retry in 0..3 {
                let result = self.put_chunk(&key, n, data.clone()).await;
                if result.is_ok() {
                    break;
                }
                if retry == 2 {
                    result?;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            eprintln!(
                "{role} {}/{} MB",
                ((n + 1) * limit).min(size).div_ceil(1_000_000),
                size.div_ceil(1_000_000)
            );
        }
        Ok(key)
    }

    pub async fn push(&self, p: &Path, a: Option<&Path>, mut opts: Options) -> Result<String> {
        let size = p.metadata()?.len()
            + a.map(|p| p.metadata().map(|s| s.len()))
                .transpose()?
                .unwrap_or_default();
        let v = if size > DIRECT {
            let key = self.upload_file(p, "book").await?;
            if let Some(path) = a {
                opts.audio_id = Some(self.upload_file(path, "audio").await?);
            }
            send(
                self.client
                    .post(self.url(&format!("uploads/{key}/complete")))
                    .json(&opts),
            )
            .await?
        } else {
            eprintln!("Uploading {} KB", size.div_ceil(1000));
            let book = fs::read(p)?;
            let audio = a.map(fs::read).transpose()?;
            let mut files = vec![("book", filename_str(p)?, book.as_slice())];
            if let (Some(path), Some(bytes)) = (a, &audio) {
                files.push(("audio", filename_str(path)?, bytes));
            }
            let mut fields = vec![
                ("title", opts.title.as_str()),
                ("author", opts.author.as_str()),
                ("voice", opts.voice.as_str()),
            ];
            if !opts.provider.is_empty() {
                fields.push(("provider", opts.provider.as_str()));
            }
            let (mime, body) = form(&fields, &files);
            send(
                self.client
                    .post(self.url("books"))
                    .header("content-type", mime)
                    .body(body),
            )
            .await?
        };
        Ok(v["book_id"].as_str().context("book id")?.into())
    }

    pub async fn watch(&self, id: &str) -> Result<()> {
        let mut events = self
            .client
            .get(self.url("events"))
            .send()
            .await?
            .error_for_status()?;
        loop {
            let b = self.book_details(id).await?;
            show_server_book(&b);
            match b["status"].as_str() {
                Some("READY") => return Ok(()),
                Some("FAILED") => bail!("{}", b["error"].as_str().unwrap_or("server job failed")),
                _ => (),
            }
            if !matches!(
                tokio::time::timeout(Duration::from_secs(25), events.chunk()).await,
                Ok(Ok(Some(_)))
            ) {
                events = self
                    .client
                    .get(self.url("events"))
                    .send()
                    .await?
                    .error_for_status()?;
            }
        }
    }
}

pub fn format_server_book(b: &Value) -> String {
    let get = |k: &str| b[k].as_str().unwrap_or("-");
    let pct = b["progress"]["audio_offset_ms"]
        .as_f64()
        .unwrap_or_default()
        * 100.
        / b["duration_ms"].as_f64().unwrap_or_default().max(1.);
    let narrator = match b["audio_source"].as_str() {
        Some("human") => "companion recording".to_string(),
        Some(src) => {
            let provider = b["provider"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| src.strip_prefix("tts:").unwrap_or(src));
            match b["voice"].as_str().filter(|s| !s.is_empty()) {
                Some(voice) => format!("{provider} ({voice})"),
                None => provider.to_string(),
            }
        }
        None => get("provider").to_string(),
    };
    let progress_pct = b["progress_pct"].as_i64().unwrap_or_default();
    let error = b["error"].as_str().unwrap_or("");
    if error.is_empty() {
        format!(
            "{}  {}  {}  {} {}%  {:.0}% played  {}  {}",
            get("id"),
            get("format"),
            get("status"),
            get("stage"),
            progress_pct,
            pct,
            get("title"),
            narrator,
        )
    } else {
        format!(
            "{}  {}  {}  {} {}%  {:.0}% played  {}  {}  {}",
            get("id"),
            get("format"),
            get("status"),
            get("stage"),
            progress_pct,
            pct,
            get("title"),
            narrator,
            error,
        )
    }
}

pub fn show_server_book(b: &Value) {
    println!("{}", format_server_book(b));
}
