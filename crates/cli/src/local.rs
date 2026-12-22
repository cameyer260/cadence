use crate::api::{
    Api, ApiError, ConfigError, filename_str, load_config, try_read_server_url,
    validate_audio_file, validate_book_file, validate_voice,
};
use anyhow::{Context, Result, bail, ensure};
use cadence_core::*;
use cadence_pipeline::ModelConfig;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::unix::{fs::OpenOptionsExt, io::AsRawFd, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UploadSession {
    pub upload_id: String,
    pub chunk_size_bytes: u64,
    pub total_size_bytes: u64,
    #[serde(default)]
    pub uploaded_chunks: Vec<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalJob {
    pub job_id: String,
    pub location: String,
    pub status: String,
    pub stage: String,
    pub progress_pct: i64,
    pub format: String,
    pub title: String,
    pub auto_title: bool,
    pub author: String,
    pub voice: String,
    pub audio_source: String,
    pub source_filename: String,
    pub source_size_bytes: u64,
    pub source_sha256: String,
    #[serde(default)]
    pub server_url: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub extracted: bool,
    #[serde(default)]
    pub audio_built: bool,
    #[serde(default)]
    pub server_book_id: Option<String>,
    #[serde(default)]
    pub upload_sessions: BTreeMap<String, UploadSession>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub worker_pid: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct StageInput<'a> {
    pub book: &'a Path,
    pub audio: Option<&'a Path>,
    pub title: &'a str,
    pub author: &'a str,
    pub voice: &'a str,
}

#[derive(Debug, Clone)]
pub struct WorkerOptions {
    pub state_dir: PathBuf,
    pub config_path: Option<PathBuf>,
    pub model_config: Option<ModelConfig>,
    pub retry_base: Duration,
}

impl WorkerOptions {
    pub fn from_env() -> Result<Self> {
        let state_dir = state_dir()?;
        let config_path = crate::api::config_path().ok();
        let retry_base = retry_base_from_env();
        Ok(Self {
            state_dir,
            config_path,
            model_config: None,
            retry_base,
        })
    }
}

pub fn retry_base_from_env() -> Duration {
    std::env::var("CADENCE_UPLOAD_RETRY_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0)
        .map(Duration::from_millis)
        .unwrap_or_else(|| Duration::from_secs(1))
}

pub fn state_dir() -> Result<PathBuf> {
    state_dir_from(|k| std::env::var_os(k))
}

pub fn state_dir_from(get: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
    let non_empty = |key| get(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = non_empty("CADENCE_STATE_DIR") {
        return Ok(dir);
    }
    if let Some(xdg) = non_empty("XDG_STATE_HOME") {
        return Ok(xdg.join("cadence"));
    }
    let home = non_empty("HOME").context("set CADENCE_STATE_DIR, XDG_STATE_HOME or HOME")?;
    Ok(home.join(".local/state/cadence"))
}

pub fn jobs_root(state_dir: &Path) -> PathBuf {
    state_dir.join("jobs")
}

pub fn job_dir(state_dir: &Path, job_id: &str) -> PathBuf {
    jobs_root(state_dir).join(job_id)
}

pub fn job_json_path(dir: &Path) -> PathBuf {
    dir.join("job.json")
}

pub fn has_local_job(state_dir: &Path, id: &str) -> bool {
    job_json_path(&job_dir(state_dir, id)).is_file()
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("missing parent directory")?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn load_job(dir: &Path) -> Result<LocalJob> {
    let raw = fs::read_to_string(job_json_path(dir))
        .with_context(|| format!("missing local job state in {}", dir.display()))?;
    serde_json::from_str(&raw).context("invalid local job.json")
}

pub fn save_job(dir: &Path, job: &mut LocalJob) -> Result<()> {
    job.updated_at = now();
    let bytes = serde_json::to_vec_pretty(job)?;
    atomic_write(&job_json_path(dir), &bytes)
}

pub fn list_local_jobs(state_dir: &Path) -> Result<Vec<LocalJob>> {
    let root = jobs_root(state_dir);
    let entries = match fs::read_dir(&root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut jobs = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() || !job_json_path(&path).is_file() {
            continue;
        }
        match load_job(&path) {
            Ok(job) => jobs.push(job),
            Err(err) => eprintln!("warning: skipping unreadable job {}: {err}", path.display()),
        }
    }
    jobs.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.job_id.cmp(&a.job_id))
    });
    Ok(jobs)
}

pub fn format_local_job_list_line(job: &LocalJob) -> String {
    let book_id = job.server_book_id.as_deref().unwrap_or("-");
    match job.error.as_deref().filter(|e| !e.is_empty()) {
        Some(err) => format!(
            "{}  {}  {}  {} {}%  {}  {}  {}",
            job.job_id,
            job.format,
            job.status,
            job.stage,
            job.progress_pct,
            job.title,
            book_id,
            err
        ),
        None => format!(
            "{}  {}  {}  {} {}%  {}  {}",
            job.job_id, job.format, job.status, job.stage, job.progress_pct, job.title, book_id
        ),
    }
}

pub fn format_local_job_status(job: &LocalJob) -> String {
    let book_id = job.server_book_id.as_deref().unwrap_or("-");
    match job.error.as_deref().filter(|e| !e.is_empty()) {
        Some(err) => format!(
            "{}  {}  {}  {}  {} {}%  {}  book_id={}  {}",
            job.job_id,
            job.location,
            job.format,
            job.status,
            job.stage,
            job.progress_pct,
            job.title,
            book_id,
            err
        ),
        None => format!(
            "{}  {}  {}  {}  {} {}%  {}  book_id={}",
            job.job_id,
            job.location,
            job.format,
            job.status,
            job.stage,
            job.progress_pct,
            job.title,
            book_id
        ),
    }
}

fn copy_and_hash(src: &Path, dst: &Path) -> Result<(u64, String)> {
    let mut input = fs::File::open(src)?;
    let mut output = fs::File::create(dst)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 131_072];
    let mut total = 0u64;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
        total += n as u64;
    }
    output.sync_all()?;
    Ok((total, format!("{:x}", hash.finalize())))
}

