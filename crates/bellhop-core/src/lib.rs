//! Core library for `bellhop-ai` (`v0.1` + `v0.2`).

pub mod advise;
pub mod config;
pub mod doctor;
pub mod firewall;
pub mod git;
pub mod global_config;
pub mod handoff;
pub mod hooks;
pub mod init;
pub mod loadout;
pub mod perks;
pub mod preflight;
pub mod process;
pub mod providers;
pub mod review;
pub mod scoreboard;
pub mod test_normalizer;
pub mod trust;
pub mod unicode;
pub mod verify;
pub mod waste;
pub mod worktree;

use thiserror::Error;

/// Top-level error type returned by `bellhop-core`.
#[derive(Debug, Error)]
pub enum BellhopError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Git error: {0}")]
    Git(String),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Workspace Trust error: {0}")]
    Trust(String),

    #[error("Process execution error: {0}")]
    Process(String),
}

pub type Result<T> = std::result::Result<T, BellhopError>;
