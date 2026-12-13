//! Persistent (Windows) and ephemeral (POSIX) `CODEX_HOME` management with
//! file locking, atomic `config.toml` rewrites, and protected `auth.json` sync.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tempfile::NamedTempFile;

use crate::global_config::{ProviderEntry, default_global_config_path};
use crate::{BellhopError, Result};

use super::ProviderRequest;

const LOCK_POLL_INTERVAL: Duration = Duration::from_millis(50);
const MIN_LOCK_TIMEOUT_SECS: u64 = 30;

/// Holds an isolated `CODEX_HOME` directory and optional exclusive file lock
/// for the duration of a delegated Codex CLI invocation.
#[derive(Debug)]
pub struct CodexHomeGuard {
    path: PathBuf,
    _lock: Option<File>,
}

impl CodexHomeGuard {
    /// Path to the prepared `CODEX_HOME` directory.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Resolve the persistent bellhop-owned `CODEX_HOME` directory
/// (`BELLHOP_CODEX_HOME` override or `<global_config_dir>/codex-home`).
pub fn default_persistent_codex_home() -> Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("BELLHOP_CODEX_HOME")
        && !explicit.is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }
    let cfg_path = default_global_config_path()?;
    let parent = cfg_path
        .parent()
        .ok_or_else(|| BellhopError::Config("Global config path has no parent directory".into()))?;
    Ok(parent.join("codex-home"))
}

/// Return `true` when Codex's Windows sandbox setup marker exists in `codex_home`.
pub fn codex_windows_sandbox_is_initialized(codex_home: &Path) -> bool {
    codex_home
        .join(".sandbox")
        .join("setup_marker.json")
        .is_file()
}

/// Prepare `CODEX_HOME` for a Codex invocation:
/// uses a locked persistent directory on Windows (or when `BELLHOP_CODEX_HOME` is set),
/// and an ephemeral per-run directory inside `scratch_dir` otherwise.
pub fn prepare_codex_home(
    entry: &ProviderEntry,
    req: &ProviderRequest,
    scratch_dir: &Path,
) -> Result<CodexHomeGuard> {
    let explicit_persistent = std::env::var_os("BELLHOP_CODEX_HOME")
        .is_some_and(|v| !v.is_empty());
    let use_persistent = cfg!(windows) || explicit_persistent;
    let (codex_home, use_lock) = if use_persistent {
        (default_persistent_codex_home()?, true)
    } else {
        (scratch_dir.join("codex-home"), false)
    };
    let auth_src = find_codex_auth_json();
    let lock_timeout = Duration::from_secs(req.timeout_secs.saturating_add(5).max(MIN_LOCK_TIMEOUT_SECS));
    prepare_codex_home_in(
        &codex_home,
        entry,
        req,
        auth_src.as_deref(),
        use_lock,
        lock_timeout,
    )
}

/// Prepare `CODEX_HOME` inside an explicit directory, optionally holding an
/// exclusive lock file for concurrent-run safety.
pub fn prepare_codex_home_in(
    codex_home: &Path,
    entry: &ProviderEntry,
    req: &ProviderRequest,
    auth_src: Option<&Path>,
    use_lock: bool,
    lock_timeout: Duration,
) -> Result<CodexHomeGuard> {
    let created_dir = !codex_home.exists();
    std::fs::create_dir_all(codex_home)?;
    #[cfg(unix)]
    if created_dir {
        set_unix_permissions(codex_home, 0o700)?;
    }
    #[cfg(not(unix))]
    let _ = created_dir;

    let lock_file = if use_lock {
        Some(acquire_codex_home_lock(codex_home, lock_timeout)?)
    } else {
        None
    };

    let resolved_model = req
        .model_override
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| entry.model.trim());
    let effort = req
        .effort_override
        .as_deref()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| entry.effort.trim())
        .trim();

    validate_codex_model_effort(resolved_model, effort)?;

    if let Some(src) = auth_src
        && let Err(e) = sync_codex_auth_json(src, codex_home)
    {
        eprintln!("bellhop-ai: warning: failed to sync Codex auth.json: {e}");
    }

    let mut cfg = String::new();
    if !resolved_model.is_empty() {
        let escaped = resolved_model.replace('\\', "\\\\").replace('"', "\\\"");
        cfg.push_str(&format!("model = \"{escaped}\"\n"));
    }
    if !effort.is_empty() {
        let escaped = effort.replace('\\', "\\\\").replace('"', "\\\"");
        cfg.push_str(&format!("model_reasoning_effort = \"{escaped}\"\n"));
    }
    cfg.push_str("\n[features]\nhooks = false\nplugins = false\napps = false\n");

    write_atomic_in_dir(codex_home, &codex_home.join("config.toml"), cfg.as_bytes(), false)?;

    Ok(CodexHomeGuard {
        path: codex_home.to_path_buf(),
        _lock: lock_file,
    })
}

