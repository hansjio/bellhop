//! Hardened synchronous subprocess runner using `process-wrap`.
//!
//! Assigns Win32 Job Objects (`JobObject` + `CREATE_NO_WINDOW`) on Windows and
//! `ProcessGroup::leader()` on Unix so timeouts and parent exits cleanly terminate
//! the entire child process tree.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use process_wrap::std::*;

use crate::{BellhopError, Result};

/// Captured result of running a child command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub argv: Vec<String>,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub duration_ms: u64,
}

/// Run an argv slice synchronously inside an isolated process group / Job Object.
pub fn run_argv(
    argv: &[String],
    cwd: &Path,
    timeout: Option<Duration>,
    env_overrides: &[(&str, &str)],
    env_removals: &[&str],
) -> Result<ProcessOutput> {
    run_argv_with_env_mode(argv, cwd, timeout, env_overrides, env_removals, false, None)
}

/// Run an argv slice with a strict allowlist environment (`cmd.env_clear()` first).
pub fn run_argv_allowlist_env(
    argv: &[String],
    cwd: &Path,
    timeout: Option<Duration>,
    allowlist_env: &[(String, String)],
    stdin_text: Option<&str>,
) -> Result<ProcessOutput> {
    let pairs: Vec<(&str, &str)> = allowlist_env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    run_argv_with_env_mode(argv, cwd, timeout, &pairs, &[], true, stdin_text)
}

fn run_argv_with_env_mode(
    argv: &[String],
    cwd: &Path,
    timeout: Option<Duration>,
    env_overrides: &[(&str, &str)],
    env_removals: &[&str],
    clear_inherited_env: bool,
    stdin_text: Option<&str>,
) -> Result<ProcessOutput> {
    if argv.is_empty() {
        return Err(BellhopError::Process("Cannot run an empty argv.".into()));
    }

    let mut command = CommandWrap::with_new(&argv[0], |cmd| {
        cmd.args(&argv[1..]);
        cmd.current_dir(cwd);
        if stdin_text.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        if clear_inherited_env {
            cmd.env_clear();
        } else {
            for key in env_removals {
                cmd.env_remove(key);
            }
        }
        for (k, v) in env_overrides {
            cmd.env(k, v);
        }
    });

    #[cfg(unix)]
    {
        command.wrap(ProcessGroup::leader());
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.wrap(CreationFlags(CREATE_NO_WINDOW));
        command.wrap(JobObject);
    }

    let start = Instant::now();
    let mut child = command.spawn().map_err(|e| {
        BellhopError::Process(format!("Failed to spawn '{}': {e}", argv[0]))
    })?;

    let stdout_reader = spawn_pipe_reader(child.stdout().take());
    let stderr_reader = spawn_pipe_reader(child.stderr().take());
    let stdin_worker = if let Some(input) = stdin_text
        && let Some(mut child_stdin) = child.stdin().take()
    {
        let bytes = input.as_bytes().to_vec();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let _ = child_stdin.write_all(&bytes);
            drop(child_stdin);
            let _ = tx.send(());
        });
        Some((handle, rx))
    } else {
        None
    };

    let mut timed_out = false;
    let status = match timeout {
        None => Some(
            child
                .wait()
                .map_err(|e| BellhopError::Process(format!("Wait failed: {e}")))?,
        ),
        Some(limit) => loop {
            if let Some(done) = child
                .try_wait()
                .map_err(|e| BellhopError::Process(format!("try_wait failed: {e}")))?
            {
                break Some(done);
            }
            if start.elapsed() >= limit {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            thread::sleep(Duration::from_millis(25));
        },
    };

    // Drop child (and its Win32 JobObject / process group handle) before draining pipes.
    drop(child);

    if let Some((handle, rx)) = stdin_worker {
        if timed_out {
            if rx.recv_timeout(Duration::from_millis(200)).is_ok() {
                let _ = handle.join();
            }
        } else {
            let _ = handle.join();
        }
    }

    let stdout = finish_pipe_reader(stdout_reader, timed_out);
    let stderr = finish_pipe_reader(stderr_reader, timed_out);
    let exit_code = if timed_out {
        124
    } else {
        status.and_then(|s| s.code()).unwrap_or(1)
    };

    Ok(ProcessOutput {
        argv: argv.to_vec(),
        exit_code,
        stdout,
        stderr,
        timed_out,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

type PipeReaderState = (thread::JoinHandle<()>, mpsc::Receiver<()>, Arc<Mutex<Vec<u8>>>);

fn spawn_pipe_reader<R: Read + Send + 'static>(pipe: Option<R>) -> Option<PipeReaderState> {
    let mut reader = pipe?;
    let buf = Arc::new(Mutex::new(Vec::new()));
    let buf_clone = Arc::clone(&buf);
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if let Ok(mut guard) = buf_clone.lock() {
                        guard.extend_from_slice(&chunk[..n]);
                    }
                }
            }
        }
        let _ = tx.send(());
    });
    Some((handle, rx, buf))
}

fn finish_pipe_reader(reader: Option<PipeReaderState>, timed_out: bool) -> String {
    let Some((handle, rx, buf)) = reader else {
        return String::new();
    };
    if timed_out {
        // Bounded wait so escaped Windows MSIX/grandchild handles cannot hang the sidecar.
        if rx.recv_timeout(Duration::from_millis(500)).is_ok() {
            let _ = handle.join();
        }
    } else {
        let _ = handle.join();
    }
    let bytes = buf.lock().map(|g| g.clone()).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn runs_simple_command_and_captures_stdout() {
        let dir = TempDir::new().unwrap();
        let argv = vec!["git".to_string(), "--version".to_string()];
        let out = run_argv(&argv, dir.path(), Some(Duration::from_secs(10)), &[], &[]).unwrap();
        assert_eq!(out.exit_code, 0);
        assert!(!out.timed_out);
        assert!(out.stdout.to_lowercase().contains("git version"));
    }

    #[test]
    fn enforces_timeout_and_kills_child() {
        let dir = TempDir::new().unwrap();
        #[cfg(windows)]
        let argv = vec![
            "powershell.exe".to_string(),
            "-NoProfile".to_string(),
            "-Command".to_string(),
            "Start-Sleep -Seconds 30".to_string(),
        ];
        #[cfg(not(windows))]
        let argv = vec!["sh".to_string(), "-c".to_string(), "sleep 30".to_string()];

        let out = run_argv(
            &argv,
            dir.path(),
            Some(Duration::from_millis(250)),
            &[],
            &[],
        )
        .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, 124);
    }

    #[test]
    fn large_stdin_respects_timeout_without_deadlock() {
        let dir = TempDir::new().unwrap();
        #[cfg(windows)]
        let argv = vec![
            "powershell.exe".to_string(),
            "-NoProfile".to_string(),
            "-Command".to_string(),
            "Start-Sleep -Seconds 30".to_string(),
        ];
        #[cfg(not(windows))]
        let argv = vec!["sh".to_string(), "-c".to_string(), "sleep 30".to_string()];

        let huge_input = "x".repeat(512 * 1024);
        let out = run_argv_with_env_mode(
            &argv,
            dir.path(),
            Some(Duration::from_millis(250)),
            &[],
            &[],
            false,
            Some(&huge_input),
        )
        .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, 124);
    }
}
