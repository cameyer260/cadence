//! Explicit provisioning only. Verification and inference work entirely offline.
use anyhow::{Context, Result, bail, ensure};
use cadence_core::DEFAULT_VOICE;
use reqwest::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};
use tokio::io::AsyncWriteExt;

pub const WHISPER_RUNTIME: &str = "ggml-org/whisper.cpp v1.9.6";
const INSTALL: &str = "run `cadence models install`";

#[derive(Clone, Copy, Debug)]
pub struct ModelSpec {
    pub path: &'static str,
    pub url: &'static str,
    pub license: &'static str,
    pub sha256: &'static str,
}

macro_rules! kokoro {
    ($name:literal, $remote:literal, $hash:literal) => {
        ModelSpec {
            path: concat!("kokoro-v1/", $name),
            url: concat!("https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231/", $remote),
            license: "Apache-2.0",
            sha256: $hash,
        }
    };
}
macro_rules! whisper {
    ($name:literal, $hash:literal) => {
        ModelSpec {
            path: concat!("whisper/", $name),
            url: concat!("https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/", $name),
            license: "MIT",
            sha256: $hash,
        }
    };
}

pub const TOKENIZER: ModelSpec = kokoro!(
    "tokenizer.json",
    "tokenizer.json",
    "77a02c8e164413299b4b4c403b14f8e0e1c1b727db4d46a09d6327b861060a34"
);
pub const MICHAEL: ModelSpec = kokoro!(
    "am_michael.bin",
    "voices/am_michael.bin",
    "1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1"
);
pub const QUANTIZED: ModelSpec = kokoro!(
    "model_quantized.onnx",
    "onnx/model_quantized.onnx",
    "fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478"
);
pub const FP32: ModelSpec = kokoro!(
    "model.onnx",
    "onnx/model.onnx",
    "8fbea51ea711f2af382e88c833d9e288c6dc82ce5e98421ea61c058ce21a34cb"
);
pub const SMALL_EN: ModelSpec = whisper!(
    "ggml-small.en.bin",
    "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d"
);
pub const TURBO: ModelSpec = whisper!(
    "ggml-large-v3-turbo-q5_0.bin",
    "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2"
);

fn kokoro_spec(variant: &str) -> Result<ModelSpec> {
    match variant {
        "quantized" => Ok(QUANTIZED),
        "fp32" => Ok(FP32),
        _ => bail!("CADENCE_KOKORO_MODEL must be quantized or fp32"),
    }
}

fn whisper_spec(variant: &str) -> Result<(ModelSpec, &'static str)> {
    match variant {
        "small.en" => Ok((SMALL_EN, "small.en")),
        "turbo" => Ok((TURBO, "large.v3.turbo")),
        _ => bail!("CADENCE_WHISPER_MODEL must be small.en or turbo"),
    }
}

pub(crate) fn voice_name(voice: &str) -> Result<&str> {
    let voice = if voice.is_empty() {
        DEFAULT_VOICE
    } else {
        voice
    };
    ensure!(
        voice.len() <= 64
            && voice
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')),
        "invalid Kokoro voice, expected [a-z0-9_-]{{1,64}}"
    );
    Ok(voice)
}

fn executable(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    meta.is_file()
}

#[derive(Clone, Debug)]
pub struct ModelConfig {
    pub models_dir: PathBuf,
    pub kokoro_model: String,
    pub whisper_model: String,
    pub whisper_bin: PathBuf,
    pub threads: usize,
}

#[derive(Debug, Serialize)]
pub struct ModelStatus {
    pub models_dir: PathBuf,
    pub kokoro_model: String,
    pub kokoro_ready: bool,
    pub whisper_model: String,
    pub whisper_ready: bool,
    pub whisper_cli_ready: bool,
    pub whisper_bin: PathBuf,
    pub missing: Vec<String>,
    pub corrupt: Vec<String>,
}

impl ModelConfig {
    pub fn from_env() -> Result<Self> {
        Self::parse(|key| env::var_os(key))
    }

