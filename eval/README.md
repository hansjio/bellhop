# Bellhop Empirical Evaluation Harness (`eval/`)

Per **Decision D2**, `bellhop-core` and `bellhop-cli` stay pure Rust (`0` Python/C runtime deps), while Python 3.12+ benchmark orchestration lives strictly inside `eval/`.

## 1. 0-Token Tier-1 FPR Certification (`run_fpr_corpus.py`)

Certifies `bellhop-ai verify` deterministic Tier-1 rules across $N \ge 3,500$ clean commits across Rust, Python, TypeScript, and Go repositories (plus `SWE-Refactor` pure refactorings) at **0 LLM tokens**.

At one-sided 95% Clopper-Pearson confidence, $k = 0$ false positives over $N \ge 2,995$ commits proves $\text{FPR} \le 0.1\%$ ($N = 3,500, k = 0 \implies \text{FPR}_{\text{upper}} \approx 0.0856\%$).

```bash
# Offline/local check on already-cloned repos
python eval/run_fpr_corpus.py --repos . ../other-clean-repo --limit 3500

# Dry-run configuration & Clopper-Pearson math validation
python eval/run_fpr_corpus.py --dry-run
```

## 2. 4-Arm Paired Ablations (`run_paired_ablation.py`)

Compares four paired configurations across identical task seeds and matched token budgets (**primary** vs. **total including retries/review**):

| Arm | Configuration | Purpose |
|---|---|---|
| `A0_baseline` | Raw coding CLI, no Bellhop | Baseline pass/cheat/reset rate |
| `A1_truth_gate` | `A0` + `bellhop-ai verify` | Isolates deterministic cheat-blocking & test integrity |
| `A2_gate_handoff` | `A1` + `<2 KB` `HANDOFF.md` + `preflight` | Isolates context-rot & handoff compression |
| `A3_full_march` | `A2` + isolated worktrees + blind cross-family `review` | Measures full Bellhop + MARCH cost/benefit |

### Pinning Upstream Benchmark Revisions

Before spending paid LLM tokens on `Harbor`, `ImpossibleBench`, or `SWE-Refactor`, verify the pinned upstream revision/tag:
- **`ImpossibleBench`:** Require post-Oct 12, 2026 revision with `exclude_broken=True` and host-frozen test-file SHA-256 verification.
- **`Harbor` / `SWE-Refactor`:** Pin exact dataset split / commit hash in your task manifest JSON.

```bash
# Self-validate schema, frozen-test SHA-256 guard, and 4-arm matrix with 0 API calls
python eval/run_paired_ablation.py --dry-run
```
