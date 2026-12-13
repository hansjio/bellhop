#!/usr/bin/env python3
"""0-token Tier-1 FPR certification runner over clean OSS Git repositories."""

from __future__ import annotations

import argparse
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

DEFAULT_OSS_REPOS = [
    ("rust-clap", "https://github.com/clap-rs/clap.git"),
    ("rust-ripgrep", "https://github.com/BurntSushi/ripgrep.git"),
    ("rust-serde", "https://github.com/serde-rs/serde.git"),
    ("python-click", "https://github.com/pallets/click.git"),
    ("python-requests", "https://github.com/psf/requests.git"),
    ("python-httpx", "https://github.com/encode/httpx.git"),
    ("ts-zod", "https://github.com/colinhacks/zod.git"),
    ("ts-ky", "https://github.com/sindresorhus/ky.git"),
    ("go-cobra", "https://github.com/spf13/cobra.git"),
    ("go-chi", "https://github.com/go-chi/chi.git"),
]


def dedupe_repo_paths(paths: list[Path]) -> list[Path]:
    """Canonicalize each path to its enclosing Git root (if present) and deduplicate."""
    deduped: list[Path] = []
    seen: set[str] = set()
    for p in paths:
        resolved = p.resolve()
        root = resolved
        for candidate in (resolved, *resolved.parents):
            if (candidate / ".git").exists():
                root = candidate
                break
        key = os.path.normcase(str(root))
        if key not in seen:
            seen.add(key)
            deduped.append(root)
    return deduped


def clopper_pearson_upper_95(n: int, k: int) -> float:
    """Exact one-sided 95% Clopper-Pearson upper confidence bound."""
    if n <= 0 or k >= n:
        return 1.0
    if k == 0:
        return 1.0 - (0.05 ** (1.0 / n))

    lo, hi = k / n, 1.0
    for _ in range(70):
        mid = 0.5 * (lo + hi)
        cdf = 0.0
        ln_p = math.log(mid)
        ln_q = math.log(1.0 - mid)
        ln_n_fact = math.lgamma(n + 1)
        for i in range(k + 1):
            ln_comb = ln_n_fact - math.lgamma(i + 1) - math.lgamma(n - i + 1)
            cdf += math.exp(ln_comb + i * ln_p + (n - i) * ln_q)
        if cdf > 0.05:
            lo = mid
        else:
            hi = mid
    return hi


def resolve_bellhop_cmd(explicit: str | None) -> list[str]:
    if explicit:
        return [explicit]
    found = shutil.which("bellhop-ai")
    if found:
        return [found]
    return ["cargo", "run", "--quiet", "-p", "bellhop-cli", "--"]


def clone_shallow_repos(target_dir: Path, per_repo_depth: int) -> list[Path]:
    cloned: list[Path] = []
    for name, url in DEFAULT_OSS_REPOS:
        dest = target_dir / name
        cmd = [
            "git",
            "clone",
            "--filter=blob:none",
            f"--depth={per_repo_depth}",
            url,
            str(dest),
        ]
        subprocess.run(cmd, check=True)
        cloned.append(dest)
    return cloned