    fn parse(get: impl Fn(&str) -> Option<OsString>) -> Result<Self> {
        let path = |key| get(key).filter(|s| !s.is_empty()).map(PathBuf::from);
        let setting = |key, default: &str| {
            get(key)
                .unwrap_or_else(|| default.into())
                .into_string()
                .map_err(|_| anyhow::anyhow!("{key} must be UTF-8"))
        };
        let home = path("HOME");
        let models_dir = path("CADENCE_MODELS_DIR")
            .or_else(|| {
                path("XDG_DATA_HOME")
                    .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
                    .map(|base| base.join("cadence/models"))
            })
            .context("set CADENCE_MODELS_DIR, XDG_DATA_HOME or HOME")?;
        let whisper_bin = path("CADENCE_WHISPER_BIN")
            .or_else(|| {
                env::split_paths(&get("PATH")?)
                    .map(|p| p.join("whisper-cli"))
                    .find(|p| executable(p))
            })
            .or_else(|| home.map(|h| h.join(".local/bin/whisper-cli")))
            .unwrap_or_else(|| "whisper-cli".into());
        let kokoro_model = setting("CADENCE_KOKORO_MODEL", "quantized")?;
        let whisper_model = setting("CADENCE_WHISPER_MODEL", "small.en")?;
        kokoro_spec(&kokoro_model)?;
        whisper_spec(&whisper_model)?;
        let default = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8);
        let threads = setting("CADENCE_THREADS", &default.to_string())?
            .parse::<usize>()
            .ok()
            .filter(|&n| n > 0 && n <= i32::MAX as usize)
            .context("CADENCE_THREADS must be a positive integer")?;
        Ok(Self {
            models_dir,
            kokoro_model,
            whisper_model,
            whisper_bin,
            threads,
        })
    }

    /// Hash all selected files and check the default voice. CLI availability
    /// is separate from Whisper model readiness. Run this off the async executor.
    pub fn status(&self) -> ModelStatus {
        let mut status = ModelStatus {
            models_dir: self.models_dir.clone(),
            kokoro_model: self.kokoro_model.clone(),
            whisper_model: self.whisper_model.clone(),
            whisper_bin: self.whisper_bin.clone(),
            whisper_cli_ready: executable(&self.whisper_bin),
            kokoro_ready: true,
            whisper_ready: true,
            missing: vec![],
            corrupt: vec![],
        };
        let mut check = |spec: Result<ModelSpec>| {
            match spec {
                Ok(file) if file.verify(&self.models_dir).is_ok() => return true,
                Ok(file) if !self.models_dir.join(file.path).exists() => {
                    status.missing.push(file.path.into())
                }
                Ok(file) => status.corrupt.push(file.path.into()),
                Err(e) => status.corrupt.push(e.to_string()),
            }
            false
        };
        // Report every missing file, even when the entire directory is absent.
        for file in [Ok(TOKENIZER), Ok(MICHAEL), kokoro_spec(&self.kokoro_model)] {
            status.kokoro_ready &= check(file);
        }
        status.whisper_ready = check(whisper_spec(&self.whisper_model).map(|s| s.0));
        if !status.whisper_cli_ready {
            status.missing.push(format!(
                "executable {} ({WHISPER_RUNTIME})",
                self.whisper_bin.display()
            ));
        }
        status
    }

    pub(crate) fn kokoro_files(&self) -> Result<(PathBuf, PathBuf)> {
        Ok((
            kokoro_spec(&self.kokoro_model)?.verify(&self.models_dir)?,
            TOKENIZER.verify(&self.models_dir)?,
        ))
    }

    pub(crate) fn voice_file(&self, voice: &str) -> Result<PathBuf> {
        let voice = voice_name(voice)?;
        if voice == DEFAULT_VOICE {
            return MICHAEL.verify(&self.models_dir);
        }
        // User-supplied voices have no pinned digest. Check the matrix dimensions.
        let path = self.models_dir.join(format!("kokoro-v1/{voice}.bin"));
        ensure!(
            path.metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() % 1024 == 0),
            "missing or invalid voice {}. Supply a Kokoro voice or {INSTALL} for {DEFAULT_VOICE}",
            path.display()
        );
        Ok(path)
    }

    pub fn verify_kokoro(&self, voice: &str) -> Result<()> {
        self.voice_file(voice)?;
        self.kokoro_files()?;
        Ok(())
    }

    pub(crate) fn whisper_files(&self) -> Result<(PathBuf, &'static str)> {
        let (model, preset) = whisper_spec(&self.whisper_model)?;
        let path = model.verify(&self.models_dir)?;
        ensure!(
            executable(&self.whisper_bin),
            "missing whisper-cli executable at {}. Install {WHISPER_RUNTIME} and set CADENCE_WHISPER_BIN",
            self.whisper_bin.display()
        );
        Ok((path, preset))
    }

    pub fn verify_whisper(&self) -> Result<()> {
        self.whisper_files()?;
        Ok(())
    }

    /// Provision a specific pair without changing the current environment.
    /// The caller should use an HTTP client without library credentials.
    pub async fn install_models(
        &self,
        client: &Client,
        kokoro_variant: &str,
        whisper_variant: &str,
    ) -> Result<()> {
        let files = [
            TOKENIZER,
            MICHAEL,
            kokoro_spec(kokoro_variant)?,
            whisper_spec(whisper_variant)?.0,
        ];
        for file in files {
            file.install(client, &self.models_dir).await?;
        }
        Ok(())
    }
}

