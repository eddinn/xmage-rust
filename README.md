# xmage-rust

Rust client for XMage **1.4.63-V2** servers. The headless commands read live tables, server capabilities, and lobby chat as a guest. The desktop client supports guest and registered sessions, matches, and Constructed, Draft, Sealed, and Jumpstart tournaments. It also searches printings, displays card and token artwork, and edits local decks. The client requires no Java runtime.

## Install

The client runs on Windows, macOS, and Linux. The [Build workflow](https://github.com/eddinn/xmage-rust/actions/workflows/build.yml) on the GitHub mirror packages each platform when a `v*` tag is pushed or the workflow is started by hand. Open a finished run while signed in to GitHub and download its artifact. No tagged release has been published yet.

**Windows.** Unzip `xmage-rust-windows-x86_64.zip` and open `xmage-rust.exe`. The file carries the app icon. Windows may warn about an app from an unknown publisher, since the build isn't signed. Run the same file from PowerShell or Command Prompt with `--lobby` or `--once` to print to that window.

**macOS.** Unzip `xmage-rust-macos-universal.zip` and move **XMage Rust** to Applications. The app runs natively on Apple silicon and Intel Macs. The build isn't signed, so open it the first time with Control-click and **Open**. This package hasn't been tried on a Mac yet.

**Linux.** Unpack the archive, then install the program, its icon, and a menu entry for your user:

```sh
mkdir -p xmage-rust && tar -xzf xmage-rust-linux-x86_64.tar.gz -C xmage-rust
cd xmage-rust
install -Dm755 xmage-rust ~/.local/bin/xmage-rust
install -Dm644 xmage-rust.png ~/.local/share/icons/hicolor/256x256/apps/xmage-rust.png
mkdir -p ~/.local/share/applications
sed "s|^Exec=.*|Exec=$HOME/.local/bin/xmage-rust|" xmage-rust.desktop > ~/.local/share/applications/xmage-rust.desktop
```

**XMage Rust** then appears in the application menu. To build from source on any of the three, install Rust 1.92 or later and run `cargo build --release --locked`. On Windows, Rust's MSVC toolchain and the Windows SDK it installs supply the resource compiler that embeds the icon.

## Run

Build with Cargo and choose an unused guest username.

```sh
cargo build --release --locked
./target/release/xmage-rust --server beta.xmage.today:17171 --guest my_guest --lobby
./target/release/xmage-rust --server beta.xmage.today:17171 --guest my_guest --once
```

`--lobby` prints one snapshot of the main lobby. Each table shows its status, occupied and total seats, game mode, and deck format. The snapshot also lists all advertised game modes, tournament modes, and deck formats, with minimum and maximum seats for each mode.

`--once` exits after the first lobby chat callback, including a join notice, or fails after 30 seconds. Use `--listen-seconds 20` for a timed session or omit the mode flag to keep listening. Connection status goes to stderr. Snapshots and callbacks go to stdout.

## Desktop lobby

Open the installed app, or build and launch it from a terminal. On Linux this needs a graphical session; WSLg works.

```sh
cargo build --release --locked
./target/release/xmage-rust desktop
```

Open **Lobby** and enter a username. Include a password to sign in on a server that requires an account. Leave the password empty to connect as a guest on servers that allow it. **Create account** and **Reset password** use the selected server's email service. The client remembers the server and username locally after a sign-in. It keeps the password in memory for the active session.

On a fresh install, the server field starts at XMage Beta. Enter another compatible host and port or choose a saved entry under **Recent servers**. If the connection drops, the client reconnects by itself, as MTG Arena does: after 1, 3, 10, 30 and 60 seconds, with a countdown, and XMage restores the waiting room or match. **Reconnect now** tries at once, and **Disconnect** gives up. After five failed tries it waits for you. The server can expire disconnected sessions.

**Feedback…** beside **Disconnect** sends a bug report, an idea, thanks or a question to the people who run the server, as the stock client's Feedback does: a title of up to 100 characters, up to 300 characters on what happened or what you would like, and an optional email address for a reply. **Players** lists who is online with their ratings and flags; **Whisper** starts a whisper to them in the lobby chat (the server's `\w name text`), and **Ignore** or **Unignore** changes your ignore list. Whispers show as "Whisper from" and "Whisper to", as in the stock chat.

The table list refreshes automatically. Search by table, format, game mode, or host, or use **Open seats only**. **Filters** has the stock lobby's toggles: waiting or playing tables, matches or Constructed or Limited tournaments, format families, skill level, rated or unrated, and open or password tables. A table shows when it matches a toggle that is on in every group, and the filters are kept on this device. **Sort** orders the list as the server sends it, open tables first, or by name, format, game mode or open seats. Each row lists the host, the skill level, whether the table is rated, and any quit or rating limit. **Lobby chat**, **Players**, and **Match history** open the live chat, searchable roster, and published results.

