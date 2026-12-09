#!/usr/bin/env python3
"""Packs DumpXmageBoosters.java's output into data/xmage-boosters.tsv.gz: one booster a line,
"CODE<TAB>cards", each card its collector number, or "SET:number" when it comes from another
set (basic lands from a parent set). XMage's Star Wars set (SWS), which Scryfall lacks, is left
out. The gzip header carries no time or name, so the same boosters give the same file.

pack.py xmage-boosters-raw.tsv data/xmage-boosters.tsv.gz MAGE-COMMIT
"""
import gzip
import io
import sys

LEFT_OUT = {"SWS"}


def main():
    raw, output, commit = sys.argv[1:4]
    lines = [f"# Boosters made by XMage's own ExpansionSet.createBooster (DumpXmageBoosters.java), magefree/mage {commit},\n",
             "# for the card selector's Open Booster. CODE<TAB>cards; a card is its number, or SET:number.\n"]
    count = 0
    for line in open(raw, encoding="utf-8"):
        code, _, cards = line.rstrip("\n").partition("\t")
        if code in LEFT_OUT or not cards:
            continue
        own = code + ":"
        packed = [card[len(own):] if card.startswith(own) else card for card in cards.split(" ")]
        lines.append(code + "\t" + " ".join(packed) + "\n")
        count += 1
    buffer = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=buffer, compresslevel=9, mtime=0) as out:
        out.write("".join(lines).encode("utf-8"))
    open(output, "wb").write(buffer.getvalue())
    print(f"{count} boosters written, {len(buffer.getvalue())} bytes")


if __name__ == "__main__":
    main()
