#!/usr/bin/env python3
"""Checks that a staged change is one the release watch makes, before it is committed and pushed.

    git apply --index change.patch && python3 tools/xmage-release/allowed.py

The release watch builds its change in a job that runs XMage's downloaded Java code without
any token; the job that pushes runs this on the change first. Allowed:

- anything under data/ and the watch's record tools/xmage-release/known.json;
- a new release note docs/releases/v<version>.md;
- in src/client.rs, Cargo.toml, Cargo.lock, README.md and docs/guide.md, lines whose only
  difference is a version (each removed line paired with an added one that reads the same once
  the numbers are set aside).

Anything else, or a file deleted, renamed or of another mode, exits 1 and names it.
"""
import re
import subprocess
import sys

FREE = re.compile(r"(data/.+|tools/xmage-release/known\.json)")
NOTE = re.compile(r"docs/releases/v[0-9][0-9A-Za-z.-]*\.md")
VERSION_ONLY = {"src/client.rs", "Cargo.toml", "Cargo.lock", "README.md", "docs/guide.md"}
# A version or tag: starts with a digit (1.4.63-V2, 0.1.14-beta) or names XMage's tag.
NUMBER = re.compile(r"(xmage_)?[0-9][0-9A-Za-z._-]*")


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def same_but_numbers(old, new):
    return NUMBER.sub("#", old) == NUMBER.sub("#", new)


def version_only(path):
    removed, added = [], []
    for line in git("diff", "--cached", "-U0", "--", path).splitlines():
        if line.startswith(("---", "+++")):
            continue
        if line.startswith("-"):
            removed.append(line[1:])
        elif line.startswith("+"):
            added.append(line[1:])
    return len(removed) == len(added) and all(map(same_but_numbers, removed, added))


def main():
    problems = []
    for entry in git("diff", "--cached", "--name-status", "--no-renames").splitlines():
        status, path = entry.split("\t", 1)
        if FREE.fullmatch(path) and status in ("A", "M"):
            continue
        if NOTE.fullmatch(path) and status == "A":
            continue
        if path in VERSION_ONLY and status == "M" and version_only(path):
            continue
        problems.append(f"{status} {path}")
    if problems:
        print("The change holds more than the release watch makes:")
        print("\n".join(f"  {problem}" for problem in problems))
        return 1
    print("The change is one the release watch makes.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