/// Prepare an ephemeral `CODEX_HOME` directory containing only `auth.json` (if found)
/// and a minimal isolated `config.toml` pinning `model`, `model_reasoning_effort`,
/// and disabling hooks/plugins/apps/MCP servers.
pub fn prepare_ephemeral_codex_home(
    entry: &ProviderEntry,
    req: &ProviderRequest,
    scratch_dir: &Path,
) -> Result<PathBuf> {
    let codex_home = scratch_dir.join("codex-home");
    let auth_src = find_codex_auth_json();
    let guard = prepare_codex_home_in(
        &codex_home,
        entry,
        req,
        auth_src.as_deref(),
        false,
        Duration::from_secs(5),
    )?;
    Ok(guard.path().to_path_buf())
}

/// Validate `(model, effort)` compatibility before spawning Codex CLI.
pub fn validate_codex_model_effort(model: &str, effort: &str) -> Result<()> {
    let e = effort.trim();
    if e.is_empty() {
        return Ok(());
    }
    let lower_e = e.to_ascii_lowercase();
    if !matches!(
        lower_e.as_str(),
        "minimal" | "low" | "medium" | "high" | "xhigh"
    ) {
        return Err(BellhopError::Config(format!(
            "Unsupported Codex reasoning effort '{e}' (expected minimal|low|medium|high|xhigh)."
        )));
    }
    let lower_m = model.trim().to_ascii_lowercase();
    if lower_m.contains("mini") && lower_e == "xhigh" {
        return Err(BellhopError::Config(format!(
            "Codex model '{model}' does not support effort 'xhigh'."
        )));
    }
    Ok(())
}

pub(crate) fn find_codex_auth_json() -> Option<PathBuf> {
    if let Some(codex_home) = std::env::var_os("CODEX_HOME")
        && !codex_home.is_empty()
    {
        let p = PathBuf::from(codex_home).join("auth.json");
        if p.is_file() {
            return Some(p);
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())?;
    let p = PathBuf::from(home).join(".codex").join("auth.json");
    p.is_file().then_some(p)
}

fn acquire_codex_home_lock(codex_home: &Path, timeout: Duration) -> Result<File> {
    let lock_path = codex_home.join(".bellhop-codex.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    let deadline = Instant::now() + timeout;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(LOCK_POLL_INTERVAL);
            }
            Err(e) => {
                return Err(BellhopError::Process(format!(
                    "Timed out waiting for Codex home lock '{}': {e}",
                    lock_path.display()
                )));
            }
        }
    }
}