pub fn stage_pc_job(
    state_dir: &Path,
    config_path: Option<&Path>,
    input: &StageInput<'_>,
) -> Result<LocalJob> {
    let format = validate_book_file(input.book)?;
    if let Some(audio) = input.audio {
        validate_audio_file(audio)?;
    }
    let validated_voice = validate_voice(input.voice, input.audio.is_some())?;
    ensure!(
        input.title.len() < 512 && input.author.len() < 512,
        "title or author is too long"
    );
    let source_filename = filename_str(input.book)?.to_string();
    ensure!(source_filename.len() <= 512, "filename is too long");

    let job_id = id();
    let dir = job_dir(state_dir, &job_id);
    let work = dir.join("work");
    fs::create_dir_all(&work)?;

    let stage_result = (|| -> Result<LocalJob> {
        let (source_size_bytes, source_sha256) =
            copy_and_hash(input.book, &work.join(format!("source.{format}")))?;
        if let Some(audio_path) = input.audio {
            let mut src = fs::File::open(audio_path)?;
            let mut dst = fs::File::create(work.join("companion"))?;
            io::copy(&mut src, &mut dst)?;
            dst.sync_all()?;
        }

        let auto_title = input.title.trim().is_empty();
        let resolved_title = if auto_title {
            input
                .book
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        } else {
            input.title.trim().to_string()
        };

        let (voice, audio_source) = if input.audio.is_some() {
            (String::new(), AUDIO_SOURCE_HUMAN.to_string())
        } else {
            let resolved_voice = if validated_voice.is_empty() {
                DEFAULT_VOICE.to_string()
            } else {
                validated_voice
            };
            (resolved_voice, AUDIO_SOURCE_KOKORO.to_string())
        };

        let timestamp = now();
        let server_url = config_path.and_then(try_read_server_url);
        let mut job = LocalJob {
            job_id: job_id.clone(),
            location: "pc".to_string(),
            status: "queued".to_string(),
            stage: "Queued".to_string(),
            progress_pct: 0,
            format,
            title: resolved_title,
            auto_title,
            author: input.author.trim().to_string(),
            voice,
            audio_source,
            source_filename,
            source_size_bytes,
            source_sha256,
            server_url,
            created_at: timestamp.clone(),
            updated_at: timestamp,
            extracted: false,
            audio_built: false,
            server_book_id: None,
            upload_sessions: BTreeMap::new(),
            error: None,
            worker_pid: None,
        };
        save_job(&dir, &mut job)?;
        Ok(job)
    })();

    if stage_result.is_err() {
        let _ = fs::remove_dir_all(&dir);
    }
    stage_result
}

