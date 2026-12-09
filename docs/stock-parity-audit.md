# Stock client parity audit

On 2026-12-08 the owner asked whether the client has every function of the stock XMage client, and required that it does ("all functionality must be identical"). The earlier [stock client study](stock-client-study.md) had read about 45 of the stock client's files. This audit reads all of them.

## Scope

The owner's rule (2026-12-08): this project does not ship a server, so server-specific work is not ours. The audit covers the player client and everything the client sends to or receives from the server. The stock admin console (`Mage.Server.Console`, a separate program) and server-side behaviour are out of scope.

## How it was done

- **Source:** the stock client at tag `xmage_1.4.63V2` (commit c5a5215): 293 Java files, 87,149 lines in `Mage.Client/src/main/java`, plus the view classes in `Mage.Common/src/main/java/mage/view`.
- **Groups:** the files were split into ten groups with no overlap, from preferences to card drawing. Each group was read whole by a research helper. For every user-visible function, the helper recorded where stock does it and where this client does, with a verdict. The ten tables hold 1,138 rows.
- **Checks:** every MISSING, PARTIAL, DIFFERENT and UNVERIFIED row was then checked again in both codebases before it counted. Several helper verdicts were wrong, and those are listed below as false alarms.
- **Two mechanical checks:**
  - Server callbacks: all 43 are handled except the four `REPLAY_*` callbacks (server-saved replays). `GAME_REDRAW_GUI` is only used inside the stock client.
  - View fields: 114 fields the server sends are never named in our source. Some are read under names built at run time, so that list only pointed at places to check.

The working files (briefs, the ten group tables, the field list and the verified list) are kept outside the repository, in `~/claude-wok/xmage-rust/audit/`.

## Errors found in the earlier study

- **Ability picker (1.8):** the stock cancel key is **Backspace**, not Escape (`components/ability/AbilityPicker.java:471-472`; the stock comment says Escape can be lost to an exile window).
- **Network tab (4):** the stock tab holds only the proxy, which the client forces to None (`dialog/PreferencesDialog.java:3362-3365`). It doesn't hold the server, port and user name.
- **Gaps by priority (7):** the list there is not complete. This audit replaces it.

## False alarms

Rows that looked like gaps but are not:

- **Chat commands:** `/h`, `/w`, `/pings` and `/fix` run on the server (`Mage.Server ChatManagerImpl.java:204-339`), and this client sends chat text unchanged. Only the stock help line is missing (stage 1).
- **User requests:** the server only ever sends three request actions (rollback accept and deny, see hand; `GameSessionPlayer.java:160-179`), and all three are handled. The stock client's other requests are its own confirmation dialogs.
- **Priority clock:** the stock clock colours are drawn (green while buffer time lasts, red under five minutes; `game_ui/widgets.rs:1072-1126`).
- **Stop watching:** it asks first (`lobby_ui.rs:3684`).
- **Three-button requests:** they are read (`wire.rs:500-507` builds the field names).

## Choices for the owner

These are different by design, or were never decided. There are nine. Each needs a yes or no before it is built or kept:

1. **Default phase stops.** Stock turns every phase stop on for both turns, and has "stop on any main step", "stop on any end step" and "stop when an object joins the stack" off. This client stops only at Main 1 and Main 2 and has those three on (`game.rs:384-395`, unchanged since the first commit). A change would affect only new players' defaults.
2. **Drawn card frames.** Stock can draw cards itself (render modes MTGO, M15, Retro), with options for card names on cards, ability icons, playable icons and the ability text overlay. This client always shows pictures.
3. **Zones as windows.** Stock opens graveyard, exile, revealed, looked-at, sideboard and companion cards in windows. This client shows them in the seat and the right column, with the same cards and clicks.
4. **Themes and backgrounds.** Stock has six colour themes, its own app and battlefield background pictures, and a random-background folder. This client has dark, light, follow system, and five table colours.
5. **About and What's New windows.**
6. **Card back.** Drawn here; stock downloads `cardback.jpg`. **Decided 2026-12-08 (owner): face-down cards show the original Magic card back.** Done: Scryfall's card back, kept as `card-back.jpg` in the pictures folder (the stock folder's `default/cardback.jpg` first when in use), on face-down cards everywhere and in other players' hand fans.
7. **Server-saved replays.** Stock can ask the server to replay a finished game (six requests, four `REPLAY_*` callbacks, Replay on finished matches). It works only on a server with `saveGameActivated`, which is off by default, and upstream marks it as outdated. This client records games itself instead. Should the stock route be built as well?
8. **Scryfall "slow down" (HTTP 429).** Stock stops the run. This client waits 30 seconds, as Scryfall's own rules ask, then tries again.
9. **Smaller design differences:**
   - "Always" answers sit in a menu instead of a right-click on Yes/No.
   - Trigger-order options sit in a menu.
   - Target arrows are always drawn.
   - A chat card click opens a window.
   - Deck cards move by menu as well as by drag.
   - Preferences save at once, with no Exit-without-saving.