impl ModelSpec {
    fn verify(self, dir: &Path) -> Result<PathBuf> {
        let path = dir.join(self.path);
        let mut input = fs::File::open(&path)
            .with_context(|| format!("missing or unreadable {}. {INSTALL}", path.display()))?;
        let mut hash = Sha256::new();
        io::copy(&mut input, &mut hash)
            .with_context(|| format!("cannot read {}. {INSTALL}", path.display()))?;
        ensure!(
            format!("{:x}", hash.finalize()) == self.sha256,
            "corrupt {} (SHA-256 mismatch). {INSTALL}",
            path.display()
        );
        Ok(path)
    }

    async fn install(self, client: &Client, dir: &Path) -> Result<()> {
        let base = dir.to_owned();
        if tokio::task::spawn_blocking(move || self.verify(&base))
            .await?
            .is_ok()
        {
            return Ok(());
        }
        let dest = dir.join(self.path);
        let parent = dest.parent().context("missing model directory")?;
        tokio::fs::create_dir_all(parent).await?;
        let (file, temp) = tempfile::Builder::new()
            .suffix(".part")
            .tempfile_in(parent)?
            .into_parts();
        let mut out = tokio::fs::File::from_std(file);
        let mut response = client.get(self.url).send().await?.error_for_status()?;
        let mut hash = Sha256::new();
        while let Some(chunk) = response.chunk().await? {
            hash.update(&chunk);
            out.write_all(&chunk).await?;
        }
        ensure!(
            format!("{:x}", hash.finalize()) == self.sha256,
            "SHA-256 mismatch for {}. Retry with `cadence models install`",
            self.path
        );
        out.flush().await?;
        out.sync_all().await?;
        drop(out);
        temp.persist(dest)?;
        Ok(())
    }
}