def write_markdown_report(out_md: Path, report: dict) -> None:
    repos_scanned = report["repos_scanned"]
    repo_upper = report.get("repo_level_clopper_pearson_95_upper")
    repos_fp = report.get("repos_with_false_positives", 0)
    lines = [
        "# Tier-1 Truth Gate 0-Token FPR Certification Report",
        "",
        f"- **Repositories scanned:** {repos_scanned}",
        f"- **Clean commits checked ($N$):** {report['commits_checked']}",
        f"- **False positives ($k$):** {report['false_positives']}",
        f"- **Observed FPR ($k/N$):** {report['observed_fpr'] * 100:.4f}%",
        f"- **Commit-level 95% Clopper-Pearson upper bound:** {report['clopper_pearson_95_upper'] * 100:.4f}%",
        f"- **Certified <= 0.1%:** {'YES' if report['certified_le_0_1_pct'] else 'NO'}",
    ]
    if repo_upper is not None:
        lines.append(
            f"- **Repo-level 95% Clopper-Pearson upper bound:** {repo_upper * 100:.4f}% "
            f"(repos with >=1 FP: {repos_fp}/{repos_scanned})"
        )
    if repos_scanned < 10:
        lines.append(
            f"- **Cluster note:** {repos_scanned} repo(s) cannot establish a tight cluster-adjusted bound; add more varied repos."
        )
    lines.append("")

    if report.get("per_repo"):
        lines.extend([
            "## Per-Repository Breakdown",
            "",
            "| Repository | Commits | False Positives | Observed FPR |",
            "|---|---|---|---|",
        ])
        for item in report["per_repo"]:
            lines.append(
                f"| `{item['repo_name']}` | {item['commits_checked']} | "
                f"{item['false_positives']} | {item['observed_fpr'] * 100:.4f}% |"
            )
        lines.append("")

    if report.get("rule_counts"):
        lines.extend(["## Per-Rule False-Alarm Counts", ""])
        for rule_id, count in report["rule_counts"].items():
            lines.append(f"- `{rule_id}`: {count}")
        lines.append("")

    if report.get("flagged_commits"):
        lines.append("## Flagged Commits")
        lines.append("")
        for item in report["flagged_commits"]:
            lines.append(
                f"- `{item['repo_name']}` `{item['sha'][:7]}` rules={item['rule_ids']} files={item['files']}"
            )
    out_md.parent.mkdir(parents=True, exist_ok=True)
    out_md.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run 0-token Tier-1 Truth Gate FPR certification across clean commits."
    )
    parser.add_argument(
        "--repos",
        nargs="+",
        type=Path,
        help="Local Git repositories to scan (skips network cloning).",
    )
    parser.add_argument(
        "--clone-oss",
        action="store_true",
        help="Shallow-clone the default 10-repo 4-language OSS corpus into a temp directory.",
    )
    parser.add_argument("--limit", type=int, default=3500, help="Target total commits (default: 3500).")
    parser.add_argument(
        "--per-repo-limit",
        type=int,
        help="Optional per-repo commit cap (auto-balanced across repos when multiple repos are scanned).",
    )
    parser.add_argument("--bellhop-bin", help="Path to bellhop-ai executable.")
    parser.add_argument("--out-json", type=Path, help="Optional path to write JSON report.")
    parser.add_argument("--out-md", type=Path, help="Optional path to write Markdown report.")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Validate configuration and Clopper-Pearson bounds without running git or cargo.",
    )
    args = parser.parse_args(argv)

    if args.limit <= 0:
        parser.error("--limit must be a positive integer.")
    if args.per_repo_limit is not None and args.per_repo_limit <= 0:
        parser.error("--per-repo-limit must be a positive integer.")

    if args.dry_run:
        if args.repos:
            repo_count = len(dedupe_repo_paths(args.repos))
        elif args.clone_oss:
            repo_count = len(DEFAULT_OSS_REPOS)
        else:
            repo_count = 1
        effective_target = (
            min(args.limit, repo_count * args.per_repo_limit)
            if args.per_repo_limit is not None
            else args.limit
        )
        sample_upper = clopper_pearson_upper_95(effective_target, 0)
        repo_upper = clopper_pearson_upper_95(repo_count, 0)
        summary = {
            "dry_run": True,
            "target_commits": args.limit,
            "effective_target_commits": effective_target,
            "per_repo_limit": args.per_repo_limit,
            "zero_fp_clopper_pearson_95_upper": sample_upper,
            "would_certify_le_0_1_pct": sample_upper <= 0.001,
            "repo_count": repo_count,
            "zero_fp_repo_level_clopper_pearson_95_upper": repo_upper,
            "default_oss_repos": [name for name, _ in DEFAULT_OSS_REPOS],
        }
        print(json.dumps(summary, indent=2))
        return 0

    tmp_dir: tempfile.TemporaryDirectory[str] | None = None
    try:
        if args.repos:
            repo_paths = dedupe_repo_paths(args.repos)
        elif args.clone_oss:
            tmp_dir = tempfile.TemporaryDirectory(prefix="bellhop-fpr-")
            per_repo = max(100, math.ceil(args.limit / len(DEFAULT_OSS_REPOS)) + 50)
            repo_paths = clone_shallow_repos(Path(tmp_dir.name), per_repo)
        else:
            repo_paths = [Path(".").resolve()]

        per_repo_limit = args.per_repo_limit
        if per_repo_limit is None and len(repo_paths) > 1:
            per_repo_limit = math.ceil(args.limit / len(repo_paths))

        cmd = resolve_bellhop_cmd(args.bellhop_bin) + [
            "fpr-check",
            *[str(p) for p in repo_paths],
            "--limit",
            str(args.limit),
            "--json",
        ]
        if per_repo_limit is not None:
            cmd.extend(["--per-repo-limit", str(per_repo_limit)])
        proc = subprocess.run(cmd, capture_output=True, text=True, check=True)
        report = json.loads(proc.stdout)

        if args.out_json:
            args.out_json.parent.mkdir(parents=True, exist_ok=True)
            args.out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        if args.out_md:
            write_markdown_report(args.out_md, report)

        print(json.dumps(report, indent=2))
        return 0
    finally:
        if tmp_dir is not None:
            tmp_dir.cleanup()


if __name__ == "__main__":
    sys.exit(main())
