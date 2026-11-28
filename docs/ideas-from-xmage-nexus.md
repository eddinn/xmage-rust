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
| Rewind and replay files | One snapshot of the game view per step (at most 40), a slider to look back, **Save replay** as a gzipped file and **Open replay file** without a server | Built 2026-11-28: **Rewind** in the match header, **Save replay…**, **Open replay…** in the lobby | Each step's last `GameView` with the game log, a rewind bar over the dock, `.xreplay` files (gzipped JSON) |
| Deck check before joining | A dialog lists every card whose printing the server will reject (unknown set or number, card not in XMage) with a suggested printing | Built 2026-11-28 | The deck editor and the match, join and tournament forms check every entry against XMage's card list (the picture index) and offer **Use printings XMage has**; named cards get a printing XMage has first |
| Opponent-turn recap | When your priority returns, a strip sums up what happened ("played X, attacked with Y, you lost 4") and marks new and changed permanents | Built 2026-11-28 | A card at the top right of the table when your turn starts (`src/recap.rs`, from the views before and after and the attacks between), new permanents glowing gold for 20 seconds |
| Deck tracker | A side tab with the cards left in your library and the odds of drawing each | Built 2026-11-28 | **Library** beside Chat and Game log: cards left by type with draw odds |
| Smart stops | Stop only when the server says you can play something | Built 2026-11-28 | An opt-in setting on the Game tab: a priority stop passes by itself when only lands to tap for mana are playable |
| Power and toughness against the printed values | Green when higher, red when lower, the printed values on hover; a mark on permanents that entered this turn | Plain power and toughness | Tint the numbers on our cards and the inspector; keep the entered-this-turn mark from the views |
| Match statistics on the result screen | The key card, turns, life lost, spells cast, creatures destroyed | Built 2026-11-28 | "This game" in the result window: turns, damage dealt, life lost and gained, spells cast, creatures died, your star (`src/match_stats.rs`) |
| Personal history and deck statistics | Every finished game recorded with deck, format and opponent; win rate by deck, format and opponent | Built 2026-11-28 | Each finished game kept in the catalogue (`game_history`); records on **My decks** tiles and by format, deck and opponent on **Match history** |
| Pool-aware draft helper | The top three picks with reasons (rarity, colour fit, curve, creature count), never picking for you | The server's pick suggestions as badges | Add our own reasons beside the server's suggestions, from the pool so far and Scryfall data |
| Rules-text search | Typing part of a card's text narrows the deck editor's results | Search by name, set and type | Add the oracle text to the search index as a lower tier, so "draw a card" finds cards that say it |
| Grouping in the deck editor | Piles by type, mana value, colour, colour identity, rarity or freely, saved in the `.dck` layout | Columns by mana value | Add the stock `DragCardGrid` groupings and save the layout the stock client reads |
| Waiting state with a clock | The action button names who holds priority, with a thinking clock that warns after a minute | Built 2026-11-28 | "Waiting for Computer 1 · 0:23" in the dock, amber after a minute |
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
