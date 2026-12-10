# Accessibility Statement

## Commitment

Bellhop (`bellhop-ai`) is designed to be usable, predictable, and scriptable for all developers, including users relying on screen readers, keyboard-only workflows, high-contrast terminals, and non-TTY automation.

## Supported Environments & Accessibility Features

- **Plain-text & JSON output:** All core commands emit structured plain text and support `--json` for screen readers, scripts, and assistive tooling without requiring full-screen TUI rendering.
- **No mandatory color dependence:** Status outputs pair textual labels (`PASS`, `BLOCKED`, `WARNING`, `HEALTHY`) with formatting rather than relying on color alone, and respect standard terminal color settings (`NO_COLOR` / non-TTY streams).
- **Cross-platform terminals:** Tested across Windows (`windows-latest`), macOS (`macos-latest`), and Linux (`ubuntu-latest`) terminals.
- **Human-readable summaries:** Verification and review commands highlight concise `Human Review Focus` cues and explicit `Not checked` items to reduce cognitive overload.

## Known Limitations

- Some diagnostic tables and progress lines use ASCII/Unicode markers that may read verbosely in certain screen-reader configurations (`--json` provides a cleaner structured alternative).
- A native Desktop GUI is planned for a future milestone (`v1.0`/`v2.0`) and will target native platform accessibility APIs once implemented.

## Reporting Accessibility Barriers

If any command output, help text, or documentation creates an accessibility barrier, please [open a GitHub issue](https://github.com/hansjio/bellhop/issues/new/choose) describing your terminal/assistive setup and what failed to read or navigate cleanly.
