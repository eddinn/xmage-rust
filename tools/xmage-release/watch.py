#!/usr/bin/env python3
"""Checks whether XMage has moved past the release this client speaks.

XMage servers accept only clients of their exact version, so every XMage release needs a
client update. The release this client speaks is recorded in known.json. This script compares
it with the latest release on GitHub and with the build the XMage launcher installs (the
launcher's config.json on xmage.today, which public servers such as Beta follow).

    python3 tools/xmage-release/watch.py

It prints what it found and exits 0. Under Forgejo or GitHub Actions it also sets the step
outputs `changed` (true or false), `zip` (the release archive), `summary`, `tag` (the latest
release) and `launcher` (the launcher's build).
"""
import json
import os
import pathlib
import re
import sys
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
RELEASES = "https://api.github.com/repos/magefree/mage/releases/latest"
LAUNCHER = "https://xmage.today/config.json"
USER_AGENT = "xmage-rust-release-watch"


def fetch_json(url):
    request = urllib.request.Request(
        url, headers={"User-Agent": USER_AGENT, "Accept": "application/json"}
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        return json.loads(response.read().decode("utf-8"))


# What the release data may look like before the workflow uses it: it comes from GitHub's API and
# xmage.today, so anything else (a newline, a quote, another site) stops the run instead.
TAG = re.compile(r"[A-Za-z0-9._-]{1,64}")
BUILD = re.compile(r"[A-Za-z0-9 ._():-]{1,64}")
ARCHIVE = re.compile(r"https://[A-Za-z0-9.-]+/[A-Za-z0-9._~/%+-]*\.zip")
HOSTS = ("github.com", "xmage.today")


def checked(tag, build, archive):
    """Raises ValueError unless the release data is plain: a tag, a launcher build, and an https
    address of a zip on GitHub or xmage.today (or none)."""
    if not TAG.fullmatch(tag):
        raise ValueError(f"unexpected release tag {tag!r}")
    if not BUILD.fullmatch(build):
        raise ValueError(f"unexpected launcher build {build!r}")
    if archive:
        host = urllib.parse.urlsplit(archive).hostname or ""
        if not ARCHIVE.fullmatch(archive) or not any(
            host == allowed or host.endswith("." + allowed) for allowed in HOSTS
        ):
            raise ValueError(f"unexpected release archive {archive!r}")


def main():
    known = json.loads((HERE / "known.json").read_text(encoding="utf-8"))
    release = fetch_json(RELEASES)
    tag = release["tag_name"]
    asset = next(
        (item["browser_download_url"] for item in release.get("assets", [])
         if item["name"].startswith("mage-full") and item["name"].endswith(".zip")),
        "",
    )
    launcher = fetch_json(LAUNCHER)["XMage"]
    build, full = launcher["version"], launcher.get("full", "")

    print(f"Client speaks:    {known['tag']} (launcher build {known['launcher']})")
    print(f"Latest on GitHub: {tag}")
    print(f"Launcher build:   {build}")
    new_tag, new_build = tag != known["tag"], build != known["launcher"]
    changed = new_tag or new_build
    if new_tag:
        summary, archive = f"release {tag}", asset or full
    elif new_build:
        summary, archive = f"launcher build {build}", full
    else:
        summary, archive = "nothing new", asset or full
    checked(tag, build, archive)
    print("New XMage " + summary + ": the client needs an update." if changed else "No new XMage release.")

    outputs = os.environ.get("GITHUB_OUTPUT")
    if outputs:
        with open(outputs, "a", encoding="utf-8") as out:
            out.write(f"changed={'true' if changed else 'false'}\n")
            out.write(f"zip={archive}\n")
            out.write(f"summary={summary}\n")
            out.write(f"tag={tag}\n")
            out.write(f"launcher={build}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
