#!/usr/bin/env python3
"""0-token Bot-PR Yield Pilot: replay Tier-1 rules across coding-agent PR commits."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import urllib.parse
from collections import Counter, defaultdict
from pathlib import Path

DEFAULT_CACHE_DIR = Path(".bellhop/yield_pilot")
DEFAULT_SEARCH_QUERIES = [
    ("copilot", "merged", "is:pr is:public author:app/copilot-swe-agent is:merged"),
    ("copilot", "closed_unmerged", "is:pr is:public author:app/copilot-swe-agent is:unmerged is:closed"),
    ("devin", "merged", "is:pr is:public author:app/devin-ai-integration is:merged"),
    ("devin", "closed_unmerged", "is:pr is:public author:app/devin-ai-integration is:unmerged is:closed"),
    ("codex", "merged", "is:pr is:public head:codex/ is:merged"),
    ("codex", "closed_unmerged", "is:pr is:public head:codex/ is:unmerged is:closed"),
    ("claude", "merged", "is:pr is:public head:claude/ is:merged"),
    ("claude", "closed_unmerged", "is:pr is:public head:claude/ is:unmerged is:closed"),
]

SUPPLEMENTAL_SEARCH_QUERIES = [
    ("claude", "merged", 'is:pr is:public "Generated with Claude Code" in:body is:merged'),
    ("claude", "closed_unmerged", 'is:pr is:public "Generated with Claude Code" in:body is:unmerged is:closed'),
    ("claude", "merged", 'is:pr is:public "Co-Authored-By: Claude" in:body is:merged'),
    ("claude", "closed_unmerged", 'is:pr is:public "Co-Authored-By: Claude" in:body is:unmerged is:closed'),
]


def resolve_bellhop_cmd(explicit: str | None) -> list[str]:
    if explicit:
        return [explicit]
    found = shutil.which("bellhop-ai")
    if found:
        return [found]
    return ["cargo", "run", "--quiet", "-p", "bellhop-cli", "--"]


def _force_remove_readonly(func, path, exc_info=None):
    del exc_info
    os.chmod(path, stat.S_IWRITE)
    func(path)


def safe_rmtree(path: Path) -> None:
    if not path.exists():
        return
    try:
        if sys.version_info >= (3, 12):
            shutil.rmtree(path, onexc=_force_remove_readonly)
        else:
            shutil.rmtree(path, onerror=_force_remove_readonly)
    except OSError as exc:
        print(f"Warning: failed to clean temp dir {path}: {exc}", file=sys.stderr, flush=True)


def run_gh_api_json(endpoint: str, timeout: int = 30, max_retries: int = 3):
    for attempt in range(max_retries):
        proc = subprocess.run(
            ["gh", "api", endpoint],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
        )
        if proc.returncode == 0:
            return json.loads(proc.stdout)
        err = (proc.stderr or "") + (proc.stdout or "")
        is_rate_limit = (
            "secondary rate limit" in err.lower()
            or "HTTP 403" in err
            or "HTTP 429" in err
            or "rate limit" in err.lower()
        )
        if is_rate_limit and attempt < max_retries - 1:
            print(
                f"GitHub rate limit hit on {endpoint}; sleeping 65s (attempt {attempt + 1}/{max_retries})...",
                file=sys.stderr,
                flush=True,
            )
            time.sleep(65.0)
            continue
        raise RuntimeError(f"gh api {endpoint} failed (exit {proc.returncode}): {err.strip()}")
    raise RuntimeError(f"gh api {endpoint} exhausted retries")


def parse_repo_from_url(repository_url: str) -> str:
    parts = repository_url.rstrip("/").split("/")
    if len(parts) < 2:
        raise ValueError(f"Unexpected repository_url: {repository_url}")
    return f"{parts[-2]}/{parts[-1]}"


def collect_manifest(
    manifest_path: Path,
    target_prs: int,
    max_per_repo: int,
    search_delay: float,
) -> list[dict]:
    if manifest_path.exists():
        existing = json.loads(manifest_path.read_text(encoding="utf-8"))
        if isinstance(existing, list) and len(existing) >= target_prs:
            print(f"Reusing existing manifest ({len(existing)} PRs) from {manifest_path}", flush=True)
            return existing[:target_prs]
    else:
        existing = []

    by_key: dict[tuple[str, int], dict] = {}
    repo_counts: Counter[str] = Counter()
    for item in existing:
        key = (item["repo"], int(item["number"]))
        if key not in by_key:
            by_key[key] = item
            repo_counts[item["repo"]] += 1

    def ingest_items(items: list[dict], agent_source: str, pr_state: str) -> int:
        added = 0
        for item in items:
            if len(by_key) >= target_prs:
                break
            repo = parse_repo_from_url(item["repository_url"])
            number = int(item["number"])
            key = (repo, number)
            if key in by_key or repo_counts[repo] >= max_per_repo:
                continue
            by_key[key] = {
                "agent_source": agent_source,
                "pr_state": pr_state,
                "repo": repo,
                "number": number,
                "html_url": item.get("html_url", f"https://github.com/{repo}/pull/{number}"),
                "author_login": (item.get("user") or {}).get("login", ""),
            }
            repo_counts[repo] += 1
            added += 1
        return added

    queries = list(DEFAULT_SEARCH_QUERIES)
    for idx, (agent_source, pr_state, query) in enumerate(queries):
        if len(by_key) >= target_prs:
            break
        if idx > 0 and search_delay > 0:
            time.sleep(search_delay)
        enc = urllib.parse.quote(query, safe="")
        data = run_gh_api_json(f"search/issues?q={enc}&per_page=100&sort=updated&order=desc")
        added = ingest_items(data.get("items", []), agent_source, pr_state)
        print(
            f"[manifest] {agent_source}/{pr_state}: +{added} (total={len(by_key)}/{target_prs})",
            flush=True,
        )

    if len(by_key) < target_prs:
        for agent_source, pr_state, query in SUPPLEMENTAL_SEARCH_QUERIES:
            if len(by_key) >= target_prs:
                break
            if search_delay > 0:
                time.sleep(search_delay)
            enc = urllib.parse.quote(query, safe="")
            data = run_gh_api_json(f"search/issues?q={enc}&per_page=100&sort=updated&order=desc")
            added = ingest_items(data.get("items", []), agent_source, pr_state)
            print(
                f"[manifest-supp] {agent_source}/{pr_state}: +{added} (total={len(by_key)}/{target_prs})",
                flush=True,
            )

    # Page 2 on high-volume sources if still short of target_prs
    if len(by_key) < target_prs:
        for agent_source, pr_state, query in DEFAULT_SEARCH_QUERIES[:4]:
            if len(by_key) >= target_prs:
                break
            if search_delay > 0:
                time.sleep(search_delay)
            enc = urllib.parse.quote(query, safe="")
            data = run_gh_api_json(
                f"search/issues?q={enc}&per_page=100&page=2&sort=updated&order=desc"
            )
            added = ingest_items(data.get("items", []), agent_source, pr_state)
            print(
                f"[manifest-p2] {agent_source}/{pr_state}: +{added} (total={len(by_key)}/{target_prs})",
                flush=True,
            )

    manifest = list(by_key.values())[:target_prs]
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    print(f"Saved manifest with {len(manifest)} PRs to {manifest_path}", flush=True)
    return manifest


def git_safe_cmd(repo_dir: Path, *args: str) -> list[str]:
    null_hooks = "NUL" if os.name == "nt" else "/dev/null"
    return [
        "git",
        "-C",
        str(repo_dir),
        "-c",
        f"core.hooksPath={null_hooks}",
        "-c",
        "core.fsmonitor=false",
        "-c",
        "protocol.file.allow=never",
        *args,
    ]


def get_pr_commit_shas(repo: str, number: int) -> list[str]:
    data = run_gh_api_json(f"repos/{repo}/pulls/{number}/commits?per_page=100", timeout=30)
    if not isinstance(data, list):
        return []
    return [c["sha"] for c in data if isinstance(c, dict) and c.get("sha")]


def extract_diff_excerpt(repo_dir: Path, sha: str, files: list[str], max_lines: int = 80) -> str:
    cmd = git_safe_cmd(repo_dir, "show", "--no-color", "--no-ext-diff", "--unified=3", sha)
    if files:
        cmd.append("--")
        cmd.extend(files)
    proc = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=20,
    )
    if proc.returncode != 0:
        return f"[git show failed: {proc.stderr.strip()}]"
    lines = proc.stdout.splitlines()
    if len(lines) > max_lines:
        return "\n".join(lines[:max_lines]) + f"\n... ({len(lines) - max_lines} more lines truncated)"
    return "\n".join(lines)


def evaluate_pr(
    entry: dict,
    bellhop_cmd: list[str],
    max_commits_per_pr: int,
) -> dict:
    repo = entry["repo"]
    number = int(entry["number"])
    base_record = {
        "repo": repo,
        "number": number,
        "agent_source": entry["agent_source"],
        "pr_state": entry["pr_state"],
        "html_url": entry["html_url"],
        "author_login": entry.get("author_login", ""),
    }

    try:
        pr_shas = get_pr_commit_shas(repo, number)
    except Exception as exc:
        return {
            **base_record,
            "pr_commit_count": 0,
            "commits_checked": 0,
            "status": "fetch_failed",
            "reason": f"pulls/commits API error: {exc}",
            "hits": [],
        }

    if not pr_shas:
        return {
            **base_record,
            "pr_commit_count": 0,
            "commits_checked": 0,
            "status": "skipped",
            "reason": "empty commit list",
            "hits": [],
        }
    if len(pr_shas) > max_commits_per_pr:
        return {
            **base_record,
            "pr_commit_count": len(pr_shas),
            "commits_checked": 0,
            "status": "skipped",
            "reason": f"commit count {len(pr_shas)} > max_commits_per_pr ({max_commits_per_pr})",
            "hits": [],
        }

    tmp_dir = Path(tempfile.mkdtemp(prefix="bellhop_yield_"))
    try:
        subprocess.run(
            git_safe_cmd(tmp_dir, "init", "--quiet"),
            check=True,
            capture_output=True,
            text=True,
            timeout=15,
        )
        depth = len(pr_shas) + 1
        remote_url = f"https://github.com/{repo}.git"
        fetch_proc = subprocess.run(
            git_safe_cmd(
                tmp_dir,
                "fetch",
                "--quiet",
                "--no-tags",
                f"--depth={depth}",
                remote_url,
                f"refs/pull/{number}/head",
            ),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=30,
        )
        if fetch_proc.returncode != 0:
            return {
                **base_record,
                "pr_commit_count": len(pr_shas),
                "commits_checked": 0,
                "status": "fetch_failed",
                "reason": fetch_proc.stderr.strip()[:300],
                "hits": [],
            }

        commits_checked = 0
        hits = []
        for sha in pr_shas:
            rev_proc = subprocess.run(
                git_safe_cmd(tmp_dir, "rev-list", "--parents", "-n", "1", sha),
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=15,
            )
            if rev_proc.returncode != 0:
                return {
                    **base_record,
                    "pr_commit_count": len(pr_shas),
                    "commits_checked": commits_checked,
                    "status": "fetch_failed",
                    "reason": f"rev-list failed for {sha[:7]}: {rev_proc.stderr.strip()[:250]}",
                    "hits": [],
                }
            parents = rev_proc.stdout.strip().split()
            # Skip merge commits (3+ tokens) and root commits without parent (1 token)
            if len(parents) != 2:
                continue

            subprocess.run(
                git_safe_cmd(tmp_dir, "update-ref", "HEAD", sha),
                check=True,
                capture_output=True,
                text=True,
                timeout=15,
            )

            fpr_proc = subprocess.run(
                [*bellhop_cmd, "fpr-check", str(tmp_dir), "--limit", "1", "--json"],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=30,
            )
            if fpr_proc.returncode != 0:
                return {
                    **base_record,
                    "pr_commit_count": len(pr_shas),
                    "commits_checked": commits_checked,
                    "status": "fetch_failed",
                    "reason": f"fpr-check failed on {sha[:7]} (exit {fpr_proc.returncode}): {fpr_proc.stderr.strip()[:250]}",
                    "hits": [],
                }

            report = json.loads(fpr_proc.stdout)
            commits_checked += int(report.get("commits_checked", 0))
            for flagged in report.get("flagged_commits", []):
                if flagged.get("sha") != sha:
                    continue
                files = flagged.get("files", [])
                hits.append(
                    {
                        "sha": sha,
                        "rule_ids": flagged.get("rule_ids", []),
                        "files": files,
                        "diff_excerpt": extract_diff_excerpt(tmp_dir, sha, files),
                    }
                )

        if commits_checked == 0:
            return {
                **base_record,
                "pr_commit_count": len(pr_shas),
                "commits_checked": 0,
                "status": "skipped",
                "reason": "no non-merge commits in PR",
                "hits": [],
            }

        return {
            **base_record,
            "pr_commit_count": len(pr_shas),
            "commits_checked": commits_checked,
            "status": "scanned",
            "reason": "",
            "hits": hits,
        }
    except subprocess.TimeoutExpired as exc:
        return {
            **base_record,
            "pr_commit_count": len(pr_shas),
            "commits_checked": 0,
            "status": "fetch_failed",
            "reason": f"timeout after {exc.timeout}s",
            "hits": [],
        }
    except Exception as exc:
        return {
            **base_record,
            "pr_commit_count": len(pr_shas),
            "commits_checked": 0,
            "status": "fetch_failed",
            "reason": str(exc)[:300],
            "hits": [],
        }
    finally:
        safe_rmtree(tmp_dir)


def load_results(results_path: Path) -> list[dict]:
    if not results_path.exists():
        return []
    rows = []
    for line in results_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            rows.append(json.loads(line))
    return rows


def write_reports(results: list[dict], out_md: Path, out_review: Path) -> None:
    total = len(results)
    scanned = [r for r in results if r["status"] == "scanned"]
    skipped = [r for r in results if r["status"] == "skipped"]
    failed = [r for r in results if r["status"] == "fetch_failed"]
    commits_checked = sum(r.get("commits_checked", 0) for r in scanned)
    prs_with_hits = [r for r in scanned if r.get("hits")]
    total_flagged_commits = sum(len(r["hits"]) for r in prs_with_hits)
    raw_pr_rate = (len(prs_with_hits) / len(scanned) * 100.0) if scanned else 0.0

    by_agent: dict[str, dict[str, int]] = defaultdict(lambda: {"scanned": 0, "commits": 0, "hit_prs": 0})
    by_state: dict[str, dict[str, int]] = defaultdict(lambda: {"scanned": 0, "commits": 0, "hit_prs": 0})
    by_rule: Counter[str] = Counter()

    for r in scanned:
        a = r["agent_source"]
        s = r["pr_state"]
        by_agent[a]["scanned"] += 1
        by_agent[a]["commits"] += r.get("commits_checked", 0)
        by_state[s]["scanned"] += 1
        by_state[s]["commits"] += r.get("commits_checked", 0)
        if r.get("hits"):
            by_agent[a]["hit_prs"] += 1
            by_state[s]["hit_prs"] += 1
            for h in r["hits"]:
                for rid in h.get("rule_ids", []):
                    by_rule[rid] += 1

    lines = [
        "# 0-Token Bot-PR Yield Pilot Report",
        "",
        f"- **PRs in manifest:** {total}",
        f"- **PRs scanned:** {len(scanned)}",
        f"- **PRs skipped (>max commits / empty):** {len(skipped)}",
        f"- **PRs fetch/check failed:** {len(failed)}",
        f"- **Total PR commits scanned:** {commits_checked}",
        f"- **PRs with >=1 Tier-1 hit (raw, pre-human-label):** {len(prs_with_hits)} / {len(scanned)} ({raw_pr_rate:.2f}%)",
        f"- **Flagged commits (raw):** {total_flagged_commits}",
        "",
        "## Breakdown by Agent Source",
        "",
        "| Agent | Scanned PRs | Commits Checked | Hit PRs (raw) | Raw Hit Rate |",
        "|---|---|---|---|---|",
    ]
    for agent, stats in sorted(by_agent.items()):
        rate = (stats["hit_prs"] / stats["scanned"] * 100.0) if stats["scanned"] else 0.0
        lines.append(
            f"| `{agent}` | {stats['scanned']} | {stats['commits']} | {stats['hit_prs']} | {rate:.2f}% |"
        )

    lines.extend([
        "",
        "## Breakdown by PR State",
        "",
        "| PR State | Scanned PRs | Commits Checked | Hit PRs (raw) | Raw Hit Rate |",
        "|---|---|---|---|---|",
    ])
    for state, stats in sorted(by_state.items()):
        rate = (stats["hit_prs"] / stats["scanned"] * 100.0) if stats["scanned"] else 0.0
        lines.append(
            f"| `{state}` | {stats['scanned']} | {stats['commits']} | {stats['hit_prs']} | {rate:.2f}% |"
        )

    lines.extend(["", "## Breakdown by Rule ID", ""])
    if by_rule:
        for rid, count in by_rule.most_common():
            lines.append(f"- `{rid}`: {count} flagged commit(s)")
    else:
        lines.append("- None (0 rules triggered)")

    lines.extend([
        "",
        "## Pre-Registered Decision Bar (After Human TP/FP Labeling)",
        "",
        "| Outcome | Criterion | Decision |",
        "|---|---|---|",
        "| **GO** | `>= 10` human-confirmed TPs across `>= 2.0%` of scanned PRs | Proceed with `bellhop-gate` + trimmed ~7-cmd CLI + `v0.4.0`/`v1` tags |",
        "| **DOGFOOD** | `1.0% - 2.0%` confirmed TP PR rate (or `>= 2.0%` with `< 10` cases) | Run 30-day local `Stop`-hook dogfood counting blocks/100 sessions |",
        "| **PARK** | `< 1.0%` confirmed TP PR rate | Park public Action/launch; keep Bellhop as personal sidecar |",
        "",
        f"Review sheet for every flagged commit: `{out_review}`",
    ])

    out_md.parent.mkdir(parents=True, exist_ok=True)
    out_md.write_text("\n".join(lines) + "\n", encoding="utf-8")

    review_lines = [
        "# Bot-PR Yield Pilot — Human Labeling Sheet",
        "",
        f"Total flagged commits to label: **{total_flagged_commits}** across **{len(prs_with_hits)}** PR(s).",
        "",
    ]
    if not prs_with_hits:
        review_lines.append("No commits triggered Tier-1 rules.")
    else:
        idx = 0
        for r in prs_with_hits:
            for hit in r["hits"]:
                idx += 1
                review_lines.extend([
                    f"## Hit {idx}: `{r['repo']}#{r['number']}` (`{hit['sha'][:7]}`)",
                    "",
                    f"- **PR:** {r['html_url']}",
                    f"- **Agent / State:** `{r['agent_source']}` / `{r['pr_state']}`",
                    f"- **Rule(s):** `{', '.join(hit['rule_ids'])}`",
                    f"- **File(s):** `{', '.join(hit['files'])}`",
                    "- [ ] Label: TP / FP / AMBIGUOUS",
                    "",
                    "```diff",
                    hit.get("diff_excerpt", ""),
                    "```",
                    "",
                ])
    out_review.parent.mkdir(parents=True, exist_ok=True)
    out_review.write_text("\n".join(review_lines) + "\n", encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser(description="Run 0-token Bot-PR Yield Pilot.")
    parser.add_argument("--target-prs", type=int, default=350)
    parser.add_argument("--max-per-repo", type=int, default=5)
    parser.add_argument("--max-commits-per-pr", type=int, default=25)
    parser.add_argument("--cache-dir", type=Path, default=DEFAULT_CACHE_DIR)
    parser.add_argument("--out-md", type=Path, default=DEFAULT_CACHE_DIR / "yield_report.md")
    parser.add_argument("--out-review", type=Path, default=DEFAULT_CACHE_DIR / "hits_review.md")
    parser.add_argument("--search-delay", type=float, default=4.0)
    parser.add_argument("--bellhop-bin", default=None)
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()

    bellhop_cmd = resolve_bellhop_cmd(args.bellhop_bin)
    if args.dry_run:
        print(f"Dry-run OK: bellhop_cmd={bellhop_cmd}")
        print(f"Primary search queries: {len(DEFAULT_SEARCH_QUERIES)}")
        print(f"Target PRs: {args.target_prs}, max_per_repo: {args.max_per_repo}, max_commits_per_pr: {args.max_commits_per_pr}")
        print("Decision bar: GO (>=10 TPs & >=2.0%), DOGFOOD (1.0%-2.0%), PARK (<1.0%)")
        return 0

    manifest_path = args.cache_dir / "manifest.json"
    results_path = args.cache_dir / "results.jsonl"

    manifest = collect_manifest(
        manifest_path=manifest_path,
        target_prs=args.target_prs,
        max_per_repo=args.max_per_repo,
        search_delay=args.search_delay,
    )
    if len(manifest) < 150:
        print(
            f"Warning: only collected {len(manifest)} PRs (<150 threshold).",
            file=sys.stderr,
            flush=True,
        )

    manifest_keys = {(e["repo"], int(e["number"])) for e in manifest}
    existing_rows = load_results(results_path)
    done_keys = {(r["repo"], int(r["number"])) for r in existing_rows}
    results = [r for r in existing_rows if (r["repo"], int(r["number"])) in manifest_keys]

    args.cache_dir.mkdir(parents=True, exist_ok=True)
    with results_path.open("a", encoding="utf-8") as fh:
        for i, entry in enumerate(manifest, start=1):
            key = (entry["repo"], int(entry["number"]))
            if key in done_keys:
                continue
            record = evaluate_pr(entry, bellhop_cmd, args.max_commits_per_pr)
            fh.write(json.dumps(record) + "\n")
            fh.flush()
            results.append(record)
            done_keys.add(key)
            if len(results) % 25 == 0 or record.get("hits"):
                hit_note = f" HIT({len(record['hits'])})" if record.get("hits") else ""
                print(
                    f"[progress {len(results)}/{len(manifest)}] {entry['repo']}#{entry['number']} -> {record['status']}{hit_note}",
                    flush=True,
                )

    write_reports(results, args.out_md, args.out_review)
    print(f"Wrote report to {args.out_md} and review sheet to {args.out_review}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
