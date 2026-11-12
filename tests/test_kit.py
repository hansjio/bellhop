import json
import os
import re
import shutil
import subprocess
import time
from pathlib import Path
import pytest

KIT_ROOT = Path(__file__).resolve().parent.parent
QUEUE_DIR = KIT_ROOT / "queue"
INSTALL_SCRIPT = KIT_ROOT / "install.ps1"
WATCH_SCRIPT = QUEUE_DIR / "watch_tasks.ps1"
CLOSE_SCRIPT = QUEUE_DIR / "close_window.ps1"
START_SCRIPT = QUEUE_DIR / "start_task.ps1"
CHECK_SCRIPT = QUEUE_DIR / "check_round.ps1"


def clean_env():
    return {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}


def run_ps(args, timeout=30, cwd=None):
    cmd = ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass"] + args
    return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, env=clean_env(), cwd=cwd)


def run_git(args, cwd=None):
    cmd = ["git"] + args
    return subprocess.run(cmd, capture_output=True, text=True, check=True, env=clean_env(), cwd=cwd)


def init_git_repo(path, branch="main"):
    path.mkdir(parents=True, exist_ok=True)
    run_git(["init", "-b", branch, str(path)])
    run_git(["-C", str(path), "config", "user.name", "Test Runner"])
    run_git(["-C", str(path), "config", "user.email", "runner" + chr(64) + "example.invalid"])


def test_watcher_done_with_reports(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    run_git(["-C", str(repo), "commit", "--allow-empty", "-m", "init"])

    for task in ["t01", "t02"]:
        wt = repo / ".worktrees" / task
        init_git_repo(wt)
        (wt / ".tmp").mkdir(parents=True, exist_ok=True)
        (wt / ".tmp" / "REPORT.md").write_text("BEGIN WORKER REPORT\nSTATUS: DONE\nEND WORKER REPORT\n", encoding="utf-8")
        run_git(["-C", str(wt), "commit", "--allow-empty", "-m", "wt init"])

    res = run_ps([
        "-File", str(WATCH_SCRIPT),
        "-Tasks", "t01,t02",
        "-Root", str(repo),
        "-PollSeconds", "1"
    ])
    assert res.returncode == 0, f"Expected 0, got {res.returncode}. Output:\n{res.stdout}\n{res.stderr}"
    assert "DONE" in res.stdout


def test_watcher_missing_worktree_exits_3(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    run_git(["-C", str(repo), "commit", "--allow-empty", "-m", "init"])

    res = run_ps([
        "-File", str(WATCH_SCRIPT),
        "-Tasks", "t99",
        "-Root", str(repo),
        "-PollSeconds", "1"
    ])
    assert res.returncode == 3, f"Expected 3, got {res.returncode}. Output:\n{res.stdout}\n{res.stderr}"
    assert "STUCK" in res.stdout or "no worktree" in res.stdout


def test_close_window_process_matching(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)

    wt_01 = repo / ".worktrees" / "t01"
    launcher_01 = wt_01 / ".tmp" / "launch_task.ps1"
    launcher_01.parent.mkdir(parents=True, exist_ok=True)
    launcher_01.write_text("# dummy launcher", encoding="utf-8")

    wt_02 = repo / ".worktrees" / "t02"
    launcher_02 = wt_02 / ".tmp" / "launch_task.ps1"
    launcher_02.parent.mkdir(parents=True, exist_ok=True)
    launcher_02.write_text("# dummy launcher", encoding="utf-8")

    p1 = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-Command", f"Start-Sleep -Seconds 60 # {launcher_01}"
    ], env=clean_env())
    p2 = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-Command", f"Start-Sleep -Seconds 60 # {launcher_02}"
    ], env=clean_env())

    try:
        time.sleep(1)
        assert p1.poll() is None, "p1 should be running"
        assert p2.poll() is None, "p2 should be running"

        res = run_ps([
            "-File", str(CLOSE_SCRIPT),
            "-Task", "t01",
            "-Root", str(repo)
        ])
        assert res.returncode == 0, f"close_window failed:\n{res.stdout}\n{res.stderr}"

        deadline = time.time() + 5
        while time.time() < deadline:
            if p1.poll() is not None:
                break
            time.sleep(0.2)

        assert p1.poll() is not None, "p1 was not terminated by close_window.ps1"
        assert p2.poll() is None, "p2 should still be running"

    finally:
        for proc in (p1, p2):
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    proc.kill()


