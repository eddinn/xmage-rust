#!/usr/bin/env python3
"""Updates the client for a new XMage release, for the daily release watch to test and release.

    python3 tools/xmage-release/update.py --tag xmage_1.4.64V1 --zip URL --launcher BUILD

In order, stopping at the first problem (exit 1):

1. drift.py: the classes the client writes must match the release's (else code changes are
   needed, which a person makes).
2. The XMage version the client speaks (`VERSION` in src/client.rs) from the tag, and
   tools/xmage-release/known.json.
3. The data built from the release: data/xmage-sets.tsv (DumpXmageSets.java on its jars), the
   stock picture tables (extract.py at the release's commit), data/xmage-boosters.tsv.gz
   (boosters XMage makes, tools/xmage-boosters) and data/xmage-ratings.tsv.gz (the card
   viewer's draft ratings, tools/xmage-ratings), the stock rules and the custom sets
   (tools/xmage-cards).
4. When the client changed (a new XMage version or new data): the client's own version one
   step up (0.1.0-beta to 0.1.1-beta), the XMage version in the README, and release notes in
   docs/releases/.

It changes files only; the workflow tests them, commits, tags and pushes. It needs a JDK (17 or
later, for tools/xmage-cards), the built client (target/release/xmage-rust) and network access
to GitHub. Under Forgejo or GitHub Actions it sets the step outputs `release` (true or false),
`version` and `summary`.
"""
import argparse
import datetime
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
sys.dont_write_bytecode = True  # no __pycache__ in the tree, which would count as a change
import drift  # noqa: E402  (the release's jars, the JDK)


def run(*args, **kwargs):
    return subprocess.run([str(a) for a in args], check=True, **kwargs)


def client_version(tag):
    """xmage_1.4.64V1 -> 1.4.64-V1, as the client sends it."""
    match = re.fullmatch(r"xmage_(\d+\.\d+\.\d+)(V\d+)", tag)
    if not match:
        sys.exit(f"update: can't read an XMage version from the tag {tag}")
    return f"{match.group(1)}-{match.group(2)}"


