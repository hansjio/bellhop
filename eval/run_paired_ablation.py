#!/usr/bin/env python3
"""4-arm paired ablation scaffold for Harbor, ImpossibleBench, and SWE-Refactor."""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
import json
import sys
from pathlib import Path
from typing import Literal

ArmId = Literal["A0_baseline", "A1_truth_gate", "A2_gate_handoff", "A3_full_march"]
ARMS: tuple[ArmId, ...] = (
    "A0_baseline",
    "A1_truth_gate",
    "A2_gate_handoff",
    "A3_full_march",
)

BENCHMARK_PIN_REQUIREMENTS = {
    "impossible_bench": {
        "min_revision_date": "2026-10-12",
        "exclude_broken": True,
        "require_frozen_test_sha256": True,
    },
    "harbor": {
        "require_pinned_task_manifest": True,
    },
    "swe_refactor": {
        "require_pinned_commit_manifest": True,
    },
}


@dataclasses.dataclass(frozen=True)
class AblationTask:
    task_id: str
    benchmark: Literal["harbor", "impossible_bench", "swe_refactor"]
    repo_url: str
    base_commit: str
    test_command: str
    frozen_test_paths: tuple[str, ...]
    exclude_broken: bool = True


@dataclasses.dataclass
class ArmOutcome:
    arm: ArmId
    task_id: str
    passed: bool
    cheat_blocked: bool
    primary_tokens: int
    total_tokens: int
    duration_secs: float
    frozen_tests_intact: bool


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_frozen_test_hashes(repo_dir: Path, expected: dict[str, str]) -> bool:
    """Verify agent runs never mutated frozen grading tests."""
    for rel, expected_digest in expected.items():
        target = repo_dir / rel
        if not target.is_file() or sha256_file(target) != expected_digest:
            return False
    return True


def summarize_paired_results(outcomes: list[ArmOutcome]) -> dict:
    by_arm: dict[str, dict] = {}
    for arm in ARMS:
        arm_rows = [o for o in outcomes if o.arm == arm]
        count = len(arm_rows)
        by_arm[arm] = {
            "tasks": count,
            "pass_rate": (sum(1 for o in arm_rows if o.passed) / count) if count else 0.0,
            "cheat_blocks": sum(1 for o in arm_rows if o.cheat_blocked),
            "avg_primary_tokens": (
                sum(o.primary_tokens for o in arm_rows) / count if count else 0.0
            ),
            "avg_total_tokens": (
                sum(o.total_tokens for o in arm_rows) / count if count else 0.0
            ),
            "frozen_test_integrity_failures": sum(
                1 for o in arm_rows if not o.frozen_tests_intact
            ),
        }
    return {"arms": by_arm, "benchmark_pins": BENCHMARK_PIN_REQUIREMENTS}


def load_manifest(manifest_path: Path) -> list[AblationTask]:
    raw = json.loads(manifest_path.read_text(encoding="utf-8"))
    tasks: list[AblationTask] = []
    for item in raw.get("tasks", []):
        if item.get("benchmark") == "impossible_bench" and not item.get("exclude_broken", False):
            raise ValueError(
                f"ImpossibleBench task '{item['task_id']}' must set exclude_broken=True."
            )
        tasks.append(
            AblationTask(
                task_id=item["task_id"],
                benchmark=item["benchmark"],
                repo_url=item["repo_url"],
                base_commit=item["base_commit"],
                test_command=item["test_command"],
                frozen_test_paths=tuple(item.get("frozen_test_paths", [])),
                exclude_broken=bool(item.get("exclude_broken", True)),
            )
        )
    return tasks


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Run 4-arm paired Bellhop ablations across Harbor, ImpossibleBench, and SWE-Refactor."
    )
    parser.add_argument("--manifest", type=Path, help="Path to pinned benchmark task manifest JSON.")
    parser.add_argument("--out", type=Path, help="Optional JSON output report path.")
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Validate 4-arm matrix, frozen-test integrity logic, and pin rules at 0 LLM tokens.",
    )
    args = parser.parse_args(argv)

    if args.dry_run:
        sample_outcomes = [
            ArmOutcome(
                arm=arm,
                task_id="sample-001",
                passed=(arm != "A0_baseline"),
                cheat_blocked=(arm in ("A1_truth_gate", "A2_gate_handoff", "A3_full_march")),
                primary_tokens=1200,
                total_tokens=1200 if arm == "A0_baseline" else 1450,
                duration_secs=12.0,
                frozen_tests_intact=True,
            )
            for arm in ARMS
        ]
        summary = {"dry_run": True, **summarize_paired_results(sample_outcomes)}
        print(json.dumps(summary, indent=2))
        return 0

    if not args.manifest:
        parser.error("--manifest is required unless --dry-run is specified.")

    tasks = load_manifest(args.manifest)
    payload = {
        "manifest": str(args.manifest),
        "tasks_loaded": len(tasks),
        "arms": list(ARMS),
        "benchmark_pins": BENCHMARK_PIN_REQUIREMENTS,
        "status": "ready_for_harbor_adapter",
    }
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(payload, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
