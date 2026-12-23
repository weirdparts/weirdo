#!/usr/bin/env python3
"""Report relative Markdown links that point at files missing from the repository.

Checks README.md, CONTRIBUTING.md, boards/, examples/, runtimes/,
crates/*/README.md, docs/internal/ and docs/reference/. External URLs and
pure anchors are skipped; links inside code spans and fenced code blocks are ignored.
"""

import re
import sys
from pathlib import Path
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {"target", "node_modules", ".weirdo", ".git", "dist"}

INLINE = re.compile(r"!?\[(?:[^\[\]]|\[[^\]]*\])*\]\(\s*(<[^>]*>|[^)\s]+)(?:\s+\"[^\"]*\")?\s*\)")
REFERENCE = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*(<[^>]*>|\S+)")
HTML = re.compile(r"""<(?:a|img)\b[^>]*?\b(?:href|src)=["']([^"']+)["']""", re.IGNORECASE)
CODE_SPAN = re.compile(r"(`+).*?\1")
FENCE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")


def markdown_files():
    files = [ROOT / "README.md", ROOT / "CONTRIBUTING.md"]
    files += sorted(ROOT.glob("crates/*/README.md"))
    for top in ("boards", "examples", "runtimes", "docs/internal", "docs/reference"):
        for path in sorted((ROOT / top).rglob("*.md")):
            if not SKIP_DIRS.intersection(path.relative_to(ROOT).parts):
                files.append(path)
    return [f for f in files if f.is_file()]


def links(text):
    fence = None
    for number, line in enumerate(text.splitlines(), 1):
        match = FENCE.match(line)
        if match:
            marker = match.group(1)
            if fence is None:
                fence = marker
            elif marker[0] == fence[0] and len(marker) >= len(fence):
                fence = None
            continue
        if fence is not None:
            continue
        line = CODE_SPAN.sub("", line)
        for pattern in (INLINE, REFERENCE, HTML):
            for found in pattern.finditer(line):
                yield number, found.group(1).strip("<>")


def is_external(target):
    return re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target) is not None or target.startswith("//")


def main():
    problems = []
    for path in markdown_files():
        for number, target in links(path.read_text(encoding="utf-8")):
            if not target or target.startswith("#") or is_external(target):
                continue
            file_part = unquote(target.split("#", 1)[0].split("?", 1)[0])
            if not file_part:
                continue
            base = ROOT if file_part.startswith("/") else path.parent
            resolved = (base / file_part.lstrip("/")).resolve()
            if not resolved.exists():
                problems.append(f"{path.relative_to(ROOT)}:{number}: {target}")
    for problem in problems:
        print(problem)
    if problems:
        print(f"{len(problems)} broken relative link(s)", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
