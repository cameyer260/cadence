use anyhow::{Result, bail};
use cadence_core::DEFAULT_VOICE;
use cadence_pipeline::{
    ModelConfig, ModelStatus,
    models::{FP32, MICHAEL, QUANTIZED, SMALL_EN, TOKENIZER, TURBO, WHISPER_RUNTIME},
};
use clap::{Subcommand, ValueEnum};
use std::time::Duration;

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum KokoroVariant {
    Quantized,
    Fp32,
}

impl KokoroVariant {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quantized => "quantized",
            Self::Fp32 => "fp32",
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
pub enum WhisperVariant {
    #[value(name = "small.en")]
    SmallEn,
    Turbo,
}

impl WhisperVariant {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SmallEn => "small.en",
            Self::Turbo => "turbo",
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum ModelsAction {
    /// Show local Kokoro and Whisper model readiness
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Download and SHA-256 verify local Kokoro and Whisper models
    Install {
        #[arg(long, value_enum)]
        kokoro: Option<KokoroVariant>,
        #[arg(long, value_enum)]
        whisper: Option<WhisperVariant>,
    },
    /// Verify Kokoro (am_michael), Whisper model and whisper-cli readiness
    Verify,
}

pub fn format_model_status(status: &ModelStatus) -> String {
    let flag = |ok: bool| if ok { "ready" } else { "not ready" };
    let mut out = String::new();
    out.push_str(&format!("models_dir: {}\n", status.models_dir.display()));
    out.push_str(&format!(
        "kokoro: {} ({}, voice {DEFAULT_VOICE})\n",
        flag(status.kokoro_ready),
        status.kokoro_model
    ));
    out.push_str(&format!(
        "whisper: {} ({})\n",
        flag(status.whisper_ready),
        status.whisper_model
    ));
    out.push_str(&format!(
        "whisper-cli: {} ({})\n",
        flag(status.whisper_cli_ready),
        status.whisper_bin.display()
    ));
    if !status.missing.is_empty() {
        out.push_str("missing:\n");
        for item in &status.missing {
            out.push_str(&format!("  - {item}\n"));
        }
    }
    if !status.corrupt.is_empty() {
        out.push_str("corrupt:\n");
        for item in &status.corrupt {
            out.push_str(&format!("  - {item}\n"));
        }
    }
    if !status.kokoro_ready || !status.whisper_ready {
        out.push_str("recovery: run `cadence models install` to download or repair model files\n");
    }
    if !status.whisper_cli_ready {
        out.push_str(&format!(
            "recovery: install {WHISPER_RUNTIME} (`whisper-cli`) on PATH or set CADENCE_WHISPER_BIN\n"
        ));
    }
    out
}

pub async fn run_models(action: ModelsAction) -> Result<()> {
    let cfg = ModelConfig::from_env()?;
    match action {
        ModelsAction::Status { json } => {
            let status = tokio::task::spawn_blocking(move || cfg.status()).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&status)?);
            } else {
                print!("{}", format_model_status(&status));
            }
            Ok(())
        }
        ModelsAction::Install { kokoro, whisper } => {
            let kokoro_variant = kokoro
                .map(KokoroVariant::as_str)
                .unwrap_or(&cfg.kokoro_model)
                .to_string();
            let whisper_variant = whisper
                .map(WhisperVariant::as_str)
                .unwrap_or(&cfg.whisper_model)
                .to_string();

            // Clean HTTP client with zero library credentials; redirects allowed for HuggingFace CDN.
            let client = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(30))
                .build()?;

            eprintln!(
                "Installing models into {} (kokoro={kokoro_variant}, whisper={whisper_variant})...",
                cfg.models_dir.display()
            );
            cfg.install_models(&client, &kokoro_variant, &whisper_variant)
                .await?;

            let mut check_cfg = cfg.clone();
            check_cfg.kokoro_model = kokoro_variant.clone();
            check_cfg.whisper_model = whisper_variant.clone();
            let status = tokio::task::spawn_blocking(move || check_cfg.status()).await?;

            let kokoro_spec = if kokoro_variant == "fp32" {
                FP32
            } else {
                QUANTIZED
            };
            let whisper_spec = if whisper_variant == "turbo" {
                TURBO
            } else {
                SMALL_EN
            };
            println!("Installed and verified:");
            for spec in [TOKENIZER, MICHAEL, kokoro_spec, whisper_spec] {
                println!("  {}", cfg.models_dir.join(spec.path).display());
            }
            print!("{}", format_model_status(&status));
            if !status.kokoro_ready || !status.whisper_ready {
                bail!("model verification failed after installation");
            }
            Ok(())
        }
        ModelsAction::Verify => {
            let verify_cfg = cfg.clone();
            let (kokoro_res, whisper_res, status) = tokio::task::spawn_blocking(move || {
                let k = verify_cfg.verify_kokoro(DEFAULT_VOICE);
                let w = verify_cfg.verify_whisper();
                let s = verify_cfg.status();
                (k, w, s)
            })
            .await?;
            print!("{}", format_model_status(&status));
            let mut errors = Vec::new();
            if let Err(e) = kokoro_res {
                errors.push(format!("kokoro: {e}"));
            }
            if let Err(e) = whisper_res {
                errors.push(format!("whisper: {e}"));
            }
            if !errors.is_empty() {
                bail!("{}", errors.join("; "));
            }
            println!("All local models and whisper-cli verified.");
            Ok(())
        }
    }
}
