# Project Work Log (Human Digest)

> Built from real Git commits and verified receipts.

## v0.1 Pure-Rust Sidecar & Truth Gate (`verified_at: ed86fc8`)
- **Summary:** Implemented bellhop-core + bellhop-cli (bellhop-ai): init, Workspace Trust, Two-Tier verify gate, polyglot test normalizer, preflight, <2 KB handoff, check-claims, doctor, and selftest.
- **Verification:** Not run in this digest call
- **Commits:**
  - `ed86fc8 chore(core): remove old monolithic verify.rs and test_normalizer.rs after split`
  - `4054738 refactor(core): split verify and test_normalizer into small submodules and add OPEN_QUESTIONS.md`
  - `06b04e9 docs: keep GitHub repo named bellhop while reserving bellhop-ai for packages and CLI`
  - `538e61f feat(v0.1): add preflight, <2KB handoff, check-claims, digest, doctor, selftest, and README diagram`
  - `064799f feat(verify): implement Two-Tier Truth Gate, polyglot normalizer, and cheat regression suite`
  - `fff6bcc feat(core): scaffold bellhop-core + bellhop-cli with GitRunner, config, trust, and init`
  - `30fa79a docs: lock bellhop-ai Rust architecture, decisions, and staged blueprint`
- **Files Touched:**
  - `.bellhop.toml`
  - `.gitignore`
  - `Cargo.lock`
  - `Cargo.toml`
  - `README.md`
  - `crates/bellhop-cli/Cargo.toml`
  - `crates/bellhop-cli/src/main.rs`
  - `crates/bellhop-cli/tests/cli_smoke.rs`
  - `crates/bellhop-core/Cargo.toml`
  - `crates/bellhop-core/src/config.rs`
  - `crates/bellhop-core/src/doctor.rs`
  - `crates/bellhop-core/src/git.rs`
  - `crates/bellhop-core/src/handoff.rs`
  - `crates/bellhop-core/src/init.rs`
  - `crates/bellhop-core/src/lib.rs`
  - `crates/bellhop-core/src/preflight.rs`
  - `crates/bellhop-core/src/process.rs`
  - `crates/bellhop-core/src/test_normalizer/mod.rs`
  - `crates/bellhop-core/src/test_normalizer/parsers.rs`
  - `crates/bellhop-core/src/test_normalizer/runners.rs`
  - `crates/bellhop-core/src/trust.rs`
  - `crates/bellhop-core/src/unicode.rs`
  - `crates/bellhop-core/src/verify/checks.rs`
  - `crates/bellhop-core/src/verify/mod.rs`
  - `crates/bellhop-core/src/verify/output.rs`
  - `crates/bellhop-core/tests/verify_gate_regression.rs`
  - `docs/BLUEPRINT.md`
  - `docs/DECISIONS.md`
  - `docs/OPEN_QUESTIONS.md`
  - `docs/RESEARCH_SYNTHESIS.md`
  - `tests/test_kit.py`
- **Rejected Alternatives:**
  - Python-only core (VIRTUAL_ENV leakage)
  - git2/libgit2 C builds on Windows