## Gaps, in the proposed fix order

Each stage is built, tested, seen live and reviewed before the next one starts, and rc.12 waits for all of them. The letters after each item name the audit group and its row numbers: A preferences, B1 lobby dialogs, B2 game dialogs, C game screen, D card areas, E card drawing, F deck editor, G lobby and main window, H pictures, I utilities.

### Stage 1: game play

1. **Done 2026-12-08.** **Your own face-down permanents** (morph, manifest, disguise, cloak) show only "Face-down card". The server sends the controller the real card as `original`, and the client drops it. (E-21; `game.rs:1059-1072, 1162-1166`; stock `PermanentView.java:58-83`)
2. **Seen on archvillain 2026-12-08.** **Phased-out permanents** are drawn as present. Stock hides them (`isPhasedIn`). (C-123, E-23) Review fix: a phased-out permanent opens in the inspector on a right-click (seen: Grizzly Bears under **Phased out**), and the card hints window lists it with the battlefield, as stock does (unit-tested).
3. **Seen on archvillain 2026-12-08.** **Split, adventure, omen and modal double-faced cards:** read each half's name, cost, type line and rules (`leftSplit*`, `rightSplit*`), and show both halves in hover text and the inspector. (E-66, I)
4. **Seen on archvillain 2026-12-08.** **Server card icons** (`cardIcons`): the X value, "has N targets", commander, ring-bearer, face-down, restrictions, ability icons, and the "+N" fold. (D-63..68, E-40..43) Seen: the X value and the target count. The commander, ring-bearer, face-down and restriction icons rest on unit tests, as no test card brought them. Review fix: the keyword row lacked Defender and Crew, two of XMage's 14 ability icons; both are added, and the row now also takes any ability icon XMage sends that the rules text doesn't show as a keyword line (seen: Wall of Omens, Smuggler's Copter).
5. **Seen on archvillain 2026-12-08.** **Mutate:** a marker, plus a window with the cards under the creature. (D-112, E-8) Live checking found the count one too high and the creature listed among its own cards: XMage's list (`PermanentImpl.mutationsForView`) already holds the top card, so the badge counts the list as sent and the window shows it top first; fixed and seen again.
6. **Seen on archvillain 2026-12-08.** **Copy marker,** and a view of the copied card. (E-7) Review fix: a token copy's original is the token itself, so it shows only its **Copy** tag, not the same card again (seen: Cackling Counterpart's copy of Wall of Omens). Only for a token: a card that keeps its name while copying, as Lazav, Dimir Mastermind, still shows its own card (unit-tested).
7. **Seen on archvillain 2026-12-08.** **Flip cards** turned 180° when flipped; a transform animation; a face toggle on the card; mouse-wheel enlarge (up for this face, down for the other face). The stock buttons at a card's top left (day/night face toggle, copy source, mutate) are drawn too. (E-4..6, G-131) The transform animation was not seen live. Review fix: the wheel's page goes when the pointer leaves the card, so the next hover starts on the card itself (seen with a mutated Grizzly Bears).
8. **Seen on archvillain 2026-12-08.** **Power and toughness colours:** compare with `originalPower`/`originalToughness` (the base after effects), not the printed card. (E-28)
9. **Seen on archvillain 2026-12-08.** **Separate highlights** for playable cards, legal targets, selected cards, and creatures that can attack or block. (E-17..20)
10. **Seen on archvillain 2026-12-08.** **Hover text:** owner and controller tags; ability type ("Triggered Ability") and a token mark; colour indicator; rarity-coloured set symbol; "Missing image" line. The missing-image line follows a new Preferences box, off by default as in stock (A-5). (E-11, E-32, E-77, E-88, I) Not seen live: owner and controller tags (no card changed control in the test) and the missing-image line. Review fix: the missing-image line also shows when the table has no picture for the card (seen: "Missing image: DDK #4").
11. **Seen on archvillain 2026-12-08.** **Mana symbols** `{H}`, `{TK}`, `{P}` and `{|}`; mana symbols in chat. (E-72..76) Review fix: `{|}` now drops only the cost's colour symbols right before it, not the text before them; a typed `{|}` stays text (seen: "look {G}{|}{2} and {|} x" showed "look ② and {|} x").
12. **Seen on archvillain 2026-12-08.** **"Always" by ability:** besides the text variant, answer "always" for this ability (`REQUEST_AUTO_ANSWER_ID_YES/NO` with `originalId#message`). (C-49)
13. **Seen on archvillain 2026-12-08.** **Hold Alt+1** to use first mana abilities, off on release. (C-70) One change from stock, a fix: let go, the mode goes back to what it was, where stock always turns it off, even when it was on from the menu, and its menu then still shows it on.
14. **Seen on archvillain 2026-12-08.** **Ability menu:** Backspace cancels; the mouse wheel moves the highlight. (D-85, D-86)
15. **Seen on archvillain 2026-12-08.** **Prompt titles:** keep card links, so names in choice and number prompts show the card on hover. (B2-70, B2-81)
16. **Seen on archvillain 2026-12-08.** **Amount prompts:** a mana symbol and colour name for W, U, B, R, G; number prompts say "from MIN to MAX". (B2-86, B2-82)
17. **Seen on archvillain 2026-12-08.** **Ctrl+click Done** in a select prompt sends 0. (C-42) As in stock, a Ctrl+click also holds priority whatever it answers (`GamePanel.handleEvent` sends `HOLD_PRIORITY` on every Ctrl+press, and XMage drops the hold at its next priority check), so Ctrl+click on Yes while casting keeps priority after the spell. Seen in the trace: a hold then the land for a Plains, and 0 for Resolve; a review change after that check restored the hold on Resolve, as stock sends it.
18. **Seen on archvillain 2026-12-08.** **Turn control:** the messages "You control other player's turn" and "You lost control on other player's turn". (C-76) Worded "You control another player's turn. Their hand shows in the column …" and "You no longer control another player's turn.", clearer than stock's "You control other player's turn" and "You lost control on other player's turn". The release message rests on a unit test.
19. **Seen on archvillain 2026-12-08.** **Chat lines:** time and turn ("T3") on each line, and the server's message colours. (C-135, C-136) Live checking found the game log lines had neither time nor turn; they now start "20:40, T2.M1: " as stock's, and XMage's orange lines are orange. A player's talk line has no turn, as stock's server sends it without the game (`MageServerImpl.java:508`).
20. **Coded 2026-12-08; unit-tested, not seen live.** **Server messages** (`SERVER_MESSAGE`, `SHOW_USERMESSAGE`) stay until closed, like errors. (C-12, C-13) A live check needs a server operator's message, which is server side.
21. **Seen on archvillain 2026-12-08.** **Chat start message:** the stock list of hotkeys and chat commands. The game chat's keys come from your keymap and match the F1 list; the lobby's gives the picture download, `\list`, your ignore list and the profanity whisper; the tournament's is the stock text. No start message on a replay or a waiting room, as in stock. (C-10, I)
22. **Seen on archvillain 2026-12-08.** **Card hints helper window:** Game actions → Card hints helper, up to five at once (a sixth brings the last to the front); player filter (all, you, each other player), Hints and Cards grouping, search by any word in player, zone, card, id or hint, and a clear button; card ids and names show the card on hover; XMage's helper emblems (`myHelperEmblems`) are decoded for it. Two changes from stock, both fixes: a player's cards met twice (your hand, then your battlefield after another player's) stay under one heading, where stock dropped the first part; ids after a hint go in the order they read, where Java's signed order put "[800]" before "[100]". (B2-15..22, C-83) Review fix: card ids of XMage's helper emblems show the decoded emblem on hover (seen: "Helper Emblem, Day or night").
23. **Seen on archvillain 2026-12-08.** **Short card lists** (under 10 cards) sorted by name, as are the scry and surveil halves and the two piles, all of which stock draws with `CardArea`. (D-8)
24. **Seen on archvillain 2026-12-08.** **Hold priority from the keyboard:** Ctrl+Enter or Ctrl+Space (Cmd on macOS), as well as Ctrl+click. (stock `GamePanel.java:3158-3191`; Rust `table.rs`, `hold_priority_key`)
25. **Seen on archvillain 2026-12-08.** **Hold Alt+E** to enlarge the card under the pointer at once, and **Alt+S** for its other face or the card it really is (face down or a copy), as stock's `ENLARGE` and `ENLARGE_SOURCE` keys; let go, the preview waits for the pointer to rest again. (stock `GamePanel.java:2619-2661`) Review fix: letting go with the pointer at rest also starts the wait again (layout test, which fails without the fix; a screenshot takes 2 s, longer than the longest delay, so it can't be seen live).
26. **Seen on archvillain 2026-12-08.** **Trigger order "always last":** after "always last" for the ability or for its text, the client sends a null answer, as stock does. The server (`HumanPlayer.chooseTriggeredAbility`, lines 1568-1650 of tag xmage_1.4.63V2) then builds the list again without that ability, and picks by itself when one is left. Before, the old list stayed up with the ability still in it. Live checking found the client refused the server's question that follows ("XMage has updated the game prompt"); the refreshed trigger picker now takes it, and the next cast asked nothing.

