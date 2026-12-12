use anyhow::{Context, Result, bail, ensure};
use cadence_core::*;
use clap::{Parser, Subcommand};
use reqwest::{Client, RequestBuilder, Url, header::HeaderMap};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Parser)]
#[command(version, about = "Manage your Cadence library")]
struct Args {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    Login,
    Ls,
    Status {
        book_id: String,
    },
    Rm {
        book_id: String,
    },
    Retry {
        book_id: String,
    },
    Push {
        book: PathBuf,
        #[arg(long)]
        audio: Option<PathBuf>,
        #[arg(long, default_value = "")]
        title: String,
        #[arg(long, default_value = "")]
        author: String,
        /// auto (Google allowance then DeepInfra), google-chirp3, deepinfra-kokoro or deepinfra-orpheus
        #[arg(long, default_value = "")]
        provider: String,
        /// Voice name for a specific provider. Leave empty with auto.
        #[arg(long, default_value = "")]
        voice: String,
        #[arg(long)]
        watch: bool,
    },
}
#[derive(Serialize, Deserialize)]
struct Config {
    url: String,
    client_id: String,
    client_secret: String,
}
impl Config {
    fn settings(&self) -> Result<(Url, HeaderMap)> {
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
    fn client(&self) -> Result<Api> {
        let (url, headers) = self.settings()?;
        Ok(Api {
            client: Client::builder()
                .default_headers(headers)
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(15))
                .build()?,
            base: format!("{}api/v1", url),
        })
    }
}
fn ask(prompt: &str, secret: bool) -> Result<String> {
    use std::process::Command;
    eprint!("{prompt} ");
    io::stderr().flush()?;
    let echo = |arg: &str| {
        Command::new("stty")
            .arg(arg)
            .status()
            .is_ok_and(|s| s.success())
    };
    if secret {
        ensure!(echo("-echo"), "login needs a terminal")
    }
    let mut s = String::new();
    let rc = io::stdin().read_line(&mut s);
    if secret {
        echo("echo");
        eprintln!()
    }
    rc?;
    Ok(s.trim().into())
}
struct Api {
    client: Client,
    base: String,
}
async fn send(r: RequestBuilder) -> Result<Value> {
    let res = r.timeout(Duration::from_secs(300)).send().await?;
    let status = res.status();
    let bytes = res.bytes().await?;
    if !status.is_success() {
        let err = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
        bail!(
            "HTTP {} {}",
            status,
            err["error"].as_str().unwrap_or("check Access credentials")
        )
    }
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes).context("expected JSON from Cadence")
}
fn name(p: &Path) -> Result<&str> {
    p.file_name()
        .and_then(|n| n.to_str())
        .context("invalid filename")
}
impl Api {
    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }
    async fn upload(&self, path: &Path, role: &str) -> Result<String> {
        let mut input = fs::File::open(path)?;
        let size = input.metadata()?.len();
        let v = send(self.client.post(self.url("uploads")).json(&Upload {
            filename: name(path)?.into(),
            file_role: role.into(),
            total_size_bytes: size,
        }))
        .await?;
        let key = v["upload_id"].as_str().context("upload id")?;
        let limit = v["chunk_size_bytes"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= DIRECT)
            .context("chunk size")?;
        for n in 0..size.div_ceil(limit) {
            let mut data = vec![0; limit.min(size - n * limit) as usize];
            input.read_exact(&mut data)?;
            for retry in 0..3 {
                let result = send(
                    self.client
                        .put(self.url(&format!("uploads/{key}/chunks/{n}")))
                        .body(data.clone()),
                )
                .await;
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
                ((n + 1) * limit).min(size).div_ceil(1000000),
                size.div_ceil(1000000)
            );
        }
        Ok(key.into())
    }
    async fn push(&self, p: &Path, a: Option<&Path>, mut opts: Options) -> Result<String> {
        let size = p.metadata()?.len()
            + a.map(|p| p.metadata().map(|s| s.len()))
                .transpose()?
                .unwrap_or_default();
        let v = if size > DIRECT {
            let key = self.upload(p, "book").await?;
            if let Some(path) = a {
                opts.audio_id = Some(self.upload(path, "audio").await?)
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
            let mut files = vec![("book", name(p)?, book.as_slice())];
            if let (Some(path), Some(bytes)) = (a, &audio) {
                files.push(("audio", name(path)?, bytes))
            }
            let (mime, body) = form(
                &[
                    ("title", &opts.title),
                    ("author", &opts.author),
                    ("provider", &opts.provider),
                    ("voice", &opts.voice),
                ],
                &files,
            );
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
    async fn watch(&self, id: &str) -> Result<()> {
        let mut events = self
            .client
            .get(self.url("events"))
            .send()
            .await?
            .error_for_status()?;
        loop {
            let b = send(self.client.get(self.url(&format!("books/{id}")))).await?;
            show(&b);
            match b["status"].as_str() {
                Some("READY") => return Ok(()),
                Some("FAILED") => bail!("{}", b["error"]),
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
fn show(b: &Value) {
    let get = |k: &str| b[k].as_str().unwrap_or("-");
    let pct = b["progress"]["audio_offset_ms"]
        .as_f64()
        .unwrap_or_default()
        * 100.
        / b["duration_ms"].as_f64().unwrap_or_default().max(1.);
    let narrator = match b["audio_source"].as_str() {
        Some("human") => "companion recording".to_string(),
        _ => match (
            b["fallback_provider"].as_str(),
            b["fallback_from_sentence"].as_u64(),
        ) {
            (Some(next), Some(index)) => format!(
                "{} then {next} from sentence {}",
                get("provider"),
                index.saturating_add(1)
            ),
            _ => get("provider").to_string(),
        },
    };
    println!(
        "{}  {}  {}  {} {}%  {:.0}% played  {}  {}  {}  {}",
        get("id"),
        get("format"),
        get("status"),
        get("stage"),
        b["progress_pct"],
        pct,
        get("title"),
        narrator,
        b["provider_reason"].as_str().unwrap_or(""),
        b["error"].as_str().unwrap_or("")
    );
}
fn valid(id: &str) -> Result<()> {
    ensure!(
        id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid book id"
    );
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    let action = Args::parse().command;
    let path = PathBuf::from(std::env::var("HOME")?).join(".config/cadence/config.toml");
    if matches!(action, Action::Login) {
        let url = ask("Server [https://books.christophermeyer.dev]", false)?;
        let mut c = Config {
            url: if url.is_empty() {
                "https://books.christophermeyer.dev".into()
            } else {
                url
            },
            client_id: String::new(),
            client_secret: String::new(),
        };
        if c.url.starts_with("https:") {
            c.client_id = ask("Access client ID", false)?;
            c.client_secret = ask("Access client secret", true)?;
        }
        let api = c.client()?;
        send(api.client.get(api.url("health"))).await?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(id());
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(toml::to_string(&c)?.as_bytes())?;
        fs::rename(tmp, path)?;
        return Ok(());
    }
    ensure!(
        path.metadata()
            .context("run cadence login")?
            .permissions()
            .mode()
            & 0o077
            == 0,
        "set config permissions to 0600"
    );
    let api = toml::from_str::<Config>(&fs::read_to_string(path)?)?.client()?;
    match action {
        Action::Ls => {
            for b in send(api.client.get(api.url("books")))
                .await?
                .as_array()
                .context("library")?
            {
                show(b)
            }
        }
        Action::Push {
            book,
            audio,
            title,
            author,
            provider,
            voice,
            watch,
        } => {
            let id = api
                .push(
                    &book,
                    audio.as_deref(),
                    Options {
                        title,
                        author,
                        provider,
                        voice,
                        audio_id: None,
                    },
                )
                .await?;
            println!("{id}");
            if watch {
                api.watch(&id).await?
            }
        }
        Action::Status { book_id: id } => {
            valid(&id)?;
            show(&send(api.client.get(api.url(&format!("books/{id}")))).await?)
        }
        Action::Rm { book_id: id } => {
            valid(&id)?;
            send(api.client.delete(api.url(&format!("books/{id}")))).await?;
        }
        Action::Retry { book_id: id } => {
            valid(&id)?;
            send(
                api.client
                    .post(api.url(&format!("jobs/{id}/retry")))
                    .json(&json!({})),
            )
            .await?;
        }
        Action::Login => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn config(url: &str) -> Config {
        Config {
            url: url.to_owned(),
            client_id: "mock".into(),
            client_secret: "test".into(),
        }
    }
    #[test]
    fn token_only_sent_over_https() {
        for bad in [
            "http://example.org",
            "https://example.org/extra",
            "https://example.org/?parameter=yes",
        ] {
            assert!(config(bad).client().is_err());
        }
        let local = config("http://127.0.0.1:3100");
        let production = config("https://example.org");
        for (cfg, secret) in [(local, false), (production, true)] {
            let (_, headers) = cfg.settings().unwrap();
            let client = cfg.client().unwrap();
            let r = client.client.get(client.url("books")).build().unwrap();
            assert_eq!(headers.contains_key("cf-access-client-secret"), secret);
            assert_eq!(r.url().path(), "/api/v1/books");
            assert_eq!(headers["x-device-name"], "cli");
        }
    }
    #[test]
    fn book_id_must_be_one_valid_path_segment() {
        assert!(valid(&id()).is_ok());
        assert!(valid("../books").is_err());
        assert!(valid("").is_err());
    }
}
