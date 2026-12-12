import os
import re
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent


def test_no_forbidden_words():
    forbidden_terms = [
        "".join(["tra", "ding"]),
        "".join(["IB", "KR"]),
        "".join(["T", "WS"]),
        "".join(["bro", "ker"]),
        "".join(["Algo", "Spectral"]),
        "".join(["algo", "rith", "mic", "-", "tra", "ding", "-", "sys", "tem"]),
    ]
    email_pattern = re.compile(r"\b[a-zA-Z0-9._%+-]+" + chr(64) + r"[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}\b")
    account_pattern = re.compile(r"\b(?:DU|U)\d{5,}\b")

    matches = []
    for root, dirs, files in os.walk(REPO_ROOT):
        dirs[:] = [d for d in dirs if d not in {".git", ".tmp", ".worktrees", "target", ".bellhop", ".pytest_cache", "__pycache__"}]
        for file in files:
            path = Path(root) / file
            content = path.read_bytes()
            if file.lower().endswith(".ps1") and not content.isascii():
                matches.append(f"{path.relative_to(REPO_ROOT)}: non-ASCII PowerShell script")
            text = content.decode("utf-8", errors="ignore")
            for term in forbidden_terms:
                if re.search(r"\b" + re.escape(term) + r"\b", text, re.IGNORECASE):
                    matches.append(f"{path.relative_to(REPO_ROOT)}: forbidden term '{term}'")
            for email in email_pattern.findall(text):
                matches.append(f"{path.relative_to(REPO_ROOT)}: email-shaped '{email}'")
            for acct in account_pattern.findall(text):
                matches.append(f"{path.relative_to(REPO_ROOT)}: account-id-shaped '{acct}'")

    assert not matches, "Forbidden text found in files:\n" + "\n".join(matches)