fn sync_codex_auth_json(auth_src: &Path, codex_home: &Path) -> Result<()> {
    if !auth_src.is_file() {
        return Ok(());
    }
    let dst = codex_home.join("auth.json");
    if dst.is_file() {
        let canon_src = dunce::canonicalize(auth_src).unwrap_or_else(|_| auth_src.to_path_buf());
        let canon_dst = dunce::canonicalize(&dst).unwrap_or_else(|_| dst.clone());
        if canon_src == canon_dst {
            #[cfg(unix)]
            set_unix_permissions(&dst, 0o600)?;
            return Ok(());
        }
        // Preserve in-place token refreshes in persistent CODEX_HOME if dst is newer than src.
        if let (Ok(src_meta), Ok(dst_meta)) = (std::fs::metadata(auth_src), std::fs::metadata(&dst))
            && let (Ok(src_mtime), Ok(dst_mtime)) = (src_meta.modified(), dst_meta.modified())
            && dst_mtime > src_mtime
        {
            #[cfg(unix)]
            set_unix_permissions(&dst, 0o600)?;
            return Ok(());
        }
    }
    let src_bytes = std::fs::read(auth_src)?;
    if dst.is_file()
        && let Ok(dst_bytes) = std::fs::read(&dst)
        && dst_bytes == src_bytes
    {
        #[cfg(unix)]
        set_unix_permissions(&dst, 0o600)?;
        return Ok(());
    }
    write_atomic_in_dir(codex_home, &dst, &src_bytes, true)
}

fn write_atomic_in_dir(
    dir: &Path,
    dst: &Path,
    bytes: &[u8],
    restrict_permissions: bool,
) -> Result<()> {
    let mut tmp = NamedTempFile::new_in(dir)?;
    #[cfg(unix)]
    if restrict_permissions {
        set_unix_permissions(tmp.path(), 0o600)?;
    }
    #[cfg(not(unix))]
    let _ = restrict_permissions;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dst).map_err(|e| {
        BellhopError::Io(std::io::Error::new(
            e.error.kind(),
            format!("Failed to persist '{}': {}", dst.display(), e.error),
        ))
    })?;
    Ok(())
}