### Stage 2: lobby, tables, tournaments and drafts

Built 2026-12-09 and checked on archvillain against the stock 1.4.63 server in test mode, with computer players. "Seen" means seen on screen there; the rest rests on unit tests, as the note says.

1. **Seen on archvillain 2026-12-09.** **Deck type against game type** when creating a table or tournament (Commander, Freeform, Brawl, Tiny Leaders, Momir, Oathbreaker), both ways, with the stock messages word for word (`NewTableDialog.checkMatchOptions`). Seen: Commander Two Player Duel with Limited gave "Deck type Commander needs also a Commander game type". (B1-41, B1-63)
2. **Coded; unit-tested.** **Draft pick protection:** for 1.5 s after a new pack (100 ms on a test-mode server, as stock), a double-click only marks the card. Double-click picks were seen working through a whole draft; the guard itself is too short to catch on a screenshot. (G-115)
3. **Coded; unit-tested.** **User requests** are queued, not overwritten. Review round 1 found the connection still kept only the newest, so answering the older one failed and left its dialog stuck; the connection now keeps them all (unit-tested). A live check needs two requests at once from other humans. (B1-85, B1-86)
4. **Seen on archvillain 2026-12-09.** **Seat moves** are enabled only in Ready to start. Seen: moving your seat below a computer's. (B1-75)
5. **Seen on archvillain 2026-12-09.** **Waiting room:** Rating, Player Type and History for each seat. (B1-73)
6. **Seen on archvillain 2026-12-09.** **Tournament option** "play as single game", with the stock warning above six players (seen: "Warning, in single game mode you can choose 6 human/ai players but selected 8"); draft bots don't count, as stock. Swiss rounds at least 3 above four players (unit-tested). (B1-57, B1-52)
7. **Seen on archvillain 2026-12-09.** **"Wait for me"** on exit keeps games running; session restore after a restart; auto-connect. Seen: closing with a waiting table asked "Confirm exit" with **Cancel**, **Wait for me** and **Quit from 1 table**; after **Wait for me** and a restart of the client, connecting brought the waiting room back; with **Automatically connect** ticked, a restart connected by itself. Review round 1 found a match left with **Wait for me** between games came back without its sideboarding (XMage restores only the offer, no game); it now opens, held for the match's next game (unit-tested). Seen after the fix: **Wait for me** during sideboarding, a client restart and a connect reopened the sideboard with its time left; submitting it started game 2 in its place, and the match finished with its full length. (B1-89, B1-8, G-13, G-20, G-22)
8. **Seen on archvillain 2026-12-09.** **Connect:** the stock messages, shown on the turned-off **Connect** button; default port 17171; Enter connects. Seen: "Please provide a user name", "Invalid port number" for port 0, and Enter connecting. The empty server message and the default port are unit-tested. Review round 1 found **Create account** and **Reset password** without the default port; they now add it as **Connect** does. Seen after the fix: **Email reset code** for "127.0.0.1" tried 127.0.0.1:17171. (B1-5, B1-16)
9. **Seen on archvillain 2026-12-09.** **Tables list:**
   - Info (`additionalInfo`, whole on hover), created or started age, match or tournament mark, and round or pick status (`tableStateText`). Seen: "🏆 Tournament · gamma, Computer - mad 1, … · Casual · Pack 1, pick 5 · Started 1 min ago".
   - Double-click a row to run its action (unit-tested).
   - Sort by any stock column, either way, kept on this device.
   - Tournament **Show** for any running tournament, spectators allowed or not, through `roomWatchTournament`; on your own tournament it brings its screen back. Seen both: our own draft reopened, and another event watched after withdrawing.

   (G-41..60, G-67, I)
