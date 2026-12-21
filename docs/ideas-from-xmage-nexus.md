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
| Deck check before joining | A dialog lists every card whose printing the server will reject (unknown set or number, card not in XMage) with a suggested printing | Built 2026-11-28 | The deck editor and the match, join and tournament forms check the local XMage picture index and offer **Use listed printings** when replacements are available. Cards entered by name prefer a listed printing. |
| Opponent-turn recap | When your priority returns, a strip sums up what happened ("played X, attacked with Y, you lost 4") and marks new and changed permanents | Built 2026-11-28 | A card at the top right of the table when your turn starts (`src/recap.rs`, from the views before and after and the attacks between), new permanents glowing gold for 20 seconds |
| Deck tracker | A side tab with the cards left in your library and the odds of drawing each | Built 2026-11-28 | **Library** beside Chat and Game log: cards left by type with draw odds |
| Smart stops | Stop only when the server says you can play something | Built 2026-11-28 | An opt-in setting on the Game tab: a priority stop passes by itself when only lands to tap for mana are playable |
| Power and toughness against the printed values | Green when higher, red when lower, the printed values on hover; a mark on permanents that entered this turn | Built 2026-11-28: green and red numbers in the badge, "(printed 1/1)" with the card's text; your own cards compare with XMage's printed card, other players' with the catalogue | Entered-this-turn mark built 2026-11-28: a **New** tag on the top edge, from the battlefield of the view before |
| Match statistics on the result screen | The key card, turns, life lost, spells cast, creatures destroyed | Built 2026-11-28 | "This game" in the result window: turns, damage dealt, life lost and gained, spells cast, creatures died, your star (`src/match_stats.rs`) |
| Personal history and deck statistics | Every finished game recorded with deck, format and opponent; win rate by deck, format and opponent | Built 2026-11-28 | Each finished game kept in the catalogue (`game_history`); records on **My decks** tiles and by format, deck and opponent on **Match history** |
| Pool-aware draft helper | The top three picks with reasons (rarity, colour fit, curve, creature count), never picking for you | Built 2026-11-28: each pack card carries our reasons beside XMage's numbered suggestions (rarity, removal, in or outside the colours your picks lean to, colourless, short of creatures or cheap spells), the first on a strip along its foot and all in its tooltip; it never picks for you | |
| Rules-text search | Typing part of a card's text narrows the deck editor's results | Built 2026-11-28: the rules text is in the search index as its last tier, the typed phrase first, then every word in any order, from three letters on | |
| Grouping in the deck editor | Piles by type, mana value, colour, colour identity, rarity or freely, saved in the `.dck` layout | Built 2026-11-28: **Group by** in the Cards view: mana value (lands last), type, colour or rarity, kept on this device; saved in the `.dck` file as the stock editor's layout lines, and read back from them (2026-11-28) | — |
| Waiting state with a clock | The action button names who holds priority, with a thinking clock that warns after a minute | Built 2026-11-28 | "Waiting for Computer 1 · 0:23" in the dock, amber after a minute |
| Mana solver that keeps colours open | An opt-in exact solver that taps sources for the cost and keeps colours open for instants in hand | Built 2026-11-28: auto-pay spends the colours of the instants and flash cards in hand last, for generic mana and hybrid symbols; unit-tested, not yet seen in a game where it changes the lands | |
| Mechanics panel | A tab with each mechanic in play (day and night, dungeons, the Ring, the monarch) and who holds it | Built 2026-11-28: **Mechanics** beside Chat, Game log and Library lists the monarch, the initiative, designations, player counters (poison, energy, rad and the like) and command-zone objects other than commanders (emblems, dungeons, the Ring, planes), each with its holders and meaning; the list is unit-tested, the tab seen on archvillain | |
| Commander damage matrix | Damage dealt by each commander to each player, with warnings from 12 and 18 | Built 2026-11-28: each player's sidebar shows the combat damage each commander dealt them ("Atraxa, Praetors' Voice 13/21"), amber from 12 and red from 18, read from the lines XMage's `CommanderInfoWatcher` adds to the commander's rules; unit-tested, not yet seen in a live Commander game | |
| Rank tiers from ratings | Arena-style tiers in the player list and a leaderboard of the room | Built 2026-11-28: a tier beside each rating in **Players** (Bronze to Master, from XMage's displayed rating), explained on hover; seen on archvillain ("800 Bronze") | |

## Hand, battlefield, stack and animations (read 2026-11-28)

From Nexus's `docs/specs/hand.md`, `board.md`, `fx.md`, `buenas_animaciones.md` and the readme's
GIFs. Ideas to build in our own style, not its look. Some go against rules set earlier for this
client (marked **rule**), so they wait for a decision.

| Area | What Nexus does | What we do now | Our way |
| --- | --- | --- | --- |
| Hand | A fan over the bottom edge of the table that takes no room: cards arc, half shown at rest; pointing lifts the fan, and the card under the pointer straightens and grows in place, its neighbours sliding aside, with no separate preview; playable cards sit higher and glow; printed costs as small bubbles above each card's corner; fan, column or row as a setting | A fanned hand in the dock beside the prompt, always whole; hover shows a large preview beside it | Decided 2026-11-28: the hand stays whole in the dock, no overlay fan; grow-in-place on hover and raised playable cards could still come inside the dock |
| Opponent's hand | One back per card, with the cards you know face up among them | Built 2026-11-28: backs along the far edge of each other player's seat, known cards showing their tops; the count and the list in the right column stay | |
| Stack | A deck of cards: the top one whole, a tab per object below; the top card pulses and a thin bar fills while you can respond; several spells leaving at once resolve one by one | Built 2026-11-28 as a pile: the newest object in front, older ones peeking above with their names, abilities as cards with a line to their source | Built 2026-11-28: what leaves the stack together goes one after another, top first, each spell flying to its graveyard or exile |
| Casting | The spell rises to the centre, holds, and flies to the stack; another player's the same | Another player's spell shows large for about two seconds | Built 2026-11-28: your own spells rise from your hand to the middle of the table, hold, then go to the stack; another player's spell still shows large on the left |
| Zones | Cards fly between zones: draws slide from the library, permanents drop onto the table from the stack, the dead burn to the graveyard, exiled ones flash to exile, bounced ones swirl to the hand | Cards glide when they move on the table | Built 2026-11-28: cards fly to their graveyard or exile, drawn cards slide out of your library into your hand, and permanents come down from the stack onto the table |
| Combat | Attackers lunge; at damage each attacker strikes in turn, and life and damage change as each hit lands | Arrows, and since 2026-11-28 attackers stepping out of their row; numbers change at once | Built 2026-11-28: at combat damage the attackers lunge one after another, and each defender's life changes as the last strike at them lands |
| Numbers | `-3` and `+2` float off creatures and players; counters, loyalty and power and toughness pop when they change | Built 2026-11-28: damage ("-3"), power and toughness ("+3/+3", "-2/-2") and counters added ("+1 +1/+1") float up off the card and fade; life totals did already | Still to do: counters and loyalty pulsing |
| Targets | An orb flies from the spell to each target when it resolves | Arrows while on the stack | Built 2026-11-28: a spell or ability leaving the stack sends a bolt to each of its targets, with a burst where it lands (seen only in a unit test) |
| Turn | A banner with the turn number and player; the priority mark flies to whoever gets priority | Phase bar and seat rings; a turn banner and, since 2026-11-28, an amber ring that travels from the seat that had priority to the one that gets it | |
| Low life | The edges of the screen pulse red at 5 life or less | Nothing | **rule** (static board): a faint edge glow, or nothing |
| Settings | Effects on or off, reduced motion (fades only), and a speed setting, half to 1.5× | Built 2026-11-28: **Animations** Full, Fades only or Off, and **Animation speed** 50 to 150 %, under Preferences → Appearance; **Follow the system** (the default) reads the system's reduced-motion setting itself on Windows, macOS, GNOME and KDE, since egui doesn't pass it on (2026-11-28) | — |
| Compact cards | Battlefield cards as art crops with name, type and power and toughness, as an option | Built 2026-11-28: **Battlefield cards** under Preferences → Appearance shows each permanent as its art with its name across the top, badges and keywords as usual | |
| Card inspector | The battlefield state beside the card: changed power and toughness, damage, counters, attachments, controller, both faces | Built 2026-11-28: beside gained keywords (blue) and power and toughness against the printed values, the card's text lists "Lost: …" for each printed rules line the permanent no longer has; compared only when XMage sends the printed card of the same card | |

## Considered and left out

- **Screen-wide effects** (board shakes, flashes and darkening for heavy spells, sweeping waves for
  board wipes): against the static board; the card-level animations above fit, as cards move and the
  board stays still. WSLg draws in software, so each animation must cost frames only while it runs.
- **Invite links** (`#join=` and `#watch=`): first left out, as a desktop client needs a registered
  URL scheme on each system; built after all on 2026-11-28 as `xmage://join/<server>/<table>`, with
  registration on Windows and Linux, a paste field everywhere, and hand-off to a running client.
  Watch links are still left out.
- **Phone layouts**: a desktop client.
- **A JSON proxy**: we speak XMage's protocol directly.
- **Emblem cards**: they left them out; we built them (2026-11-28).