def test_watcher_next_queue(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    run_git(["-C", str(repo), "commit", "--allow-empty", "-m", "init"])

    queue_copy = repo / "queue"
    shutil.copytree(QUEUE_DIR, queue_copy)

    stub_ps1 = """
param([string]$Task, [string]$Model = '', [string]$Root = '')
if (-not $Root) { $Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path }
$wt = Join-Path (Join-Path $Root '.worktrees') $Task.ToLower()
New-Item -ItemType Directory -Force (Join-Path $wt '.tmp') | Out-Null
Set-Content (Join-Path $wt '.tmp\\REPORT.md') "BEGIN WORKER REPORT`nSTATUS: DONE`nEND WORKER REPORT"
Add-Content (Join-Path $Root 'started.log') "$Task"
git init -b main $wt | Out-Null
git -C $wt config user.name "Test Runner" | Out-Null
git -C $wt config user.email "runner_noemail" | Out-Null
git -C $wt commit --allow-empty -m "stub init" | Out-Null
Write-Host "Started $Task"
"""
    (queue_copy / "start_task.ps1").write_text(stub_ps1.strip(), encoding="utf-8")

    res = run_ps([
        "-File", str(queue_copy / "watch_tasks.ps1"),
        "-Next", "n01,n02,n03",
        "-Root", str(repo),
        "-PollSeconds", "1",
        "-MaxRunning", "1"
    ])
    assert res.returncode == 0, f"Expected 0, got {res.returncode}. Output:\n{res.stdout}\n{res.stderr}"
    assert "STARTED: n01" in res.stdout
    assert "STARTED: n02" in res.stdout
    assert "STARTED: n03" in res.stdout
    assert "DONE" in res.stdout

    started_log = (repo / "started.log").read_text(encoding="utf-8").strip().splitlines()
    assert started_log == ["n01", "n02", "n03"]


def test_install_script(tmp_path):
    proj = tmp_path / "target_repo"
    init_git_repo(proj)
    run_git(["-C", str(proj), "commit", "--allow-empty", "-m", "init"])

    res1 = run_ps(["-File", str(INSTALL_SCRIPT), "-Project", str(proj)])
    assert res1.returncode == 0, f"install.ps1 failed:\n{res1.stdout}\n{res1.stderr}"

    assert (proj / ".agents" / "queue" / "start_task.ps1").is_file()
    assert (proj / ".agents" / "queue" / "review_task.ps1").is_file()
    assert (proj / ".agents" / "queue" / "watch_tasks.ps1").is_file()
    assert (proj / ".agents" / "queue" / "check_round.ps1").is_file()
    assert (proj / ".agents" / "queue" / "remove_task.ps1").is_file()
    assert (proj / ".agents" / "queue" / "close_window.ps1").is_file()
    assert (proj / ".agents" / "queue" / "settings.ps1").is_file()
    assert (proj / ".agents" / "queue" / "kit.settings.json").is_file()
    assert (proj / ".agents" / "queue" / "kit.settings.example.json").is_file()
    assert (proj / ".agents" / "queue" / "COMMON.md").is_file()
    assert (proj / ".agents" / "queue" / "TEMPLATE.md").is_file()
    assert (proj / ".agents" / "queue" / "README.md").is_file()
    assert (proj / ".agents" / "queue" / "tasks" / ".gitkeep").is_file()
    assert (proj / "CLAUDE.md").is_file()
    assert (proj / "AGENTS.md").is_file()
    assert (proj / "AGENT_STATUS.md").is_file()
    assert (proj / ".codex" / "COORDINATION.md").is_file()
    assert (proj / "docs" / "WORK_LOG.md").is_file()

    # Discovery files
    assert (proj / ".codex" / "DISCOVERY.md").is_file()
    assert (proj / ".codex" / "QUESTIONS.md").is_file()
    assert (proj / "docs" / "SCOPE.md").is_file()

    (proj / "AGENTS.md").write_text("EDITED AGENTS", encoding="utf-8")
    (proj / ".agents" / "queue" / "kit.settings.json").write_text('{"edited": true}', encoding="utf-8")
    (proj / ".agents" / "queue" / "tasks" / "TASK_X.md").write_text("# Task X", encoding="utf-8")
    (proj / "docs" / "SCOPE.md").write_text("CUSTOM SCOPE", encoding="utf-8")

    res2 = run_ps(["-File", str(INSTALL_SCRIPT), "-Project", str(proj)])
    assert res2.returncode == 0, f"Second install.ps1 run failed:\n{res2.stdout}\n{res2.stderr}"

    assert (proj / "AGENTS.md").read_text(encoding="utf-8") == "EDITED AGENTS"
    assert (proj / ".agents" / "queue" / "kit.settings.json").read_text(encoding="utf-8") == '{"edited": true}'
    assert (proj / ".agents" / "queue" / "tasks" / "TASK_X.md").read_text(encoding="utf-8") == "# Task X"
    assert (proj / "docs" / "SCOPE.md").read_text(encoding="utf-8") == "CUSTOM SCOPE"

    assert "kept (already exists): AGENTS.md" in res2.stdout
    assert "kept (already exists): .agents/queue/kit.settings.json" in res2.stdout
    assert "kept (already exists): docs/SCOPE.md" in res2.stdout


def test_watcher_closes_finished_window(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    run_git(["-C", str(repo), "commit", "--allow-empty", "-m", "init"])

    wt_01 = repo / ".worktrees" / "t01"
    init_git_repo(wt_01)
    launcher_01 = wt_01 / ".tmp" / "launch_task.ps1"
    launcher_01.parent.mkdir(parents=True, exist_ok=True)
    launcher_01.write_text("# dummy launcher", encoding="utf-8")
    (wt_01 / ".tmp" / "REPORT.md").write_text("BEGIN WORKER REPORT\nSTATUS: DONE\nEND WORKER REPORT\n", encoding="utf-8")
    run_git(["-C", str(wt_01), "commit", "--allow-empty", "-m", "wt init"])

    wt_02 = repo / ".worktrees" / "t02"
    init_git_repo(wt_02)
    (wt_02 / ".tmp").mkdir(parents=True, exist_ok=True)
    run_git(["-C", str(wt_02), "commit", "--allow-empty", "-m", "wt init"])

    p1 = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-Command", f"Start-Sleep -Seconds 60 # {launcher_01}"
    ], env=clean_env())

    try:
        time.sleep(1)
        assert p1.poll() is None

        watcher_proc = subprocess.Popen([
            "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", str(WATCH_SCRIPT),
            "-Tasks", "t01,t02",
            "-Root", str(repo),
            "-PollSeconds", "1"
        ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=clean_env())

        deadline = time.time() + 6
        while time.time() < deadline:
            if p1.poll() is not None:
                break
            time.sleep(0.3)

        assert p1.poll() is not None, "Watcher did not close p1 after 2 polls"

        (wt_02 / ".tmp" / "REPORT.md").write_text("BEGIN WORKER REPORT\nSTATUS: DONE\nEND WORKER REPORT\n", encoding="utf-8")
        stdout, stderr = watcher_proc.communicate(timeout=10)
        assert watcher_proc.returncode == 0
        assert "CLOSED WINDOW: t01" in stdout
        assert "DONE" in stdout

    finally:
        if p1.poll() is None:
            p1.terminate()


def test_start_task_prompts(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    run_git(["-C", str(repo), "commit", "--allow-empty", "-m", "init"])

    queue_dir = repo / "queue"
    shutil.copytree(QUEUE_DIR, queue_dir)

    settings = {
        "workerName": "Worker",
        "workerCommand": "Write-Host '{prompt}'",
        "branchPrefix": "task/",
        "worktreeRoot": ".worktrees"
    }
    (queue_dir / "kit.settings.json").write_text(json.dumps(settings), encoding="utf-8")

    task_content = "# T01: Test task\n- Allow: test.txt\n- Pytest:\n- Web: no\n\n## Why\nTest\n## Change\n1. Do task\n"
    (queue_dir / "tasks" / "T01_task.md").write_text(task_content, encoding="utf-8")

    # 1. Normal start
    res1 = run_ps([
        "-File", str(queue_dir / "start_task.ps1"),
        "-Task", "T01",
        "-Root", str(repo)
    ])
    assert res1.returncode == 0, f"start_task failed:\n{res1.stdout}\n{res1.stderr}"

    launcher = repo / ".worktrees" / "t01" / ".tmp" / "launch_task.ps1"
    assert launcher.is_file()
    content1 = launcher.read_text(encoding="utf-8")
    assert "Read the task file .tmp/TASK.md in this folder and carry it out exactly, step by step." in content1

    # Close any launched window
    run_ps(["-File", str(queue_dir / "close_window.ps1"), "-Task", "T01", "-Root", str(repo)])

    # 2. Resume start
    res2 = run_ps([
        "-File", str(queue_dir / "start_task.ps1"),
        "-Task", "T01",
        "-Resume",
        "-Root", str(repo)
    ])
    assert res2.returncode == 0, f"start_task -Resume failed:\n{res2.stdout}\n{res2.stderr}"

    content2 = launcher.read_text(encoding="utf-8")
    assert "An earlier session started this task and was cut off before it finished" in content2
    assert "look at git status, git diff and git log first" in content2

    run_ps(["-File", str(queue_dir / "close_window.ps1"), "-Task", "T01", "-Root", str(repo)])


def test_watch_tasks_quota_exit_5(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    run_git(["-C", str(repo), "commit", "--allow-empty", "-m", "init"])

    queue_dir = repo / "queue"
    shutil.copytree(QUEUE_DIR, queue_dir)

    settings = {
        "quotaLogGlob": "*.log",
        "quotaPattern": "quota exceeded|no usage left",
        "pollSeconds": 1,
        "worktreeRoot": ".worktrees"
    }
    (queue_dir / "kit.settings.json").write_text(json.dumps(settings), encoding="utf-8")

    wt = repo / ".worktrees" / "t01"
    init_git_repo(wt)
    (wt / ".tmp").mkdir(parents=True, exist_ok=True)
    run_git(["-C", str(wt), "commit", "--allow-empty", "-m", "wt init"])

    # Log file with a pre-existing matching line before watch starts
    log_file = wt / "worker.log"
    pre_existing_line = "old line: quota exceeded for pre_user" + chr(64) + "test.org key-1234567890abcdef\n"
    log_file.write_text(pre_existing_line, encoding="utf-8")

    watcher_proc = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-File", str(queue_dir / "watch_tasks.ps1"),
        "-Tasks", "t01",
        "-Root", str(repo),
        "-PollSeconds", "1"
    ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=clean_env())

    try:
        # Give it 2 seconds: should not exit 5 on the pre-existing line
        time.sleep(2)
        assert watcher_proc.poll() is None, "Watcher exited early on pre-existing log line"

        # Now append a new matching line after watch started
        new_line = "error: no usage left for agent_account" + chr(64) + "corp.net sk-abcdef1234567890abcdef\n"
        with open(log_file, "a", encoding="utf-8") as f:
            f.write(new_line)

        stdout, stderr = watcher_proc.communicate(timeout=10)
        assert watcher_proc.returncode == 5, f"Expected exit code 5, got {watcher_proc.returncode}. Output:\n{stdout}\n{stderr}"
        assert "no usage left" in stdout
        assert "agent_account" not in stdout, "Email should be removed"
        assert "sk-abcdef" not in stdout, "Key should be removed"

    finally:
        if watcher_proc.poll() is None:
            watcher_proc.kill()


def test_check_round(tmp_path):
    repo = tmp_path / "repo"
    init_git_repo(repo)
    (repo / "sample.txt").write_text("hello", encoding="utf-8")
    run_git(["-C", str(repo), "add", "sample.txt"])
    run_git(["-C", str(repo), "commit", "-m", "initial commit"])
    sha = run_git(["-C", str(repo), "rev-parse", "HEAD"]).stdout.strip()

    queue_dir = repo / "queue"
    shutil.copytree(QUEUE_DIR, queue_dir)

    # 1. Clean round with passing test command
    cfg_clean = {
        "fullTestCommand": "powershell -NoProfile -Command exit 0",
        "worktreeRoot": ".worktrees"
    }
    (queue_dir / "kit.settings.json").write_text(json.dumps(cfg_clean), encoding="utf-8")
    res1 = run_ps([
        "-File", str(queue_dir / "check_round.ps1"),
        "-Commit", sha,
        "-Remove",
        "-Root", str(repo)
    ])
    assert res1.returncode == 0, f"Expected clean round exit 0, got {res1.returncode}. Output:\n{res1.stdout}\n{res1.stderr}"
    assert "ROUND: clean" in res1.stdout

    # 2. Failing round with failing test command
    cfg_fail = {
        "fullTestCommand": "powershell -NoProfile -Command exit 1",
        "worktreeRoot": ".worktrees"
    }
    (queue_dir / "kit.settings.json").write_text(json.dumps(cfg_fail), encoding="utf-8")
    res2 = run_ps([
        "-File", str(queue_dir / "check_round.ps1"),
        "-Commit", sha,
        "-Remove",
        "-Root", str(repo)
    ])
    assert res2.returncode == 1, f"Expected failing round exit 1, got {res2.returncode}. Output:\n{res2.stdout}\n{res2.stderr}"
    assert "ROUND: FAILED" in res2.stdout

    # 3. Failing round due to leftover files outside .tmp/
    cfg_leftover = {
        "fullTestCommand": "powershell -NoProfile -Command \"Set-Content leftover.txt 'bad'; exit 0\"",
        "worktreeRoot": ".worktrees"
    }
    (queue_dir / "kit.settings.json").write_text(json.dumps(cfg_leftover), encoding="utf-8")
    res3 = run_ps([
        "-File", str(queue_dir / "check_round.ps1"),
        "-Commit", sha,
        "-Remove",
        "-Root", str(repo)
    ])
    assert res3.returncode == 1, f"Expected leftover failure exit 1, got {res3.returncode}. Output:\n{res3.stdout}\n{res3.stderr}"
    assert "ROUND: FAILED" in res3.stdout
    assert "Leftover files outside .tmp" in res3.stdout


def test_no_forbidden_words():
    forbidden_terms = [
        "".join(["tra", "ding"]),
        "".join(["IB", "KR"]),
        "".join(["T", "WS"]),
        "".join(["bro", "ker"]),
        "".join(["Algo", "Spectral"]),
        "".join(["algo", "rith", "mic", "-", "tra", "ding", "-", "sys", "tem"]),
    ]
    email_pattern = re.compile(r"\b[a-zA-Z0-9._%+-]+" + chr(64) + r"[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}\b")
    account_pattern = re.compile(r"\b(?:DU|U)\d{5,}\b")

    matches = []
    for root, dirs, files in os.walk(KIT_ROOT):
        dirs[:] = [d for d in dirs if d not in {".git", ".tmp", ".worktrees"}]
        for file in files:
            if "queue" in root and "tasks" in root and file != ".gitkeep":
                continue
            path = Path(root) / file
            text = path.read_text(encoding="utf-8", errors="ignore")
            for term in forbidden_terms:
                if re.search(r"\b" + re.escape(term) + r"\b", text, re.IGNORECASE):
                    matches.append(f"{path.relative_to(KIT_ROOT)}: forbidden term '{term}'")
            for email in email_pattern.findall(text):
                matches.append(f"{path.relative_to(KIT_ROOT)}: email-shaped '{email}'")
            for acct in account_pattern.findall(text):
                matches.append(f"{path.relative_to(KIT_ROOT)}: account-id-shaped '{acct}'")

    assert not matches, "Forbidden text found in files:\n" + "\n".join(matches)


def test_ps1_files_ascii_only():
    non_ascii = []
    for root, dirs, files in os.walk(KIT_ROOT):
        dirs[:] = [d for d in dirs if d not in {".git", ".tmp", ".worktrees"}]
        for file in files:
            if file.endswith(".ps1"):
                path = Path(root) / file
                content = path.read_bytes()
                for idx, b in enumerate(content):
                    if b > 127:
                        non_ascii.append(f"{path.relative_to(KIT_ROOT)}: byte 0x{b:02x} at position {idx}")
                        break
    assert not non_ascii, "Non-ASCII characters found in .ps1 files:\n" + "\n".join(non_ascii)
