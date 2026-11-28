#!/usr/bin/env python3
"""Writes data/xmage-picture-links.tsv from the stock client's Scryfall picture tables.

XMage (MIT licence) keeps two tables in Mage.Client: ScryfallImageSupportTokens maps each token,
emblem, plane and dungeon ("SET/Name" or "SET/Name/imageNumber") to its Scryfall card, and
ScryfallImageSupportCards maps the cards whose picture Scryfall keeps elsewhere ("SET/Name/number",
such as a card's back face or a variant). This keeps the Scryfall set, collector number and face
of each, so the client can find the picture in its catalogue.

Usage: extract.py COMMIT OUTPUT
"""
import re
import subprocess
import sys
from urllib.parse import unquote

BASE = "Mage.Client/src/main/java/org/mage/plugins/card/dl/sources/"
FILES = ["ScryfallImageSupportTokens.java", "ScryfallImageSupportCards.java"]
PUT = re.compile(r'^\s*put\("([^"]+)",\s*"([^"]+)"\);', re.M)
LINK = re.compile(
    r"https://api\.scryfall\.com/cards/([a-z0-9]+)/([^/?]+)(?:/[a-z]*)?/?"
    r"(?:\?format=image(?:&face=(back|front))?)?$")


def source(commit, name):
    return subprocess.run(
        ["gh", "api", "-H", "Accept: application/vnd.github.raw",
         f"repos/magefree/mage/contents/{BASE}{name}?ref={commit}"],
        check=True, capture_output=True, text=True).stdout


def main():
    commit, output = sys.argv[1:3]
    rows, skipped = {}, []
    for name in FILES:
        for key, link in PUT.findall(source(commit, name)):
            match = LINK.match(link)
            if not match:
                skipped.append((key, link))
                continue
            scryfall_set, number, face = match.groups()
            rows[key] = (scryfall_set, unquote(number), "1" if face == "back" else "0")
    with open(output, "w", encoding="utf-8") as out:
        out.write(f"# From magefree/mage {commit} ({', '.join(FILES)}), MIT licence.\n")
        out.write("# xmage key\tscryfall set\tcollector number\tface\n")
        for key in sorted(rows):
            out.write("\t".join((key, *rows[key])) + "\n")
    print(f"{len(rows)} links written, {len(skipped)} not in Scryfall's card form:")
    for key, link in skipped:
        print(f"  {key} {link}")


if __name__ == "__main__":
    main()
