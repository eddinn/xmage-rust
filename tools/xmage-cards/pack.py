#!/usr/bin/env python3
"""From the repository root, run python3 tools/xmage-cards/pack.py cards.jsonl.
Input is DumpXmageCards.java's output for magefree/mage xmage_1.4.63V2 (c5a5215).
"""
import gzip
import html
import json
from pathlib import Path
import re
import sys
import uuid

data = Path(__file__).resolve().parents[2] / 'data'
dates = {f[0].lower(): f[2] for line in (data/'xmage-sets.tsv').read_text(encoding='utf8').splitlines()
         if not line.startswith('#') and (f := line.split('\t'))}
rules, custom = {}, []
for line in open(sys.argv[1], encoding='utf8'):
    entry = json.loads(line)
    name = entry.pop('name')
    cards = entry.pop('cards')
    entry['sets'] = sorted({c['set'].upper() for c in cards})
    rules[name] = entry
    for card in cards:
        if not card.pop('custom'):
            continue
        key = f"xmage:{card['set']}:{card['collector_number']}"
        if 'Creature' not in card['type_line'] and 'Vehicle' not in card['type_line']:
            card.pop('power', None)
            card.pop('toughness', None)
        card.update(id=str(uuid.uuid5(uuid.NAMESPACE_URL, key)), name=name, layout='normal',
                    color_identity=list(entry['identity']), released_at=dates[card['set']],
                    oracle_text=html.unescape(re.sub('<[^>]+>', '', '\n'.join(entry['rules']).replace('{this}', name).replace('<br>', '\n'))))
        custom.append(card)

def encode(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()

assert len({c['id'] for c in custom}) == len(custom)
for name, raw in [('rules', encode(rules)), ('custom', b'\n'.join(map(encode, custom)))]:
    (data/f'xmage-{name}.json.gz').write_bytes(gzip.compress(raw, mtime=0))
print(len(rules), 'card names,', len(custom), 'custom printings')
