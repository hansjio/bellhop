# T00: short title (the outcome)

<!-- - Scope: <the line of the scope file this task serves> -->
<!-- - Worker: <write | search | manual | name> -->
- Web: no
- Allow: path/one.py; path/two.py; tests/test_new_thing.py
- Pytest: tests/test_new_thing.py tests/test_existing.py

<!-- The header lines above are read by start_task.ps1 and review_task.ps1.
     Scope: optional reference to the line in docs/SCOPE.md this task serves.
     Worker: optional worker name or kind (write, search, manual; defaults to first write worker).
     Web: yes runs web checks during review and prepares dependencies if configured.
     Allow: every file the worker may change, separated by ";" ("*" allowed).
     Pytest: test files the review gate runs (leave empty for docs-only tasks). -->

## Why
One or two sentences: what is wrong or missing today and who it affects. Give the evidence (file and line, log line, screenshot).

## Change
Numbered, exact steps. Name functions, signatures, setting keys and wording. Every design decision is made here, not by the worker.

## Do not
Things nearby that must stay as they are.

## Acceptance
1. Each line is something the reviewer can check with a test, a command or a screenshot.

## Checks to run
Exact commands (the Pytest line above plus anything else).