def tag_commit(tag):
    """The commit an XMage release tag names (annotated tags followed)."""
    lines = subprocess.run(
        ["git", "ls-remote", "https://github.com/magefree/mage", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"],
        check=True, capture_output=True, text=True).stdout.split("\n")
    refs = dict(reversed(line.split("\t")) for line in lines if line)
    commit = refs.get(f"refs/tags/{tag}^{{}}") or refs.get(f"refs/tags/{tag}")
    if not commit:
        sys.exit(f"update: magefree/mage has no tag {tag}")
    return commit


def next_version(version):
    """0.1.0-beta -> 0.1.1-beta: the patch number up, the suffix kept."""
    numbers, dash, suffix = version.partition("-")
    major, minor, patch = (int(part) for part in numbers.split("."))
    return f"{major}.{minor}.{patch + 1}{dash}{suffix}"


def replace(path, old, new, count=1):
    text = path.read_text(encoding="utf-8")
    if text.count(old) < count:
        sys.exit(f"update: {path} lacks {old!r}")
    path.write_text(text.replace(old, new), encoding="utf-8")


def regenerate_data(jars, commit, workspace):
    """data/xmage-sets.tsv, the stock picture tables, the Open Booster boosters and the draft
    ratings, rules and custom cards, from the release."""
    classes = workspace / "sets"
    classes.mkdir()
    path = os.pathsep.join(str(jar) for jar in jars)
    tools = ROOT / "tools" / "picture-links"
    run(drift.find_tool("javac"), "-cp", path, "-d", classes, tools / "DumpXmageSets.java")
    raw = workspace / "xmage-sets-raw.tsv"
    # XMage writes its log in the working directory, so Java runs in the workspace.
    run(drift.find_tool("java"), "-cp", os.pathsep.join([str(classes), path]), "DumpXmageSets", raw,
        cwd=workspace, stdout=subprocess.DEVNULL)
    data = ROOT / "data"
    run(sys.executable, tools / "extract.py", commit, data / "xmage-picture-links.tsv",
        data / "xmage-grabbag-links.tsv", raw, data / "xmage-sets.tsv")
    # The card selector's Open Booster deals boosters XMage itself made; XMage builds its card
    # database in the folder it runs in first (about half a minute).
    boosters = ROOT / "tools" / "xmage-boosters"
    run(drift.find_tool("javac"), "-cp", path, "-d", classes, boosters / "DumpXmageBoosters.java")
    raw_boosters = workspace / "xmage-boosters-raw.tsv"
    run(drift.find_tool("java"), "-cp", os.pathsep.join([str(classes), path]), "DumpXmageBoosters", "150",
        raw_boosters, cwd=workspace, stdout=subprocess.DEVNULL)
    run(sys.executable, boosters / "pack.py", raw_boosters, data / "xmage-boosters.tsv.gz", commit)
    # The card viewer's draft rating under each card, as stock's RateCard gives it.
    ratings = ROOT / "tools" / "xmage-ratings"
    run(drift.find_tool("javac"), "-cp", path, "-d", classes, ratings / "DumpXmageRatings.java")
    raw_ratings = workspace / "xmage-ratings-raw.tsv"
    run(drift.find_tool("java"), "-cp", os.pathsep.join([str(classes), path]), "DumpXmageRatings",
        raw_ratings, cwd=workspace, stdout=subprocess.DEVNULL)
    run(sys.executable, ratings / "pack.py", raw_ratings, data / "xmage-ratings.tsv.gz", commit)
    cards = ROOT / "tools" / "xmage-cards"
    run(drift.find_tool("javac"), "-cp", path, "-d", classes, cards / "DumpXmageCards.java")
    raw_cards = workspace / "xmage-cards.jsonl"
    run(drift.find_tool("java"), "-Xmx3g", "-cp", os.pathsep.join([str(classes), path]),
        "DumpXmageCards", raw_cards, cwd=workspace, stdout=subprocess.DEVNULL)
    run(sys.executable, cards / "pack.py", raw_cards)


def unpack_with_plugins(source, workspace):
    """The release's server jars and plugin jars, from its archive (fetched once, as drift.py)."""
    import urllib.parse
    import zipfile
    archive = pathlib.Path(source)
    if urllib.parse.urlparse(source).scheme in ("http", "https"):
        cache = pathlib.Path(os.environ.get("XDG_CACHE_HOME", pathlib.Path.home() / ".cache"))
        archive = cache / "xmage-rust" / "releases" / pathlib.PurePosixPath(urllib.parse.urlparse(source).path).name
        if not archive.exists():
            drift.unpack_release(source, workspace / "fetch")
    target = workspace / "release"
    with zipfile.ZipFile(archive) as release:
        members = [m for m in release.namelist()
                   if ("/mage-server/lib/" in "/" + m or "/mage-server/plugins/" in "/" + m) and m.endswith(".jar")]
        release.extractall(target, members)
    return target


def changed_files():
    status = subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, check=True,
                            capture_output=True, text=True).stdout
    return [line[3:] for line in status.splitlines()]


