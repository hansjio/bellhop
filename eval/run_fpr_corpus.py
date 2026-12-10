#!/usr/bin/env python3
"""0-token Tier-1 FPR certification runner over clean OSS Git repositories."""

from __future__ import annotations

import argparse
import json
import math
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

DEFAULT_OSS_REPOS = [
    ("rust-clap", "https://github.com/clap-rs/clap.git"),
    ("python-pytest", "https://github.com/pytest-dev/pytest.git"),
    ("ts-zod", "https://github.com/colinhacks/zod.git"),
    ("go-cobra", "https://github.com/spf13/cobra.git"),
]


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
    lines = [
        "# Tier-1 Truth Gate 0-Token FPR Certification Report",
        "",
        f"- **Repositories scanned:** {report['repos_scanned']}",
        f"- **Clean commits checked ($N$):** {report['commits_checked']}",
        f"- **False positives ($k$):** {report['false_positives']}",
        f"- **Observed FPR ($k/N$):** {report['observed_fpr'] * 100:.4f}%",
        f"- **95% Clopper-Pearson upper bound:** {report['clopper_pearson_95_upper'] * 100:.4f}%",
        f"- **Certified <= 0.1%:** {'YES' if report['certified_le_0_1_pct'] else 'NO'}",
        "",
    ]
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
        help="Shallow-clone the default 4-language OSS corpus into a temp directory.",
    )
    parser.add_argument("--limit", type=int, default=3500, help="Target total commits (default: 3500).")
    parser.add_argument("--bellhop-bin", help="Path to bellhop-ai executable.")
    parser.add_argument("--out-json", type=Path, help="Optional path to write JSON report.")
    parser.add_argument("--out-md", type=Path, help="Optional path to write Markdown report.")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Validate configuration and Clopper-Pearson bounds without running git or cargo.",
    )
    args = parser.parse_args(argv)

    if args.dry_run:
        sample_upper = clopper_pearson_upper_95(args.limit, 0)
        summary = {
            "dry_run": True,
            "target_commits": args.limit,
            "zero_fp_clopper_pearson_95_upper": sample_upper,
            "would_certify_le_0_1_pct": sample_upper <= 0.001,
            "default_oss_repos": [name for name, _ in DEFAULT_OSS_REPOS],
        }
        print(json.dumps(summary, indent=2))
        return 0

    tmp_dir: tempfile.TemporaryDirectory[str] | None = None
    try:
        if args.repos:
            repo_paths = [p.resolve() for p in args.repos]
        elif args.clone_oss:
            tmp_dir = tempfile.TemporaryDirectory(prefix="bellhop-fpr-")
            per_repo = max(100, math.ceil(args.limit / len(DEFAULT_OSS_REPOS)) + 50)
            repo_paths = clone_shallow_repos(Path(tmp_dir.name), per_repo)
        else:
            repo_paths = [Path(".").resolve()]

        cmd = resolve_bellhop_cmd(args.bellhop_bin) + [
            "fpr-check",
            *[str(p) for p in repo_paths],
            "--limit",
            str(args.limit),
            "--json",
        ]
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
