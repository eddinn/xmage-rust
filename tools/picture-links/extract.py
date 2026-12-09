#!/usr/bin/env python3
"""Writes data/xmage-picture-links.tsv from the stock client's Scryfall picture tables.

XMage (MIT licence) keeps two tables in Mage.Client: ScryfallImageSupportTokens maps each token,
emblem, plane and dungeon ("SET/Name" or "SET/Name/imageNumber") to its Scryfall card, and
ScryfallImageSupportCards maps the cards whose picture Scryfall keeps elsewhere ("SET/Name/number",
such as a card's back face or a variant). This keeps the Scryfall set, collector number and face
of each, so the client can find the picture in its catalogue.

Usage: extract.py COMMIT OUTPUT [GRABBAG_OUTPUT [RAW_SETS SETS_OUTPUT]]

RAW_SETS is DumpXmageSets.java's output for the same XMage release.
"""
import re
import sys
import urllib.request
from urllib.parse import unquote

BASE = "Mage.Client/src/main/java/org/mage/plugins/card/dl/sources/"
FILES = ["ScryfallImageSupportTokens.java", "ScryfallImageSupportCards.java"]
PUT = re.compile(r'^\s*put\("([^"]+)",\s*"([^"]+)"\);', re.M)
LINK = re.compile(
    r"https://api\.scryfall\.com/cards/([a-z0-9]+)/([^/?]+)(?:/[a-z]*)?/?"
    r"(?:\?format=image(?:&face=(back|front))?)?$")


def source(commit, name):
    """A stock client source file at a commit or tag, as GitHub serves it raw (no login)."""
    request = urllib.request.Request(
        f"https://raw.githubusercontent.com/magefree/mage/{commit}/{BASE}{name}",
        headers={"User-Agent": "xmage-rust-picture-links"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read().decode("utf-8")


GRABBAG = re.compile(r'^\s*singleLinks\.put\("([^"]+)",\s*"([^"]+)"\);', re.M)


def grabbag(commit, output):
    """The GrabBag source's own pictures (XMage's Star Wars set and Arena tutorial cards),
    which Scryfall doesn't have: XMage's key and the picture's address on imgur."""
    rows = {}
    for key, link in GRABBAG.findall(source(commit, "GrabbagImageSource.java")):
        if not link.startswith("http"):
            link = "https://i.imgur.com/" + link
        rows[key] = link
    with open(output, "w", encoding="utf-8") as out:
        out.write(f"# From magefree/mage {commit} (GrabbagImageSource.java), MIT licence.\n")
        out.write("# xmage key\tpicture address\n")
        for key in sorted(rows):
            out.write(f"{key}\t{rows[key]}\n")
    print(f"{len(rows)} GrabBag pictures written")


def block(text, start):
    """The text of a Java initialiser block, from `start` to its closing "};"."""
    begin = text.index(start)
    return text[begin:text.index("};", begin)]


def uncommented(text):
    return "\n".join(line for line in text.splitlines() if not line.strip().startswith("//"))


def sets_table(commit, raw_sets, output):
    """XMage's sets (from DumpXmageSets.java) with the sources that support each, as the stock
    Download images dialog lists them per source."""
    cards = uncommented(block(source(commit, "ScryfallImageSupportCards.java"), "supportedSets = new"))
    tokens = uncommented(source(commit, "ScryfallImageSupportTokens.java"))
    scryfall = set(re.findall(r'^\s*add\("([^"]+)"\);', cards, re.M))
    scryfall |= {key.split("/")[0] for key, _ in PUT.findall(tokens) if "/" in key}
    wizards = set(re.findall(r'supportedSets\.add\("([^"]+)"\);', uncommented(source(commit, "WizardCardsImageSource.java"))))
    grabbag_sets = set(re.findall(r'add\("([^"]+)"\);', uncommented(block(source(commit, "GrabbagImageSource.java"), "supportedSets = new"))))
    rows = [line.rstrip("\n").split("\t") for line in open(raw_sets, encoding="utf-8") if line.strip()]
    rows.sort(key=lambda row: (row[2], row[0]), reverse=True)
    with open(output, "w", encoding="utf-8") as out:
        out.write(f"# XMage's sets (DumpXmageSets.java) with the stock client's download sources for each,\n")
        out.write(f"# from magefree/mage {commit}. Newest first.\n")
        out.write("# code\tname\treleased\ttype\tmodern\tstandard\tscryfall\twizards\tgrabbag\tboosters\tblock\thave\tmissing\n")
        for code, name, released, kind, modern, standard, boosters, block_name, have, missing in rows:
            flags = ["1" if code in group else "0" for group in (scryfall, wizards, grabbag_sets)]
            out.write("\t".join([code, name, released, kind, modern, standard, *flags, boosters, block_name, have, missing]) + "\n")
    print(f"{len(rows)} sets written: Scryfall {len(scryfall)}, wizards.com {len(wizards)}, GrabBag {len(grabbag_sets)}")


def main():
    commit, output = sys.argv[1:3]
    if len(sys.argv) > 3:
        grabbag(commit, sys.argv[3])
    if len(sys.argv) > 5:
        sets_table(commit, sys.argv[4], sys.argv[5])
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
