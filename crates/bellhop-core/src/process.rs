//! Hardened synchronous subprocess runner using `process-wrap`.
//!
//! Assigns Win32 Job Objects (`JobObject` + `CREATE_NO_WINDOW`) on Windows and
//! `ProcessGroup::leader()` on Unix so timeouts and parent exits cleanly terminate
//! the entire child process tree.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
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

    let mut stdout_pipe = child.stdout().take();
    let mut stderr_pipe = child.stderr().take();

    let stdout_thread = thread::spawn(move || read_pipe(stdout_pipe.take()));
    let stderr_thread = thread::spawn(move || read_pipe(stderr_pipe.take()));
    let stdin_thread = if let Some(input) = stdin_text
        && let Some(mut child_stdin) = child.stdin().take()
    {
        let bytes = input.as_bytes().to_vec();
        Some(thread::spawn(move || {
            let _ = child_stdin.write_all(&bytes);
            drop(child_stdin);
        }))
    } else {
        None
    };

    let mut timed_out = false;
    let status = match timeout {
        None => child
            .wait()
            .map_err(|e| BellhopError::Process(format!("Wait failed: {e}")))?,
        Some(limit) => loop {
            if let Some(done) = child
                .try_wait()
                .map_err(|e| BellhopError::Process(format!("try_wait failed: {e}")))?
            {
                break done;
            }
            if start.elapsed() >= limit {
                timed_out = true;
                let _ = child.kill();
                break child
                    .wait()
                    .map_err(|e| BellhopError::Process(format!("Wait after kill failed: {e}")))?;
            }
            thread::sleep(Duration::from_millis(25));
        },
    };

    if let Some(handle) = stdin_thread {
        let _ = handle.join();
    }
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    let exit_code = if timed_out {
        124
    } else {
        status.code().unwrap_or(1)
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

fn read_pipe<R: Read>(pipe: Option<R>) -> String {
    let Some(mut reader) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = reader.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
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
