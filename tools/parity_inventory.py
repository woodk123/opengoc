#!/usr/bin/env python3
"""Count parity-risk markers in a committed Rust source tree without a checkout copy.

The default commit is the public parity-audit baseline 53ced6f. All source bytes
are streamed from Git's object database; the script creates no files and does
not inspect untracked or modified working-tree files.
"""

from __future__ import annotations

import re
import subprocess
import sys

BASELINE = "53ced6f"
RULES = {
    "todo": r"\b(todo|fixme)\b|unimplemented!",
    "gap": r"\b(unported|placeholder|stub|partial)\b|not (yet )?(ported|modelled|implemented)",
    "approximation": r"\b(approx\w*|assum\w*|infer\w*|guess\w*|fallback|workaround|hard.?coded|temporar\w*)\b",
    "integer": r"\b(wrapping_|saturating_|checked_|overflowing_)\w+|\bas [iu](8|16|32|64)\b",
    "rng": r"\b(rng|rand|crt|random|seed)\b",
    "silence": r"_ => (\{\}|None|false|0|return)|unwrap_or_default\(",
    "toggle": r"fix_[a-z]+\d+|original_bugs|keep_bug",
    "tests": r"#\[test\]",
    "ignore": r"#\[ignore",
    "skip": r"skipped:|skip.*missing",
    "macro": r"(?:todo|unimplemented)!\s*\(",
}


def git(*args: str, data: bytes | None = None) -> bytes:
    return subprocess.run(
        ["git", *args], input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        check=True,
    ).stdout


def main() -> int:
    rev = sys.argv[1] if len(sys.argv) > 1 else BASELINE
    # Git's --format keeps paths as bytes and separates records by newline; Rust
    # source paths in this repository contain no tabs or newlines.
    tree = git("ls-tree", "-r", "--full-tree", "--format=%(objectname)%x09%(path)", rev)
    entries = [line.split(b"\t", 1) for line in tree.splitlines()]
    rust = [(oid, path.decode("utf-8", "replace")) for oid, path in entries
            if path.endswith(b".rs")]
    payload = b"".join(oid + b"\n" for oid, _ in rust)
    batch = git("cat-file", "--batch", data=payload)
    pos = 0
    counts = {name: [0, 0] for name in RULES}
    for _, path in rust:
        end = batch.index(b"\n", pos)
        header = batch[pos:end].split()
        size = int(header[2])
        source = batch[end + 1:end + 1 + size].decode("utf-8", "replace")
        pos = end + 1 + size + 1
        lines = source.splitlines()
        for name, expression in RULES.items():
            rx = re.compile(expression, re.I)
            hits = sum(bool(rx.search(line)) for line in lines)
            counts[name][0] += hits
            counts[name][1] += bool(hits)

    md = sum(1 for _, path in entries if path.startswith(b"docs/") and path.endswith(b".md"))
    print(f"Revision: {rev}")
    print(f"Tracked files: {len(entries)}; Rust files scanned: {len(rust)}; docs/*.md files: {md}")
    print("Rule                matching lines   Rust files")
    for name, (lines, files) in counts.items():
        print(f"{name:20} {lines:>14} {files:>12}")
    print("\nThese are candidate markers for human review, not confirmed defects or parity failures.")
    print("Scope is committed Rust text at the selected revision; assets, runtime data, and working-tree edits are excluded.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
