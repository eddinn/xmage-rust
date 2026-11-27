# xmage-rust

Rust client for XMage **1.4.63-V2** servers. The headless commands read live tables, server capabilities, and lobby chat as a guest. The desktop client supports guest and registered sessions, matches, and Constructed, Draft, Sealed, and Jumpstart tournaments. It also searches printings, displays card and token artwork, and edits local decks. The client requires no Java runtime.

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

Build and launch from a graphical Linux or WSLg session.

```sh
cargo build --release --locked
./target/release/xmage-rust desktop
```

Open **Lobby** and enter a username. Include a password to sign in on a server that requires an account. Leave the password empty to connect as a guest on servers that allow it. **Create account** and **Reset password** use the selected server's email service. The client remembers the server and username locally after a sign-in. It keeps the password in memory for the active session.

On a fresh install, the server field starts at XMage Beta. Enter another compatible host and port or choose a saved entry under **Recent servers**. If the connection drops, use **Reconnect** to ask XMage to restore the waiting room or match. The server can expire disconnected sessions.

The table list refreshes automatically. Search by table, format, game mode, or host, or use **Open seats only**. **Lobby chat**, **Players**, and **Match history** open the live chat, searchable roster, and published results.

- **Create match** lets you choose a game mode and deck format advertised by the server, a seat count within the selected mode's limits, and a saved deck. The connection seats the host using that deck. A table password is optional.
- **Join** opens the selected table's deck picker. Select a saved deck and enter the table password if it is private.
- The waiting room opens on XMage's `JOINED_TABLE` callback and updates the seat list. Players can chat in the waiting room and the host can reorder seats. Once the table is ready, the host selects **Start match**. XMage then opens the **Match** view for each player.

Under **Match options**, choose a clock, priority buffer, mulligan rule, starting life or hand size, eligibility limits, and other table settings. The default clock is 25 minutes with no buffer. If the server advertises computer opponents for matches, expand **Computer opponents** to give each computer seat a saved deck and skill level.

## Tournaments

1. Choose **Create tournament**. Select a server-advertised Constructed, Booster Draft, Sealed, or Jumpstart event. Choose the number of seats and the event settings. For Constructed, choose a saved deck and format.
2. Join a tournament from its live table row. The server supplies cards in Draft, Sealed, and Jumpstart. When all seats are filled, the host chooses **Start tournament**.
3. In Draft, choose a card and click **Pick selected card** before the timer runs out. The screen shows your picks, pack, and pick number. Hover cards or select one to read its details from the local catalogue.
4. In Draft and Sealed, move cards from your pool to the main deck, add basic lands, and click **Submit deck** with at least 40 main-deck cards. Jumpstart starts with two packs in the main deck. Review the combined deck and submit it from the same screen. The client saves edits to XMage during deck building so the server can use them when the timer expires.
5. XMage publishes standings and pairings and opens each player's round-one match. Open **Tournament standings** from the game to view the event.

- **Custom cube**. Choose a Cube event and **Cube From Deck**, paste the path to an XMage `.dck` file, and select **Load**. XMage builds boosters from the file's main deck, including repeat copies.
- **Custom Jumpstart**. Choose **Jumpstart Elimination (Custom)**, paste the path to a UTF-8 `.txt` file, and select **Load**. Write one card entry per line as `QUANTITY SET COLLECTOR_NUMBER Card name`. Separate packs with a blank line. Lines starting with `#` are comments. Two 20-card packs give players a ready-to-submit deck.
- **Computer seats**. Expand **Computer seats**, set the number of bots, and choose from the types the server advertises. Constructed bots use the host's saved deck. Draft bots fill out the draft and concede their matches. Other AI types play their pairings.

Download or import the catalogue before a Limited event to see card names and rules. Known printings display their details, and the server's set and collector number identify every card in the pool.

## Playing and watching

When prompted, choose who plays first. Each player sees their own opening cards and the public battlefield, life totals, library sizes, and hand counts. Choose **Keep hand** or **Mulligan**. For a London mulligan, click the highlighted cards you want to put on the bottom of your library when XMage asks.

- Use highlighted cards, players, and prompt controls to play lands, cast spells, pay mana, choose targets, and declare attackers and blockers. The battlefield shows public zones, tapped cards, the stack, and combat assignments. Hover a card for rules, game details, and artwork saved for its printing and face.
- Open **Phase stops** to choose when to keep priority on your turn and your opponents' turns. These preferences are stored locally and sent to XMage. Use **Auto-pass** for a temporary skip or **Cancel auto-pass** to restore normal stops. **Game actions** includes undo, rollback where the server offers it, and conceding the current game.
- Use **Chat and log** to switch between match chat and server game events. Choose **Watch** on an active table that allows spectators, then **Stop watching** to return to the lobby.
- In a constructed match with multiple wins required, the sideboard screen shows the server's timer and lets you move copies between main and sideboard before submitting. The next game opens when XMage starts it.

See the [feature parity notes](docs/xmage-client-workflows.md#feature-parity) for remaining stock-client workflows.

## Card catalogue

Open the desktop viewer from a graphical Linux or WSLg session.

```sh
./target/release/xmage-rust catalogue
```

On a fresh data directory, select **Download catalogue** to load the Scryfall Default Cards export. After the download, search locally by name, set, collector number, or type. Select **Cards** or **Tokens** to narrow the list.

Select a printing, choose its face when applicable, paste a direct PNG, JPEG, WebP, or GIF link into **Image download link**, and select **Save image**. The image is stored for that printing and face and opens from disk the next time you select it.

On Linux and WSL, the SQLite database is stored under `$XDG_DATA_HOME/xmage-rust` or `~/.local/share/xmage-rust`. Use `catalogue --data-dir DIRECTORY` for a different location. Run `catalogue --sync` to refresh metadata from the terminal, or `catalogue --import FILE` to load a local Scryfall-format JSONL or JSONL.GZ export.

## Deck editor

Open the catalogue window and select **Decks**. Search for a card on the left, select its printing, then set **Copies** and choose **Add to main** or **Add to sideboard**. Each section shows its card count and lets you change quantities or remove a printing.

Enter a deck name and select **Save deck**. Use **Saved decks** to switch decks. The client reopens the last saved or opened deck on launch.

Choose **Import .dck** or **Export .dck** and paste the file path. On WSL, you can also paste a Windows drive path. Export requires explicit permission to replace an existing file. Imported entries missing from the local catalogue remain in the deck with their original printing identifiers.

## Verify

`cargo test --locked` checks Java serialization framing, lobby match and deck payloads, list decoding, modified UTF-8, XMage deck round-tripping, multiface card naming, and deck storage across database reopen. For a lobby integration check, run `--lobby` against a stock 1.4.63-V2 server with guest login enabled. For a chat check, send a message from a second client after at least two server lease intervals and confirm it appears in the Rust client's output.

Native server support is planned. The stock-client workflows for table creation, the card catalogue, image downloads, and deck editing are documented in [XMage client workflows](docs/xmage-client-workflows.md).
