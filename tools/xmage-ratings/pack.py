#!/usr/bin/env python3
"""Packs DumpXmageRatings.java's output into data/xmage-ratings.tsv.gz: the stock card viewer's
draft rating of each card, by set. A set's block starts with "=CODE"; each line after it is
"name<TAB>rating", in name order. The gzip header carries no time or name, so the same ratings
give the same file.

pack.py xmage-ratings-raw.tsv data/xmage-ratings.tsv.gz MAGE-COMMIT
"""
import gzip
import io
import sys


def main():
    raw, output, commit = sys.argv[1:4]
    sets = {}
    for line in open(raw, encoding="utf-8"):
        code, name, rating = line.rstrip("\n").split("\t")
        sets.setdefault(code, {})[name] = rating
    lines = [f"# Draft ratings as the stock card viewer shows them (RateCard, DumpXmageRatings.java), magefree/mage {commit}.\n",
             "# =CODE starts a set; then name<TAB>rating.\n"]
    count = 0
    for code in sorted(sets):
        lines.append(f"={code}\n")
        for name in sorted(sets[code]):
            lines.append(f"{name}\t{sets[code][name]}\n")
            count += 1
    buffer = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=buffer, compresslevel=9, mtime=0) as out:
        out.write("".join(lines).encode("utf-8"))
    open(output, "wb").write(buffer.getvalue())
    print(f"{count} ratings in {len(sets)} sets written, {len(buffer.getvalue())} bytes")


if __name__ == "__main__":
    main()
