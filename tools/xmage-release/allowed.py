#!/usr/bin/env python3
"""Checks that a staged change is one the release watch makes, before it is committed and pushed.

    git apply --index change.patch && python3 tools/xmage-release/allowed.py

The release watch builds its change in a job that runs XMage's downloaded Java code without
any token; the job that pushes runs this on the change first. Allowed, each as a plain file
(mode 100644: no link, no executable):

- anything under data/ and the watch's record tools/xmage-release/known.json;
- a new release note docs/releases/v<version>.md;
- src/client.rs with only its `pub const VERSION` line set to another XMage version;
- Cargo.toml with only the package's version set to another client version, and Cargo.lock with
  only the version under `name = "xmage-rust"` set to the same one: no other crate's version or
  checksum;
- in README.md and docs/guide.md, lines whose only difference is a version (each removed line
  paired with an added one that reads the same once the versions are set aside).

Anything else exits 1 and names it. `python3 allowed.py --self-test` checks the rules.
"""
import re
import subprocess
import sys

FREE = re.compile(r"(data/.+|tools/xmage-release/known\.json)")
NOTE = re.compile(r"docs/releases/v[0-9][0-9A-Za-z.-]*\.md")
DOCS = {"README.md", "docs/guide.md"}
# A client or XMage version: 0.1.14-beta, 1.4.63-V2.
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.]+)?"
# Versions in the docs' lines, and XMage's tag (xmage_1.4.63V2).
NUMBER = re.compile(r"(xmage_)?[0-9][0-9A-Za-z._-]*")
PLAIN = "100644"


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


def same_but_numbers(old, new):
    return NUMBER.sub("#", old) == NUMBER.sub("#", new)


def docs_versions_only(path):
    removed, added = [], []
    for line in git("diff", "--cached", "-U0", "--", path).splitlines():
        if line.startswith(("---", "+++")):
            continue
        if line.startswith("-"):
            removed.append(line[1:])
        elif line.startswith("+"):
            added.append(line[1:])
    return len(removed) == len(added) and all(map(same_but_numbers, removed, added))


def one_version_set(old, new, pattern):
    """Whether `new` is `old` with the one line `pattern` finds (its version as group 1) set
    to another version, and nothing else changed."""
    found = list(re.finditer(pattern, old, re.M))
    if len(found) != 1:
        return False
    line = found[0]
    start, end = line.span(1)
    prefix, suffix = old[:start], old[end:]
    if not (new.startswith(prefix) and new.endswith(suffix)):
        return False
    version = new[len(prefix) : len(new) - len(suffix)]
    return re.fullmatch(VERSION, version) is not None


CLIENT_RS = r'^pub const VERSION: &str = "([^"\n]+)";$'
# The package's own version: the first `version =` line, in [package] at the top.
CARGO_TOML = r'\A\[package\]\n(?:(?!\[)[^\n]*\n)*?version = "([^"\n]+)"$'
CARGO_LOCK = r'^name = "xmage-rust"\nversion = "([^"\n]+)"$'
RULES = {"src/client.rs": CLIENT_RS, "Cargo.toml": CARGO_TOML, "Cargo.lock": CARGO_LOCK}


def staged_versions_only(path):
    return one_version_set(git("show", f"HEAD:{path}"), git("show", f":{path}"), RULES[path])


def package_version(text):
    found = re.search(CARGO_TOML, text, re.M)
    return found.group(1) if found else None


def problems():
    found = []
    for entry in git("diff", "--cached", "--raw", "--no-renames").splitlines():
        info, path = entry.split("\t", 1)
        old_mode, new_mode, _, _, status = info.lstrip(":").split()
        if status not in ("A", "M") or new_mode != PLAIN or old_mode not in (PLAIN, "000000"):
            found.append(f"{status} {path} (mode {old_mode} to {new_mode})")
        elif FREE.fullmatch(path):
            continue
        elif NOTE.fullmatch(path) and status == "A":
            continue
        elif path in RULES and status == "M" and staged_versions_only(path):
            continue
        elif path in DOCS and status == "M" and docs_versions_only(path):
            continue
        else:
            found.append(f"{status} {path}")
    # Cargo.toml and Cargo.lock move together, to the same version.
    staged = git("diff", "--cached", "--name-only", "--no-renames").split()
    if ("Cargo.toml" in staged) != ("Cargo.lock" in staged):
        found.append("Cargo.toml and Cargo.lock must change together")
    elif "Cargo.toml" in staged:
        lock = re.search(CARGO_LOCK, git("show", ":Cargo.lock"), re.M)
        if not lock or lock.group(1) != package_version(git("show", ":Cargo.toml")):
            found.append("Cargo.lock names another version than Cargo.toml")
    return found


def self_test():
    toml = '[package]\nname = "xmage-rust"\nversion = "0.1.18-beta"\nedition = "2024"\n\n' \
        '[dependencies]\nfoo = { version = "1.2.3" }\n'
    lock = 'name = "ureq"\nversion = "3.1.0"\nchecksum = "1abc"\n\n' \
        'name = "xmage-rust"\nversion = "0.1.18-beta"\n'
    rs = 'pub const VERSION: &str = "1.4.63-V2";\nconst WAIT: u64 = 30;\n'
    cases = [
        (toml, toml.replace("0.1.18-beta", "0.1.19-beta"), CARGO_TOML, True),
        (toml, toml.replace('"1.2.3"', '"1.2.4"'), CARGO_TOML, False),
        (toml, toml.replace("0.1.18-beta", '0.1.19-beta"\nbuild = "x.rs'), CARGO_TOML, False),
        (lock, lock.replace("0.1.18-beta", "0.1.19-beta"), CARGO_LOCK, True),
        (lock, lock.replace('"3.1.0"', '"3.0.0"'), CARGO_LOCK, False),
        (lock, lock.replace('"1abc"', '"1fff"').replace("0.1.18-beta", "0.1.19-beta"),
         CARGO_LOCK, False),
        (rs, rs.replace("1.4.63-V2", "1.4.64-V1"), CLIENT_RS, True),
        (rs, rs.replace("30", "1"), CLIENT_RS, False),
        (rs, rs.replace("1.4.63-V2", "1.4.64"), CLIENT_RS, True),
        (rs, rs.replace("1.4.63-V2", 'x"; evil(); //'), CLIENT_RS, False),
    ]
    failed = [n for n, (old, new, rule, ok) in enumerate(cases) if one_version_set(old, new, rule) != ok]
    print("self-test:", "failed cases " + str(failed) if failed else "all passed")
    return 1 if failed else 0


def main():
    if sys.argv[1:] == ["--self-test"]:
        return self_test()
    found = problems()
    if found:
        print("The change holds more than the release watch makes:")
        print("\n".join(f"  {problem}" for problem in found))
        return 1
    print("The change is one the release watch makes.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