- **Play vs computer** starts a game against the computer in one click, as MTG Arena's Play does: your last match's settings with the deck chosen beside the button (the deck open in **Decks** unless you choose another, as MTG Arena's Play screen chooses one), and every other seat a computer, started as soon as the table is ready.
- **Create match** lets you choose a game mode and deck format advertised by the server, a seat count within the selected mode's limits, and a saved deck. In Standard, Pioneer, Modern, Legacy, Vintage, Pauper, Historic, Commander, Oathbreaker and Brawl, the form says under the deck whether it is legal there, as MTG Arena marks a deck that can't enter a queue; hover it for the problems. Joining a table, or creating a Constructed tournament, does the same for its format. XMage still checks the deck when you sit down. The connection seats the host using that deck. A table password is optional.
- **Join** opens the selected table's deck picker. Select a saved deck and enter the table password if it is private.
- The waiting room opens on XMage's `JOINED_TABLE` callback and updates the seat list. Players can chat in the waiting room and the host can reorder seats. Once the table is ready, the host selects **Start match**. XMage then opens the **Match** view for each player.

The form starts from your last match. Its **Settings** menu, as in the stock client, saves the form to config 1 or 2 and loads from last time, either config, or the defaults.

Under **Match options**, choose a clock, priority buffer, mulligan rule, starting life or hand size, eligibility limits, and other table settings. The default clock is 25 minutes with no buffer. If the server advertises computer opponents for matches, expand **Computer opponents** to give each computer seat a saved deck and skill level.

## Tournaments

1. Choose **Create tournament**. Select a server-advertised Constructed, Booster Draft, Sealed, or Jumpstart event. Choose the number of seats and the event settings. For Constructed, choose a saved deck and format. The form opens as you last created a tournament, and its **Settings** menu saves and loads two configurations or the defaults, as the stock dialog's does; the password isn't kept.
2. Join a tournament from its live table row. The server supplies cards in Draft, Sealed, and Jumpstart. When all seats are filled, the host chooses **Start tournament**.
3. In Draft, the pack shows as card pictures, as in MTG Arena and the stock draft. Click a card to select it and **Pick**, or double-click it, before the timer runs out; as in the stock client, XMage takes the selected card for you if time runs out first; a sound warns six seconds before when sounds are on. The screen shows your picks, pack, and pick number. Hover a card to read its details from the local catalogue. A numbered badge marks the cards XMage suggests, best first; hover one to read why, such as its rating. Your picks list their costs and the coloured symbols they ask for. Right-click a pick and choose **Hide this card** to keep it out of your deck: as in the stock draft, XMage then puts every pick you didn't hide in the main deck when deck building starts, and the hidden ones in the sideboard. **Show all hidden cards** or F9 brings them back. Each draft is logged as the stock client logs it: an MTGO-style `.draft` file in the data folder's `draft-logs`, listing every pack with your pick marked, which draft review sites read and **Import** reads back as a deck. **Preferences** can turn the log off.
4. In Draft and Sealed, build from your pool as in MTG Arena: the pool shows as card pictures in columns by mana value, lands last, with your deck in the same columns below it and its mana curve, colours and card types above. Click a card in the pool to put a copy in your deck, and click a card in your deck to put it back; clicking a basic land you added takes one out. Add basic lands, or choose **Suggest lands** to fill the deck to 40 with basics in your spells' colours, and click **Submit deck** with at least 40 main-deck cards. **List** shows the stock editor's two lists instead. The client keeps the pool XMage first offered on this device, so after a restart, when XMage sends back the deck as last saved, basics you added still count as added. Jumpstart starts with two packs in the main deck. Review the combined deck and submit it from the same screen. The client saves edits to XMage during deck building so the server can use them when the timer expires.
5. XMage publishes standings and pairings and opens each player's round-one match. Open **Tournament standings** from the game to view the event.

- **Custom cube**. Choose a Cube event and **Cube From Deck**, select **Choose a file…**, and pick an XMage `.dck` file in your system's file dialog. XMage builds boosters from the file's main deck, including repeat copies.
- **Custom Jumpstart**. Choose **Jumpstart Elimination (Custom)**, select **Choose a file…**, and pick a UTF-8 `.txt` file. Write one card entry per line as `QUANTITY SET COLLECTOR_NUMBER Card name`. Separate packs with a blank line. Lines starting with `#` are comments. Two 20-card packs give players a ready-to-submit deck.
- **Computer seats**. Expand **Computer seats**, set the number of bots, and choose from the types the server advertises. Constructed bots use the host's saved deck. Draft bots fill out the draft and concede their matches. Other AI types play their pairings.

Download or import the catalogue before a Limited event to see card names and rules. Known printings display their details, and the server's set and collector number identify every card in the pool.

## Playing and watching

When prompted, choose who plays first by clicking a player's seat or the button in your dock. Each player sees their own opening cards and the public battlefield, life totals, library sizes, and hand counts. Choose **Keep hand** or **Mulligan**. For a London mulligan, click the highlighted cards you want to put on the bottom of your library when XMage asks.

- Click highlighted cards to play lands, cast spells, pay mana, and declare attackers and blockers. When your untapped lands can pay a whole cost, **Auto-pay** (or Space) taps them for you, as MTG Arena does: basics, lands with one "{T}: Add" ability, and dual lands that make one of two colours. Coloured mana comes from lands of that colour, duals after single-colour lands, and generic mana from colourless lands first, then from the colour you have most of, and duals last; XMage picks a dual's colour itself. Costs with Phyrexian or snow symbols, and lands that make any colour or need more than a tap, are left for you to pay; if XMage asks which colour a land should make, you choose. If XMage asks for the same payment again after a land, as when it turned the land down, Auto-pay stops and leaves the rest to you rather than repeat. To have it happen without pressing anything, turn on **Tap my lands for a cost as soon as they can pay it** under **Preferences** → **Game** → **On this device**. Choose a spell's target where it is: click a highlighted creature or other permanent on the table, a spell on the stack, or a player's seat, which glows while that player can be chosen; anywhere on the seat counts, its name too. While you choose, an arrow runs from the spell or ability on the stack to the pointer, as in MTG Arena, and onto a target you may choose under it. While casting, **Cancel** stops the spell, as in the stock client, and Space doesn't press it; in a choice of several targets, **Done** (Space) finishes once you have picked some. Cards to choose from outside the battlefield, such as a library search or piles, open in a window over the table.
- A card with several spells or abilities, or one whose ability needs choosing, opens a menu where you clicked it. Click an entry or press its number. For a modal spell the menu asks again after each mode; Enter takes **Done** once the choice is complete, and Escape cancels.
- In a spell with several targets, the ones you've picked keep a steady ring and a check mark; click one again to unpick it. Hold Ctrl (Cmd on a Mac) while you click to keep priority after the spell or ability goes on the stack.
- A choice from a list, such as a creature type or a card name, opens a window over the table. Type to search; click to select and double-click, **Choose** or Enter to confirm; Up and Down move through the list. Entries from your own deck come first, then those seen this game, then the rest. Resting the pointer on a card name shows the card. A **Remember** box appears when XMage can repeat the choice.
- Rest the pointer on a card to see its picture enlarged beside its text, as in MTG Arena; **Preferences** sets how long it waits. Right-click any card, or click one that isn't a choice, to open the inspector with its picture, rules, and an explanation of each keyword. The inspector follows the card until you close it or press Escape.
- The screen layout is fixed: the table on the left, and a right column with **Chat and log** above the stack. Nothing moves or resizes during play; only cards move, and they resize to fit their space.
- Each player has a fixed area of the table: two players split it into halves, and more players sit two to a line. A sidebar in each area shows the player's name, clock, life, library and hand counts, **Graveyard**, **Exile**, and **Command** buttons, mana pool, counters, designations such as monarch, and match wins. Other players' hands show as face-down card backs. The clock of the player with priority counts down between XMage's updates, as the stock timer does: green while buffer time remains, red under five minutes. Rest the pointer on **Graveyard** to see how many card types it holds, which delirium asks about. The battlefield beside the sidebar sizes its cards to fit, so the board never scrolls. Lands sit at each player's own edge, with creatures and other permanents toward the middle.
- Your dock along the bottom of the table shows XMage's current question on the left and your hand on the right. While XMage waits for you, the dock takes the stock client's tint: blue in a main phase, red in combat, green otherwise. The main answer is a large button, as in MTG Arena, with its key beside it: **Pass**, **Resolve** while something is on the stack, **Attack** or **No attacks**, **Block** or **No blocks**, **Keep hand**, **Done**, or **Confirm**. While you decide on a mulligan, the opening hand shows large over the table. Hand cards keep their size and overlap as the hand grows, and the card under the pointer lifts above its neighbours. Drag a card onto the table to play it, as in MTG Arena, or drop it elsewhere in your hand to move it there; your order stays as new cards join at the right. When XMage asks for payment, a mana colour you hold glows in your sidebar; click it to spend that mana.
- The battlefield shows card images with rounded corners. Tapped cards turn sideways, auras and equipment tuck under the permanent they're attached to, and identical permanents stack. Badges show power and toughness, loyalty, counters, and damage. An X marks creatures with summoning sickness. Keyword abilities such as flying, lifelink, and deathtouch show as icons along the lower frame, as in MTG Arena, and abilities a permanent gained are ringed in blue. Cards glide to new places, fade in when they appear, turn when they tap, and lift under the pointer. Life totals flash and show the change.
- When another player casts a spell, it shows large over the left of the table for two seconds and fades, as MTG Arena shows what an opponent casts; the game log tells the client who cast what.
- The stack, newest first, and revealed cards sit in the right column under **Chat and log**, including a player's top library card while they play with it revealed (Courser of Kruphix, Future Sight and the like). Click a section's title to fold it; the column scrolls when the open sections don't fit. Select **Graveyard**, **Exile**, or **Command** in a player's sidebar to show those cards; a zone holding a legal choice opens by itself.
- Arrows are drawn as light from the acting card, with pulses flowing toward what they affect. During combat, red arrows run from attackers to the player or permanent they attack, and turn grey once the attacker is blocked. Blue arrows run from blockers to the attackers they block. Hover a card to see red arrows to its targets and a blue arrow from an ability's source. Paired cards, banded cards, and auras on players use green, yellow, and magenta arrows.
- The turn line shows each step, as MTG Arena's phase bar does: an amber mark under a step stops there on your turn, and a blue mark over it stops there on your opponents' turns. Click a step to change its stop for the turn under way, or right-click it to set both. Open **Phase stops** for the whole list, the combat and stack stops, how mana is paid, and whether others may ask to see your hand. These preferences are stored locally and sent to XMage.
- At the right end of the turn line, use **Auto-pass** for a temporary skip, with the active one marked, or **Cancel auto-pass** to restore normal stops. **Full control** stops at every step of every turn until you turn it off, as in MTG Arena; your saved stops come back afterwards. **Hold priority** keeps priority after you cast or activate. **Game actions** includes undo, rollback where the server offers it, and conceding the current game.
- Right-click the empty table for the stock client's game menu: pass or confirm, auto-pass, hold priority, full control, phase stops, mana payment, forgetting remembered answers, your deck and sideboard, undo, rollback, and concede.
- Keys work as in the stock client and in MTG Arena, while no text field or menu has the keyboard:

  | Key | Action |
  | --- | --- |
  | Space or F2 | Pass priority, or answer OK or Yes |
  | Enter or F4 | Pass until the next turn, stopping when someone acts |
  | Shift+Enter or F6 | Pass until the next turn, whatever happens |
  | F5, F7, F9, F10, F11 | Pass until the next end step, the next main phase, your next turn, the stack resolves, or the end step before your turn |
  | F3 | Cancel auto-pass |
  | Z | Undo, when XMage offers it |
  | Ctrl+Shift (Cmd+Shift on a Mac), pressed and released | Full control on or off |
  | Ctrl+click (Cmd+click) | Hold priority as you play a card or answer |

  After an undo, the table shows the result when XMage sends its next view.
- Mana costs and symbols in rules text, prompts, buttons, and the log are drawn as symbols, such as {W} for white mana or {T} for tapping.
- Open **Options** in a player's sidebar (**…** when the seat is short). On your own seat it shows your deck and sideboard, switches this game's mana payment (pay from the pool automatically, keep mana already in the pool for manual use, use a land's first mana ability), lets others ask to see your hand or stops them, hides your hand again from everyone you allowed, and forgets remembered replacement-effect, trigger-order, and yes/no choices. On a computer's seat it shows that deck and sideboard; XMage doesn't show other human players' decks.
- Choose **Ask to see their hand** in another player's **Options**. A person sees your request and can accept it; a computer agrees at once. Hands you may see appear in the right column. When someone asks to see your hand, accept or reject in the dialog.
- When a spell divides an amount, such as damage among targets, the dock shows XMage's title and header, a field for each target, and a running total that turns green once it fits; **Cancel** appears only when XMage allows it.
- A yes/no question that XMage can remember offers **Always** next to its answers, so XMage answers it by itself for the rest of the game. When several of your triggers need ordering, each one in the choice window has an **Order** menu to put it, or every ability with the same text, first or last from now on.
- When a match ends, **Victory** or **Defeat** shows large over the table for a few seconds, as in MTG Arena, and then the result shows the game and match outcome, each player's life and match wins, and the game length. Select **Game result** to open it again. Messages XMage sends only to you open in a dialog. If the server reports an error in the game, **Copy report** copies its details with the latest game log lines.
- Use **Chat and log** to switch between match chat and server game events. In the game log, the cards and other objects XMage names are highlighted, as the stock log links them; hover one to see the card as it is in the game, or its printing from the catalogue once it has left. **Emotes** sends one of MTG Arena's phrases, such as "Good luck, have fun!" or "Good game!", as an ordinary chat line every client shows, and **Mute opponents** hides what the other players say in this match; your own lines, server notices and whispers stay. In any chat, `/ignore name` hides that player's talk and whispers and the tables they host, `/unignore name` brings them back, and `/ignore` lists who you ignore; the list is kept per server on this device, as in the stock client. Choose **Watch** on an active table that allows spectators, then **Stop watching** to close that view.
- Several games can be open at once, played or watched. While a game is open, a row of tabs shows **Lobby** (or **Tournament**) and each game; a game whose tab turns amber is waiting for your answer. From the lobby you can join or watch another table while your games go on. **Leave match** or **Stop watching** closes only that game.
- In a constructed match with multiple wins required, the sideboard screen shows the server's timer and lets you move copies between main and sideboard before submitting. As in MTG Arena, the deck and the sideboard show as card pictures in mana-value columns with the deck's curve above; a click moves a copy across, and **List** shows the stock lists. The next game opens when XMage starts it.

See the [feature parity notes](docs/xmage-client-workflows.md#feature-parity) for remaining stock-client workflows.

## Card catalogue

The same window opens on the catalogue with:

```sh
./target/release/xmage-rust catalogue
```

On a fresh data directory, select **Download catalogue** to load the Scryfall Default Cards export; **Preferences** → **Appearance** → **Catalogue from** can name another address instead, a file of Scryfall card objects one a line, plain or gzipped, as Scryfall's bulk files are. Each download or **Refresh catalogue** reads the whole list again, adds what is new and updates the rest, and also fetches the picture index hosted at [mtg.eddinn.net](https://mtg.eddinn.net/): every card, token, emblem, plane and dungeon of XMage 1.4.63 with the address of its picture, built by [tools/picture-links/build-index.py](tools/picture-links/build-index.py) (it finds a picture for 94,862 of XMage's 94,932 cards and 2,778 of its 2,781 tokens, emblems, planes and dungeons). The client looks a card up there when its own matching, below, finds nothing; if the index can't be fetched, the refresh says so and keeps the catalogue it read. After the download, search as you type: the list shows one row per card, with how many printings it has, ranked by how its name matches. An exact name comes first, then names that start with what you typed, then names holding each word you typed as a whole word or the start of one, then names with your words inside a word; cards that match only by set or type come last. Accents, case and punctuation don't count, so "urzas mine" finds Urza's Mine and "lim dul" Lim-Dûl, and when no name matches exactly, close names count, one wrong or swapped letter in a word of four letters or more and two in one of eight or more, so "lightening bolt" and "lighning blot" find Lightning Bolt. "Urza" lists the cards named Urza first, then the rest of Urza's Saga, Legacy and Destiny. A row shows the printing a deck gets (the newest core set or expansion), or the set's own when you browse a set; a card's **Details** list every printing to choose from, newest first. On the full catalogue a search takes about 5 ms. Select **Cards** or **Tokens** to narrow the list. Open **Filters** to show only some colours (the mana symbols, C for colourless), mana values, card types, rarities, or cards legal in a format, like MTG Arena's filters. A card shows when it matches any choice within a group. A catalogue downloaded before the filters existed needs **Refresh catalogue** once to fill in what they use.

Each printing in the results, the deck lists and a selected card's details carries its set's symbol, coloured by rarity as Scryfall and MTG Arena colour it (common in the text colour, uncommon silver, rare gold, mythic orange, special and bonus purple), and the set filter lists each set with its symbol. **Refresh catalogue** keeps the address of each set's symbol from Scryfall's list of sets (1,069 sets, 591 of XMage's 595, on 2026-11-28); a symbol, an SVG on Scryfall's symbol host, is fetched the first time it shows, kept in the catalogue, and drawn with [resvg](https://github.com/linebender/resvg). Set symbols are a nicety: a refresh that can't fetch the list keeps the catalogue it read.

The page of results shows as card pictures, as in MTG Arena's collection; hover a picture for its set and collector number, and click it to open its **Details**. **Pictures** goes back to the page. To browse one set as the stock Card Viewer does, open **Filters**, pick it from **Any set** (type part of its name or code to find it), and page through it in collector-number order with **Previous** and **Next**. The other filters still apply, so a set can be narrowed to its rares or its creatures.

Select a printing to see its picture, fetched from Scryfall and cached as in games, with its cost and rules drawn with mana symbols. To use your own picture instead, choose its face when applicable, paste a direct PNG, JPEG, WebP, or GIF link into **Image download link**, and select **Save image**. The image is stored for that printing and face and opens from disk the next time you select it.

The catalogue also keeps Scryfall's image link for each printing and face. When a card first appears in a match, the client downloads its image from the picture source (Scryfall's image host unless you chose another, below), one card at a time, and stores it in the catalogue, unless **Preferences** has turned downloading off. A card that has left the screen before its turn is skipped until it shows again, so a new page's pictures come first. An image you saved yourself takes priority. A download that fails, as when the network drops for a moment, is tried again after 30 seconds. XMage's names and numbers are matched to Scryfall's as the stock client matches them: names without accents (Anduril for Andúril), one half of a split card, variant numbers ending in `*` or `+` (Scryfall's ★ and †), and, through the stock client's own table of Scryfall pictures ([data/xmage-picture-links.tsv](data/xmage-picture-links.tsv), from XMage under its MIT licence, made by [tools/picture-links/extract.py](tools/picture-links/extract.py)), emblems, planes, dungeons and the tokens, backs and variants Scryfall keeps under another set or number. Measured against XMage 1.4.63's own lists on 2026-11-28, that finds a picture for 94,508 of its 94,932 cards and 2,764 of its 2,781 tokens, emblems, planes and dungeons; nearly all the rest are XMage's own Star Wars set, which Scryfall doesn't have. Select **Refresh catalogue** once to add image links to a catalogue downloaded before this feature. Cards without an image keep a text tile with their name, types, and mana cost.

Pictures come from the source chosen under **Preferences** → **Appearance** → **Pictures from**, the stock client's download sources: Scryfall's normal size (the default, good quality), large (high quality) or small (small files, text hard to read); Wizards' Gatherer by the printing's multiverse ID (low quality, cards only, so tokens still come from Scryfall); or an address of your own with `{set}`, `{number}`, `{name}` and `{id}` (Scryfall's printing ID) in it. XMage's own Star Wars set and Arena tutorial cards come from the stock client's GrabBag pictures on imgur ([data/xmage-grabbag-links.tsv](data/xmage-grabbag-links.tsv)). A picture is kept once downloaded, whatever its source.

**Download pictures…**, beside **Refresh catalogue**, is the stock client's Download images with its sources and lists, word for word. **Images source to download**: 1. wizards.com (low quality, cards only), 2a. scryfall.com BIG, 2b. normal (the default) or 2c. small, 3. GrabBag (the unofficial Star Wars and Arena tutorial cards), and 4. your own address in place of the stock copy-and-paste experiment. **Sets to download**: "- ALL images from selected source (can be slow)", "- MODERN images (can be slow)", "- STANDARD images" and "- BASIC LAND images" for a source of card pictures, "- TOKEN images" for a source of token pictures, then each set the source supports as "Name (CODE, year)", newest first. As in the stock dialog, the queue is XMage's own cards and tokens, those of the chosen sets the source has a picture of, not kept yet unless **Re-download all selected images** is ticked; MODERN is the sets of a Modern-legal type released after 27 July 2003 and STANDARD the Standard validator's sets, and BASIC LAND the Plains, Islands, Swamps, Mountains and Forests. The dialog counts in the background ("Finding missing images..."), then shows "Missing: N card images / M token images" and the queue with its size at the stock sources' average picture size. XMage's sets and what each source supports come from [data/xmage-sets.tsv](data/xmage-sets.tsv), made by [tools/picture-links](tools/picture-links) from the XMage 1.4.63 server's own jars (DumpXmageSets.java) and the stock client's sources; the cards and tokens come from the picture index, so **Refresh catalogue** fetches it first. On 2026-11-28, with Scryfall normal: ALL 93,834 cards and 2,740 tokens, MODERN 34,111 and 1,200, STANDARD 8,746 and 364, BASIC LAND 4,098, TOKEN 2,740; with wizards.com: ALL 32,999 cards; with GrabBag: 354 cards and 14 tokens. The download runs one picture at a time in the background, its progress at the top of the window with **Stop**, and says how it ended when it does.

The SQLite database is stored under `%LOCALAPPDATA%\xmage-rust` on Windows, `~/Library/Application Support/xmage-rust` on macOS, and `$XDG_DATA_HOME/xmage-rust` or `~/.local/share/xmage-rust` on Linux and WSL. Use `catalogue --data-dir DIRECTORY` for a different location. Run `catalogue --sync` to refresh metadata from the terminal, or `catalogue --import FILE` to load a local Scryfall-format JSONL or JSONL.GZ export.

## Deck editor

Open the catalogue window and select **Decks**. Search for a card on the left, select its printing, then set **Copies** and choose **Add to main** or **Add to sideboard**. Each section shows its card count and lets you change quantities or remove a printing.

**My decks** shows every saved deck as a deck box, as MTG Arena's Decks page does: the deck's card, its name, its size, and its format when you have chosen one, with a warning mark when the deck isn't legal there (hover it for the problems). Click a box to open the deck, or the first box to start a new one; **Edit deck** goes back to the open deck. A deck's box shows its most expensive spell until you right-click a card in the **Cards** view and choose **Use as deck box**.

Each entry in the list shows its mana cost beside its name, as MTG Arena's deck list does, and hovering a name shows the printing's picture beside its text. **Sort** keeps the order you added cards in, or sorts by mana value with lands last as MTG Arena does, by name, or by colour. As in MTG Arena's collection, double-click a printing in the catalogue list to add a copy to the main deck, or right-click it to add a copy to the main deck or the sideboard. You can also drag a printing from the catalogue onto the deck, as in MTG Arena and the stock editor: the picture follows the pointer, the editor outlines where it will go, and letting go over the sideboard column adds it there, anywhere else to the main deck.

Enter a deck name and select **Save deck**. Use **Saved decks** to switch decks. The client reopens the last saved or opened deck on launch.

**Import** reads deck lists in the formats the stock client reads: XMage `.dck`, plain or MTGO text, MTG Arena (also Moxfield and Archidekt exports), `.dec`, Magic Workstation `.mwdeck`, MTGO `.dek`, Cockatrice `.cod`, OCTGN `.o8d`, MTGJSON `.json`, and XMage draft logs.

- **From the clipboard** works as in MTG Arena: copy a list anywhere, choose it, and the list becomes a new deck named *Imported Deck* (numbered when that name is taken).
- **From a file…** opens your system's own file dialog: Explorer's on Windows, Finder's on macOS, the desktop portal's on Linux (zenity where there's no portal). Dropping a deck file on the window does the same. On a Linux desktop with neither, the client asks for a typed path instead; on WSL a Windows drive path works there too.
- **Paste or type a list…** opens a box filled from the clipboard, as the stock dialog does. Import it as a new deck or **Add to this deck**.

Cards after an empty line, or under a Sideboard, Commander or Companion heading, go to the sideboard. A card named without a set gets XMage's preferred printing, the newest core set or expansion. Names match without accents, and a two-faced card by its front name. Cards the catalogue lacks are listed in the import's message; hover it to see them all. A `.dck` file keeps entries the catalogue lacks with their original printing.

**Export** copies the deck for MTG Arena or as MTGO text in one click, or as XMage `.dck`. **To a file…** saves it as `.dck`, MTGO `.txt` or Arena `.mtga`, chosen by the file name's extension, and the dialog asks before replacing a file.

**Test hand…** deals a sample opening hand of seven from the shuffled main deck as card pictures; **Draw a card** adds the next one, and **Mulligan** deals seven again and asks you to click a card per mulligan to put on the bottom, as the London mulligan does. **Lands…** adds basic lands from a set of your choice, defaulting to the set your basics already come from. **Suggest lands** fills the deck to the chosen size (60 by default) the way the stock client does: by the coloured mana symbols of your spells, with hybrid symbols split between your colours, less the colours your other lands make.

**Generate…** opens on **Popular decks**, a helper for players starting out or trying a new kind of deck, read on 2026-11-28 and copied once into [data/popular-decks.json](data/popular-decks.json); nothing is fetched while you play. Every card in them is one XMage 1.4.63 has. Two groups:

- **Most played in tournaments**, most played first: every archetype with at least 8 % of its format on [MTGTop8](https://www.mtgtop8.com/)'s metagame pages, in Standard, Pioneer, Modern, Legacy, Vintage, Pauper and Premodern, each with a recent first-place list. Historic comes from Wizards' [Arena Championship 12](https://magic.gg/news/arena-championship-12-historic-metagame-breakdown) (May 2026), the newest Historic data found: of its archetypes above 8 %, only Izzet Phoenix can be played in XMage, with the printed Demilich for Arena's rebalanced A-Demilich; Azorius High Noon and Orzhov Blink play four copies of Arena-only cards in every list. Commander's tournament fields are spread far wider, so Duel Commander and cEDH bring the three most played commanders XMage has, counted over MTGTop8's last two weeks of events, each with its best recent list.
- **Commander precons**: Wizards' ready-made Commander decks of the past year whose cards XMage has, newest first, with lists from [MTGJSON](https://mtgjson.com/) (MIT licence).

Narrow the list to one format with the row above it. Choose a deck to see its colours, format, style and share, a few plain words on how it plays, where the list comes from with a link to it, and its cards; **Use this deck** (or a double-click) opens it as a new deck with that format chosen, to look over and save. A Commander deck's commander is in its sideboard, as XMage keeps it.

**Random deck** makes a random deck as the stock client's generator does: choose colours, a size of 40, 60 or 100, a format the cards must be legal in, singleton, artifacts, non-basic lands or colourless cards, a low, average or high mana curve, and the share of creatures, other spells and lands (38, 21 and 41 % by default). It opens as a new deck to look over and save.

Under the format badges, **Mana curve and card types** shows the main deck's mana curve, as in MTG Arena's deck builder, with creatures and other spells apart; the card types; the coloured mana symbols your spells ask for; and the average mana value. The deck shows its cards: **View** opens on **Cards**, the main deck as card pictures in columns by mana value, lands last, and the sideboard as pictures below it, each with its copies; rest the pointer on a card to see it large with its text, and click it (or right-click) for its menu: add, remove or move a copy to the other section. **List** shows each card with a small picture beside its name, cost, set and copies, sorted as you choose; the picture shows the card on hover and opens the same menu on a click. The view you pick is kept on this device.

The **Formats** row checks the deck in Standard, Pioneer, Modern, Legacy, Vintage, Pauper, Historic, Commander, Oathbreaker and Brawl. A badge is green when the deck is legal, yellow when only its size is off, red when it isn't legal, and grey before **Refresh catalogue** has stored legality data. Hover a badge to see the problems. A catalogue downloaded before 2026-11-28 needs **Refresh catalogue** once: Scryfall's Art Series cards carry a card's name with no legality, and they used to replace the card's rules, so legal cards such as Hogaak, Arisen Necropolis or Invoke Despair failed every format; the catalogue now leaves Art Series cards out. Sizes, copies, singleton rules, commanders and colour identity follow XMage's validators; banned, restricted and legal sets come from Scryfall's current data, so they can differ from an older XMage release's lists, and XMage still checks the deck when it takes a seat. Click a badge to make that the deck's format, as an MTG Arena deck has one: its problems show under the badges, and the cards it concerns turn red in the list.

## Preferences

Select **Preferences** in the header. Changes apply at once and are saved on this device.

- **Appearance**: a dark or light theme, or one that follows the system; the interface size from 70 % to 200 %; how long the pointer rests before card text appears; whether card pictures are downloaded (off, only pictures already kept or saved show, and other cards keep their text tiles); where pictures come from and where **Refresh catalogue** reads the catalogue (**Card pictures and catalogue**, [Card catalogue](#card-catalogue)); and the table's colour (emerald, sapphire, crimson, violet or slate felt), as MTG Arena offers battlefields and the stock client backgrounds. Ctrl and + or − change the size anywhere, and Ctrl and 0 returns to 100 % (Cmd on a Mac). The game table keeps its dark felt in either theme.
- **Game**: whether lands are tapped for your costs without Auto-pay (on this device, off by default); your flag, chosen from the stock client's list of countries, regions and identity flags, which XMage shows other players beside your name (shown, as in the stock client, as its picture, with the name on hover, in the player list, the waiting room and game seats, and in the list you choose from; the 264 pictures are the stock client's own, from XMage under its MIT licence, in [data/flags](data/flags) and built into the client); your phase stops and the game settings XMage keeps for your session, the same as **Phase stops** in a game, plus how targets are chosen for you when only one fits (none, most, or all, as in the stock client) and whether XMage asks for the order of cards put into a graveyard together. They're sent to the server you're signed in to.
- **Keys**: every game key, with the stock client's and MTG Arena's defaults. In a game, F1 or **Keyboard shortcuts** in **Game actions** lists them with the mouse and size shortcuts. **Add a key** waits for the next key, or for modifiers pressed and let go together as a chord; a key taken from another command says so. Click a key to remove it, or restore the defaults.
- **Sounds**: off unless you turn them on. The client plays the stock XMage client's own sounds for the same events: taps, spells and creatures entering, creatures dying, attacks and blocks, auto-pass, the game starting and ending, players joining and leaving, draft picks and timers, and a sound when a game asks you something while it isn't in front of you. With the window in the background, its taskbar entry also asks for attention, sounds or not. Choose the sounds folder of an XMage installation (`mage-client/sounds`, or the installation's own folder). Windows plays them itself; macOS uses `afplay`, and Linux uses PipeWire's `pw-play`, PulseAudio's `paplay` or ALSA's `aplay`.

## Keeping up with XMage releases

XMage servers accept only clients of their exact version, and XMage releases every few weeks: 1.4.62-V1 on 2026-10-03, 1.4.63-V1 on 2026-10-31, and 1.4.63-V2 on 2026-11-17. Each release therefore needs a client update. The release the client speaks is `VERSION` in `src/client.rs`, recorded with the launcher's build name in `tools/xmage-release/known.json`. A test keeps the two in step.

Once a day the **XMage release watch** workflow on ci0 compares them with the latest release on GitHub and with the build the XMage launcher installs from `xmage.today`, which public servers such as Beta follow. When either is newer, the run compares the client's protocol with that release, prints the differences, and fails, so its owner gets mail. The same check runs by hand:

```sh
python3 tools/xmage-release/watch.py
```

```text
Client speaks:    xmage_1.4.63V2 (launcher build 1.4.63-dev (2026-11-17 18-06))
Latest on GitHub: xmage_1.4.63V2
Launcher build:   1.4.63-dev (2026-11-17 18-06)
No new XMage release.
```

The drift check lists every class the client writes whose serialization ID, stream flags, parent, or fields differ in a release, and every enum constant the client sends that the release lacks. It needs a JDK, version 8 or later, and downloads the release archive once, about 255 MB, into `~/.cache/xmage-rust/releases`. XMage is MIT-licensed.

```sh
cargo build --release --locked
python3 tools/xmage-release/drift.py --zip https://github.com/magefree/mage/releases/download/xmage_1.4.63V2/mage-full_1.4.63-dev_2026-11-17_18-06.zip
```

```text
No differences: 43 classes and 69 enum constants match the release.
```

`--release-dir` takes an unpacked XMage install instead. When a release arrives:

1. Run `drift.py` against the archive the watch run names.
2. Set `VERSION` in `src/client.rs` to the new version, such as `1.4.64-V1`. The login handshake and the lobby text take the version from it.
3. Update the class descriptors in `src/jwrite.rs` that the report names, and handle any new enum constants. Run `drift.py` again until it reports no differences.
4. Record the new tag and launcher build in `tools/xmage-release/known.json` and update the version in this README.
5. Run `cargo test --locked`, play a game against the new release's stock server and on Beta, then commit and push.

## Verify

`cargo test --locked` checks Java serialization framing, modified UTF-8, lobby match and deck payloads, list decoding, end-of-game, game-error and sideboard-view callbacks, deck-list grouping, Limited and Jumpstart pools, XMage deck round-tripping, multiface card naming, rules-text entities, server profiles, card image links and image matching, battlefield rows, piles, tapped-card rotation, rounded card pictures, fixed seat regions and card fitting, the hand fan, card and arrow animation, arrows, keyword detection and icon glyphs, player counters and designations, the app icon, the protocol schema export and the version handshake, mana symbols, hand requests, saved match settings, export file names and file dialog answers, and deck storage across database reopen. For a lobby integration check, run `--lobby` against a stock 1.4.63-V2 server with guest login enabled. For a chat check, send a message from a second client after at least two server lease intervals and confirm it appears in the Rust client's output.

Native server support is planned. The stock-client workflows for table creation, the card catalogue, image downloads, and deck editing are documented in [XMage client workflows](docs/xmage-client-workflows.md).
