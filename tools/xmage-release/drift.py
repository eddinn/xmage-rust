#!/usr/bin/env python3
"""Compares the Java classes this client writes with an XMage release.

XMage servers deserialize what the client sends. A class whose serialVersionUID, stream flags,
parent or fields changed in a release makes the server reject the request, and an enum
constant the client sends must still exist. This script asks the client for what it writes
(`xmage-rust protocol-schema`), reads the same classes from a release's server jars with
Schema.java, and reports every difference. It exits 1 when anything differs.

    python3 tools/xmage-release/drift.py --release-dir /path/to/xmage
    python3 tools/xmage-release/drift.py --zip https://github.com/.../mage-full_....zip

It needs a JDK (javac and java, version 8 or later) on PATH or in JAVA_HOME. Downloaded
release archives are kept in ~/.cache/xmage-rust/releases.
"""
import argparse
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
USER_AGENT = "xmage-rust-release-check"


def parse(text):
    """Reads protocol-schema lines into {class: {head, fields, sends, constants, status}}."""
    classes, current = {}, None
    for line in text.splitlines():
        kind, _, rest = line.partition(" ")
        if kind == "class":
            name, uid, flags, parent = rest.split(" ")
            current = classes[name] = {
                "head": (uid, flags, parent), "fields": [], "sends": [], "constants": [],
                "status": "present", "partial": False,
            }
        elif kind in ("missing", "unserializable"):
            classes[rest] = {"status": kind}
            current = None
        elif current is not None and kind == "partial":
            current["partial"] = True
        elif current is not None and kind in ("field", "sends", "constant"):
            current["fields" if kind == "field" else kind + ("" if kind == "sends" else "s")].append(rest)
    return classes


def compare(expected, actual):
    problems = []
    for name, want in expected.items():
        have = actual.get(name, {"status": "missing"})
        if have["status"] != "present":
            problems.append(f"{name}: {have['status']} in the release")
            continue
        for label, mine, theirs in zip(("serialVersionUID", "flags", "parent"), want["head"], have["head"]):
            if mine != theirs:
                problems.append(f"{name}: {label} {mine} in the client, {theirs} in the release")
        # Java matches fields by name, so order doesn't matter. A class the client writes in
        # part may gain fields; any other new field is a setting the client doesn't send yet.
        removed = [field for field in want["fields"] if field not in have["fields"]]
        added = [] if want["partial"] else [f for f in have["fields"] if f not in want["fields"]]
        if removed:
            problems.append(f"{name}: the release lacks or retyped {', '.join(removed)}")
        if added:
            problems.append(f"{name}: the release adds {', '.join(added)}")
        gone = [constant for constant in want["sends"] if constant not in have["constants"]]
        if gone:
            problems.append(f"{name}: the release has no {', '.join(gone)}")
    return problems


def find_tool(name):
    home = os.environ.get("JAVA_HOME")
    if home and (pathlib.Path(home) / "bin" / name).exists():
        return str(pathlib.Path(home) / "bin" / name)
    found = shutil.which(name)
    if not found:
        sys.exit(f"drift: {name} not found; install a JDK or set JAVA_HOME")
    return found


def server_jars(root):
    """The jar directory of an XMage server: the one holding mage-common."""
    # Installs often link lib to a shared copy, so links are followed.
    for directory, _, files in sorted(os.walk(root, followlinks=True)):
        folder = pathlib.Path(directory)
        if folder.name == "lib" and any(name.startswith("mage-common-") for name in files):
            return sorted(folder.glob("*.jar"))
    sys.exit(f"drift: no XMage server lib directory under {root}")


def unpack_release(source, workspace):
    """Downloads a release archive if needed and unpacks only the server's jars."""
    if urllib.parse.urlparse(source).scheme in ("http", "https"):
        cache = pathlib.Path(os.environ.get("XDG_CACHE_HOME", pathlib.Path.home() / ".cache"))
        cache = cache / "xmage-rust" / "releases"
        cache.mkdir(parents=True, exist_ok=True)
        archive = cache / pathlib.PurePosixPath(urllib.parse.urlparse(source).path).name
        if not archive.exists():
            print(f"Downloading {source}", file=sys.stderr)
            request = urllib.request.Request(source, headers={"User-Agent": USER_AGENT})
            partial = archive.with_suffix(".part")
            with urllib.request.urlopen(request, timeout=120) as response, open(partial, "wb") as out:
                shutil.copyfileobj(response, out, 1 << 20)
            partial.rename(archive)
    else:
        archive = pathlib.Path(source)
    target = workspace / "release"
    with zipfile.ZipFile(archive) as release:
        members = [
            member for member in release.namelist()
            if "/mage-server/lib/" in "/" + member and member.endswith(".jar")
        ]
        if not members:
            sys.exit(f"drift: {archive} has no mage-server/lib jars")
        release.extractall(target, members)
    return target


def release_schema(jars, names, workspace):
    classes = workspace / "classes"
    classes.mkdir()
    subprocess.run(
        [find_tool("javac"), "-d", str(classes), str(HERE / "Schema.java")], check=True
    )
    path = os.pathsep.join([str(classes)] + [str(jar) for jar in jars])
    # XMage's logging writes mageserver.log in the working directory, so Java runs in the
    # temporary workspace.
    result = subprocess.run(
        [find_tool("java"), "-cp", path, "Schema"],
        input="\n".join(names) + "\n", capture_output=True, text=True, check=True,
        cwd=workspace,
    )
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--release-dir", type=pathlib.Path, help="an unpacked XMage release or server")
    source.add_argument("--zip", help="a mage-full release archive: a path or an https URL")
    parser.add_argument("--client", default="target/release/xmage-rust", help="the xmage-rust binary")
    args = parser.parse_args()

    expected = parse(
        subprocess.run([args.client, "protocol-schema"], capture_output=True, text=True, check=True).stdout
    )
    with tempfile.TemporaryDirectory() as directory:
        workspace = pathlib.Path(directory)
        root = args.release_dir if args.release_dir else unpack_release(args.zip, workspace)
        actual = parse(release_schema(server_jars(root), list(expected), workspace))
    problems = compare(expected, actual)
    sent = sum(len(entry["sends"]) for entry in expected.values())
    if problems:
        print(f"{len(problems)} differences between the client and the release:")
        for problem in problems:
            print(f"  {problem}")
        return 1
    print(f"No differences: {len(expected)} classes and {sent} enum constants match the release.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
