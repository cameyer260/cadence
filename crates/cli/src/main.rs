mod api;
mod local;
mod models;

use anyhow::{Result, bail, ensure};
use api::{
    Config, config_path, load_config, save_config, show_server_book, valid_id, validate_audio_file,
    validate_book_file, validate_voice,
};
use cadence_core::Options;
use clap::{Parser, Subcommand, ValueEnum};
use local::{
    RetryOutcome, StageInput, WorkerOptions, format_local_job_list_line, format_local_job_status,
    has_local_job, job_dir, list_local_jobs, load_job, prepare_local_retry, run_worker,
    spawn_detached_worker, stage_pc_job, state_dir, watch_local_job,
};
use models::{ModelsAction, run_models};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::Command,
};

#[derive(Parser, Debug)]
#[command(version, about = "Manage your Cadence library")]
struct Args {
    #[command(subcommand)]
    command: Action,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum Where {
    Pc,
    Server,
}

#[derive(Subcommand, Debug)]
enum Action {
    /// Configure server origin and Cloudflare Access service token
    Login,
    /// List books in the configured server library
    Ls,
    /// List local PC processing jobs
    Jobs,
    /// Check status of a local PC job or a server book
    Status { id: String },
    /// Delete a book from the configured server library
    Rm { book_id: String },
    /// Retry a local PC job or server job on its original machine
    Retry {
        id: String,
        #[arg(long)]
        watch: bool,
        #[arg(long)]
        foreground: bool,
    },
    /// Import an ebook (and optional companion recording) on this PC or on the server
    Push {
        book: PathBuf,
        #[arg(long = "where", value_enum, value_name = "WHERE")]
        where_: Where,
        #[arg(long)]
        audio: Option<PathBuf>,
        #[arg(long, default_value = "")]
        title: String,
        #[arg(long, default_value = "")]
        author: String,
        /// Kokoro voice override (defaults to am_michael). Omit with --audio.
        #[arg(long, default_value = "")]
        voice: String,
        #[arg(long)]
        watch: bool,
        /// Run PC processing inline instead of detaching (only valid with --where pc)
        #[arg(long)]
        foreground: bool,
    },
    /// Inspect, install or verify local Kokoro and Whisper models
    Models {
        #[command(subcommand)]
        action: ModelsAction,
    },
    #[command(hide = true)]
    Worker { job_id: String },
}

fn ask(prompt: &str, secret: bool) -> Result<String> {
    eprint!("{prompt} ");
    io::stderr().flush()?;
    let echo = |arg: &str| {
        Command::new("stty")
            .arg(arg)
            .status()
            .is_ok_and(|s| s.success())
    };
    if secret {
        ensure!(echo("-echo"), "login needs a terminal");
    }
    let mut s = String::new();
    let rc = io::stdin().read_line(&mut s);
    if secret {
        echo("echo");
        eprintln!();
    }
    rc?;
    Ok(s.trim().into())
}

fn require_api() -> Result<api::Api> {
    let path = config_path()?;
    let cfg = load_config(&path)?;
    cfg.client()
}

#[tokio::main]
async fn main() -> Result<()> {
    let action = Args::parse().command;
    match action {
        Action::Login => {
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
            if c.url.to_ascii_lowercase().starts_with("https:") {
                c.client_id = ask("Access client ID", false)?;
                c.client_secret = ask("Access client secret", true)?;
            }
            let api = c.client()?;
            api.health().await?;
            let path = config_path()?;
            save_config(&path, &c)?;
            Ok(())
        }
        Action::Ls => {
            let api = require_api()?;
            for b in api.list_books().await? {
                show_server_book(&b);
            }
            Ok(())
        }
        Action::Jobs => {
            let dir = state_dir()?;
            for job in list_local_jobs(&dir)? {
                println!("{}", format_local_job_list_line(&job));
            }
            Ok(())
        }
        Action::Status { id } => {
            valid_id(&id)?;
            let dir = state_dir()?;
            if has_local_job(&dir, &id) {
                let job = load_job(&job_dir(&dir, &id))?;
                println!("{}", format_local_job_status(&job));
                return Ok(());
            }
            let api = require_api()?;
            show_server_book(&api.book_details(&id).await?);
            Ok(())
        }
        Action::Rm { book_id } => {
            valid_id(&book_id)?;
            let api = require_api()?;
            api.delete_book(&book_id).await
        }
        Action::Retry {
            id,
            watch,
            foreground,
        } => {
            valid_id(&id)?;
            let dir = state_dir()?;
            if has_local_job(&dir, &id) {
                match prepare_local_retry(&dir, &id)? {
                    RetryOutcome::AlreadyReady(job) => {
                        println!(
                            "{}  already published  book_id={}",
                            job.job_id,
                            job.server_book_id.as_deref().unwrap_or("-")
                        );
                        Ok(())
                    }
                    RetryOutcome::AlreadyRunning(job) => {
                        if foreground {
                            bail!("worker is already running for local job {}", job.job_id);
                        }
                        println!("{}", job.job_id);
                        io::stdout().flush()?;
                        if watch {
                            watch_local_job(&job_dir(&dir, &id), None).await?;
                        }
                        Ok(())
                    }
                    RetryOutcome::Restarted(job) => {
                        if foreground {
                            println!("{}", job.job_id);
                            io::stdout().flush()?;
                            let opts = WorkerOptions::from_env()?;
                            run_worker(opts, &job.job_id).await?;
                            let final_job = load_job(&job_dir(&dir, &job.job_id))?;
                            println!("{}", format_local_job_status(&final_job));
                            Ok(())
                        } else {
                            let child = spawn_detached_worker(&dir, &job.job_id)?;
                            println!("{}", job.job_id);
                            io::stdout().flush()?;
                            if watch {
                                watch_local_job(&job_dir(&dir, &job.job_id), Some(child)).await?;
                            }
                            Ok(())
                        }
                    }
                }
            } else {
                if foreground {
                    bail!("--foreground is only supported for local PC jobs");
                }
                let api = require_api()?;
                api.retry_job(&id).await?;
                if watch {
                    api.watch(&id).await?;
                }
                Ok(())
            }
        }
        Action::Push {
            book,
            where_,
            audio,
            title,
            author,
            voice,
            watch,
            foreground,
        } => match where_ {
            Where::Pc => {
                let dir = state_dir()?;
                let cfg_path = config_path().ok();
                let job = stage_pc_job(
                    &dir,
                    cfg_path.as_deref(),
                    &StageInput {
                        book: &book,
                        audio: audio.as_deref(),
                        title: &title,
                        author: &author,
                        voice: &voice,
                    },
                )?;
                if foreground {
                    println!("{}", job.job_id);
                    io::stdout().flush()?;
                    let opts = WorkerOptions::from_env()?;
                    run_worker(opts, &job.job_id).await?;
                    let final_job = load_job(&job_dir(&dir, &job.job_id))?;
                    println!("{}", format_local_job_status(&final_job));
                    Ok(())
                } else {
                    let child = spawn_detached_worker(&dir, &job.job_id)?;
                    println!("{}", job.job_id);
                    io::stdout().flush()?;
                    if watch {
                        watch_local_job(&job_dir(&dir, &job.job_id), Some(child)).await?;
                    }
                    Ok(())
                }
            }
            Where::Server => {
                if foreground {
                    bail!("--foreground is only supported with --where pc");
                }
                validate_book_file(&book)?;
                if let Some(a) = &audio {
                    validate_audio_file(a)?;
                }
                let validated_voice = validate_voice(&voice, audio.is_some())?;
                ensure!(
                    title.len() < 512 && author.len() < 512,
                    "title or author is too long"
                );
                let api = require_api()?;
                let id = api
                    .push(
                        &book,
                        audio.as_deref(),
                        Options {
                            title,
                            author,
                            provider: String::new(),
                            voice: validated_voice,
                            audio_id: None,
                        },
                    )
                    .await?;
                println!("{id}");
                io::stdout().flush()?;
                if watch {
                    api.watch(&id).await?;
                }
                Ok(())
            }
        },
        Action::Models { action } => run_models(action).await,
        Action::Worker { job_id } => {
            valid_id(&job_id)?;
            let opts = WorkerOptions::from_env()?;
            run_worker(opts, &job_id).await
        }
    }
}

#[cfg(test)]
mod tests;
