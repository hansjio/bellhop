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


def run_ps(args, timeout=30):
    cmd = ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass"] + args
    return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)


def test_watcher_done_with_reports(tmp_path):
    subprocess.run(["git", "init", str(tmp_path)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(tmp_path), "commit", "--allow-empty", "-m", "init"], check=True, capture_output=True)

    for task in ["t01", "t02"]:
        wt = tmp_path / ".worktrees" / task
        (wt / ".tmp").mkdir(parents=True)
        (wt / ".tmp" / "REPORT.md").write_text("BEGIN WORKER REPORT\nSTATUS: DONE\nEND WORKER REPORT\n", encoding="utf-8")
        subprocess.run(["git", "init", str(wt)], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(wt), "commit", "--allow-empty", "-m", "wt init"], check=True, capture_output=True)

    res = run_ps([
        "-File", str(WATCH_SCRIPT),
        "-Tasks", "t01,t02",
        "-Root", str(tmp_path),
        "-PollSeconds", "1"
    ])
    assert res.returncode == 0, f"Expected 0, got {res.returncode}. Output:\n{res.stdout}\n{res.stderr}"
    assert "DONE" in res.stdout


def test_watcher_missing_worktree_exits_3(tmp_path):
    subprocess.run(["git", "init", str(tmp_path)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(tmp_path), "commit", "--allow-empty", "-m", "init"], check=True, capture_output=True)

    res = run_ps([
        "-File", str(WATCH_SCRIPT),
        "-Tasks", "t99",
        "-Root", str(tmp_path),
        "-PollSeconds", "1"
    ])
    assert res.returncode == 3, f"Expected 3, got {res.returncode}. Output:\n{res.stdout}\n{res.stderr}"
    assert "STUCK" in res.stdout or "no worktree" in res.stdout