struct JobLock {
    _file: fs::File,
}

impl JobLock {
    fn try_acquire(dir: &Path) -> Result<Option<Self>> {
        let lock_path = dir.join("worker.lock");
        let file = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)?;
        // SAFETY: flock operates on a valid open file descriptor owned by `file`.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            Ok(Some(Self { _file: file }))
        } else {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                Ok(None)
            } else {
                Err(err).context("failed to acquire worker.lock")
            }
        }
    }
}

pub fn is_worker_running(dir: &Path) -> bool {
    matches!(JobLock::try_acquire(dir), Ok(None))
}

pub fn spawn_detached_worker(state_dir: &Path, job_id: &str) -> Result<Child> {
    let exe = std::env::current_exe().context("cannot locate cadence executable")?;
    let dir = job_dir(state_dir, job_id);
    let devnull = fs::File::open("/dev/null").context("cannot open /dev/null")?;
    let log_out = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir.join("worker.log"))
        .context("cannot open worker.log")?;
    let log_err = log_out.try_clone()?;

    let mut cmd = Command::new(exe);
    cmd.args(["worker", job_id])
        .stdin(Stdio::from(devnull))
        .stdout(Stdio::from(log_out))
        .stderr(Stdio::from(log_err));

    // SAFETY: `setsid` is async-signal-safe (POSIX.1-2008) and detaches the
    // worker into a new session so closing the terminal or agent cannot kill it.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }

    cmd.spawn().context("failed to spawn detached PC worker")
}

