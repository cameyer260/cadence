//! Shared, blocking book processing. Async workers should use a blocking thread.
//! Only explicit model installation performs HTTP requests.
//!
//! Use [`extract()`] to make an untimed manifest for early reading. Set the book
//! ID and call [`ModelConfig::build_audio`] to master it in the same directory.
//! Persist the timed manifest and [`make_timeline`] before [`validate_bundle`].

pub mod audio;
pub mod extract;
pub mod kokoro;
pub mod models;
pub mod whisper;

pub use audio::{ValidatedBundle, build_audio, make_timeline, validate_bundle};
pub use extract::{Extracted, cover, extract};
pub use kokoro::{KokoroEngine, Synthesizer};
pub use models::{ModelConfig, ModelStatus, install_models};
pub use whisper::{TimedWord, Transcriber, WhisperCli};