#[cfg(unix)]
fn set_unix_permissions(path: &Path, mode: u32) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::global_config::{AuthRoute, BillingMode, OveragePolicy, ProviderKind, WorkerScope};
    use tempfile::TempDir;

    fn sample_codex_entry(model: &str, effort: &str) -> ProviderEntry {
        ProviderEntry {
            kind: ProviderKind::Codex,
            auth_route: AuthRoute::Subscription,
            billing_mode: BillingMode::IncludedOnly,
            overage_policy: OveragePolicy::ForbidOverage,
            command: "echo".into(),
            base_url: String::new(),
            api_key_env: String::new(),
            model: model.into(),
            effort: effort.into(),
            scopes: vec![WorkerScope::ReadOnly],
            quota_remaining: "unknown".into(),
            enabled: true,
            extra_args: Vec::new(),
            allow_repo_selection: None,
        }
    }

    fn sample_req(model_override: Option<&str>, effort_override: Option<&str>) -> ProviderRequest {
        ProviderRequest {
            prompt: "check".into(),
            scope: WorkerScope::ReadOnly,
            model_override: model_override.map(str::to_string),
            effort_override: effort_override.map(str::to_string),
            timeout_secs: 15,
            extra_dirs: Vec::new(),
        }
    }

    #[test]
    fn persistent_codex_home_preserves_sandbox_marker_and_rewrites_config() {
        let dir = TempDir::new().unwrap();
        let codex_home = dir.path().join("codex-home");
        let marker = codex_home.join(".sandbox").join("setup_marker.json");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, r#"{"version":5}"#).unwrap();

        let entry = sample_codex_entry("gpt-5", "low");
        let guard1 = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, None),
            None,
            true,
            Duration::from_secs(5),
        )
        .unwrap();
        let cfg1 = std::fs::read_to_string(guard1.path().join("config.toml")).unwrap();
        assert!(cfg1.contains("model = \"gpt-5\""));
        assert!(cfg1.contains("model_reasoning_effort = \"low\""));
        assert!(!cfg1.contains("[mcp_servers"));
        drop(guard1);

        let guard2 = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(Some("gpt-6.3-astra"), Some("high")),
            None,
            true,
            Duration::from_secs(5),
        )
        .unwrap();
        let cfg2 = std::fs::read_to_string(guard2.path().join("config.toml")).unwrap();
        assert!(cfg2.contains("model = \"gpt-6.3-astra\""));
        assert!(cfg2.contains("model_reasoning_effort = \"high\""));
        assert!(marker.is_file(), "setup_marker.json must survive config rewrites");
    }

    #[test]
    fn concurrent_codex_home_runs_serialize_without_clobbering_config() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = TempDir::new().unwrap();
        let codex_home = dir.path().join("codex-home");
        let entry = sample_codex_entry("gpt-6.3-astra", "medium");

        let guard1 = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, Some("low")),
            None,
            true,
            Duration::from_secs(5),
        )
        .unwrap();

        let t2_acquired = Arc::new(AtomicBool::new(false));
        let t2_acquired_clone = Arc::clone(&t2_acquired);
        let codex_home_t2 = codex_home.clone();
        let entry_t2 = entry.clone();
        let handle = std::thread::spawn(move || {
            let guard2 = prepare_codex_home_in(
                &codex_home_t2,
                &entry_t2,
                &sample_req(None, Some("high")),
                None,
                true,
                Duration::from_secs(5),
            )
            .unwrap();
            t2_acquired_clone.store(true, Ordering::SeqCst);
            let cfg = std::fs::read_to_string(guard2.path().join("config.toml")).unwrap();
            assert!(cfg.contains("model_reasoning_effort = \"high\""), "cfg={cfg}");
        });

        std::thread::sleep(Duration::from_millis(150));
        assert!(
            !t2_acquired.load(Ordering::SeqCst),
            "thread 2 must block until thread 1 releases CodexHomeGuard"
        );
        let cfg_while_locked = std::fs::read_to_string(guard1.path().join("config.toml")).unwrap();
        assert!(
            cfg_while_locked.contains("model_reasoning_effort = \"low\""),
            "thread 2 clobbered locked config: {cfg_while_locked}"
        );
        drop(guard1);

        handle.join().unwrap();
        assert!(t2_acquired.load(Ordering::SeqCst));
    }

    #[test]
    fn lock_timeout_returns_process_error_when_held() {
        let dir = TempDir::new().unwrap();
        let codex_home = dir.path().join("codex-home");
        let entry = sample_codex_entry("gpt-6.3-astra", "medium");
        let _guard = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, None),
            None,
            true,
            Duration::from_secs(5),
        )
        .unwrap();

        let err = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, None),
            None,
            true,
            Duration::from_millis(120),
        )
        .unwrap_err();
        assert!(matches!(err, BellhopError::Process(_)), "got: {err:?}");
    }

    #[test]
    fn auth_json_is_copied_refreshed_and_skips_self_copy() {
        let dir = TempDir::new().unwrap();
        let src_dir = dir.path().join("src");
        let codex_home = dir.path().join("codex-home");
        std::fs::create_dir_all(&src_dir).unwrap();
        let auth_src = src_dir.join("auth.json");
        std::fs::write(&auth_src, r#"{"token":"v1"}"#).unwrap();

        let entry = sample_codex_entry("gpt-5", "medium");
        let guard = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, None),
            Some(&auth_src),
            false,
            Duration::from_secs(5),
        )
        .unwrap();
        let dst = guard.path().join("auth.json");
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), r#"{"token":"v1"}"#);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Refresh when source changes.
        std::fs::write(&auth_src, r#"{"token":"v2"}"#).unwrap();
        let _guard2 = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, None),
            Some(&auth_src),
            false,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), r#"{"token":"v2"}"#);

        // Self-copy (auth_src == dst) must not fail or truncate.
        let _guard3 = prepare_codex_home_in(
            &codex_home,
            &entry,
            &sample_req(None, None),
            Some(&dst),
            false,
            Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&dst).unwrap(), r#"{"token":"v2"}"#);
    }

    #[test]
    fn detects_missing_and_present_windows_sandbox_marker() {
        let dir = TempDir::new().unwrap();
        let codex_home = dir.path().join("codex-home");
        assert!(!codex_windows_sandbox_is_initialized(&codex_home));

        let marker = codex_home.join(".sandbox").join("setup_marker.json");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, r#"{"version":5}"#).unwrap();
        assert!(codex_windows_sandbox_is_initialized(&codex_home));
    }
}
