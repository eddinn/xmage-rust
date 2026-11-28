# Ideas from XMage Nexus

[XMage Nexus](https://github.com/Adamychen/xmage-nexus) (MIT) is another modern XMage
1.4.63-V2 client: a React 19 web client that talks JSON to a Java proxy, which speaks
XMage's protocol to the server, plus a Tauri desktop launcher that bundles a JRE, the server
and the proxy. It was read on 2026-11-28 from its readme, `ROADMAP.md`, `docs/enhancements.md`,
`docs/user-manual.md` and `docs/specs/`. Nothing here was run, so what it does is as its own
documents describe it. Each idea is to be built our own way, in Rust and egui, on our own data,
without copying its code.

## Worth building

| Idea | What they describe | What we have | Our way |
| --- | --- | --- | --- |
| Rewind and replay files | One snapshot of the game view per step (at most 40), a slider to look back, **Save replay** as a gzipped file and **Open replay file** without a server | Nothing: server replays need `saveGameActivated`, off by default | Keep each step's `GameView` as it arrives, a rewind bar over the board, save and open replay files from **Match history**. Closes our replay gap on any server |
| Deck check before joining | A dialog lists every card whose printing the server will reject (unknown set or number, card not in XMage) with a suggested printing | Legality by format; the server's own check when you sit down | Check every entry against XMage's card list (the picture index holds XMage's cards by set and number) when you choose a deck, and offer a printing XMage has, one click for all |
| Opponent-turn recap | When your priority returns, a strip sums up what happened ("played X, attacked with Y, you lost 4") and marks new and changed permanents | The game log | A short summary in the dock when your turn starts, from the views before and after, and a brief glow on new permanents |
| Deck tracker | A side tab with the cards left in your library and the odds of drawing each | Your deck list in the editor | A tab beside the log: cards left, by type, with draw odds, from your submitted deck minus what you have seen |
| Smart stops | Stop only when the server says you can play something | Phase stops and full control | An opt-in setting that passes a stop at once when nothing is playable (`canPlayObjects` empty), as MTG Arena does |
| Power and toughness against the printed values | Green when higher, red when lower, the printed values on hover; a mark on permanents that entered this turn | Plain power and toughness | Tint the numbers on our cards and the inspector; keep the entered-this-turn mark from the views |
| Match statistics on the result screen | The key card, turns, life lost, spells cast, creatures destroyed | Win or loss, wins, duration | Count from the game views and the log during the match and show them in the result window |
| Personal history and deck statistics | Every finished game recorded with deck, format and opponent; win rate by deck, format and opponent | The server's match history | Keep each finished game in the catalogue database and show win rates by deck and format on **My decks** |
| Pool-aware draft helper | The top three picks with reasons (rarity, colour fit, curve, creature count), never picking for you | The server's pick suggestions as badges | Add our own reasons beside the server's suggestions, from the pool so far and Scryfall data |
| Rules-text search | Typing part of a card's text narrows the deck editor's results | Search by name, set and type | Add the oracle text to the search index as a lower tier, so "draw a card" finds cards that say it |
| Grouping in the deck editor | Piles by type, mana value, colour, colour identity, rarity or freely, saved in the `.dck` layout | Columns by mana value | Add the stock `DragCardGrid` groupings and save the layout the stock client reads |
| Waiting state with a clock | The action button names who holds priority, with a thinking clock that warns after a minute | "Waiting" in the dock | Name the player and count their thinking time in the dock |
| Mana solver that keeps colours open | An opt-in exact solver that taps sources for the cost and keeps colours open for instants in hand | Auto-pay and auto-tap | Choose lands so the colours of the instants still in hand stay untapped where the cost allows |
| Mechanics panel | A tab with each mechanic in play (day and night, dungeons, the Ring, the monarch) and who holds it | Designations in the seat sidebar | A tab that explains each mechanic in play and its owner, from the view's designations |
| Commander damage matrix | Damage dealt by each commander to each player, with warnings from 12 and 18 | Not shown | Show it in the seat sidebar of Commander games, if the view carries it (to check in a recorded game) |
| Rank tiers from ratings | Arena-style tiers in the player list and a leaderboard of the room | Ratings as numbers | A tier badge beside the rating, derived from it, explained on hover |

## Considered and left out

- **Animations of every event** (spell slams, sequential combat strikes, screen shake, shattering
  counterspells, dice): they fit a browser with a GPU. Our rule is a static board where only cards
  move, and WSLg draws in software, so we keep animation to cards and arrows.
- **Invite links** (`#join=` and `#watch=`): natural in a browser. A desktop client would need a
  registered URL scheme on three systems; later, if players ask.
- **Phone layouts**: a desktop client.
- **A JSON proxy**: we speak XMage's protocol directly.
- **Emblem cards**: they left them out; we built them (2026-11-28).
