# Stock client study

This study describes how the stock XMage client behaves, read from its source at the `xmage_1.4.63V2` tag (commit [c5a5215](https://github.com/magefree/mage/tree/c5a5215fa086f487c793627446d5d27e81dfbc97)). Each part lists what the stock client does, with the file that does it, and how the Rust client compares. Parts marked **Gap** are behaviour the Rust client still lacks or does differently. Parts marked **Decided** record the project owner's answer where the code alone didn't settle the choice.

It read about 45 of the stock client's 293 files. The [stock parity audit](stock-parity-audit.md) of 2026-12-08 read all of them, and lists every gap still open.

Paths are relative to `Mage.Client/src/main/java/mage/client/` unless they start with another module.

## 1. Game screen

### 1.1 Server prompts

`remote/CallbackClientImpl.java` hands every game callback to one `GamePanel` method. Each method first redraws the game with the prompt's options, then asks in one of three places: on the table, in the feedback panel (the prompt area with its buttons), or in a dialog.

| Callback | Stock client (`game/GamePanel.java`) | Answer sent | Rust client |
|---|---|---|---|
| `GAME_ASK` | Feedback panel, **Yes**/**No**, or the texts in `UI.left.btn.text`/`UI.right.btn.text` (`ask`, line 1769) | boolean | Same. **Always** menu matches the helper's auto-answer menu. |
| `GAME_TARGET` | Marks the targets on the table. Only when `cardsView1` holds cards (targets off the table) a `ShowCardsDialog` opens. Feedback panel shows no buttons if required, **Cancel** if optional, and **Special** when offered (`pickTarget`, line 2060). | UUID, or `false` | Table targets glow and answer a click, players by their seat (since 4157173). Off-table cards open the choice window. |
| `GAME_SELECT` | Priority and combat. Playable objects glow; feedback panel shows **Done** (pass) and **Special** (e.g. **All attack**), plus undo when the player has saved states and the stack is empty. Extra line: "Your turn / step / priority X" (`select`, line 2109). | UUID, `false`, `"special"` | Same, as **Pass priority** / **Confirm combat choices**. |
| `GAME_PLAY_MANA` | Playable mana sources glow; **Cancel** (`playMana`, line 2156). | UUID, mana type, `false` | Same; pool colours click to pay. |
| `GAME_PLAY_XMANA` | **OK** / **Cancel** (`playXMana`, line 2164). | `true`/`false` | Same. |
| `GAME_CHOOSE_ABILITY` | `AbilityPicker` at the mouse position (`pickAbility`, line 2176). | UUID or cancel | Menu at the pointer, number keys, Escape (4157173). |
| `GAME_CHOOSE_CHOICE` | `PickChoiceDialog` (`getChoice`, line 2231). See 1.6. | string, `#`-prefixed when the special box is ticked | Choice window with message, sub-message, search, the server's order, card hints and the special box; your deck's entries first. |
| `GAME_CHOOSE_PILE` | `PickPileDialog`, two card piles (`pickPile`, line 2257). | boolean | Pile window. |
| `GAME_GET_AMOUNT` | `PickNumberDialog` (`getAmount`, line 2201). | integer, or `false` | Number field. |
| `GAME_GET_MULTI_AMOUNT` | `PickMultiNumberDialog` (`getMultiAmount`, line 2215). | space-separated string, or `false` | Amount fields. |
| `GAME_UPDATE_AND_INFORM` | Feedback panel text, no buttons (`inform`). | — | Status line. |
| `GAME_OVER` | Feedback panel **Close game**, clicked by itself after a timeout (`endMessage`, `FeedbackPanel.endWithTimeout`). | — | Game result window; no auto-close. |

What is selectable (`prepareSelectableView`, line 1786): for each prompt the client marks objects in the hand (also other players' hands it may see), stack, battlefield, graveyards, sideboards, exile, command zone, companion, revealed and looked-at windows. Three marks exist on a card: **choosable** (in the prompt's `targets`), **selected** (in the `chosenTargets` option, i.e. already picked in a multi-target choice), and **playable** (in `canPlayObjects`, with a count of playable abilities). The `targetZone` option limits marking to one zone.

- The Rust client marks `chosenTargets` with a steady ring and a check mark; a click on one unchooses it, as `HumanPlayer` removes a target clicked again.

### 1.2 Feedback panel

`game/FeedbackPanel.java` and `game/HelperPanel.java`.

- Modes: `QUESTION` (Yes/No), `CONFIRM` (OK/Cancel), `CANCEL` (Cancel), `SELECT` (Done), `INFORM` (no buttons), `END` (Close game).
- A second line comes from the client (turn and step on `SELECT`) and from the server's `SECOND_MESSAGE` option. The Rust client shows `secondMessage`.
- **Special** shows with the text from `SPECIAL_BUTTON` (e.g. **All attack**), else "Special" when the view says a special action exists.
- **Undo** sends `PlayerAction.UNDO`; it's enabled on `SELECT` when the player has saved states and the stack is empty.
- The panel's background tints while the game waits for you: blue in main phases, red in combat, green otherwise (`HelperPanel.setGameNeedFeedback`, line 303). Done in the Rust client: the dock takes the same tint while XMage waits for you.
- Focus moves to the panel's button unless the chat input has focus, so Enter or Space answers.
- Right-click on **Yes**/**No** opens auto-answer items: for the same text, or the same text and ability, plus reset. XMage 1.4.63-V2 no longer sends `originalId`, so only the text variant works (see the workflow notes).

### 1.3 Cards on the table

`plugins/adapters/MageActionCallback.java`, `util/DefaultActionCallback.java`.

- **Click** sends the card's ID, or the ability's ID for an ability card on the stack (`DefaultActionCallback.mouseClicked`). The server decides: cast, activate, or ask with the ability picker (`HumanPlayer.priority`, server module `Mage.Server.Plugins/Mage.Player.Human`).
- **Hover** shows the card in the big card preview and, after the tooltip delay (preference, 300 ms default), an info popup next to the card. Hover also draws arrows to targets, from the source, to paired and banded cards and to enchanted players (`handleMouseMoveOverNewCard`, line 493). The Rust client matches this with the tooltip and hover arrows.
- **Mouse wheel** over a card opens an enlarged view; one direction shows the normal card, the other the alternate (back face or rotated). Turning the wheel back closes it (`mouseWheelMoved`, line 597). Done in the Rust client as MTG Arena's hover: the picture enlarged beside the text; the inspector still opens by right-click.
- **Drag** works in the hand only: cards drag sideways to reorder the hand; a press without movement is a click (`mouseDragged`, line 342). Done in the Rust client: drag within the hand to reorder it, or onto the table to play the card.
- **Right-click** on a card raises a context menu event; in a game it's used by the trigger-order cards (`GamePanel.getShowCardsEventListener`, line 3053). Right-click on the battlefield opens the player menu (1.5).
- **Ctrl+click** (Cmd on macOS) or Ctrl+Enter/Space on any action holds priority: the client sends `HOLD_PRIORITY` and shows a hold notice until the next priority (`GamePanel.handleEvent`, line 3160). The Rust client sends `HOLD_PRIORITY` before an answer given with Ctrl or Cmd held, besides its **Hold priority** button.

### 1.4 Player panel

`game/PlayerPanelExt.java`.

- The avatar is the player's chosen picture with the country flag, life on the avatar (green or red flash on change), and the name. A click on the avatar or the name button answers the player's ID (line 582, 591).
- Borders: yellow while the player can be chosen, green when chosen or active, red when the player left. The panel background turns green for the active player and grey-red for a player who left.
- Counters: life, poison, energy, experience, rad, ticket; hand and library counts; graveyard count with "Card Types: N" in its tooltip (for delirium-style counts); exile and command zone counts. Graveyard and exile counts turn the active colour when they hold a playable or choosable card.
- Clicks: graveyard opens a graveyard window, exile an exile dialog, command zone an emblems dialog, library the top-of-library window (for cards that let you look at or play from the top), and a hints button the card hints helper.
- The match timer shows on the avatar and beside it, green while in buffer time, red under five minutes. The tooltip has name, flag, match wins, and match time left.
- Rust client: seat sidebar with the same counts, designations and zone buttons, a click on the seat for a choice, the clock in the stock colours counting down, and the graveyard's card-type count on hover. The top library card, when a player plays with it revealed, shows in the right column as the stock window shows it. **Gap:** avatar pictures and flags.

### 1.5 Battlefield right-click menu

`game/PlayAreaPanel.java`, lines 115–480. On your own battlefield:

- **F2** Confirm current request, **F3** Cancel active skip, **Ctrl+click** Hold priority (checkbox).
- **Skip**: F4 next turn, F5 next end step, F6 everything until next turn, F7 next main phase, F9 your next turn, F11 end step before your next turn.
- **Mana payment**: automatic, no automatic use of mana already in the pool, use first mana ability when tapping lands.
- **Auto-answers**: reset replacement effects, trigger order, yes/no.
- **Rollback**: current turn, previous turn, two or three turns back.
- **Concede**: game or match, each with a confirmation.
- **Cards on hand**: request to see, allow requests, revoke.
- **View deck**, **View sideboard**.
- Spectators get **Stop watching** and **Request permission to see hand cards**.

The Rust client has the same actions in **Game actions**, **Auto-pass** and each seat's **Options**. Done in the Rust client: a right-click on the empty table opens the same menu, with full control. Right-click on an empty part of the battlefield can open it without taking right-click on a card away from the inspector.

### 1.6 Choice dialog

`dialog/PickChoiceDialog.java`, `Mage/src/main/java/mage/choices/Choice.java`.

- A message and a sub-message.
- A search field when the choice enables it (e.g. naming a card); Up and Down move through the list from the search field; Escape cancels.
- Items in the server's sort order when it sends one, otherwise by value.
- Per-item hints: hovering an item shows a card, a dungeon card, a game object or a text hint.
- A **special** checkbox when the choice enables it (text and tooltip from the server), e.g. to answer the same way next time. Its answer gets a `#` prefix (`GamePanel.getChoice`, line 2240).
- The window keeps its position between choices.

### 1.7 Hotkeys

`dialog/PreferencesDialog.java` lines 315–326 and 3870–3925, bound in `GamePanel.initComponents` (line 2430 onward). Every key is rebindable with a modifier in Preferences.

| Default | Action |
|---|---|
| F2 | Confirm: presses OK, Yes or Done |
| F3 | Cancel active skip |
| F4 | Skip to next turn |
| F5 | Skip to end step |
| F6 | Skip everything until next turn |
| F7 | Skip to next main phase |
| F8 | Toggle macro recording |
| F9 | Skip until your next turn |
| F10 | Skip until the stack resolves |
| F11 | Skip to the end step before your next turn |
| F12 | Switch in and out of the chat input |

The Rust client has F2–F5, F7, F9–F12 fixed. Done in the Rust client: F6 and rebinding on the Preferences screen, with MTG Arena's keys beside the stock ones. F8 (macros) is not built: the stock client no longer shows its button (`//pnlShortCuts.add(btnToggleMacro)` in `GamePanel`), and the server marks macro recording "outdated, delete it" (`HumanPlayer`).

### 1.8 Ability picker

`components/ability/AbilityPicker.java`, server side `HumanPlayer` (module `Mage.Server.Plugins/Mage.Player.Human`).

- The server uses `GAME_CHOOSE_ABILITY` for three things: choosing among a card's usable spells and abilities after a click ("Choose spell or ability to play"), choosing a special action, and choosing the modes of a modal spell (`HumanPlayer`, line 2620).
- For modes, the server adds its own **Done** (ID `33e72ad6-17ae-4bfb-a097-6e7aa06b49e9`, only when the selection is already valid) and **Cancel** (ID `0125bd0c-5610-4eba-bc80-fc6d0a7b9de6`) entries, and asks again after each mode until **Done** (`Mage/src/main/java/mage/abilities/Modes.java`, line 34). Its **Cancel** clears the chosen modes.
- The picker adds its own **Cancel** only when the server sent none. Number keys pick the entry whose label starts with that number, Space or Enter picks **Done**, and **Backspace** picks the server's **Cancel** or closes the picker; the stock code notes that Escape can be lost to an exile window (`AbilityPicker.java:471-472`; corrected 2026-12-08, an earlier version said Escape) (`tryChoiceOption`, `tryChoiceDone`, `tryChoiceCancel`, line 400 onward).
- The picker opens **centred** on the screen. `GamePanel.pickAbility` passes the mouse position, but `show` ignores it and calls `MageDialog.makeWindowCentered`.
- Rust client: menu at the clicked card; number keys pick by label, Enter or Space picks the server's **Done**, Escape its **Cancel**, and the menu adds its own Cancel only when the server sent none. **Decided (2026-11-27):** keep the menu at the clicked card.

### 1.9 Skip buttons and phase bar

`GamePanel.java`, lines 1320–1500 and 2846–2960.

- Six skip buttons with icons: next turn (F4), end of turn (F5), next main (F7), your turn (F9), until stack resolved (F10), end step before your turn (F11), plus cancel (F3) and the macro toggle (F8). The F6 handler only logs "Skip action don't used".
- A button stays pressed while its skip is active, from the player's `isPassedTurn`, `isPassedUntilEndOfTurn`, `isPassedUntilNextMain`, `isPassedAllTurns`, `isPassedUntilStackResolved` and `isPassedUntilEndStepBeforeMyTurn`. Tooltips add the player's stop settings (stop on every end step or main phase, stop on new stack objects).
- Each skip plays the skip sound; cancel plays the cancel sound.
- A left click on the phase bar opens Preferences on the phase-stops tab.
- **Switch hand** picks which hand fills the hand area when the player may see other hands.
- Concede asks for confirmation first.
- Done in the Rust client: the menu marks the active skip and shows each skip's keys. Macro recording is not built, as above.

### 1.10 Other game dialogs

- `ShowCardsDialog`: cards outside the table (library searches, revealed choices), not modal; trigger-order cards get a right-click menu.
- `CardInfoWindowDialog`: windows for revealed cards, looked-at cards, graveyards, exile, sideboards and the companion. They stay open, update their marks with each prompt, and keep their title with the card count.
- `PickPileDialog`: two piles with **Choose pile 1** / **Choose pile 2**.
- `PickNumberDialog`: spinner with min and max, Enter confirms.
- `PickMultiNumberDialog`: title and header from options; one spinner per row with mana symbols; a "N out of M" counter; **Choose** button. Done in the Rust client: title, header, "N out of M", and Cancel only with `canCancel`.
- `GameEndDialog`: game and match result, game and match duration, life at end, match score, player info; plays won or lost sound.
- `UserRequestDialog`: up to three buttons, each sending a player action (rollback, hand requests, concede confirmations).

### 1.11 Sounds

`util/audio/AudioManager.java`. Files come from a `sounds` folder beside the client (`Constants.BASE_SOUND_PATH`); match music from a `music` folder. Preferences turn four groups on or off: game, draft, skip buttons, other; plus match music with its folder.

| Sound | Plays when |
|---|---|
| FeedbackNeeded | the game starts waiting for your answer (`HelperPanel`) |
| OnGameStart | your game starts |
| OnAttack, OnBlock | attackers or blockers are declared (`CombatManager`) |
| OnSummon, OnAddPermanent, OnAddArtifact, OnSummon- | a creature, other permanent or artifact enters; a creature dies (`BattlefieldPanel`) |
| OnTapPermanent | a permanent taps (`CardPanel`) |
| OnButtonOk, OnButtonCancel | feedback buttons |
| OnSkipButton, OnSkipButtonCancel | skip buttons |
| OnPlayerWon, OnPlayerLost | game end dialog |
| OnDraftSelect, OnCountdown1 | draft pick, draft timer |
| OnPlayerJoined, GameCanStart, OnPlayerLeft | waiting room |
| OnTournamentStart, OnPlayerSubmittedDeck, OnPlayerQuitTournament, OnPlayerWhispered | tournament and chat events |

**Decided (2026-11-27):** no sounds by default; an option lets a player turn on XMage's own sounds.

### 1.12 Chat

`chat/ChatPanelBasic.java`, `chat/LocalCommands.java`.

- Local commands `/ignore` and `/unignore` keep an ignore list per server; other commands go to the server.
- Message colours by type: status, personal info, whisper to and from, game messages; a profanity filter preference (off, filter, hide).
- F12 moves focus into and out of the chat input.
- Done in the Rust client: the ignore list and its commands, and MTG Arena's per-match mute. Since 2026-11-28 the profanity filter too (`ChatPanelBasic.containsSwearing`, ported word for word in `src/profanity.rs`: both word lists, the same folding, levels 0 off by default, 1 mark and 2 hide with the stricter list; set on the Preferences screen's Game tab or by `\w yourname profanity 0|1|2`; players' lines and whispers only, as the stock chat skips USER_INFO, GAME and STATUS lines).

## 2. Deck editor

`deckeditor/DeckEditorPanel.java`, `deckeditor/CardSelector.java`, `cards/DragCardGrid.java`, `dialog/AddLandDialog.java`, `deckeditor/DeckLegalityPanel.java`, and the importers and exporters in `Mage/src/main/java/mage/cards/decks/`.

### 2.1 Decks are files

The stock editor keeps no deck library. **NEW**, **LOAD** and **SAVE** work on `.dck` files (also `.dck_info`, with extra data) through file choosers that remember the last folder (`lastImportFolder`, `lastExportFolder`). The Rust client keeps decks in its local database and exchanges `.dck` files through the system dialogs; that's a deliberate difference.

### 2.2 Import and export

- **Import** asks: **From file**, **From clipboard (new deck)**, **From clipboard (append cards)** (`importChoose`, line 779). Files and plain text dropped on the editor import too (line 596).
- File importers by extension (`DeckImporter.getDeckImporter`): `.dec` (Decked Builder, Apprentice, old Magic Online), `.mwdeck` (Magic Workstation), `.txt` (plain or MTGO text; a `//sideboard` or `SB: ` line marks a sideboard section), `.dck` (XMage), `.dek` (MTGO XML), `.cod` (Cockatrice), `.o8d` (OCTGN), `.json` (MTGJSON deck), `.draft` (draft logs), `.mtga` (Arena).
- The clipboard dialog prefills its text box with format examples followed by the clipboard; Escape closes it. On **Import** it strips the examples, uses the Arena importer when `MtgaImporter.isMTGA` recognises the text (Arena, Moxfield, Archidekt: `Deck`/`Sideboard`/`Commander` headers and `4 Name (SET) 123` lines), otherwise the plain-text importer (`DeckImportClipboardDialog.onOK`).
- Problems found during import show in one warning ("Found problems with deck"), and the deck is validated right after.
- **Export** asks **To file** or **To clipboard**. Formats: XMage `.dck`, XMage with info, MTGO, MTG Arena (`DeckFormats`). The clipboard dialog picks a format, shows the text, and copies it.
- Rust client: `.dck` import and export through the system dialogs. Done in the Rust client: clipboard import (new or append) with MTG Arena's one click, every stock format, dropped files, clipboard export, MTGO and Arena export.

### 2.3 Legality

`DeckLegalityPanel` runs XMage's real validators on the deck and shows one badge per format at once: Standard, Pioneer, Modern, Legacy, Vintage, Pauper, Historic, Commander, Oathbreaker, Brawl, Frontier, Historical Type 2, Penny Dreadful Commander, European Highlander, Canadian Highlander. Each badge is green (legal), yellow (partly valid, e.g. only too few cards), red (not legal) or grey (unknown), and its tooltip lists up to 20 sorted problems (`LegalityLabel`). Extra badges show an EDH power level (`EdhPowerLevelLegalityLabel`, scores from `util/comparators/CardViewEDHPowerLevelComparator.java`) and Commander brackets 1–5 (`BracketLegalityLabel`: game changers, two-card infinite combos, mass land destruction, extra turns, tutors). **Validate** shows the panel; loading or importing a deck validates automatically.

The validators' rules, read from the server's `mage-deck-constructed` and `mage-deck-limited` jars:

| Format | Rules |
|---|---|
| Constructed (Standard, Pioneer, Modern, Legacy, Vintage, Pauper, Historic, Premodern, Old School, Frontier, Extended, Eternal, blocks…) | main deck at least 60, sideboard at most 15, at most 4 copies (basic lands and "any number" cards excepted), banned list, Vintage-style restricted list, Pauper rarity, legal sets |
| Commander and its variants | 100 cards (101 with a companion), commanders and at most one companion in the sideboard, singleton, colour identity, commander must be able to lead |
| Brawl | brawler and at most one companion in the sideboard, singleton, colour identity, legal sets |
| Oathbreaker | 60 cards, sideboard of 2 or 4 (oathbreaker and signature spell, two of each with partners), singleton, colour identity |
| Tiny Leaders | 49 cards plus the leader named in the deck name, sideboard at most 10, mana values 3 or less |
| Australian, Canadian, European Highlander | singleton; Canadian and European 100 or more with no sideboard; Australian and Canadian also a points list |
| Freeform | main deck at least 40, nothing else |
| Freeform Unlimited | nothing |
| Momir Basic | 60 basic lands only |
| Limited | main deck at least 40 |

The Rust client can't run the Java validators. It can check sizes, copies and singleton exactly, and banned, restricted, legal-set and colour-identity rules from the catalogue's Scryfall data, which follows current rules rather than XMage 1.4.63's own lists. Done in the Rust client (2026-11-27) as decided. **Decided (2026-11-27):** both: a badge row for the formats, and a click on a badge lists that format's problems and marks the cards they concern. Scryfall's data drives the banned, restricted, set and colour checks; XMage still checks the deck at the table.

### 2.4 Basic lands

`dialog/AddLandDialog.java`, `Mage/src/main/java/mage/util/DeckBuildUtils.java`.

- Counts for Plains, Island, Swamp, Mountain, Forest; **Deck size** (40 by default); **From set** with search, the default taken from the deck's own sets when building Limited, and **<Random lands>**; **Only full art lands**; snow basics only in free building.
- **Suggest lands** fills the counts up to the deck size: it finds the deck's colours from single-colour mana symbols, counts coloured symbols (hybrid symbols split between deck colours), subtracts what non-basic lands already produce, and splits the remaining lands by those weights (`landCountSuggestion`).
- Done in the Rust client: **Lands…** in the free editor and **Suggest lands** in the Limited editor. The Limited editor builds as MTG Arena does: the pool and the deck as pictures in mana-value columns, a click moving a copy across, and the curve above; the stock lists remain as **List**.

### 2.5 Card search and deck view

- `CardSelector`: toggles for colour (Alt-click selects only that colour, Ctrl-click all others), card type, and rarity; a set or format list (all sets, formats, blocks, single sets); a Penny Dreadful filter; text search over names, types and rules with an "unique" option; list or image view; sort with piles.
- `DragCardGrid`: the deck shown as card images in columns sorted by mana value, type, colour, rarity or name (creatures optionally in their own row), with a count per column and land and creature counts. Cards drag between main deck and sideboard; double-click moves them. Menus hide and show cards, select by criteria, analyse mana (coloured symbols and land types), "bling" (swap to special printings) and switch to the oldest non-promo printing.
- `ManaBarChart`, `ManaPieChart`: mana curve and colour charts.
- **Deck generator** (`deck/generator/`): random deck by colours, format and size, with ratio sliders for creatures, non-creatures and lands.
- Rust client: text search with All/Cards/Tokens, a text deck list with quantities. Done in the Rust client: colour, mana value, type, rarity and format filters; a card view by mana value; MTG Arena's mana curve; the generator. A double-click in the catalogue adds a copy, as a click does in MTG Arena's collection, and a right-click adds to either section; dragging a printing onto the deck adds it too, to the sideboard when dropped on its column. **My decks** shows the saved decks as MTG Arena's deck boxes, with a card you choose for each. **Decided (2026-11-27):** stay a list and add the tools: filters, clipboard import and export, more formats, lands, legality.

## 3. Lobby, tables, tournaments, draft

### 3.1 Tables

`table/TablesPanel.java`, `table/TablesTableModel.java`.

- Columns: M/T, Deck Type, Name, Seats, Owner / Players, Game Type, Info, Status, Password, Created / Started, Skill Level, Rated, Quit %, Min Rating, Action. Column widths and order are saved. Sorting puts open seats first, newest first.
- Toggle filters: state (waiting, active, finished); type (match, constructed tournament, limited tournament); format groups (block, Standard, Modern, Pioneer, Legacy, Vintage, Premodern, Commander family, Tiny Leaders, Oathbreaker, Limited, other); skill (beginner, casual, serious); rated or unrated; with or without password. Tables of ignored users are hidden.
- A second list shows finished matches with duration, start and end.
- Rust client: tables with **Open seats only** and a search field, plus **Match history**. Done in the Rust client: the state, type, format, skill, rated and password toggles, and sorting by openness, name, format, game mode or open seats.

### 3.2 Creating and waiting

- `dialog/NewTableDialog.java` options: name, password, deck type, time limit, buffer time, game type, rollbacks, spectators, players with their types and skill, skill level, wins, allowed quit %, EDH power level, minimum rating, rated, custom options (mulligan, range of influence, attack option). Settings save to and load from "config 1", "config 2", "last time", or defaults.
- `dialog/TableWaitingDialog.java`: seats with **Move Up** / **Move Down**, **Start**, **Cancel**; sounds when a player joins or leaves and when the game can start. The stock client opens one such window per table, so a player can wait at several tables; the Rust client does the same since 2026-11-28, with a tab per table (the session keeps a list of waiting seats, each with its chat, deck and start deadline, and routes table chat and seat updates by table).
- Rust client: the same options, remembers the last match. Done in the Rust client: the two saved configurations, last time and defaults, for matches and tournaments (`NewTournamentDialog` saves the same three). Since 2026-11-28 also the custom options' emblem cards (`CustomOptionsDialog`: a per-player and a starting-player .dck, sent as `perPlayerEmblemCards` and `globalEmblemCards`, one `DeckCardInfo` of amount 1 a copy of the main deck; the Rust client picks saved decks) and `bannedUsers`, which the stock dialogs and the quick start fill from the ignore list (`IgnoreList.getIgnoredUsers`) so ignored players can't join. Checked live on 2026-11-28 against the isolated stock 1.4.63 server through the client's own request code: a table banning one guest name refused that guest ("Join Table: A Human player can't join this table.", the server's `Table.userIsBanned` leaving no seat for them) while another guest joined; a duel against a MAD computer with Glorious Anthem as every player's emblem and Elite Vanguard as the starting player's put Glorious Anthem ("Creatures you control get +1/+1.") in both command zones and Elite Vanguard in the starting player's; and the avatar sent with the preferences (25) came back on the seat, the computer's as 64, the stock AI picture.

### 3.3 Players and chat

`table/PlayersChatPanel.java`: online players with flag, name, constructed rating, limited rating, matches, match quit % (MQP), tournaments, tournament quit % (TQP), and current games. Chat colours whispers. Rust client: players list with ratings. Done in the Rust client: the ignore list, and quit and rating limits on table rows; flags, chosen on the Preferences screen from the stock list (`CountryComboBox`) and sent as `UserData.flagName`, and shown for others as the stock flag picture with the name on hover in the player list, waiting room seats (`SeatView.flagName`) and game seats (`PlayerView.userData`). The 264 stock pictures (`Mage.Client/src/main/resources/flags`, 16 × 11 PNGs) are built in since 2026-11-28, on his choice; before that the client showed the code.

### 3.3a Random booster drafts

`NewTournamentDialog` with a Random, Rich Man or Reshuffled type shows `RandomPacksSelectorDialog`: XMage's sets with boosters (`ExpansionRepository.getWithBoostersSortedByReleaseDate`), all ticked at first, saved per configuration. On OK it sends `LimitedOptions.isRandom`, `isRichMan` or `isReshuffled` and `setCodes`: the pool shuffled and cut to `3 × seats` (Random) or 36 (Rich Man), or the whole pool (Reshuffled), and refuses an empty pool. Rust client since 2026-11-28: the same, with the sets from `data/xmage-sets.tsv`'s boosters column (`ExpansionSet.hasBoosters`, 186 of 595 sets in 1.4.63); checked live in all three modes.

### 3.4 Draft

`draft/DraftPanel.java`, `draft/DraftGrid.java`.

- A single click **marks** a card (`sendCardMark`): if the timer runs out, the server picks the marked card. A double-click picks it, guarded by a short protection timer so a fast double-click from the previous pack can't pick by accident. The pick sound plays.
- Cards from the pack show pick suggestions (`pickSuggests`).
- Picked cards: right-click **Hide this card**, F9 or the area menu **Show all hidden cards**; hidden cards are sent with the pick.
- The pick timer plays a countdown sound at one minute; a tray message and taskbar blink when the window isn't active.
- Each draft writes a `.draft` log to `gamelogs` (importable later in the deck editor).
- Rust client: pick by selection and **Pick selected card** or double-click, confirms each loaded booster. Done in the Rust client: the pack as pictures with a selected card, the countdown sound, and the draft log. The selected card is marked for the server's timeout pick (`sendDraftCardMark`). Done too: the server's pick suggestions as numbered badges with the stock hint, and hiding picks (right-click, **Show all hidden cards**, F9), sent with each pick so XMage builds the main deck from the shown picks.

### 3.4a Replays

`TablesPanel` offers **Replay** on finished games: `replayInit` makes the server send `REPLAY_GAME`, and `replayStart`, `replayNext`, `replayPrevious` and `replaySkipForward` step through `REPLAY_INIT` and `REPLAY_UPDATE` views until `REPLAY_DONE`. The server can only replay games it saved, and saving is off unless its `config.xml` sets `saveGameActivated="true"`; the isolated stock server has the default `false`. Rust client: XMage's replays not built, as servers keep no games to replay by default; instead, since 2026-11-28, the client records each game itself (the last view of each step, with the game log), rewinds it during play and saves and opens `.xreplay` files, an idea from XMage Nexus (see [ideas-from-xmage-nexus.md](ideas-from-xmage-nexus.md)). A test game against MAD on the isolated stock server recorded 45 views as 17 steps, saved as 2.5 kB and reopened with the same players, life, battlefields and hand.

### 3.5 Tournament panel

`tournament/TournamentPanel.java`: name, type, state, start and end time, players with points and state, rounds with pairings and results; **Quit Tournament**; watching a running match. Rust client: tournament screen with standings and pairings.

## 4. Preferences

`dialog/PreferencesDialog.java` (4,311 lines), tabs: Main, My Avatar, GUI Size, GUI Theme, GUI Images, Game – Phases & Priority, Game – Hotkeys, Sounds, Network.

- **Main**: card names written on card panels, tooltip delay (0 turns tooltips off), path of a missing image, non-land permanents in the creature row, player names always on avatars, life on the avatar, allow hand requests, confirm passing with mana in the pool, ask for the order of cards going to the graveyard (`askMoveToGraveOrder`), auto-choose targets **Off** / **Most** / **All** (`autoTargetLevel` 0–2, default 1).
- **My Avatar**: pick the avatar picture other players see (`avatarId`).
- **GUI Size**: sizes for fonts, cards in hand, on the battlefield, in the stack, in dialogs, and more.
- **GUI Theme**: colour themes (`themes/ThemeType.java`), app and battlefield backgrounds (theme default, a chosen picture, or random from a folder).
- **GUI Images**: image folder, zip storage, card language, ability icons on cards, reminder text, hidden set symbols, ability text over the big card, render mode (scanned image or drawn frame).
- **Game – Phases & Priority**: stop steps for your and opponents' turns, stop on declare attackers and blockers, the F5 and F7 extra modes, stop on new stack objects, pass priority after casting or activating.
- **Game – Hotkeys**: the table in 1.7, each with **Reset to default**.
- **Sounds**: the four groups and match music (1.11).
- **Network**: only the proxy, which the stock client forces to None (`dialog/PreferencesDialog.java:3362-3365`). (Corrected 2026-12-08: an earlier version of this study said this tab held the server, port, user name and password.)

Rust client: **Phase stops** covers the phases-and-priority tab and the mana and hand settings; `askMoveToGraveOrder` is always off, `autoTargetLevel` always 1, `avatarId` always 0 (until 2026-11-28; see below). Done in the Rust client on the Preferences screen: interface size, dark, light or system theme, sounds, key rebinding, tooltip delay, the auto-target and graveyard-order settings. Done too: a table colour among five felts, in place of the stock background pictures, and a switch for downloading card pictures (the stock Images tab chooses picture sources and download options). Since 2026-11-28 the avatar too: the stock Avatars tab's 23 pictures (10 to 32, default 10) as a grid on the Game tab, sent as `avatarId`; seats show each player's avatar by the stock `PlayerPanelExt` rule (64 is `i64.jpg`, 1001 and up `special/N.gif`, anything else outside 10 to 32 the default). The server's `Session` keeps a number outside 10 to 32 at 10 and turns 11 into the special pictures for the names North, BetaSteward, Bandit, fireshoes, noxx and magenoxx (read from the 1.4.63 server jar with `javap`).

## 5. Main window

`MageFrame.java`: toolbar with **Preferences**, **Connect**, **Deck Editor**, **Card Viewer**, **Feedback**, **Download** (card images and mana symbols), **About**; several games, tournaments and editors open as internal windows that **Switch panels** moves between; a tray icon with messages and blinking; F2–F12 are kept for the game screen.

- **Card Viewer** (`deckeditor/collection/viewer/MageBook.java`): browses one set as pages of card images, with page sounds.
- **Feedback** sends a message to the server's developers.
- Rust client: header tabs for Lobby, Card catalogue and Decks, game tabs per open game, card images fetched from Scryfall. Done in the Rust client: the taskbar entry asks for attention, with the sound, when a game needs you while the window is in the background; the catalogue shows its page as pictures, as MTG Arena's collection does, and a set filter browses one set page by page in collector-number order, as the Card Viewer does, with the other filters still applying; The stock **Feedback** form (`serverAddFeedbackMessage`) was built and then removed on 2026-11-28 at the owner's request, as only a server's operators read it; a line along the bottom of the window links the project's GitHub page instead.

## 6. MTG Arena patterns

His direction (2026-11-27): use what MTG Arena does well wherever it fits, without breaking compatibility with stock XMage servers. Each pattern below maps to an XMage request or answer the stock client already sends, so a server sees no difference.

### 6.1 Deck builder

- **Import** reads the clipboard in one click and adds the deck as "Imported Deck", numbered when the name exists; a clipboard without a deck list gives an error ([Wizards support: Importing a Deck](https://mtgarena-support.wizards.com/hc/en-us/articles/360049857771-Importing-a-Deck), [VideoGamer](https://www.videogamer.com/guides/how-to-import-decks-on-mtg-arena/)). The Rust client offers this beside the stock choices (file, paste into a new deck, paste added to the deck).
- **Export** copies the deck in Arena's text format in one click. The stock MTGO and Arena exporters write the same lines.
- **Suggest Lands** adds basic lands by the deck's colours, about 24 in Constructed and 17 in Limited ([draftsim](https://draftsim.com/?p=141157), [mtgazone](https://mtgazone.com/using-arena-interface-and-add-ons/)). The stock land dialog fills the deck up to a chosen size with the same weighting (2.4); the Rust dialog defaults that size to 60, which gives Arena's 24 lands for a deck of 36 spells; set 40 for a Limited deck.
- **Format per deck**: a deck has a format, cards that aren't legal in it show in red, and an invalid deck shows a red triangle ([draftsim: invalid deck](https://draftsim.com/mtg-arena-invalid-deck/)). In the Rust client a click on a format badge (2.3) makes it the deck's format and marks its cards.
- **Filters**: clickable colour and colourless mana symbols, and an advanced pane for type, rarity, set and mana value ([mtgazone](https://mtgazone.com/?p=91267), [beginner's guide](https://sites.google.com/view/beginners-guide-to-mtga/the-deckbuilder)).

- **Play**: one button into a game. The Rust lobby's **Play vs computer** creates the last match with computer seats and starts it once XMage reports the table ready (2026-11-27).

### 6.2 In game

- **Full control**: holding Ctrl keeps priority for the current phase; Ctrl+Shift turns it on until turned off ([draftsim: keyboard shortcuts](https://draftsim.com/mtg-arena-keyboard-shortcuts/), [mtgazone: hot keys](https://mtgazone.com/arena-hot-keys-and-interface-guide-simplify-your-game-with-these-easy-tricks/)). XMage equivalent: `HOLD_PRIORITY` / `UNHOLD_PRIORITY`, the stock Ctrl+click.
- **Passing**: Space passes to the next stop, Enter passes until the opponent does something, Shift+Enter passes the turn (same sources). XMage equivalents: pass priority (`false` answer), `PASS_PRIORITY_UNTIL_STACK_RESOLVED` or the next-turn skips (F4/F9).
- **Phase stops on the phase bar**: clicking a phase sets a stop, orange for your turn and blue for the opponent's ([flipsidegaming](https://flipsidegaming.com/blogs/magic-blog/mtg-arena-hot-keys-and-using-the-interface)). XMage equivalent: the user's skip steps (`UserSkipPrioritySteps`), which the Rust client already sends from **Phase stops**.
- Already in the Rust client: keyword icons on the battlefield, target arrows, hover enlargement of the card's text, click-to-target.
- Done in the Rust client (2026-11-28): MTG Arena's tapping for you, as **Auto-pay** (Space) on a payment when lands that make one kind of mana can pay it all; XMage asks for each source in turn (`GAME_PLAY_MANA`) and the client answers each with the planned land, as a click would. The game log's object links (`GameLog` marks names with `object_id`; the stock `MageEditorPane` shows the card on hover), shown with the card as it is in the game or from the catalogue; MTG Arena's emotes as plain chat lines, and its mute of opponents' chat for the match; its aiming arrow from the spell or ability on the stack to the pointer while you choose a target; and its large view of a spell another player casts, found from the game log's "Name casts" line, as stack views carry no controller.
- Done in the Rust client (2026-11-27): the main answer as a large button with Arena's words (Pass, Resolve, Attack, No attacks, Block, No blocks, Keep hand), the opening hand large during the mulligan, and a Victory or Defeat banner before the match result.
- Done in the Rust client (2026-11-27): Space, Enter and Shift+Enter beside the stock F2, F4 and F6; Z for undo; Ctrl+Shift toggles full control, sent as every stop on in `UserSkipPrioritySteps` and your own stops again when it ends; the phase bar's amber and blue stop marks, changed by a click. Holding Ctrl for a moment of full control maps to the stock Ctrl+click hold priority, which keeps priority after you cast.

## 7. Gaps by priority

This list is not complete: it came from the files this study read. The [stock parity audit](stock-parity-audit.md) of 2026-12-08 read every stock client file and replaces it.

Game play first, since every game depends on it:

1. ~~Ability picker: honour the server's **Done** and **Cancel** entries (modal spells), Enter/Space for **Done**, Escape for the server's **Cancel**.~~ Done.
2. ~~Show targets already chosen in a multi-target choice (`chosenTargets`).~~ Done: a steady ring and a check mark; a click unchooses.
3. ~~Choice dialog: sub-message, the special checkbox with its `#` answer, the server's sort order, card hints on items.~~ Done, as a window over the table. Beyond the stock client, items from your deck come first, then those seen this game (his request, 2026-11-27).
4. ~~Hold priority with Ctrl+click (Cmd+click on macOS).~~ Done.
5. ~~Show which skip is active on **Auto-pass** (the `isPassed…` flags).~~ Done: a pill on the turn line and a mark in the menu, with each skip's keys.
6. ~~Prompt area tinted by phase while the game waits for you, and the "feedback needed" sound.~~ Done: the dock's tint, and the sound when sounds are on.
7. ~~Right-click menu on the empty battlefield.~~ Done, with the stock items and MTG Arena's full control.
8. ~~Mouse-wheel enlarged card~~ done as MTG Arena's hover: the picture enlarged beside the text; ~~reordering the hand by dragging~~ done, with MTG Arena's drag onto the table to play.
9. ~~Multi-amount header, title and running total.~~ Done, with Cancel only when the server allows it (`canCancel`).
10. Player sidebar: ~~graveyard card-type count, timer colours~~ done, with the clock counting down between views; ~~top-of-library window~~ done in the right column; ~~flags~~ done with the stock pictures; avatars remain.

Deck editor (the parity work in progress):

11. ~~Clipboard import as a new deck or appended, with Arena and plain-text detection; the other file formats; drag and drop.~~ Done, with MTG Arena's one-click clipboard import.
12. ~~Clipboard export; MTGO and Arena formats.~~ Done.
13. ~~Legality badges with problem lists.~~ Done for ten formats, with Arena's per-deck format and red cards.
14. ~~Basic land dialog with **Suggest lands**.~~ Done, the stock algorithm.
15. ~~Search filters (colour, type, rarity, format)~~ done, with mana value; ~~image views, charts~~ done as MTG Arena's mana curve and a card view by mana value; ~~the generator~~ done with the stock options, curves and shares.
16. ~~Generator: besides a generated deck, offer a complete deck from the 20 most popular decks in each format, such as Standard, Modern and Historic, as sites like [MTGGoldfish](https://www.mtggoldfish.com/metagame) and [MTGDecks](https://mtgdecks.net/) rank them (his request, 2026-11-28).~~ Done the same day as **Popular decks** in **Generate…**, on his decision: a one-time copy of the 20 to 30 most popular decks regardless of format, as the helper's first choice, not fetched again. The 25 decks are every archetype with at least 8 % of its format on MTGTop8's metagame pages on 2026-11-28 (Standard, Pioneer, Modern, Legacy, Vintage, Pauper, Premodern), each with its best recent first-place list whose cards are all classes in XMage 1.4.63's `mage-sets` jar; two archetypes' best lists used cards 1.4.63 lacks (Q, Stacking the Deck; Borg Cube), so their next first-place lists were taken. Historic was left out because MTGTop8's newest Historic list is from 2023, Extended because it is an old format, and Commander because its pages are built differently. The lists come from MTGTop8, whose robots rules allow it with five seconds between requests and which shows no terms of use; MTGGoldfish's and MTGDecks' terms don't allow passing their content on. Each deck links to its list on MTGTop8. The plan for a fetch, kept for reference: run a fetched list through the existing Arena and MTGO import, with printings from the catalogue, and show the format and the deck's rank and share where the site gives them. Terms and robots rules, read on 2026-11-28 (his rule: terms before any scripted download):
    - MTGGoldfish ([terms of use](https://www.mtggoldfish.com/policies/terms-of-use), [robots.txt](https://www.mtggoldfish.com/robots.txt)): contents are for personal, non-commercial use, may be downloaded or copied for personal use only, and may not be reproduced, distributed, displayed or modified. Robots may read the metagame pages but not the deck downloads (`Disallow: /deck/download*`).
    - MTGDecks ([terms](https://mtgdecks.net/pages/terms), [robots.txt](https://mtgdecks.net/robots.txt)): the same personal-use wording. Robots may not read the text exports (`Disallow: */txt`) or the format analysis pages, and a crawler named MTGMeta-Scraper is shut out; a plain script's request for a format page got 403 from Cloudflare.
    - MTGTop8 ([robots.txt](https://www.mtgtop8.com/robots.txt)): no terms of use found, only a privacy page; robots may read everything but `/compare`, with a five-second delay between requests.
    - So a fetch inside the client fits MTGTop8's published rules. For MTGGoldfish and MTGDecks, the client can open the format's page in the browser, where the player copies a list with the site's own button and imports it in one click (11), unless their operators allow a fetch.

Preferences and comfort (selected earlier): ~~interface size, theme, sounds, hotkey rebinding, plus tooltip delay, auto-target and graveyard-order settings~~ done on the Preferences screen (2026-11-27); the avatar remains.

Lobby and draft: ~~table filters~~ done with the stock groups, ~~quit percentages~~ shown with skill and rating on each row; ~~saved table configurations~~ done as the stock two configs, last time and defaults, flags, ~~ignore list~~ done with the stock commands; ~~draft marking~~ done as a picture grid whose selected card the server takes at timeout, ~~pick suggestions, hiding picks~~ done as in the stock draft, ~~countdown sound~~ done with sounds, ~~draft logs~~ done in the stock format.