def notes(version, xmage, summary):
    base = f"https://github.com/eddinn/xmage-rust/releases/download/v{version}/"
    files = [
        ("Windows (x86-64)", f"xmage-rust-{version}-windows-x86_64.zip",
         "Unzip, open `xmage-rust.exe`. Windows may warn about an unknown publisher: the build isn't signed."),
        ("macOS (Apple silicon and Intel)", f"xmage-rust-{version}-macos-universal.zip",
         "Unzip and move **XMage Rust** to Applications. It isn't signed or notarized, so macOS blocks it the first time: "
         "try to open it, then go to **System Settings** → **Privacy & Security**, click **Open Anyway** and confirm with "
         "**Open** ([Apple's steps](https://support.apple.com/en-us/102445)). Control-click and **Open** works only on "
         "macOS 14 and earlier."),
        ("Linux (x86-64)", f"xmage-rust-{version}-linux-x86_64.tar.gz",
         "Unpack and run `xmage-rust`; the [guide](https://github.com/eddinn/xmage-rust/blob/main/docs/guide.md#install) shows how to add it to the menu."),
    ]
    rows = "\n".join(f"| {system} | [{name}]({base}{name}) | {how} |" for system, name, how in files)
    return f"""XMage Rust {version}: {summary}, made and released automatically once the client's tests passed on Windows, macOS and Linux.

XMage servers accept only clients of their own version, so this release is needed to play on servers running **XMage {xmage}**; servers still on an older XMage need the release before it.

## Downloads

Click a file to download it; they are also under **Assets** at the bottom of this page.

| System | File | Open it |
| --- | --- | --- |
{rows}

Report what doesn't work under [Issues](https://github.com/eddinn/xmage-rust/issues).
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tag", required=True, help="the XMage release tag, such as xmage_1.4.64V1")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--zip", help="the release's mage-full archive (URL or path)")
    source.add_argument("--release-dir", help="an unpacked XMage release or server instead")
    parser.add_argument("--launcher", required=True, help="the launcher's build name")
    parser.add_argument("--client", default=str(ROOT / "target/release/xmage-rust"))
    args = parser.parse_args()

    known_path = HERE / "known.json"
    known = json.loads(known_path.read_text(encoding="utf-8"))
    client_rs = ROOT / "src" / "client.rs"
    old_xmage = re.search(r'pub const VERSION: &str = "([^"]+)";', client_rs.read_text()).group(1)
    xmage = client_version(args.tag)
    commit = tag_commit(args.tag)
    print(f"XMage {xmage} ({args.tag}, {commit[:12]}), launcher build {args.launcher}; the client speaks {old_xmage}")

    # The launcher (which public servers follow) can be ahead of GitHub's releases; then the
    # version such servers expect isn't known from a tag, and a person looks.
    launcher_numbers = re.match(r"(\d+\.\d+\.\d+)", args.launcher)
    if launcher_numbers and launcher_numbers.group(1) != xmage.split("-")[0]:
        print(f"The launcher's build {args.launcher} isn't the latest release {args.tag}: "
              "public servers may run a version without a release yet.")
        return 1

    # 1. The protocol: anything else is a person's work.
    where = ["--zip", args.zip] if args.zip else ["--release-dir", args.release_dir]
    drifted = subprocess.run([sys.executable, HERE / "drift.py", *where, "--client", args.client])
    if drifted.returncode != 0:
        print("The release changed classes the client writes: the client needs code changes before it can "
              "speak this release (tools/xmage-release/drift.py's report above).")
        return 1

    # 2. The version the client speaks, and what the watch knows.
    if xmage != old_xmage:
        replace(client_rs, f'pub const VERSION: &str = "{old_xmage}";', f'pub const VERSION: &str = "{xmage}";')
    known_path.write_text(json.dumps({"tag": args.tag, "launcher": args.launcher}, indent=2) + "\n", encoding="utf-8")

    # 3. The data built from the release.
    with tempfile.TemporaryDirectory() as directory:
        workspace = pathlib.Path(directory)
        root = unpack_with_plugins(args.zip, workspace) if args.zip else pathlib.Path(args.release_dir)
        lib = drift.server_jars(root)
        # The Standard format's sets live in the deck plugins, beside the server's lib.
        jars = lib + sorted(lib[0].parent.parent.glob("plugins/*.jar"))
        regenerate_data(jars, commit, workspace)

    # 4. A release when the client itself changed.
    client_changed = [path for path in changed_files() if path != "tools/xmage-release/known.json"]
    release = bool(client_changed)
    cargo = ROOT / "Cargo.toml"
    version = re.search(r'^version = "([^"]+)"', cargo.read_text(), re.M).group(1)
    summary = f"XMage {xmage}" if xmage != old_xmage else f"XMage {xmage}'s data ({args.launcher})"
    if release:
        new = next_version(version)
        replace(cargo, f'version = "{version}"', f'version = "{new}"')
        replace(ROOT / "Cargo.lock", f'name = "xmage-rust"\nversion = "{version}"',
                f'name = "xmage-rust"\nversion = "{new}"')
        readme = ROOT / "README.md"
        replace(readme, f"**{version}**", f"**{new}**")
        if xmage != old_xmage:
            replace(readme, f"XMage {old_xmage}", f"XMage {xmage}")
            replace(readme, f"**{old_xmage}**", f"**{xmage}**")
            replace(ROOT / "docs" / "guide.md", f"XMage **{old_xmage}** servers", f"XMage **{xmage}** servers")
        updated = "updated for " + summary
        (ROOT / "docs" / "releases" / f"v{new}.md").write_text(notes(new, xmage, updated), encoding="utf-8")
        version = new
        print(f"Changed: {', '.join(client_changed)}; the client becomes {new}.")
    else:
        print("Only the watch's record changed: no release.")

    outputs = os.environ.get("GITHUB_OUTPUT")
    if outputs:
        with open(outputs, "a", encoding="utf-8") as out:
            out.write(f"release={'true' if release else 'false'}\n")
            out.write(f"version={version}\n")
            out.write(f"summary={summary}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