pub async fn install_models(
    client: &Client,
    kokoro_variant: &str,
    whisper_variant: &str,
) -> Result<()> {
    ModelConfig::from_env()?
        .install_models(client, kokoro_variant, whisper_variant)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, &str)]) -> Result<ModelConfig> {
        ModelConfig::parse(|key| pairs.iter().find(|p| p.0 == key).map(|p| p.1.into()))
    }

    #[test]
    fn environment_defaults_overrides_and_bad_settings() {
        let cfg = settings(&[("HOME", "/fake")]).unwrap();
        assert_eq!(
            cfg.models_dir,
            Path::new("/fake/.local/share/cadence/models")
        );
        assert_eq!(cfg.whisper_bin, Path::new("/fake/.local/bin/whisper-cli"));
        assert_eq!(cfg.kokoro_model, "quantized");
        assert_eq!(cfg.whisper_model, "small.en");
        assert!((1..=8).contains(&cfg.threads));
        let cfg = settings(&[("HOME", "/home"), ("XDG_DATA_HOME", "/data")]).unwrap();
        assert_eq!(cfg.models_dir, Path::new("/data/cadence/models"));
        let cfg = settings(&[
            ("CADENCE_MODELS_DIR", "/m"),
            ("CADENCE_WHISPER_BIN", "/bin/w"),
            ("CADENCE_THREADS", "10"),
            ("CADENCE_KOKORO_MODEL", "fp32"),
            ("CADENCE_WHISPER_MODEL", "turbo"),
        ])
        .unwrap();
        assert_eq!(cfg.models_dir, Path::new("/m"));
        assert_eq!(cfg.whisper_bin, Path::new("/bin/w"));
        assert_eq!(cfg.threads, 10);
        assert_eq!(kokoro_spec(&cfg.kokoro_model).unwrap().path, FP32.path);
        assert_eq!(
            whisper_spec(&cfg.whisper_model).unwrap().1,
            "large.v3.turbo"
        );
        for bad in [
            ("CADENCE_THREADS", "-2"),
            ("CADENCE_THREADS", "0"),
            ("CADENCE_THREADS", "nan"),
            ("CADENCE_KOKORO_MODEL", "other"),
            ("CADENCE_WHISPER_MODEL", "other"),
        ] {
            assert!(settings(&[("HOME", "/fake"), bad]).is_err());
        }
        for bad in [
            "../outside",
            "a/b",
            "space here",
            "CAPS",
            ".",
            &"a".repeat(65),
        ] {
            assert!(voice_name(bad).is_err());
        }
        assert_eq!(voice_name("").unwrap(), DEFAULT_VOICE);
    }

    #[test]
    fn status_distinguishes_missing_corrupt_and_executable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().to_str().unwrap();
        let bin = tmp.path().join("whisper-cli");
        fs::write(&bin, "#!/bin/sh\n")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o700))?;
        }
        let cfg = settings(&[("PATH", path), ("CADENCE_MODELS_DIR", path)])?;
        assert_eq!(cfg.whisper_bin, bin);
        fs::create_dir(tmp.path().join("kokoro-v1"))?;
        fs::write(tmp.path().join(QUANTIZED.path), "incomplete")?;
        let state = cfg.status();
        assert!(!state.kokoro_ready && !state.whisper_ready && state.whisper_cli_ready);
        assert_eq!(state.missing, [TOKENIZER.path, MICHAEL.path, SMALL_EN.path]);
        assert_eq!(state.corrupt, [QUANTIZED.path]);
        for result in [
            cfg.verify_kokoro(""),
            cfg.verify_whisper(),
            QUANTIZED.verify(tmp.path()).map(|_| ()),
        ] {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("cadence models install")
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn installation_checks_content_before_replacing_and_skips_valid_files() -> Result<()> {
        use tokio::{
            io::{AsyncBufReadExt, BufReader},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").await?;
        let client = Client::builder()
            .no_proxy()
            .resolve("models.invalid", server.local_addr()?)
            .build()?;
        let task = tokio::spawn(async move {
            for data in ["bad", "abc"] {
                let (mut stream, _) = server.accept().await.unwrap();
                let mut lines = BufReader::new(&mut stream).lines();
                assert_eq!(
                    lines.next_line().await.unwrap().unwrap(),
                    "GET /model HTTP/1.1"
                );
                while lines
                    .next_line()
                    .await
                    .unwrap()
                    .is_some_and(|line| !line.is_empty())
                {}
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\n{data}"
                );
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        let file = ModelSpec {
            url: "http://models.invalid/model",
            path: "test.bin",
            license: "MIT",
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        let tmp = tempfile::tempdir()?;
        let dest = tmp.path().join(file.path);
        fs::write(&dest, "previous")?;
        let error = file.install(&client, tmp.path()).await.unwrap_err();
        assert!(error.to_string().contains("SHA-256"), "{error:#}");
        assert_eq!(fs::read(&dest)?, b"previous");
        file.install(&client, tmp.path()).await?;
        task.await?;
        file.install(&client, tmp.path()).await?;
        assert_eq!(fs::read(&dest)?, b"abc");
        assert_eq!(fs::read_dir(tmp.path())?.count(), 1);
        Ok(())
    }
}