10. **Seen on archvillain 2026-12-09.** **Finished matches:** the stock Duration column (h:mm:ss), start and end on hover, sort by any column, refreshed every 30 s while the page is open. Review round 1 found no End time sort; added, and the list opens by End time, newest first, as stock's does (unit-tested; seen: "Sort: End time" with the latest match on top). (G-74, G-76)
11. **Seen on archvillain 2026-12-09.** **Message of the day:** `serverGetPromotionMessages` (a zipped list) at connect and every 5 minutes, shown above the tables with links: web addresses, and "www." ones opened with http://, as stock `URLHandler` finds them (review round 1 found the second kind missing; unit-tested). Seen: the lab server's "Server uptime …" message. **Next message** is unit-tested: the lab server has one message. (G-28, G-78, I)
12. **Seen on archvillain 2026-12-09.** **Players list:** MQP, TQP, ping, and the stock Games heading with threads and limit ("Games 0 ( limit: 10)", stock's text), sort by any column, refreshed every 10 s while open. (G-82..87)
13. **Seen on archvillain 2026-12-09.** **Draft screen:**
    - "Pack 1 · Pick 5", "Card #5", the clock orange from 30 s and red from 10 s, pack checkboxes with "Pack 1: TRK - Star Trek", and the seat table with the passing direction.
    - Picks as a list, or as cards sorted by the stock **Sort by**, with piles. Seen: Card Type piles. Review round 1 found two piles off stock's comparators: Card Type merged artifact creatures with creatures, and Name made one pile; now each card type list and each name has its own pile, as stock's `getCategoryName` (unit-tested; seen: "Artifact, Creature", "Artifact" and "Creature" piles, a pile per name, and the EDH Power Level piles "EDH: 0", "EDH: 1", "EDH: 3"). Review round 2 found Color still in WUBRG order; it now follows stock `ObjectColor.compareTo` (colorless, black, blue, green, red, white, then one multicolored pile), and Color Identity gives each colour combination its own pile in stock's hash order (unit-tested). Writing these notes found the **EDH Power Level** sort missing: it is stock's own rules-text score (`CardViewEDHPowerLevelComparator`), now ported rule for rule and name for name in `edh_power.rs` (unit-tested; stage 3 item 5 uses it for the deck editor). It reads the catalogue's rules text, where stock reads XMage's, so a card whose wording differs between the two can score differently.
    - The select sound on a pick and on each pack that replaces one still shown, as stock `DraftGrid` (unit-tested; sounds stay off at night). Live checking found the second case missing; added. Review round 1 found the first pack sounding, where stock's empty grid keeps it silent; fixed.

    (G-108..110, D-57..59, I)
14. **Seen on archvillain 2026-12-09.** **Tournament screen:**
    - Start and end time ("running..."), the state line "Dueling (0:00:14)", counting each second.
    - Flag, state, points, results and History for each player. Live checking found the state shown only on hover and an empty result leaving a stray "·"; both fixed, and seen after the fix: "Finished (Winner) · 6 points · R1 gamma [1-0] …", "Eliminated · 0 points · …".
    - **Close window**, a **🏆 Tournament** tab to bring it back, and a 2 s refresh. Review round 1 found two gaps: Close window during the draft hid its running clock, where stock's draft and deck editor stay open, so it is now offered on the standings only; and the lobby behind it refused every new seat, where stock's lobby stays usable, so matches can now be created, joined and watched beside the tournament. Seen after the fix: no Close window during the draft or deck building; on the standings it showed the lobby, where a match against a computer was created and played. Watching beside it is not seen live (the same check). Review round 2 found three more gaps beside a tournament, all fixed and unit-tested: the lobby chat still refused messages; after **Wait for me** and a restart, a match played beside the tournament wasn't reopened (XMage announces the tournament before the games); and closing the client with only a restored sideboard open didn't ask first, nor did **Quit from N tables** leave that match. Fable's round 2 found three more, also fixed and unit-tested: a waiting room's ⏳ tab didn't bring it in front of an open tournament; a match beside it sideboarding hid the tournament's next draft or deck building with its clock (the tournament's tab now shows it, the match's tab the sideboard); and a spectator view that didn't reopen after a reconnect dropped your own tournament from the screen. Seen after the fix on archvillain 2026-12-09: the ⏳ tab brought a waiting room in front of the tournament, and a lobby chat line sent with a tournament game running showed ("gamma: chat-beside-tournament"); no errors in trace-213. The sideboard-over-draft order, the restart and the spectator view are unit-tested only.

    (G-97..107, I)
15. **Seen on archvillain 2026-12-09.** **Window attention:** game start and a pick due, with the window behind another, flashed the taskbar entry. Players joining or leaving and "The game can start" count human seats only (unit-tested; a live check needs a second human). (D-119..121, B1-79, I)
16. **Seen on archvillain 2026-12-09.** **Window title** "XMage Rust  Client: 0.2.0-rc.11  Server: 1.4.63-V2", and "<not connected>". (G-1, G-3)
17. **Seen on archvillain 2026-12-09.** **Game end:** game and match length in h:mm:ss with start and end on hover, and the server's score. Seen: "Game length · 0:00:32 Match length · 0:00:32", "Score · Computer 1 [1-0], gamma [0-1]". (B2-60..63, I)
18. **Seen on archvillain 2026-12-09.** **`draftQuit`** when withdrawing during a draft, after stock's question "Are you sure you want to quit the draft tournament?". The server logged "draft player gamma quit, no other humans - draft tournament aborted": the same `TournamentController.quit` as `tournamentQuit`. (G-122)
19. **Seen on archvillain 2026-12-09.** **Smaller items:**
    - Tooltips on match options, the stock dialog's text (seen on the clock).
    - Why Create is off, on hover (seen: "Give the table a name.").
    - **Generate deck…** in the table forms. Live checking found it could pick cards XMage lacks (the server would refuse the deck); it now draws only XMage's printings, as the stock generator does, which also fixes the Decks tab's generator. Review round 1 found it made a 60-card singleton for a Commander or Brawl table, which XMage refuses without a commander; it is off for formats with a commander until stage 3 item 11 brings the generator's Commander option (seen: off at a Commander table, with its reason on hover).
    - The reset e-mail, kept per server host (seen after closing and opening the dialog).
    - Stock defaults: "Game", Two Player Duel, Limited, computer skill 2; "Tournament", Sealed Elimination, 4 seats for a draft and 2 otherwise, the newest set with boosters (TRK). Live checking found **Load default settings** still took the first format; fixed.

    (B1-28, B1-33, B1-37, B1-46, B1-47, B1-50, B1-69)

Stage 2 changes from stock, kept on purpose:

- No tray icon or balloon. The taskbar flash and a lobby notice stand in for the tray blink and its messages.
- "The game can start" also sounds when computer seats fill the table. Stock compares the human count with the seat count, so with any computer seat it never fires.
- No exit or disconnect question with no tables, or with the connection already lost; there is nothing to keep.
- The Playing filter counts Starting tables as active. Stock's Active filter (`Dueling|Constructing|Drafting|Sideboard`) hides a table while it starts.
- The table type filter reads the table's tournament and Limited flags where stock matches the game type's name (`Two|Commander|Free|Tiny|Momir`, `Constructed`, `Booster|Sealed|Jumpstart`); on 1.4.63's game types both give the same rows.
- Finished matches are on the **Match history** page, refreshed while it is open, where stock shows them under the tables behind its Finished toggle. The table rows have no resizable columns, so there are no widths to save.
- Generated decks are saved to your decks, where stock writes a temporary file.
- Unsorted picks keep stock's name order.
- The end of a tournament brings back a closed tournament screen, to show the result.
- One tournament at a time: joining, creating or showing a second asks you to withdraw from the first. Matches beside it, to play or watch, are fine.
- Message of the day links open only web addresses; stock's `URL` would also take kinds such as file: links, which a server's message shouldn't open here.
- Auto-connect connects as a guest when no password is kept, as the client never stores passwords.

### Stage 3: deck editor

1. **Deck grid:**
   - Select cards by click, Shift, a dragged box or a column label.
   - Drag inside the grid and between deck and sideboard.
   - Select By (types with counts, Multiples, text).
   - Hide selected and Show all; invert; select same.
   - Double-click to delete or move, with Alt.

   (D-26..36, D-40, D-41, D-53)
2. **Sorts:**
   - All seven stock sorts, plus No Sort.
   - Colour Identity as its own sort (`deck_editor.rs:278` maps it to colour).
   - Creatures in a separate first row; the card size slider; the layout saved with the deck.

   (D-23, D-25, D-49, D-51, I)
3. **Mana Analyser:** a pie of mana symbols, basic land types, mana sources, and a colour-stacked bar by mana value. (D-42..46)
4. **Bling and Old version** buttons. (D-47, D-48)
5. **Commander Bracket 1–5 and EDH Power Level** badges; the EDH power sort. (D-101, D-102, I)
6. **Search:**
   - Mana symbols such as `{W}` and exact "quoted" text (`card_search.rs:203-211` strips both).
   - Names, Types and Rules checkboxes.
   - Match count; Sort by and Piles for results.
   - Clear button.

   (F-56, F-57, F-59, F-60, F-71, F-72)
7. **Filters:**
   - Alt-click (only this) and Ctrl-click (all others).
   - Rarity Special and Bonus; Penny Dreadful.
   - Several sets at once, with search and Clear.
   - Set groups (Extended, Frontier, blocks, Joke, Custom).
   - Open Booster and Clear.

   (F-47, F-49, F-51..55, B2-32..36)
8. **Catalogue to deck:** select several and add them all; the double-click hint. (F-61, F-62, F-70)
9. **Limited:**
   - Colour, type and rarity filters on the pool.
   - Add lands with Random lands, full-art only, snow basics, random printings and the deck's sets.
   - A delayed "Submit in 1 min".
   - Save a viewed limited deck.

   (F-67, B2-5..13, F-28, F-137)
10. **Files:**
    - Write `.dck_info` (stock writes it, `DeckEditorPanel.java:1459-1473`). Whether stock also reads it depends on `DeckImporter`, which is not in the source tree; check before building a reader.
    - An export preview with a format choice and Copy.
    - A Paste button on import; dropped plain text.

    (F-6, F-11, F-14, F-16, F-17)
11. **Generator:** Commander option, random colour "X", remembered choices, linked sliders, and Reset that resets the curve. (F-92..104, I)
12. **Collection viewer:** 3×3 and 4×4 views, set tabs with next and previous, set caption, "N cards of M are available", numbers under cards, draft rating; natural collector-number order. (F-120..128, I)
13. **More legality formats:** stock checks 15, Rust 10. Missing: Frontier, Historical Type 2, Penny Dreadful Commander, European Highlander, Canadian Highlander. Label local checks as local; "no data" never means legal. (F-84)

### Stage 4: preferences and files

1. **Tooltip delay:** 0 to 5,000 ms, 0 turns card pop-ups off, and new players start at 300 ms. (A-6, D-75)
2. **Sizes:** dialog font, chat font, editor and draft cards, the card pop-up, the player panel, the battlefield, hand and stack, and other zones, besides the overall size. (A-21..28)
3. **Non-land permanents** in their own row (the stock reader's default), as a setting. (A-7)
4. **Player names** on the avatar only on hover, and **life on the avatar**, as settings. (A-8, A-9; stock `PlayerPanelExt.java:261, 577`)
5. **Match music:** on and off, a folder, mp3 and wav. (A-65, I)
6. **Automatic saves:**
   - An HTML game log at game end (on by default).
   - JSON game logs.
   - A Limited deck saved on submit.

   (A-14, A-16, A-17, B2-65, B2-66)
7. **F12** as a rebindable chat toggle that leaves the chat on a second press; the hotkey help text. (A-61, A-63, C-69)
8. **Error report:**
   - The version, time and system header.
   - The bug-report note and issue link.
   - The feedback form (`serverAddFeedbackMessage`).

   (B2-48..57)
9. **Custom options and the booster selector:** an active-options count, tooltips, the Planechase text, the stock number ranges, a title by draft type, a message when no set is chosen. (B2-37..43, B2-93, B2-97)
10. **Show-cards window** that can be moved and closed; the sideboard as pictures. (B2-104, B2-23..30)

### Stage 5: pictures

1. **Stop a download run** after 50 errors or 300 failures in a row. (H)
2. **`last-download.log`** with the failure causes. (H)
3. **Download threads** setting (default 5), and a search in the sets list. (H, B1-22, B1-23)
4. **Collector numbers:** `Ph` → Φ. (H)

## His audit package (2026-12-08)

The owner's Codex-made source audit (`xmage-client-audit-2026-12-08.zip`, against upstream master c50860c1, which is 128 commits after the tag and still 1.4.63-V2) was compared with this audit, and each new item was checked in both codebases:

- It added four gaps (hold priority from the keyboard, Alt+E, the trigger-order refresh, life on the avatar), the five legality formats and the server-replay choice, all listed above.
- Twelve behaviours it describes are already in this client, among them player counters, mana pool buttons, undo, multi-turn rollback, hand permissions, viewing your own or a computer's deck and sideboard, F6, the replacement-effect reset, `{this}` in trigger text, spectators' hands, keys held back while typing in chat, and chat keeping focus.
- Where it disagrees with this audit, the code says: proxy support is switched off at the tag (`PreferencesDialog.java:54, 3362-3365`); `roomWatchTable` reaches the same server call as `roomWatchTournament`; stock F6 as a key hits a commented-out handler, so this client is ahead; `REQUEST_PERMISSION_TO_ROLLBACK_TURN` and the `CLIENT_*` actions have no client send site.
- Its 341 acceptance cases are kept as the test ledger for the stages: 265 are runtime tests of features this client has, and the rest map to gaps here.

## Still to check

These rows need a check in code or live before their verdict is final:

- **GrabBag Referer header** for imgur. (H)
- **Hand drag threshold** (20 px). (G-130)
- **Free-build deck size** (60 here, 40 in stock) and the land suggestion algorithm. Stock `DeckBuildUtils` is not in the source tree yet. (B2-3, B2-4)
- **Stock defaults for new tables** (format order, player count by type); deck error and warning texts; bold text in requests. (B1-31, B1-33, B1-50, B1-53, B1-60, B1-83)
- **Rotated big card** for split and aftermath cards. (D-3)
- **Token copy pictures:** a token copy (Cackling Counterpart's copy of Wall of Omens) came with the set and number DDK #4 and no picture was found, so it showed as text. Check what the stock client draws for it and from which fields. (H)
