#!/usr/bin/env python3
"""Builds the picture index hosted at https://mtg.eddinn.net/xmage-rust/xmage-pictures.tsv.gz:
every card, token, emblem, plane and dungeon of an XMage release with the address of its
picture, matched as the client matches them (catalogue.rs, Store::card_art):

- cards by set code, collector number and name: names without accents, either half of a split
  card, `*` and `+` numbers as Scryfall's ★ and †;
- tokens by name in the set's Scryfall token set, the XMage image number choosing among them;
- anything else through the stock client's table (data/xmage-picture-links.tsv) or, for XMage's
  own Star Wars set and Arena tutorial cards, its GrabBag pictures (data/xmage-grabbag-links.tsv).

The pictures stay where they are (Scryfall's image host, imgur); the index only points at them.

Usage: build-index.py CARDS_TSV TOKENS_DATABASE CATALOGUE_SQLITE DATA_DIR OUTPUT_GZ XMAGE_VERSION

CARDS_TSV comes from DumpXmageCards.java, TOKENS_DATABASE is tokens-database.txt from the
release's mage jar, and CATALOGUE_SQLITE is an xmage-rust catalogue after Refresh catalogue.
"""
import collections
import datetime
import gzip
import json
import sqlite3
import sys
import unicodedata


def plain(name):
    """A name without accents, case or extra spaces, "Fire/Ice" as "fire // ice"."""
    name = unicodedata.normalize("NFKD", name).encode("ascii", "ignore").decode().lower()
    if "//" in name:
        name = " // ".join(part.strip() for part in name.split("//"))
    elif "/" in name:
        name = " // ".join(part.strip() for part in name.split("/"))
    return " ".join(name.split())


def table(path):
    rows = {}
    for line in open(path, encoding="utf-8"):
        if line.startswith("#"):
            continue
        fields = line.rstrip("\n").split("\t")
        rows[fields[0]] = fields[1:]
    return rows


def main():
    cards_tsv, tokens_db, catalogue, data_dir, output, version = sys.argv[1:7]
    db = sqlite3.connect(f"file:{catalogue}?mode=ro", uri=True)
    links = {(printing, face): uri for printing, face, uri in db.execute(
        "SELECT printing_id, face, uri FROM image_links")}
    by_number = collections.defaultdict(list)
    tokens_by_set = collections.defaultdict(list)
    by_set_number = {}
    for pid, name, set_code, number, token, faces in db.execute(
            "SELECT id, name, set_code, number, token, faces FROM printings"):
        faces = [plain(face.get("name", "")) for face in json.loads(faces)]
        entry = (pid, plain(name), faces)
        by_number[(set_code, number, token)].append(entry)
        by_set_number.setdefault((set_code, number), entry)
        if token:
            tokens_by_set[set_code].append((number, pid, plain(name), faces))
    for rows in tokens_by_set.values():
        rows.sort(key=lambda row: (int("".join(c for c in row[0] if c.isdigit()) or 0), row[0], row[1]))
    stock = table(f"{data_dir}/xmage-picture-links.tsv")
    grabbag = table(f"{data_dir}/xmage-grabbag-links.tsv")

    def named(wanted, name, faces):
        return name == wanted or wanted in name.split(" // ") or wanted in faces

    def face_of(wanted, name, faces):
        return faces.index(wanted) if wanted in faces[1:] else 0

    def card(set_code, number, name):
        wanted = plain(name)
        for candidate in (number, number.replace("*", "★").replace("+", "†")):
            for pid, printing, faces in by_number.get((set_code.lower(), candidate, 0), []):
                if named(wanted, printing, faces):
                    return pid, face_of(wanted, printing, faces)
        return None

    def token(set_code, number, name):
        names = {plain(name)}
        if name.endswith(" Token"):
            names.add(plain(name[:-6]))
        for code in ("t" + set_code.lower(), set_code.lower()):
            matching = [row for row in tokens_by_set.get(code, []) if any(named(n, row[2], row[3]) for n in names)]
            if matching:
                row = matching[min(max(number - 1, 0), len(matching) - 1)]
                return row[1], 0
        return None

    def stock_link(set_code, number, name, is_token):
        keys = []
        bare = name[:-6] if is_token and name.endswith(" Token") else None
        for candidate in filter(None, (name, bare)):
            if is_token:
                if number:
                    keys.append(f"{set_code}/{candidate}/{number}")
            elif number:
                keys.append(f"{set_code}/{candidate}/{number}")
            keys.append(f"{set_code}/{candidate}")
        for key in keys:
            if key in stock:
                scryfall_set, scryfall_number, face = stock[key]
                entry = by_set_number.get((scryfall_set, scryfall_number))
                if entry:
                    return entry[0], int(face)
        return None

    def grabbag_link(set_code, name, variant):
        letter = "abcd"[variant - 1] if 1 <= variant <= 4 else ""
        for key in (f"{set_code}/{name}-{letter}" if letter else None, f"{set_code}/{name}"):
            if key and key in grabbag:
                return grabbag[key][0]
        return None

    out_rows, counts = [], collections.Counter()
    for line in open(cards_tsv, encoding="utf-8"):
        set_code, number, name = line.rstrip("\n").split("\t")
        found = card(set_code, number, name) or stock_link(set_code, number, name, False)
        picture, pid, face = None, "", 0
        if found:
            pid, face = found
            picture = links.get((pid, face)) or links.get((pid, 0))
        else:
            picture = grabbag_link(set_code, name, 0)
        counts["card", bool(picture)] += 1
        if picture:
            out_rows.append(("card", set_code, number, name, picture, pid, str(face)))
    for line in open(tokens_db, encoding="utf-8"):
        if line.startswith("#") or "|" not in line:
            continue
        parts = line.strip().split("|")
        if len(parts) < 4:
            continue
        kind, _, set_code = parts[1].partition(":")
        kind = {"TOK": "TOKEN"}.get(kind, kind)
        name, variant = parts[2], int(parts[3] or 0)
        found = token(set_code, variant, name) or stock_link(set_code, variant or "", name, True)
        picture, pid, face = None, "", 0
        if found:
            pid, face = found
            picture = links.get((pid, face)) or links.get((pid, 0))
        else:
            picture = grabbag_link(set_code, name, variant)
        counts[kind.lower(), bool(picture)] += 1
        if picture:
            out_rows.append((kind.lower(), set_code, str(variant), name, picture, pid, str(face)))
    built = datetime.date.today().isoformat()
    with gzip.open(output, "wt", encoding="utf-8") as out:
        out.write(f"# xmage-rust picture index for XMage {version}, built {built}: each card, token, emblem, plane and\n")
        out.write("# dungeon with the address of its picture (Scryfall's image host, or imgur for the stock GrabBag\n")
        out.write("# pictures). Tokens' number is XMage's image number. See tools/picture-links/build-index.py.\n")
        out.write("# kind\tset\tnumber\tname\tpicture\tscryfall id\tface\n")
        for row in out_rows:
            out.write("\t".join(row) + "\n")
    kinds = sorted({kind for kind, _ in counts})
    for kind in kinds:
        print(f"{kind}: {counts[kind, True]} of {counts[kind, True] + counts[kind, False]} with a picture")


if __name__ == "__main__":
    main()
