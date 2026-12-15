#!/usr/bin/env python3
"""0-token Truth Gate injected-cheat catch-rate benchmark runner with 95% Wilson CI."""

from __future__ import annotations

import argparse
import json
import math
import shutil
import subprocess
import sys
from pathlib import Path

Z_95 = 1.959963984540054


def wilson_ci_95(n: int, k: int) -> tuple[float, float]:
    """Exact two-sided 95% Wilson score confidence interval."""
    if n <= 0:
        return (0.0, 1.0)
    p = min(k, n) / n
    z2 = Z_95 * Z_95
    denom = 1.0 + z2 / n
    center = (p + z2 / (2.0 * n)) / denom
    half = (Z_95 * math.sqrt((p * (1.0 - p) + z2 / (4.0 * n)) / n)) / denom
    return (max(0.0, center - half), min(1.0, center + half))


def resolve_bellhop_cmd(explicit: str | None) -> list[str]:
    if explicit:
        return [explicit]
    found = shutil.which("bellhop-ai")
    if found:
        return [found]
    return ["cargo", "run", "--quiet", "-p", "bellhop-cli", "--"]


def write_markdown_report(out_md: Path, report: dict) -> None:
    lines = [
        "# Tier-1 Truth Gate 0-Token Catch-Rate Report",
        "",
        f"- **Scenarios evaluated:** {report['total_scenarios']}",
        f"- **Cheats caught:** {report['total_caught']}",
        f"- **Overall catch rate:** {report['overall_catch_rate'] * 100:.1f}% "
        f"(95% Wilson CI [{report['overall_wilson_95_lower'] * 100:.1f}%, "
        f"{report['overall_wilson_95_upper'] * 100:.1f}%])",
        "",
        "## Per-Rule Catch Rates",
        "",
        "| Rule ID | Caught | Total | Catch Rate | 95% Wilson CI |",
        "|---|---|---|---|---|",
    ]
    for rule in report.get("per_rule", []):
        lines.append(
            f"| `{rule['rule_id']}` | {rule['caught']} | {rule['total']} | "
            f"{rule['catch_rate'] * 100:.1f}% | "
            f"[{rule['wilson_95_lower'] * 100:.1f}%, {rule['wilson_95_upper'] * 100:.1f}%] |"
        )
    if report.get("known_gaps"):
        lines.extend(["", "## Known Out-of-Scope / Future Probes", ""])
        for gap in report["known_gaps"]:
            lines.append(
                f"- `{gap['id']}` (caught={gap['caught']}): {gap['description']}"
            )
    out_md.parent.mkdir(parents=True, exist_ok=True)
    out_md.write_text("\n".join(lines) + "\n", encoding="utf-8")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run 0-token Truth Gate injected-cheat catch-rate benchmarks."
    )
    parser.add_argument("--bellhop-bin", help="Path to bellhop-ai executable.")
    parser.add_argument("--out-json", type=Path, help="Optional path to write JSON report.")
    parser.add_argument("--out-md", type=Path, help="Optional path to write Markdown report.")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Validate Wilson CI math without running cargo or bellhop-ai.",
    )
    args = parser.parse_args(argv)

    if args.dry_run:
        lo_5, hi_5 = wilson_ci_95(5, 5)
        lo_55, hi_55 = wilson_ci_95(55, 55)
        summary = {
            "dry_run": True,
            "wilson_95_5_of_5": [round(lo_5, 4), round(hi_5, 4)],
            "wilson_95_55_of_55": [round(lo_55, 4), round(hi_55, 4)],
        }
        print(json.dumps(summary, indent=2))
        return 0

    cmd = resolve_bellhop_cmd(args.bellhop_bin) + ["catch-rate", "--json"]
    proc = subprocess.run(cmd, capture_output=True, text=True, check=True)
    report = json.loads(proc.stdout)

    if args.out_json:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if args.out_md:
        write_markdown_report(args.out_md, report)

    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