def test_close_window_process_matching(tmp_path):
    wt_01 = tmp_path / ".worktrees" / "t01"
    launcher_01 = wt_01 / ".tmp" / "launch_task.ps1"
    launcher_01.parent.mkdir(parents=True, exist_ok=True)
    launcher_01.write_text("# dummy launcher", encoding="utf-8")

    wt_02 = tmp_path / ".worktrees" / "t02"
    launcher_02 = wt_02 / ".tmp" / "launch_task.ps1"
    launcher_02.parent.mkdir(parents=True, exist_ok=True)
    launcher_02.write_text("# dummy launcher", encoding="utf-8")

    p1 = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-Command", f"Start-Sleep -Seconds 60 # {launcher_01}"
    ])
    p2 = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-Command", f"Start-Sleep -Seconds 60 # {launcher_02}"
    ])

    try:
        time.sleep(1)
        assert p1.poll() is None, "p1 should be running"
        assert p2.poll() is None, "p2 should be running"

        res = run_ps([
            "-File", str(CLOSE_SCRIPT),
            "-Task", "t01",
            "-Root", str(tmp_path)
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
    subprocess.run(["git", "init", str(tmp_path)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(tmp_path), "commit", "--allow-empty", "-m", "init"], check=True, capture_output=True)

    queue_copy = tmp_path / "queue"
    shutil.copytree(QUEUE_DIR, queue_copy)

    stub_ps1 = """
param([string]$Task, [string]$Model = '', [string]$Root = '')
if (-not $Root) { $Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path }
$wt = Join-Path (Join-Path $Root '.worktrees') $Task.ToLower()
New-Item -ItemType Directory -Force (Join-Path $wt '.tmp') | Out-Null
Set-Content (Join-Path $wt '.tmp\\REPORT.md') "BEGIN WORKER REPORT`nSTATUS: DONE`nEND WORKER REPORT"
Add-Content (Join-Path $Root 'started.log') "$Task"
git init $wt | Out-Null
git -C $wt commit --allow-empty -m "stub init" | Out-Null
Write-Host "Started $Task"
"""
    (queue_copy / "start_task.ps1").write_text(stub_ps1.strip(), encoding="utf-8")

    res = run_ps([
        "-File", str(queue_copy / "watch_tasks.ps1"),
        "-Next", "n01,n02,n03",
        "-Root", str(tmp_path),
        "-PollSeconds", "1",
        "-MaxRunning", "1"
    ])
    assert res.returncode == 0, f"Expected 0, got {res.returncode}. Output:\n{res.stdout}\n{res.stderr}"
    assert "STARTED: n01" in res.stdout
    assert "STARTED: n02" in res.stdout
    assert "STARTED: n03" in res.stdout
    assert "DONE" in res.stdout

    started_log = (tmp_path / "started.log").read_text(encoding="utf-8").strip().splitlines()
    assert started_log == ["n01", "n02", "n03"]


def test_install_script(tmp_path):
    proj = tmp_path / "target_repo"
    proj.mkdir()
    subprocess.run(["git", "init", str(proj)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(proj), "commit", "--allow-empty", "-m", "init"], check=True, capture_output=True)

    res1 = run_ps(["-File", str(INSTALL_SCRIPT), "-Project", str(proj)])
    assert res1.returncode == 0, f"install.ps1 failed:\n{res1.stdout}\n{res1.stderr}"

    assert (proj / ".agents" / "queue" / "start_task.ps1").is_file()
    assert (proj / ".agents" / "queue" / "review_task.ps1").is_file()
    assert (proj / ".agents" / "queue" / "watch_tasks.ps1").is_file()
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

    (proj / "AGENTS.md").write_text("EDITED AGENTS", encoding="utf-8")
    (proj / ".agents" / "queue" / "kit.settings.json").write_text('{"edited": true}', encoding="utf-8")
    (proj / ".agents" / "queue" / "tasks" / "TASK_X.md").write_text("# Task X", encoding="utf-8")

    res2 = run_ps(["-File", str(INSTALL_SCRIPT), "-Project", str(proj)])
    assert res2.returncode == 0, f"Second install.ps1 run failed:\n{res2.stdout}\n{res2.stderr}"

    assert (proj / "AGENTS.md").read_text(encoding="utf-8") == "EDITED AGENTS"
    assert (proj / ".agents" / "queue" / "kit.settings.json").read_text(encoding="utf-8") == '{"edited": true}'
    assert (proj / ".agents" / "queue" / "tasks" / "TASK_X.md").read_text(encoding="utf-8") == "# Task X"

    assert "kept (already exists): AGENTS.md" in res2.stdout
    assert "kept (already exists): .agents/queue/kit.settings.json" in res2.stdout


def test_watcher_closes_finished_window(tmp_path):
    subprocess.run(["git", "init", str(tmp_path)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(tmp_path), "commit", "--allow-empty", "-m", "init"], check=True, capture_output=True)

    wt_01 = tmp_path / ".worktrees" / "t01"
    launcher_01 = wt_01 / ".tmp" / "launch_task.ps1"
    launcher_01.parent.mkdir(parents=True, exist_ok=True)
    launcher_01.write_text("# dummy launcher", encoding="utf-8")
    (wt_01 / ".tmp" / "REPORT.md").write_text("BEGIN WORKER REPORT\nSTATUS: DONE\nEND WORKER REPORT\n", encoding="utf-8")
    subprocess.run(["git", "init", str(wt_01)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(wt_01), "commit", "--allow-empty", "-m", "wt init"], check=True, capture_output=True)

    wt_02 = tmp_path / ".worktrees" / "t02"
    (wt_02 / ".tmp").mkdir(parents=True)
    subprocess.run(["git", "init", str(wt_02)], check=True, capture_output=True)
    subprocess.run(["git", "-C", str(wt_02), "commit", "--allow-empty", "-m", "wt init"], check=True, capture_output=True)

    p1 = subprocess.Popen([
        "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
        "-Command", f"Start-Sleep -Seconds 60 # {launcher_01}"
    ])

    try:
        time.sleep(1)
        assert p1.poll() is None

        # Start watcher asynchronously in thread or process
        watcher_proc = subprocess.Popen([
            "powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
            "-File", str(WATCH_SCRIPT),
            "-Tasks", "t01,t02",
            "-Root", str(tmp_path),
            "-PollSeconds", "1"
        ], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

        # Wait 2.5 seconds (2 polls), p1 should be closed by watcher
        deadline = time.time() + 6
        while time.time() < deadline:
            if p1.poll() is not None:
                break
            time.sleep(0.3)

        assert p1.poll() is not None, "Watcher did not close p1 after 2 polls"

        # Now finish t02 so watcher exits cleanly
        (wt_02 / ".tmp" / "REPORT.md").write_text("BEGIN WORKER REPORT\nSTATUS: DONE\nEND WORKER REPORT\n", encoding="utf-8")
        stdout, stderr = watcher_proc.communicate(timeout=10)
        assert watcher_proc.returncode == 0
        assert "CLOSED WINDOW: t01" in stdout
        assert "DONE" in stdout

    finally:
        if p1.poll() is None:
            p1.terminate()


def test_no_forbidden_words():
    pattern = re.compile(r"trading|IBKR|TWS|broker|AlgoSpectral|algorithmic-trading-system", re.IGNORECASE)
    matches = []

    for root, dirs, files in os.walk(KIT_ROOT):
        for file in files:
            path = Path(root) / file
            if path.resolve() == Path(__file__).resolve():
                continue
            text = path.read_text(encoding="utf-8", errors="ignore")
            found = pattern.findall(text)
            if found:
                matches.append(f"{path.relative_to(KIT_ROOT)}: {found}")

    assert not matches, "Forbidden words found in files:\n" + "\n".join(matches)


def test_ps1_files_ascii_only():
    non_ascii = []
    for root, dirs, files in os.walk(KIT_ROOT):
        for file in files:
            if file.endswith(".ps1"):
                path = Path(root) / file
                content = path.read_bytes()
                for idx, b in enumerate(content):
                    if b > 127:
                        non_ascii.append(f"{path.relative_to(KIT_ROOT)}: byte 0x{b:02x} at position {idx}")
                        break
    assert not non_ascii, "Non-ASCII characters found in .ps1 files:\n" + "\n".join(non_ascii)