pub async fn watch_local_job(dir: &Path, mut child: Option<Child>) -> Result<()> {
    let mut last_line: Option<String> = None;
    let mut announced_waiting = false;
    loop {
        let job = load_job(dir)?;
        let line = format_local_job_status(&job);
        if last_line.as_deref() != Some(line.as_str()) {
            println!("{line}");
            let _ = io::stdout().flush();
            if job.status == "waiting_to_upload" && !announced_waiting {
                announced_waiting = true;
                eprintln!(
                    "Local processing finished; waiting to upload to the configured server..."
                );
            }
            last_line = Some(line);
        }
        if job.status == "ready" {
            if let Some(c) = child.as_mut() {
                let _ = c.try_wait();
            }
            return Ok(());
        }
        if job.status == "failed" {
            if let Some(c) = child.as_mut() {
                let _ = c.try_wait();
            }
            bail!("{}", job.error.as_deref().unwrap_or("local PC job failed"));
        }
        let worker_exited = match child.as_mut() {
            Some(c) => c.try_wait()?.is_some() && !is_worker_running(dir),
            None => !is_worker_running(dir),
        };
        if worker_exited {
            // Re-read once after worker exit to avoid missing the final state transition.
            let final_job = load_job(dir)?;
            if final_job.status == "ready" {
                println!("{}", format_local_job_status(&final_job));
                return Ok(());
            }
            let msg = final_job.error.unwrap_or_else(|| {
                format!(
                    "local worker stopped in state '{}'; run cadence retry {}",
                    final_job.status, final_job.job_id
                )
            });
            bail!("{msg}");
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

pub enum RetryOutcome {
    AlreadyReady(LocalJob),
    AlreadyRunning(LocalJob),
    Restarted(LocalJob),
}

pub fn prepare_local_retry(state_dir: &Path, job_id: &str) -> Result<RetryOutcome> {
    let dir = job_dir(state_dir, job_id);
    let mut job = load_job(&dir)?;
    if job.status == "ready" {
        return Ok(RetryOutcome::AlreadyReady(job));
    }
    if is_worker_running(&dir) {
        // Nudge a worker that may be sleeping in waiting_to_upload backoff.
        let _ = fs::write(dir.join("wake"), b"1");
        return Ok(RetryOutcome::AlreadyRunning(job));
    }
    let work = dir.join("work");
    ensure!(
        work.join(format!("source.{}", job.format)).is_file(),
        "local job work files are missing and cannot be retried"
    );
    job.error = None;
    job.worker_pid = None;
    if job.audio_built {
        job.status = "waiting_to_upload".to_string();
        job.stage = "Waiting to upload".to_string();
        job.progress_pct = job.progress_pct.max(95);
    } else {
        job.status = "queued".to_string();
        job.stage = "Queued".to_string();
        job.progress_pct = if job.extracted { 8 } else { 0 };
    }
    save_job(&dir, &mut job)?;
    Ok(RetryOutcome::Restarted(job))
}

struct BundleFile {
    role: &'static str,
    filename: String,
    path: PathBuf,
    size: u64,
}

enum PublishStepError {
    StartUpload(ApiError),
    PutChunk(ApiError),
    Publish(ApiError),
    Local(anyhow::Error),
}

fn collect_bundle_files(work: &Path, job: &LocalJob) -> Result<Vec<BundleFile>> {
    let required = [
        (
            "book",
            job.source_filename.clone(),
            work.join(format!("source.{}", job.format)),
        ),
        ("audio", "audio.m4a".to_string(), work.join("audio.m4a")),
        (
            "manifest",
            "manifest.json".to_string(),
            work.join("manifest.json"),
        ),
        (
            "timeline",
            "timeline.json".to_string(),
            work.join("timeline.json"),
        ),
    ];
    let mut files = Vec::with_capacity(6);
    for (role, filename, path) in required {
        let size = fs::metadata(&path)
            .with_context(|| format!("missing bundle file {}", path.display()))?
            .len();
        ensure!(size > 0, "empty bundle file {}", path.display());
        files.push(BundleFile {
            role,
            filename,
            path,
            size,
        });
    }
    for (role, filename) in [("cover", "cover.jpg"), ("rendered", "rendered.html")] {
        let path = work.join(filename);
        if path.is_file() {
            let size = fs::metadata(&path)?.len();
            if size > 0 {
                files.push(BundleFile {
                    role,
                    filename: filename.to_string(),
                    path,
                    size,
                });
            }
        }
    }
    Ok(files)
}

fn upload_progress_pct(files: &[BundleFile], sessions: &BTreeMap<String, UploadSession>) -> i64 {
    let total: u64 = files.iter().map(|f| f.size).sum();
    if total == 0 {
        return 95;
    }
    let mut uploaded: u64 = 0;
    for f in files {
        if let Some(s) = sessions.get(f.role)
            && s.total_size_bytes == f.size
            && s.chunk_size_bytes > 0
        {
            for &idx in &s.uploaded_chunks {
                let start = idx.saturating_mul(s.chunk_size_bytes);
                if start < f.size {
                    uploaded += s.chunk_size_bytes.min(f.size - start);
                }
            }
        }
    }
    95 + ((uploaded.min(total) * 4) / total) as i64
}

fn backoff_delay(base: Duration, attempt: u32) -> Duration {
    let base_ms = base.as_millis().max(1) as u64;
    let factor = 1u64 << attempt.min(4);
    let capped_ms = base_ms
        .saturating_mul(factor)
        .min(base_ms.saturating_mul(15));
    Duration::from_millis(capped_ms)
}

async fn sleep_with_wake(dir: &Path, duration: Duration) {
    let wake = dir.join("wake");
    let slice = Duration::from_millis(200);
    let mut remaining = duration;
    while !remaining.is_zero() {
        if wake.exists() {
            let _ = fs::remove_file(&wake);
            return;
        }
        let step = remaining.min(slice);
        tokio::time::sleep(step).await;
        remaining = remaining.saturating_sub(step);
    }
    if wake.exists() {
        let _ = fs::remove_file(&wake);
    }
}

async fn upload_and_publish_once(
    api: &Api,
    dir: &Path,
    job: &mut LocalJob,
    files: &[BundleFile],
    made_progress: &mut bool,
) -> std::result::Result<String, PublishStepError> {
    for file in files {
        let needs_new = match job.upload_sessions.get(file.role) {
            Some(s) => s.total_size_bytes != file.size || s.chunk_size_bytes == 0,
            None => true,
        };
        if needs_new {
            let (upload_id, chunk_size_bytes) = api
                .start_upload(&Upload {
                    filename: file.filename.clone(),
                    file_role: file.role.to_string(),
                    total_size_bytes: file.size,
                })
                .await
                .map_err(PublishStepError::StartUpload)?;
            job.upload_sessions.insert(
                file.role.to_string(),
                UploadSession {
                    upload_id,
                    chunk_size_bytes,
                    total_size_bytes: file.size,
                    uploaded_chunks: Vec::new(),
                },
            );
            *made_progress = true;
            save_job(dir, job).map_err(PublishStepError::Local)?;
        }

        let (upload_id, chunk_size) = {
            let s = &job.upload_sessions[file.role];
            (s.upload_id.clone(), s.chunk_size_bytes)
        };
        let total_chunks = file.size.div_ceil(chunk_size);
        let mut reader = fs::File::open(&file.path)
            .with_context(|| format!("cannot read {}", file.path.display()))
            .map_err(PublishStepError::Local)?;

        for n in 0..total_chunks {
            if job.upload_sessions[file.role].uploaded_chunks.contains(&n) {
                continue;
            }
            let offset = n * chunk_size;
            let len = chunk_size.min(file.size - offset) as usize;
            let mut data = vec![0u8; len];
            reader
                .seek(SeekFrom::Start(offset))
                .and_then(|_| reader.read_exact(&mut data))
                .with_context(|| format!("failed reading chunk {n} of {}", file.path.display()))
                .map_err(PublishStepError::Local)?;

            api.put_chunk(&upload_id, n, data)
                .await
                .map_err(PublishStepError::PutChunk)?;

            if let Some(session) = job.upload_sessions.get_mut(file.role)
                && !session.uploaded_chunks.contains(&n)
            {
                session.uploaded_chunks.push(n);
                session.uploaded_chunks.sort_unstable();
            }
            *made_progress = true;
            job.progress_pct = upload_progress_pct(files, &job.upload_sessions);
            save_job(dir, job).map_err(PublishStepError::Local)?;
        }
    }

    let req = PublishRequest {
        client_job_id: job.job_id.clone(),
        book_upload_id: job.upload_sessions["book"].upload_id.clone(),
        audio_upload_id: job.upload_sessions["audio"].upload_id.clone(),
        manifest_upload_id: job.upload_sessions["manifest"].upload_id.clone(),
        timeline_upload_id: job.upload_sessions["timeline"].upload_id.clone(),
        cover_upload_id: job
            .upload_sessions
            .get("cover")
            .map(|s| s.upload_id.clone()),
        rendered_upload_id: job
            .upload_sessions
            .get("rendered")
            .map(|s| s.upload_id.clone()),
        title: job.title.clone(),
        author: job.author.clone(),
        audio_source: job.audio_source.clone(),
        provider: if job.audio_source == AUDIO_SOURCE_HUMAN {
            String::new()
        } else {
            LOCAL_KOKORO_PROVIDER.to_string()
        },
        voice: job.voice.clone(),
    };
    api.publish_bundle(&req)
        .await
        .map_err(PublishStepError::Publish)
}

fn is_transient_api_error(err: &ApiError) -> bool {
    match err {
        ApiError::Transport(_) => true,
        ApiError::Http { status, .. } => {
            status.is_server_error()
                || matches!(
                    *status,
                    StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS
                )
        }
        ApiError::Protocol(_) => false,
    }
}

fn is_auth_api_error(err: &ApiError) -> Option<StatusCode> {
    match err {
        ApiError::Http { status, .. }
            if matches!(*status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
                || status.is_redirection() =>
        {
            Some(*status)
        }
        _ => None,
    }
}

pub async fn run_worker(opts: WorkerOptions, job_id: &str) -> Result<()> {
    let dir = job_dir(&opts.state_dir, job_id);
    ensure!(
        job_json_path(&dir).is_file(),
        "local job {job_id} does not exist"
    );
    let Some(_lock) = JobLock::try_acquire(&dir)? else {
        eprintln!("worker already running for job {job_id}");
        return Ok(());
    };
    let mut job = load_job(&dir)?;
    if job.status == "ready" && job.server_book_id.is_some() {
        let _ = fs::remove_dir_all(dir.join("work"));
        return Ok(());
    }
    job.worker_pid = Some(std::process::id());
    job.error = None;
    save_job(&dir, &mut job)?;

    let result = execute_worker(&opts, &dir, &mut job).await;
    if let Err(err) = &result {
        job.status = "failed".to_string();
        job.stage = "Failed".to_string();
        job.error = Some(err.to_string());
        job.worker_pid = None;
        let _ = save_job(&dir, &mut job);
    } else if job.worker_pid.is_some() {
        job.worker_pid = None;
        let _ = save_job(&dir, &mut job);
    }
    result
}

async fn execute_worker(opts: &WorkerOptions, dir: &Path, job: &mut LocalJob) -> Result<()> {
    let work = dir.join("work");

    // Step A: Extraction (skipped if already extracted with manifest on disk).
    let needs_extract = !(job.extracted
        && work.join("manifest.json").is_file()
        && (!matches!(job.format.as_str(), "md" | "txt") || work.join("rendered.html").is_file()));
    if needs_extract {
        job.status = "processing".to_string();
        job.stage = "Extracting".to_string();
        job.progress_pct = 2;
        job.error = None;
        save_job(dir, job)?;

        let work_for_extract = work.clone();
        let format = job.format.clone();
        let doc = tokio::task::spawn_blocking(move || {
            cadence_pipeline::extract(&work_for_extract, &format)
        })
        .await??;

        let mut manifest = doc.manifest;
        manifest.book_id = job.job_id.clone();
        manifest.audio_source = job.audio_source.clone();
        if job.auto_title && !doc.title.is_empty() {
            job.title = doc.title;
        }
        if job.author.is_empty() && !doc.author.is_empty() {
            job.author = doc.author;
        }
        atomic_write(&work.join("manifest.json"), &serde_json::to_vec(&manifest)?)?;
        job.extracted = true;
        job.stage = "Extracted".to_string();
        job.progress_pct = 8;
        save_job(dir, job)?;
    }

    // Step B: Audio synthesis / companion alignment + mastering (skipped when bundle is already valid).
    let bundle_already_valid = if job.audio_built {
        let work_check = work.clone();
        let format_check = job.format.clone();
        tokio::task::spawn_blocking(move || {
            cadence_pipeline::validate_bundle(&work_check, &format_check).is_ok()
        })
        .await?
    } else {
        false
    };

    if !bundle_already_valid {
        let models = match &opts.model_config {
            Some(cfg) => cfg.clone(),
            None => ModelConfig::from_env()?,
        };
        let dir_for_build = dir.to_path_buf();
        let work_for_build = work.clone();
        let mut job_for_build = job.clone();

        let updated_job = tokio::task::spawn_blocking(move || -> Result<LocalJob> {
            let raw = fs::read(work_for_build.join("manifest.json"))
                .context("missing extracted manifest.json")?;
            let mut manifest: Manifest = serde_json::from_slice(&raw)?;
            let voice = job_for_build.voice.clone();
            let mut last_stage = String::new();
            let mut last_pct = -1i64;

            models.build_audio(&work_for_build, &mut manifest, &voice, &mut |stage, pct| {
                if stage != last_stage || pct != last_pct {
                    job_for_build.status = "processing".to_string();
                    job_for_build.stage = stage.to_string();
                    job_for_build.progress_pct = pct;
                    save_job(&dir_for_build, &mut job_for_build)?;
                    last_stage.clear();
                    last_stage.push_str(stage);
                    last_pct = pct;
                }
                Ok(())
            })?;

            let timeline = cadence_pipeline::make_timeline(&manifest);
            atomic_write(
                &work_for_build.join("manifest.json"),
                &serde_json::to_vec(&manifest)?,
            )?;
            atomic_write(
                &work_for_build.join("timeline.json"),
                &serde_json::to_vec(&timeline)?,
            )?;
            cadence_pipeline::validate_bundle(&work_for_build, &job_for_build.format)?;

            job_for_build.audio_source = manifest.audio_source;
            job_for_build.audio_built = true;
            job_for_build.stage = "Mastered".to_string();
            job_for_build.progress_pct = 95;
            save_job(&dir_for_build, &mut job_for_build)?;
            Ok(job_for_build)
        })
        .await??;

        *job = updated_job;
        let _ = fs::remove_dir_all(work.join("scratch"));
        let _ = fs::remove_file(work.join("companion"));
    }

    // Step C: Automatic resilient bundle publication to the configured server.
    let files = collect_bundle_files(&work, job)?;
    let mut attempt: u32 = 0;
    let mut session_resets: u32 = 0;

    loop {
        let cfg = match opts.config_path.as_deref().map(load_config) {
            Some(Ok(c)) => c,
            None | Some(Err(ConfigError::Missing)) => {
                job.status = "waiting_to_upload".to_string();
                job.stage = "Waiting to upload".to_string();
                job.error = Some(format!(
                    "configure server with cadence login, then run cadence retry {}",
                    job.job_id
                ));
                save_job(dir, job)?;
                sleep_with_wake(dir, backoff_delay(opts.retry_base, attempt)).await;
                attempt = attempt.saturating_add(1);
                continue;
            }
            Some(Err(ConfigError::Permissions)) => {
                job.status = "waiting_to_upload".to_string();
                job.stage = "Waiting to upload".to_string();
                job.error = Some(format!(
                    "set config permissions to 0600, then run cadence retry {}",
                    job.job_id
                ));
                save_job(dir, job)?;
                sleep_with_wake(dir, backoff_delay(opts.retry_base, attempt)).await;
                attempt = attempt.saturating_add(1);
                continue;
            }
            Some(Err(ConfigError::Invalid(e))) => {
                job.status = "waiting_to_upload".to_string();
                job.stage = "Waiting to upload".to_string();
                job.error = Some(format!(
                    "invalid config ({e}); run cadence login, then run cadence retry {}",
                    job.job_id
                ));
                save_job(dir, job)?;
                sleep_with_wake(dir, backoff_delay(opts.retry_base, attempt)).await;
                attempt = attempt.saturating_add(1);
                continue;
            }
        };

        let api = match cfg.client() {
            Ok(api) => api,
            Err(e) => {
                job.status = "waiting_to_upload".to_string();
                job.stage = "Waiting to upload".to_string();
                job.error = Some(format!(
                    "invalid server config ({e}); run cadence login, then run cadence retry {}",
                    job.job_id
                ));
                save_job(dir, job)?;
                sleep_with_wake(dir, backoff_delay(opts.retry_base, attempt)).await;
                attempt = attempt.saturating_add(1);
                continue;
            }
        };

        if job.server_url.as_deref() != Some(cfg.url.as_str()) {
            job.upload_sessions.clear();
            job.server_url = Some(cfg.url.clone());
        }

        job.status = "uploading".to_string();
        job.stage = "Uploading".to_string();
        job.error = None;
        job.progress_pct = upload_progress_pct(&files, &job.upload_sessions);
        save_job(dir, job)?;

        let mut made_progress = false;
        match upload_and_publish_once(&api, dir, job, &files, &mut made_progress).await {
            Ok(book_id) => {
                job.status = "ready".to_string();
                job.stage = "Ready".to_string();
                job.progress_pct = 100;
                job.server_book_id = Some(book_id);
                job.upload_sessions.clear();
                job.error = None;
                job.worker_pid = None;
                save_job(dir, job)?;
                let _ = fs::remove_dir_all(&work);
                return Ok(());
            }
            Err(PublishStepError::Local(e)) => return Err(e),
            Err(step_err) => {
                if made_progress {
                    attempt = 0;
                }
                let (is_session_step, api_err) = match step_err {
                    PublishStepError::StartUpload(e) => (false, e),
                    PublishStepError::PutChunk(e) | PublishStepError::Publish(e) => (true, e),
                    PublishStepError::Local(_) => unreachable!(),
                };

                if let Some(status) = is_auth_api_error(&api_err) {
                    job.status = "waiting_to_upload".to_string();
                    job.stage = "Waiting to upload".to_string();
                    job.error = Some(format!(
                        "authentication rejected (HTTP {}); run cadence login then cadence retry {}",
                        status.as_u16(),
                        job.job_id
                    ));
                    job.worker_pid = None;
                    save_job(dir, job)?;
                    return Ok(());
                }

                if is_session_step
                    && let ApiError::Http { status, .. } = &api_err
                    && matches!(*status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND)
                    && !job.upload_sessions.is_empty()
                    && session_resets < 2
                {
                    session_resets += 1;
                    attempt = 0;
                    job.upload_sessions.clear();
                    job.error = Some(format!("{api_err}; resetting upload sessions"));
                    save_job(dir, job)?;
                    continue;
                }

                if is_transient_api_error(&api_err) {
                    job.status = "waiting_to_upload".to_string();
                    job.stage = "Waiting to upload".to_string();
                    job.error = Some(api_err.to_string());
                    save_job(dir, job)?;
                    sleep_with_wake(dir, backoff_delay(opts.retry_base, attempt)).await;
                    attempt = attempt.saturating_add(1);
                    continue;
                }

                return Err(api_err.into());
            }
        }
    }
}
