# Testing backlog

Features built and covered by unit tests but not yet seen working in a real game or on the
player's own system. Each is checked off when it has been seen; anything that fails becomes a
fix. Kept since 2026-11-28.

## XMage Rust 0.2.0

### Combat after rollback

- [x] On 2026-12-23 tested stock XMage 1.4.63-V2 (2026-11-17 build) on an isolated server. At one life the Rust defender tapped Dryad Arbor after Memnite attacked, tried Undo and requested a current-turn rollback before blockers. In two comparison duels the shipped Java client approved rollbacks and got attack choices again. Both matches reached **Select blockers** and ended through damage. In six new Rust control duels on 2026-12-23, each of Arch Linux, Windows 11 Pro and macOS Tahoe defended twice. All six reached blockers after approval. These were separate from the earlier denial tests below.
- [x] Switched the three desktops to the attacking seats. On each, denied the first request, then received two retries before answering. Before the fix a stale dialog covered the new priority controls after approval. The traces show the incoming `GAME_SELECT` and an extra reply to dismiss the old dialog. With the fix the two retries presented a single vote and one approval removed it on all three platforms. A separate single-request retest on all three reached **Select attackers** and **Select blockers**. The restored Dryad Arbor blocked Memnite in each game. Both creatures died in combat.
- [x] Captured the other failure on the Windows attacker during that retest of overlapping requests. The client received `GAME_UPDATE_AND_INFORM` #105 with no intervening `GAME_SELECT` after approval. The live server game had finished the rollback. The attacker had `abort=true` and no open response. The defender had `abort=false` and an open response. Neither **Cancel auto-pass** nor disconnecting the test connection and rejoining (`GAME_INIT` #5) cleared the flag. The defender kept priority and requested another current-turn rollback. After approval the attacker's flag cleared, `GAME_SELECT` #16 arrived and the attacker could declare Memnite again. The same steps may fail in another game.
- [ ] The reason the server sometimes leaves `abort` set remains open. In the shipped bytecode, `GameImpl.rollbackTurns` wakes waiting players via `abort()`, and `rollbackTurnsExecution` calls `abortReset()` after the restore. A timing issue between them is possible. The snapshots cannot establish the order of writes. Neither desktop has a command to reset this flag. No server changes were made. See [the callback comparison](xmage-client-workflows.md#after-a-rollback-vote).

### Development checks for rc.25 · rollback denials

- [x] On 2026-12-23 played two one-life duels per desktop on Arch Linux, Windows 11 Pro and macOS Tahoe (Intel) against isolated stock XMage 1.4.63-V2. Each defender tapped Dryad Arbor after Memnite attacked and requested a current-turn rollback when Undo failed. All six denials replaced **Rollback requested** with the correct opposing player’s name beside **Pass**. Staggering the first refusals left the other matches pending. The Arbor stayed tapped and the defender kept priority.
- [x] Cancelling a retry through **Game actions** on all three platforms preserved the denial and sent nothing. Confirming a retry showed the pending status again. Approval cleared the status. In the second Windows duel a further request from the menu on a fresh priority prompt also showed the denial, without using Undo on that prompt.
- [x] All six duels ended through combat damage without concessions. All six catalogues passed integrity checks and retained 660 printings each. All three saved decks in each of the six profiles matched their original hashes. Four more duels on Arch with the unchanged published rc.24 clients reproduced the old status and also ended by combat damage.
- [x] [Followed up on missing choices after approval](#combat-after-rollback). These tests preceded the fix for overlapping votes in `55e1164`. In three of six development duels and one of four rc.24 controls the attacking Linux client kept receiving battlefield updates after approving the retry but received no further `GAME_SELECT` callbacks before game end. Its attacks were skipped. In the other six duels the original Arbor blocked the replayed attack. The earlier traces alone could not show the server player flags.

### Development checks for rc.24

- [x] On 2026-12-23 played five one-life duels on Arch Linux with the stock Java desktop and the Rust desktop against the same isolated, unchanged XMage 1.4.63-V2 server used for rc.23. The Java client and server both reported the 2026-11-17 17:59 build. All five games ended through combat damage without concessions.
- [x] Java defended twice, first at a Rust-created table, then at a Java-created table. After Memnite attacked, one click tapped Dryad Arbor. Undo disappeared when clicked and the creature stayed tapped. Only the second Arbor could block in the first duel. In the second duel the lone Arbor could not block and Memnite dealt lethal damage.
- [x] Rust defended at Java-created tables, first with the published rc.23 package and then with two development builds. Undo again left the Arbor tapped. As in both Java tests, the server logged `bookmark 1 does not exist` and `Saved states: [0, 3]`. With priority still open, we requested a current-turn rollback. Java accepted. In all three duels we verified by card ID that the same Arbor blocked on the replayed turn.
- [x] In rc.23, **Pass to blocks** and the Undo notice remained visible during the opponent’s upkeep after rollback. In both development builds the client named the still-tapped creature and offered **Request rollback…**. Cancelling sent nothing and **Z** did not repeat Undo. After confirmation and approval, the client showed the opponent’s upkeep without the old prompt. Space sent no stale answer. In the fifth duel (second development build), the **Request rollback…** button changed to **Rollback requested** while Java considered the request. Clicking the same spot again sent no duplicate.

### Development checks for rc.23

- [x] Tested pre-block clicks in two one-life duels on Arch Linux against stock XMage 1.4.63-V2. With Memnite attacking, **Cancel** and **Esc** sent no move. Space did not pass through the dialog. After passing priority, Dryad Arbor could block, withdraw and block again. Both creatures died and the defender stayed at one life.
- [x] Confirmed **Use ability** tapped Dryad Arbor for green mana. Twice the server offered Undo but logged a missing bookmark and left it tapped. The client now reports the request, suppresses another attempt for that prompt and waits for the player to check the battlefield. Both games ended through combat damage.
- [x] Repeated the test on the reviewed build with two copies of Dryad Arbor on the battlefield. We clicked the first copy, the only one that could tap for mana. We cancelled the activation and passed priority. The client trace confirmed that the same creature blocked Memnite. Both died. The second copy attacked for lethal damage on the next turn. All three duels finished without concessions.

### Development checks for rc.22

#### Overlapping sideboards

- [x] Reproduced the bug on the published rc.21 desktop clients against an isolated stock XMage 1.4.63-V2 server. Arch Linux played Windows 11 Pro twice. macOS Tahoe on Intel played a fourth Linux client twice. Each seat had two simultaneous best-of-three matches with identical titles and the same test deck. The Mac pair received both offers. A single editor covered both tabs, including the still-live game on Arch and Windows. All three interrupted clients lost their pending swap.
- [x] With one editor per match, the first retest kept both sets of edits. An extra reconnect after one match advanced exposed a second bug. Arch and Mac received both table notifications but no repeated offer. The 15-second restore timeout dropped the other editor. A further reconnect reopened it without the edits. Manual recovery left those two players with 61 main and 14 sideboard cards. We repeated the run from clean copies of the profiles.
- [x] Tested the final development builds on all three desktops. Dropped each connection while one game was live, again with both decks unsubmitted, after Arch and Mac had submitted the first deck, and after the first match advanced to game two. The fourth seat stayed connected. Both tabs kept their own swaps. The pending card rows and List controls matched pixel for pixel across reconnects. Submitted decks stayed locked.
- [x] On the last interruption Windows received both table notifications and a game start without a repeat sideboard offer. The remaining editor stayed open past the old timeout. The timer kept counting down. All three clients submitted without reapplying swaps. In game two, XMage’s **View deck** confirmed 58 Chancellors of the Dross and two Mountains in the first match, 59 and one in the second. Both kept 60 cards in the main deck and 15 in the sideboard.
- [x] All four final matches finished 2–0 through life loss. Each player won one match. Across the baseline, first retest and final run we completed 12 matches and 25 games without concessions. After sign-out and exit, both saved deck files in every final profile still matched their originals.
- [x] The full suites passed 497 tests on Linux, 494 on Windows and 496 on macOS. All 31 layout tests passed at 70% fitted on each platform. The installed-picture test passed separately on Linux.

#### Simultaneous tournament pairings

- [x] Reproduced on `0093b8d` against isolated stock XMage 1.4.63-V2. Four Rust desktop clients each entered two concurrent four-seat Constructed Swiss tournaments. Each ran two rounds of best-of-three matches. Arch Linux, Windows 11 Pro and macOS Tahoe on Intel disconnected together. A fourth Arch client stayed connected.
- [x] Both pending splits survived when XMage repeated both offers. After Arch and Windows submitted one deck in separate pairings, each received only the other offer. Both lost their submitted tabs after 15 seconds. With one game live, another reconnect lost the remaining editor on both desktops. The standings still showed the seats sideboarding. A later offer brought back the original deck without the swap. Both events finished through life loss.
- [x] Repeated both tournaments on the updated development clients with a 15-life start, 60 Chancellors of the Dross and 15 Mountains in the sideboard. In round one, each player swapped in two Mountains for Blue and one for Amber. Interrupted all three connections with both edits pending, with one player per pairing submitted in Blue, and with Blue in game two while Amber was still sideboarding.
- [x] All three kept both sets of edits and the submitted states past the original 15-second failure point. After Blue advanced, Arch and macOS received no repeat Amber offer. Windows received one. The list and card counts for Amber matched the screenshots before the disconnect. **View deck** returned the correct 58/2 and 59/1 main decks and complementary sideboards from XMage for all four seats.
- [x] In round two, deliberately dropped the `deckSubmit` reply on Arch and Windows in Blue, then on macOS in Amber. Reconnected all three desktops together in each case. Each interrupted submission preserved the seat without claiming success. When the game started, each affected client requested the deck automatically. A separate **View deck** request showed the one-Mountain swap. The requests reached the server. We tested loss before delivery separately in the [rc.22 package checks](#published-packages).
- [x] Five reconnects per desktop. Both tournaments finished with four 2–0 match results each, 16 games through life loss, no concessions or timeouts. Both saved deck files in every test profile retained their original hashes. The tests used the stock 1.4.63-V2 server and Rust desktop clients only. These were development builds after rc.21.
- [x] Passed 502 tests on Linux, 499 on Windows and 501 on macOS. All 31 fitted layout tests passed at 70% on each. The opt-in installed-picture check passed separately on Linux. Limited editor recovery, retry of unacknowledged saves and stale editor cleanup have automated coverage.

#### Simultaneous Limited tournament sideboards

- [x] Tested `1e4d136` on stock XMage 1.4.63-V2. Four Rust desktop clients each played two simultaneous four-seat Sealed Swiss tournaments. Each used a custom 360-card cube of Chancellors of the Dross, a 90-card pool per player, two rounds, two wins per match, three starting life and three cards in the opening hand. Each player built a 40-card deck in each event. Arch Linux, Windows 11 Pro and macOS Tahoe on Intel used separate interruptible connections. The fourth Linux desktop stayed connected.
- [x] Discarded all three `deckSubmit` requests before delivery, first with both sideboards open and again with one tournament in game two. After the second loss, Arch and Windows restored from standings but silently stopped sending saves. A repeat offer let macOS continue saving. Manual resubmission worked. Dropping `deckSave` separately led to a retry on each machine. Both tournaments finished through life loss.
- [x] Repeated both tournaments on development builds after rc.21. Lost two submissions per desktop before delivery. All three sent a fresh autosave after the second reconnect. Blue reached the end of its sideboard clock without a manual retry. Each client automatically requested the deck at game start. A separate **View deck** check on all four seats showed two Mountains and 38 Chancellors for Blue, one Plains and 39 Chancellors for Amber.
- [x] Blocked an Amber autosave before delivery on each desktop. All three retried and **View deck** showed the added Island. In Blue, accepted a 41-card submission on Arch and macOS but blocked each reply while the opponents were still editing. Both clients marked the deck unconfirmed, paused autosaves and checked the accepted deck at game start. Neither resubmitted. All eight matches finished 2–0 through life loss. Reconnecting could still hide the timed editor behind another game.
- [x] On fresh profiles with the focus fix, reconnected with both editors open, then lost Blue submissions before delivery on all three platforms. Amber advanced with one Plains. In Blue, moved one more Chancellor into the main deck and immediately submitted. The relay discarded each submission before any new save. All three kept Blue in front despite Amber's game replaying. The Mac received only standings for Blue. Each client sent a fresh save and marked just Blue for manual retry. After resubmission **View deck** showed 39 Chancellors and two Mountains with 51 cards left in the pool. The connected control kept 38 Chancellors, two Mountains and 52 cards in the pool.
- [x] Round two opened with the registered 40/50 split in Amber. Dropping each new autosave left the selected editor in front and retried the Island edit on all three, including Windows without a repeated offer. The server returned the 41-card decks.
- [x] Verified the original 40/50 split in Blue's second round too. Withheld the replies to accepted submissions on Arch and Windows while the other two players were still editing. The affected clients kept the warnings, sent no duplicate saves or submissions and automatically fetched the accepted decks as play began. **View deck** confirmed both 41-card decks. The final run restored 17 sessions, finished both events with eight 2–0 results through life loss and left the saved deck files unchanged.
- [x] Passed 506 tests on Linux, 503 on Windows and 505 on macOS, with all 32 fitted layout checks at 70% on each platform. The opt-in installed-picture test passed separately on Linux.

### Published packages

#### 0.2.0

The [first stable release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0) uses the same client code and dependencies as rc.25. It changes the version, documentation and download page. The version selects the stable update channel. The following checks used the published 0.2.0 packages.

- [x] The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/51389164949) passed 512 Linux, 509 Windows and 511 macOS tests. The installed-picture test and 33 layout checks at 70% scale passed separately on Linux.
- [x] Downloaded the three packages from [mtg.eddinn.net](https://mtg.eddinn.net/). Their SHA-256 digests matched GitHub. On Arch Linux, Windows 11 Pro and macOS Tahoe (Intel), we verified the archives and extracted executables, imported one printing into a fresh catalogue and compared the 43-class protocol schema with rc.25. All three matched. The universal Mac package also ran on Apple silicon in the release workflow.
- [x] Verified the stable version, release notes and download links on the public page. These were startup and package checks. The full desktop matches below used rc.25 and earlier candidates.

The planned additional days of play after rc.25 were not completed before release. The [server issue after an approved rollback](#combat-after-rollback) remains open.

#### 0.2.0-rc.25

The [rc.25 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.25) was built from `b2bfc5f` on 2026-12-23. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/51358429168) passed 512 Linux, 509 Windows and 511 macOS tests. The installed-picture test and 33 layout checks at 70% scale passed separately on Linux.

- [x] Verified the SHA-256 digests of all five published assets, the picture index checksum and gzip integrity. Each extracted executable matched the download, imported one printing into a fresh catalogue and returned the same 43-class schema as rc.24. Checked both architectures in the universal Mac package and ran the Intel build.
- [x] Played six one-life Limited duels against an isolated stock XMage 1.4.63-V2 server (2026-11-17 build). On Arch Linux, Windows 11 Pro and macOS Tahoe we ran each published package once as the attacker and once as the defender against a separate Linux client. On turn four the defender tapped Dryad Arbor for mana after Memnite attacked. All six Undo attempts failed on the server with `bookmark 1 does not exist`.
- [x] In every duel the defender requested the current turn, then the previous turn before the first vote was answered. The second request replaced the first. The opponent denied the newer request. Each defender saw who declined and kept priority. We then requested the previous turn followed by the current turn. One click approved the newer request. No stale dialog remained in any of the twelve pairs of requests.
- [ ] **One of six attackers missed priority after approval.** Five got their choices immediately. With the Mac attacker, the client received `GAME_UPDATE_AND_INFORM` #116 but no `GAME_SELECT` before the next request. The server had finished the rollback but still had `abort=true` for the attacker and an open response for the defender. The defender requested another current-turn rollback (vote #117 on the Mac). After approval the flag cleared and `GAME_SELECT` #125 arrived. This recovery is not guaranteed. The [server issue](#combat-after-rollback) remains open.
- [x] All six attackers eventually declared Memnite again and all six defenders reached **Select blockers**. In each, the same Arbor that tapped for mana blocked Memnite, verified by card ID. Both creatures died and the defender won through damage on turn seven without a concession. All twelve test profiles based on rc.24 data passed database integrity checks, retained 660 printings and three unchanged deck files each, and had no pending sessions.

#### 0.2.0-rc.24

The [rc.24 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.24) was built from `77c172c` on 2026-12-23. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/51329339591) passed 510 Linux, 507 Windows and 509 macOS tests. The installed-picture test and 33 layout checks at 70% scale passed separately on Linux.

- [x] Downloaded the published packages and picture index. All five SHA-256 digests matched GitHub. The index passed its own checksum and gzip checks. Each extracted client matched the downloaded executable, imported one printing into a fresh catalogue and returned the same 43-class schema as rc.23. Checked both architectures in the universal Mac package and ran the Intel build.
- [x] Played two one-life Limited duels on each of Arch Linux, Windows 11 Pro and macOS Tahoe with copies of rc.23 profiles. Each defender faced a separate Linux client on an isolated stock XMage 1.4.63-V2 server. We used 60 Dryad Arbors against 60 Memnites. After Memnite attacked on turn four, we tapped the only Arbor for mana. XMage rejected all six Undo requests with `bookmark 1 does not exist`. Each client named the tapped creature and offered **Request rollback…**.
- [x] In the first duel, **Cancel** sent nothing. We reopened the dialog, confirmed and clicked the same spot again. Each client sent exactly one rollback request. After the opponent accepted, the old **Pass** prompt cleared. Clicking its old position sent nothing. The same Arbor blocked the replayed attack, verified by card ID. Both creatures died and each defender won on turn seven.
- [x] In the second duel, the opponent denied the request. **Game log** showed who declined. The prompt still said **Rollback requested** until we passed priority. The Arbor stayed tapped and Memnite dealt lethal damage on turn four.
- [x] All six duels ended through combat damage without concessions. After sign-out and exit, all six catalogues passed SQLite integrity checks, each retained its 660 printings and all 18 saved decks matched their original hashes.

#### 0.2.0-rc.23

The [rc.23 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.23) was built from `983c020` on 2026-12-23. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/51314874540) passed 509 Linux, 506 Windows and 508 macOS tests. The installed-picture test and 33 layout checks at 70% scale passed separately on Linux.

- [x] Verified the five published SHA-256 digests, the picture index checksum and gzip integrity, and each extracted program on its target desktop. All three packages imported one printing into a new catalogue and returned the same 43-class protocol schema as rc.22. The macOS package contains both Intel and Apple silicon builds. We ran it on Intel.
- [x] Used copies of rc.22 profiles on Arch Linux, Windows 11 Pro and macOS Tahoe. Each desktop defended against a separate Linux client in two one-life duels on an isolated stock XMage 1.4.63-V2 server. The Limited test decks contained 60 copies of Dryad Arbor or Memnite.
- [x] With Memnite attacking, we clicked the first of two Dryad Arbors and chose **Cancel**. Each defender kept priority. After passing, we assigned that creature to block, withdrew it and blocked again. The traces confirmed the same card ID for all three choices. Memnite and the blocking Dryad Arbor died. The defender stayed at one life.
- [x] **Space** left the confirmation open and **Esc** dismissed it without activating or passing. We checked these shortcuts on the first attack on Arch and Windows and on the second attack on macOS using the on-screen keyboard.
- [x] In the first duel we chose **Use ability** after attackers were declared and clicked **Undo**. In the second duel we activated at the beginning of combat and pressed **Z** instead of clicking the button. Each activation tapped Dryad Arbor for green mana. Pressing **Z** again sent no duplicate. **Server limitation** — all six requests reached XMage, which logged `bookmark 1 does not exist` each time. None of the requests untapped the creature. The client showed the request and waited for the player to pass. Use **Cancel** or **Esc** before activation to keep the blocker available.
- [x] All six duels ended through combat damage without concessions. After sign-out and exit, all six catalogues passed SQLite integrity checks, each retained its 660 printings and all 18 saved deck files were byte-for-byte unchanged.

#### 0.2.0-rc.22

The [rc.22 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.22) was built from `0260f07` on 2026-12-22. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/50979577509) passed 506 Linux, 503 Windows and 505 macOS tests. The installed-picture test and 32 layout checks at 70% scale passed separately on Linux.

This candidate includes [separate match editors](https://github.com/eddinn/xmage-rust/commit/0093b8deed58a11bec09c8f974cacc8d341088fc), [tournament pairing recovery](https://github.com/eddinn/xmage-rust/commit/1e4d136de3e9e29827f737182e606fd7992e6686) and [interrupted Limited submissions](https://github.com/eddinn/xmage-rust/commit/e080f302d1b92512d53324d8626eb274d37a6db8).

- [x] Verified the five published SHA-256 digests, the picture index checksum and gzip integrity, and each extracted program on its target desktop. Each imported one printing into a new catalogue and returned the same 43-class protocol schema as rc.21. The macOS package contains both Intel and Apple silicon builds. The desktop run used Intel.
- [x] Used copies of rc.21 profiles on Arch Linux, Windows 11 Pro and macOS Tahoe with a fourth Linux desktop as a connected control. Played two simultaneous four-seat Constructed Swiss events against isolated stock XMage 1.4.63-V2. Each pairing required two wins. We used three starting life and three opening cards to shorten the games. Each deck had 60 Chancellors of the Dross and 15 Mountains in the sideboard.
- [x] Reconnected all three with both swaps pending. Blocked Blue’s Constructed submissions before delivery twice per desktop, first with both sideboards open and again with Amber in game two. After the second loss Arch received no repeat offer. Standings showed the players still sideboarding. After the recovery window we resubmitted manually. **View deck** confirmed two Mountains in Blue and one in Amber on every seat.
- [x] Both events started round two with the registered decks. In both events every player then swapped one Chancellor for a Mountain. Withheld the replies to accepted submissions on Arch and Windows in Amber, then macOS in Blue. Only the opponents still showed as sideboarding in those pairs. The interrupted clients sent no duplicate submissions and fetched the accepted decks at game start. We confirmed the one-Mountain swap. The two Constructed events finished with 12 restored sessions, eight 2–0 results and 16 games through life loss.
- [x] Repeated both tournaments as Sealed Swiss with a custom 360-card cube. Players each registered two 40-card decks from separate 90-card pools. We swapped in a Plains for Amber and a Mountain and Forest for Blue. After a reconnect with both editors open, we dropped each Blue submission before delivery. Only Blue showed **check deck**. Amber kept the Plains and advanced.
- [x] Added one more Chancellor in Blue and immediately submitted. The relay blocked all three submissions before any intervening autosave. Arch and macOS received no repeat offer on reconnect. Each client kept the 41-card edit in front, saved it again and waited for manual submission. **View deck** confirmed 39 Chancellors, a Mountain and a Forest with 51 cards left in the pool. The control client kept 40 main and 52 in the pool.
- [x] In round two, added an Island to each test player’s Amber deck and blocked the resulting autosaves before delivery. Each client kept the Amber editor in front through the reconnect while Blue was running. All three retried the Amber save. We then blocked the replies to accepted Amber submissions on Windows and macOS. Their **Submission unconfirmed** warnings stayed visible while opponents were still editing. Neither sent another save or submission. On all three desktops, **View deck** showed the added Island in Amber.
- [x] In round two of Blue, only the Arch player added an Island. We withheld the reply to that submission. Each affected Limited client requested its accepted deck automatically when the next game opened. The two Sealed events finished with 15 restored sessions, eight 2–0 results and 16 games through life loss. Across all four events each test desktop reconnected nine times. The fourth seat stayed connected. No player conceded. Both saved deck files in every test profile matched the original files after exit.

#### 0.2.0-rc.21

The [rc.21 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.21) was built from `fd24d8a` on 2026-12-21. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/50866703504) passed 494 Linux, 491 Windows and 493 macOS tests. The release includes the [sideboard reconnect fix](https://github.com/eddinn/xmage-rust/commit/8d93eb7108820b4e2fc9b4221dd856d45749d941). The installed-picture test and 31 layout tests at 70% scale passed separately on Linux.

- [x] Verified the SHA-256 digests of all five release assets and the extracted program on each desktop. The picture index passed its own checksum and gzip checks. Each client imported a printing and returned the same 43-class protocol schema.
- [x] Launched the packages on Arch Linux, Windows 11 Pro and macOS Tahoe on Intel. Each opened a copy of an rc.20 profile and the saved Spark Race deck with 60 main and 15 sideboard cards. The universal Mac binary includes x86-64 and arm64. The Apple silicon workflow runner started it and imported a card. Interactive Apple silicon play remains unverified.
- [x] Reproduced the loss of pending edits with the published rc.20 packages against an isolated stock XMage 1.4.63-V2 server. Arch played Windows and Mac played a fourth seat in separate best-of-three matches. Each player swapped a Chancellor of the Dross for a Mountain. All three interrupted clients lost the swap. The fourth seat stayed online and kept it.
- [x] Repeated both matches with the published rc.21 packages. In List view, interrupted all three connections before submission and selected **Reconnect now** after the first unsuccessful retry. The individual card rows were identical before and after the interruption. **Reset changes** restored the original split on each desktop.
- [x] Reapplied the swap, switched to Pictures and interrupted the three connections again. Each reconnected automatically after two failed retries, with Pictures still selected and the timer counting down. Switched back to List and verified the pending edits, then submitted them. In game two, **View deck** returned 59 Chancellors and one Mountain in the main deck, plus one Chancellor and 14 Mountains in the sideboard on all three reconnected clients. The fourth seat submitted the original split. Windows and Mac each won 2–0 through life loss.
- [x] Repeated the original Spark Race case. Arch moved one Spark Elemental out of its main deck and Windows moved one in. Both started with 38. We interrupted both players and the Mac spectator. The players recovered with 37 and 39 copies respectively. Both submitted without reapplying their edits. XMage confirmed those counts in game two. Mac retained its finished spectator tab and could watch the next game.
- [x] After game two, XMage offered 37 and 39 Spark Elementals. A further swap left 36 and 40. Another reconnect kept the new edits. **Reset changes** restored 37 and 39, and **View deck** confirmed those counts in game three. Windows won the match 2–1 through combat. The games ended on turns 8, 7 and 13. All three desktops agreed on the results. All seven games on rc.21 ended without a concession. After sign-out and exit, each saved Spark Race file matched the original byte for byte.

#### 0.2.0-rc.20

The [rc.20 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.20) was built from `53bf974` on 2026-12-21. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/50854542204) passed 493 Linux, 490 Windows and 492 macOS tests. The installed-picture test passed separately on Linux. All 31 small-window layout tests passed at 70% scale on Linux.

- [x] Verified the SHA-256 digests of the five release assets and the extracted program on each desktop. The picture index passed its own checksum and gzip checks. Each package imported a printing and produced the same 43-class protocol schema.
- [x] Opened copies of rc.19 profiles on Arch Linux, Windows 11 and macOS Tahoe on Intel. The saved deck had 60 main and 15 sideboard cards. The universal Mac binary includes x86-64 and arm64. The Apple silicon workflow runner started it and imported a card. Interactive Apple silicon play remains unverified.
- [x] Reproduced the final-pairing problem on rc.19. In a two-round Swiss tournament, we interrupted all three connections just before each player received `GAME_OVER` for their own last pairing. We kept the three players offline until a fourth seat showed final standings. All three waited through the 15-second timeout and lost the tournament tab.
- [x] Repeated the test on the published rc.20 clients against stock XMage 1.4.63-V2. We used four desktop seats in Constructed Swiss with a Freeform Unlimited deck of Chancellor of the Dross. Mac recovered its waiting-room seat. During round two all three clients recovered with earlier results open and both pairings continued.
- [x] In round three, none of the three interrupted clients received `GAME_OVER` or `END_GAME_INFO` for the final pairing. Screenshots saved within four seconds of the server accepting each reconnect showed the same six results as the online seat. The missing game tab closed, both earlier results reopened and the standings remained past 15 seconds without a warning. A missing individual game summary cannot be recovered from standings alone.
- [x] All six Swiss pairings finished without a concession. In a separate best-of-three, Arch beat Windows 2–1 through combat on turns 9, 7 and 9. Mac watched and recovered its spectator view during game one. Match history agreed across all three clients. The tournament standings stayed open. After disconnect and exit, the saved decks matched their rc.19 originals byte for byte.
- [x] Found a separate issue in rc.20 between games one and two. Arch moved one Spark Elemental out of its main deck and Windows moved one in. When both disconnected before submitting, XMage restored the timer and both clients reverted to 38 copies from 37 and 39. We reapplied the changes and submitted them before game two.
- [x] Tested the [sideboard fix](https://github.com/eddinn/xmage-rust/commit/8d93eb7108820b4e2fc9b4221dd856d45749d941) separately on development builds. We swapped a Chancellor for a Mountain, then disconnected Arch and Windows in one match and Mac in another. All three kept the unsent swap and List view as the countdown continued. Arch and Mac submitted the edited decks after reconnecting. Windows used **Reset changes** and submitted the original split. Both matches went on to game two. These builds passed 494 Linux, 491 Windows and 493 macOS tests, all 31 layout tests at 70% scale on each platform and the separate installed-picture test on Linux.

#### 0.2.0-rc.19

The [rc.19 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.19) was built from `6ab7d8e` on 2026-12-21. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/50843495725) passed 488 Linux, 485 Windows and 487 macOS tests. The optional installed-picture test passed separately on Linux.

- [x] Verified the SHA-256 digest of each published archive and the extracted program on its test machine. Each client imported a card into a fresh catalogue and produced the same 43-class protocol schema. Both the picture index checksum and gzip integrity check passed.
- [x] Launched the downloaded client on Arch Linux, Windows 11 and macOS Tahoe on Intel. Each opened a copy of its rc.18 profile with the original guest name and a 60-card deck with 15 sideboard cards. The universal Mac binary includes x86-64 and arm64. The Apple silicon workflow runner started the app binary and imported a card. Interactive Apple silicon play remains unverified.
- [x] Tested against an isolated stock XMage 1.4.63-V2 server. Mac recovered its waiting-room seat after a lost connection. During round two of a four-seat Swiss tournament, all three desktops recovered their seven cards and the keep prompt with round one still open. The hand images matched pixel for pixel. In round three, Arch and Mac recovered the payment prompt for Spark Elemental. Windows recovered priority while the spell was on the stack.
- [x] All six Swiss pairings finished without a concession. Arch and Windows then played a separate best-of-three with Mac watching. Arch won 2–0 through combat on turns 9 and 14. Both players swapped a card between games. The saved files matched their rc.18 originals byte for byte after exit.
- [x] Mac closed its finished spectator tab after game one. Reconnecting during game two kept that tab closed. Mac could watch again on request. Match history showed both results on all three platforms. Disconnect returned directly to sign-in.
- [x] **Found a reconnect issue in the downloads.** With the completed tournament still open, Mac recovered its spectator view and both players recovered sideboarding, but all three lost the standings tab after a 15-second wait. Both players saw an incorrect warning about the active table. **Match history → Show** reopened the standings on all three desktops.

**Development builds after rc.19** · [Reconnect fix](https://github.com/eddinn/xmage-rust/commit/ff78a411dd9f50eed8ddce363bb30a517e269189)

- [x] The client now recognizes final standings without a separate tournament-over callback, checks for a tournament ending while offline and returns from a draft or Limited editor to the final standings. Regression tests cover the connection worker and the Limited editor. The fix is absent from the published rc.19 files.
- [x] Passed 490 Linux, 487 Windows and 489 macOS tests. The optional installed-picture test passed separately on Linux. All 31 layout tests passed at 70% scale on each platform.
- [x] Played another four-seat Swiss tournament in the development builds using Chancellor of the Dross to exercise opening-hand triggers. All three clients recovered after a simultaneous connection loss in round one. Arch also recovered the live standings after finishing both pairings while the last match was still in progress.
- [x] Windows lost by drawing from an empty library on turn 109. Mac was offline when that last pairing ended and recovered the final standings on reconnect. We then left the event open for a separate best-of-three. All three clients recovered during game one and again during sideboarding within five seconds of the server accepting their connections. The two players kept their sideboard clocks and Mac kept its finished spectator view. The standings tab stayed open past the old 15-second timeout on every desktop.
- [x] Mac recovered live spectating in game two. Arch won the match 2–0 through triggered abilities. No player conceded in either test session.

#### 0.2.0-rc.18

On 2026-12-21 the [rc.18 release](https://github.com/eddinn/xmage-rust/releases/tag/v0.2.0-rc.18)
was built from `daf4f9e`. The [release workflow](https://github.com/eddinn/xmage-rust/actions/runs/50816841524)
passed 480 Linux, 477 Windows and 479 macOS tests. The optional installed-picture test passed separately on Linux.

- [x] After publication, checked the SHA-256 digest of each archive on its destination machine. Started the packaged clients on Arch Linux, Windows 11 and macOS Tahoe on Intel. The Apple silicon runner also started the universal binary and imported a card. Interactive Apple silicon play remains unverified.
- [x] Imported a card into a fresh catalogue on each platform. Reopened an rc.17 profile in rc.18 and compared the saved deck files byte for byte. All three kept two main-deck cards and one sideboard card. The rc.17 update notice appeared on Arch.
- [x] Played a single game and a best-of-three through the published clients on stock XMage 1.4.63-V2. The matches ended 1–0 and 2–0 through life loss. Checked spectator views, ordered chat, a mulligan, sideboarding and both results in match history. These were short, repeatable games.
- [x] All three original server recordings failed the gzip integrity check. Verified timeout recovery on Arch. With separate readable recordings all three clients reached frames 1, 11, 10 and 11 in sequence, then played through frame 19. Restored the original recordings and checked their hashes.

#### Further play on the published rc.18 packages, 2026-12-21

- [x] Verified the three package hashes and ran the supplied desktop applications against an isolated stock XMage 1.4.63-V2 server. Arch Linux, Windows 11 and macOS Tahoe on Intel occupied three seats alongside the server’s computer player. Three-round Swiss finished all six pairings. Single elimination finished both semifinals and the final. Arch beat Mac on turn 8 with 5 life left. Each pairing required one win.
- [x] Windows beat Arch 2–1 after losing the first game. Both players exchanged a card during sideboarding. Mac watched all three games. Mac then beat Arch 1–0 while Windows watched. All 11 matches (13 games) ended in combat without concessions or timeouts. These were repeatable stress decks with Mountains and Spark Elementals. See the separate gameplay checks below for constructed decks.
- [x] Arch returned to the same opening hand through **Wait for me**. Interrupting Windows in Swiss round two and macOS in round three returned the live hands and decisions. Windows also recovered the sideboard and a spectator view after network interruptions.
- **Two issues in the downloads.** After an earlier match or watch, reconnect could wait for the full 15-second deadline and falsely report that a game or the active table was missing. Also, a finished spectator tab counted as an active table when disconnecting on Windows and macOS.

#### Development builds after rc.18

- [x] Tested local builds with the [reconnect fixes](https://github.com/eddinn/xmage-rust/commit/b78fd509e9c7b262a47b16f9d9f42ef630c9c38e) on all three desktops in separate profiles. Finished matches and tournaments no longer delay the active game. An ended watch no longer counts as a live table when disconnecting. A watch closed after game one stayed closed through a reconnect in game two and could be reopened from the lobby.
- [x] Finished a 1–0 match and a 2–0 match with repeatable opening triggers from Chancellor of the Dross. Interrupted an Arch player, an Arch spectator and a Mac player. Cut both players’ connections during sideboarding. Windows and Mac regained their decks and submitted them for game two.
- [x] Repeated the tournament case in a four-seat, two-round Swiss event. Dropped each desktop’s connection during the round-two opening decision with the first result still open. All three kept the earlier result and regained the same seven cards and the keep prompt. Screenshots confirmed recovery within four seconds of the server accepting each reconnect. This excludes the time offline and the automatic retry delay.
- [x] The full test suites passed on Linux (488), Windows (485) and macOS (487). Each also passed 31 layout checks at 70% with Fit to window. The optional installed-picture test passed separately on Linux.

### Stability before 0.2.0

The feature freeze began on 2026-12-05. The checks below record the work leading up to the first stable release.

Everything planned for 0.2.0-rc.1 was seen, and it was the release candidate (2026-12-05). 0.2.0-rc.2 added the Auto-pass buttons below, the one feature taken in after the freeze at the owner's request. Its narrow-window layout was broken; 0.2.0-rc.3 (2026-12-05) has that fix and the ones after it below, each seen working first. 0.2.0-rc.4 (2026-12-06) has the fixes for the owner's reports after it, below, seen on Linux and Windows; the owner chose to release it before the one case not yet seen (a choice naming a card). 0.2.0-rc.5 (2026-12-06) has the fixes after it below, from the owner's reports and a review of the whole code that both reviewers approved, seen on Linux and Windows. 0.2.0-rc.6 (2026-12-07) has the folder fix after it below, reviewed and approved by both reviewers and seen on Linux, Windows and macOS. 0.2.0-rc.7 (2026-12-07) has the fixes from thorough testing on macOS after it below, reviewed and approved by both reviewers, seen on macOS, with the test suite run on Linux, Windows and macOS; macOS is no longer a beta. The owner chose to release it before three cases not yet seen in play (a spell the computer casts in your turn, a stolen creature, the dock's scroll reset for a new question), which rest on their tests. 0.2.0-rc.8 (2026-12-07) has the layout fixes for the owner's reports after it below (every wall of cards wraps into rows, at least four to a row), reviewed over two rounds and approved by both reviewers, seen on Linux, with the test suite run on Linux, Windows and macOS. The owner chose to release it before three places not yet seen (a draft's pack, sideboarding between games, the server's request buttons), which use the same grid or wrapping and rest on its tests. 0.2.0-rc.9 (2026-12-07) has the owner's floor for Fit to window after it below and the keyboard size fix its review found, reviewed over two rounds and approved by both reviewers, seen on Linux, with the test suite run on Linux, Windows and macOS. The owner chose to release it before two last small changes were seen (Ctrl and 0 drawing at once where the zoom already is 100 %, and a held Ctrl and 0 saving only a change), which rest on review and tests. 0.2.0-rc.10 (2026-12-08) has the dialog fixes after it below (headings clear of the close X, every screen at least 760 × 560 points, tall dialogs and their lists scrolling and opening at their top), reviewed over seven rounds until both reviewers approved with no findings, seen on Linux, with the test suite run on Linux, Windows and macOS. Two dialogs open at once wasn't seen (the server can't be made to send a message while one is open) and rests on its test. 0.2.0-rc.11 (2026-12-08) has the owner's deck delete and the import into a new named deck after it below, reviewed over six rounds until both reviewers approved, seen on Linux, Windows and macOS, with the test suite run on Linux, Windows and macOS. 0.2.0-rc.12 (2026-12-10) has the owner's stock parity audit ([stock-parity-audit.md](stock-parity-audit.md)): every function of the stock client that this client lacked, built in five stages by the owner's rule that all functionality must be identical, each stage seen on Linux and reviewed, then all of them checked on Windows and macOS, with the 20 fixes that pass and its two reviews found. The owner chose to release it before four cases were seen: the Option shortcuts, typing in the searches and Escape during a press on macOS (seen on Windows, same code), and a card link naming part of a card the game never showed, which rests on its tests. 0.2.0-rc.13 (2026-12-12) has the fixes from the owner's review of rc.12 (the audit's section "The owner's review of 0.2.0-rc.12"): scroll arrows, the Set list, a players list that stays still, Preferences regrouped, the features that serve no player here taken out, and the screens that cut off their content with real amounts of data, seen on Linux and reviewed over two rounds, with the test suite run on Linux. Its Windows package was then checked on Windows (the audit's section "Windows pass of 0.2.0-rc.13"), which found a sideways scroll arrow that did nothing in a small window, fixed after the release. 0.2.0-rc.14 (2026-12-12) has that fix and a build that runs once per release tag, seen on Windows and macOS (the same section), with the test suite run on Linux. 0.2.0-rc.15 (2026-12-13) has the fixes from the owner's review of rc.14, below, seen on Linux and reviewed over two rounds, with the test suite run on Linux; the owner chose to release it before they were seen on Windows and macOS. 0.2.0-rc.16 (2026-12-14) has the fix for the owner's report of a cost to attack that couldn't be paid (Propaganda), below, seen on Linux and reviewed, with the test suite run on Linux; the owner chose to release it right away. 0.2.0-rc.17 (2026-12-15) has the fixes from the owner's review of rc.16, below, seen on Linux, Windows and macOS and reviewed, with the test suite run on Linux; the one fix from that review (a click on a list's scroll bar) was seen on Linux.

0.2.0-rc.15 has the fixes from the owner's review of rc.14 (the audit's section "The owner's review of 0.2.0-rc.14"): scroll arrows and bars only where more than 3 points are hidden, a list kept open while its arrow scrolls it, the Sideboard sized to its cards, the stack column and the surveil window fitted, and attackers and blockers taken back before you confirm, with **Cancel attack**. Seen on Linux (archvillain) on 2026-12-13 and reviewed over two rounds, the test suite run on Linux; the stack column and the surveil window were found while taking the README's screenshots, after the second round.

- [x] The rc.14 review's fixes on Windows and macOS. Seen on 2026-12-13 with the published 0.2.0-rc.15 packages (checksums as in the release), wintest (Windows 11) in the owner's RDP session and mactest (macOS Tahoe, Intel), each with its own data folder, against the test server: the Sideboard between games (60 cards, an empty sideboard) without arrows in Pictures and List, in the match and under the Lobby tab, at 100 % and on Windows also at 70 % with Fit to window; a deck list and the cheat list scrolled by their arrows stayed open, the down arrow gone at the list's end and the up arrow at its top; **All attack**, a Grizzly Bears clicked back, then **Cancel attack** took back the other bear, the vigilant Serra Angel and an Ornithopter while the Juggernauts, which must attack, stayed, and the button went away; on Windows a block with the Angel taken back by a second click; on the Mac a spell on the stack shown whole with no arrow, and Consider's surveil window whole; the catalogue's board on Fit at 100 % (Mac) and 70 % with Fit to window (Windows), its arrow showing only where the page runs on. Nothing new found.
- [x] Catalogue panel, field hints and long paths at fractional zoom. All 27 layout tests passed at 70 % with Fit to window on Linux, Windows 11 and macOS Tahoe. The macOS run exposed clipping on wrapped lines in the fallback Save as field.
- [x] Chat card hover at 70 %. The regression test follows the pointer across adjacent glyphs.
- [x] Two simultaneous four-seat Sealed Swiss tournaments on stock XMage 1.4.63-V2. After **Wait for me**, the Rust client recovered both 90-card pools, submitted separate 40-card decks and received the correct opening hands and results in both rounds. The test guest conceded after each opening hand. **Show** reopened both final standings after the AI matches ended.
- [x] Disconnect counts live tables. Reopening finished standings from **Match history** had triggered a concession warning. Regression tests also cover local and server replays alongside an active tournament.
- [x] Actual Windows 11 and macOS Tahoe desktops, 1120 × 760. The Mac hosted and Windows joined a two-player match. Both clients played lands and saw the other player's board. Windows set a stop on the opponent's end step and stopped there. Both displayed a card link sent in game chat.
- [x] Restarted both desktop clients with **Wait for me** in a second match. Both recovered the Library tab with the accepted deck. With only the custom sets installed, both counted 53 remaining Islands as lands, labelled the sideboard cards and opened game two with 59 cards after moving one to the sideboard. The priority outline clears the Library and Hand counters.
- [x] Four-seat Sealed Swiss and Booster Draft Swiss on stock XMage 1.4.63-V2, each with a computer opponent and Rust desktops on Arch Linux, Windows 11 and macOS Tahoe. Each guest received 90 Sealed cards and logged all 45 draft picks over three Dominaria packs. Each submitted 23 spells and 17 basics, played two one-game rounds and saw the same four results. We used concessions to advance the pairings.
- [x] Limited search covers both card grids and keeps the submitted pool intact. A finished round left open for review no longer prompts a concession on disconnect. Regression tests cover the same tab beside a live match and a game still awaiting its next round of sideboarding.
- [x] Four-seat Constructed Elimination, custom Jumpstart Elimination and imported cube Sealed and Booster Draft Elimination on stock XMage 1.4.63-V2. Three Rust desktops on Arch Linux, Windows 11 and macOS Tahoe played alongside one computer. Each guest advanced to a final. Concessions moved the one-game rounds along.
- [x] Imported a 360-card cube with an extra card in its sideboard. All 270 Sealed cards across the three guests came from the main deck. Each draft log matched the 45 cards in that guest's deck and pool after excluding the added basics. Each custom Jumpstart deck matched two supplied packs, including one player getting the same pack twice.
- [x] Built-in Jumpstart Elimination reached a winner on the same desktops. With the final still running, the eliminated guests could leave the standings or disconnect without withdrawing, then reopen the standings and watch the final. The finalist retained the Withdraw action. The tournament type menu and the Linux file path dialog reopened above Create tournament even with a fast click.
- [x] Completed a four-seat Constructed Swiss tournament on stock XMage 1.4.63-V2 with the Arch Linux, Windows 11 and macOS Tahoe desktops and one Computer - mad seat. All four played the same Freeform Unlimited deck with 22 Mountains and 38 Spark Elementals. All six one-game matches across three rounds ended on turns 7–9 through combat damage, without concessions or timeouts. All three guests reopened the same 9/6/3/0 standings from Match history.
- [x] Completed three rounds of best-of-three Constructed Swiss on stock XMage 1.4.63-V2 with the Arch Linux, Windows 11 and macOS Tahoe desktops and one Computer - mad seat. Three matches went 2–1 and three went 2–0. All 15 games ended through combat damage on turns 7–12, without concessions or timeouts. All three guests reopened the same 9/6/3/0 standings after restarting.
- [x] Checked all 14 desktop sideboard submissions. Each player started with 38 Spark Elementals and 22 Mountains, with seven more Elementals and eight Mountains of another printing in the sideboard. Game two used 37/23 and game three used 39/21, keeping the sideboard at 15. The Library tab and opening hands reflected the changes. Each new round restored 38/22. On Arch, moving a card in Pictures and choosing Reset changes also restored 60/15 before the swap in List.
- [x] A card in both sections appeared twice in the local printing warning. On all three desktops the updated client named it once. In a separate test deck, **Use listed printings** offered one replacement for the same Mountain printing in both sections and saved all 60 main deck and 15 sideboard copies with the new printing.
- [x] Played four-player Commander Free For All to a turn 26 win on stock XMage 1.4.63-V2 with the Arch Linux, Windows 11 and macOS Tahoe desktops and a Computer - mad seat. Two Isamarus damaged the same player, traded in combat, returned to the command zone and each cost three mana to recast. Omnath eliminated the other three players at 4, 18 and 16 life through commander damage. No concessions or timeouts.
- [x] Repeated Commander with the fixed clients. All three showed separate Isamaru totals before and after the recasts. The eliminated Windows seat kept watching with both viewing menus available and no play prompt. Its result distinguished elimination on turn 21 from the end on turn 26. The life statistic now names life lost by opponents from all causes.
- [x] Reopened the same 236-step local replay on all three desktops and checked the opening step, final damage, then turns 19 and 9 in reverse. Each showed only the damage known at that step. New recordings keep totals even when a commander disappears within a step.
- [x] Tested a current-turn rollback after combat. On the retest, the Arch and Windows approval dialogs identified the Mac requester. All three restored 38 life to 40 and removed the Isamaru hit. Repeating the attack counted exactly 2/21.
- [x] Completed three single-game Legacy matches through the Rust desktop UI on stock XMage 1.4.63-V2. No concessions or timeouts. Arch Linux Burn beat Windows 11 Faeries on turn 16 at 3 life after Daze, Snap, ninjutsu, two Spellstutter Sprite counters and Counterspell on Fireblast. The local recording ends in combat damage.
- [x] macOS Tahoe White Weenie beat Arch Linux Burn on turn 14 at 13 life while Windows watched. Selected one of two Human tokens for Searing Blood, searched for equipment with Stoneforge Mystic, ordered triggers, grew two Pridemates and dealt the final two damage with Sword of Fire and Ice.
- [x] macOS beat Windows on turn 15 at 27 life. On Windows, selected one tapped Island for Snap, unselected it, chose both and saw them untap. Also bounced Thraben Inspector in response to equip and picked two of three tapped Islands. On Arch, reopened the first game as a player and the third as a spectator from local recordings and sought to the last step of each. The server logged a missing state bookmark in the first two games. All three server recordings failed gzip validation.
- [x] A partial catalogue now distinguishes missing data from confirmed deck violations. Verified the Legacy refresh hint on the create and join screens. A UI test clicks two tapped Islands separately and then unpicks the first.
- [x] Restored two simultaneous games after **Wait for me**, a client restart and guest reconnect on Arch Linux. Both hands and pending actions returned. Finished the duel against Windows 11 on turn 5 and the match against macOS Tahoe 0–2 after sideboarding. No concessions or timeouts. These were deliberately repetitive Limited stress decks in a private stock 1.4.63-V2 lobby.
- [x] A 20-creature attack with Plant, Myr and Insect tokens, Fervor, both Hornet Queens, Avenger of Zendikar, Myr Battlesphere and Craterhoof Behemoth dealt 430 damage. The long Battlesphere question hid all answers until scrolled. The text now scrolls above the buttons. The minimum game window test clicks **No** directly.
- [x] Server replay selection and seeking on all three desktops. The stock server truncated all six new recordings, in addition to the 20 earlier failures. Kept the originals and used three valid, numbered test recordings with the same game IDs in the isolated lab. Opened Game 1 and Game 2 of one match and the only game of another. Verified frame 1 → 11 → 10 → 11, pause, resume, the end at 19 and Close replay. Server file creation remains outside client scope. The previous timeout and lobby recovery check still applies. Separately, the server logged a missing undo bookmark during Show and Tell. Play continued normally.
- [x] The owner's review of rc.16 (the audit's section of that name): no scroll arrows, menus taller than the
      window scrolling, the two-line players list, and Create match's buttons in sight with its options open. Seen on
      Linux (archvillain) on 2026-12-15.
- [x] The same on macOS (2026-12-15), with the two faults found there fixed: a player's figures cut short ("MQP 1…"), and
      hand cards rising through a card's details. Both fixes seen on macOS and Linux.
- [x] The same on Windows 11 (2026-12-15), with both later fixes. Nothing new found.
- [x] The review's fix: a click on the scroll bar of a list or menu keeps it open. Seen on Linux on 2026-12-15.
- [x] Clicked the list scrollbar on Windows 11 and macOS Tahoe. The list scrolled and stayed open on each.
- [x] A cost to attack could not be paid (the owner's report of 2026-12-14, a game against a human with Propaganda):
      after **Yes** to "Pay {2} to attack?", the payment showed only **Cancel payment**, no land was lit, and a click on
      a land sent nothing. XMage lists nothing playable while attackers are declared (its "silent" step), and the
      client took land clicks during a payment only from that list; the stock client sends any click and XMage taps
      what it can. Fixed: when XMage lists nothing, a payment takes your untapped permanents that make mana (and, on a
      turn you control, that player's), lit as usual, and Auto-pay uses them. Reproduced with 0.2.0-rc.15 on
      archvillain (Propaganda against two Grizzly Bears and Plains), then seen fixed on 2026-12-14: Auto-pay paid {2}
      for one bear with tapping for you on; for the other (Shift-click, so by hand) the untapped Plains were lit,
      Auto-pay was offered, and two clicks on Plains paid it; both attacked. Archangel of Tithes' "Pay {1} to block?"
      was paid by Auto-pay and the Serra Angel blocked (there XMage named the defender as priority player, so this
      case may have worked before). Seen on Windows and macOS on 2026-12-14 with the published 0.2.0-rc.16 packages
      (checksums as in the release), wintest (Windows 11) in the owner's RDP session and mactest (macOS Tahoe, Intel),
      each with its own data folder and tapping for you off, against the test server: on both, after **Yes** the
      Plains were lit with **Auto-pay** offered; the {2} was paid three times on each system, with **Auto-pay** and
      by clicking two Plains, one bear attacked on the first turn and both on the next, and the computer lost life
      each turn. Archangel of Tithes' {1} to block was paid by a Plains click on macOS and by **Auto-pay** on
      Windows, and the Serra Angel blocked.

Test machines: archvillain (Linux, KDE), wintest (Windows 11) and, back in service by the owner's word on 2026-12-08, mactest (macOS Tahoe 26, Intel) for live checks. mactest was out of service from 2026-12-07: the macOS-specific code (folders, invite links, Cmd for keys, reduced motion, sounds, window and start-up handling) was tested on it through 0.2.0-rc.6 and rc.7, and the rest is the same code on every system. Each release's GitHub macOS job still builds the universal app, runs the test suite and starts the packaged program. A change to that macOS-specific code, an upgrade of the window, graphics or file-dialog libraries, or a report of a Mac-only problem would need a Mac again.

Double-faced cards, Close game in a best of three and the land choices with two-colour lands and hybrid costs were
seen on archvillain on 2026-12-05, and the land choices on Windows the same day. Seen on archvillain on 2026-12-05
with 0.1.20 and later: a booster draft tournament (picks, suggestions, Limited deck building, a game conceded, the
Limited sideboard, game 2 rejoined after a client restart, the match result and the finished standings); a
Constructed Elimination tournament (the game result over the lobby Sideboard screen, Back to lobby once the event
is Finished); and a Sealed Swiss tournament (the game result over the Limited sideboard). Fixed on the way: the
result hidden behind the sideboard, Withdraw offered on a finished event, and the sideboard after a restart.

Added after 0.2.0-rc.1 at the owner's request: **Auto-pass choices** under Preferences → Keys, the skips as
buttons over the game's buttons. Seen on archvillain on 2026-12-05: the setting both ways (the Auto-pass menu back
with the menu chosen), the framed buttons with their keys on hover, and a click on Next turn, Your next turn and
End step before your turn, the running skip lit (also while the game waited for a discard) and unlit once done.

- [x] The row on a line of its own in a narrow window. In 0.2.0-rc.2 it drew over Chat and log and Rewind in a
      1120 px window at 100 % (in a wrapping row `available_width` is the whole row's), and at 150 % ran off the
      window's left edge and pushed the game screen with it. Fixed: the row's width is counted from its labels,
      and it sits right-aligned on the title line when it fits, right-aligned on a line of its own when not, and
      wraps from the left when even that is too narrow. Seen on 2026-12-05 at 100 % and 150 % in the 1120 px
      window and maximized, and with Fit to window at 70 % in both; a click on Next turn worked in the wrapped row.

Found while testing the Auto-pass row, fixed after 0.2.0-rc.2 and seen on archvillain on 2026-12-05:

- [x] A game in a window too small for it at the chosen size (110 % and 150 % in the Standard window) cut the seats'
      sidebars off and pushed the boards out. A game now always has 1120 × 760 points and shows smaller to fit;
      the lobby and Preferences keep the size. Seen at 110 % and 150 % in the Standard window (games at 100 %), 200 %
      maximized on Full HD (games at 138 %), the note in Preferences, Ctrl and − shrinking a fitted game at once,
      and Ctrl and + leaving it at its room.
- [x] Cards looked soft at every size (the owner's report): mipmaps blended in each picture at half size. Pictures
      are now kept at widths from 745 down to 47 pixels, each about 0.7 of the one before, and a card is drawn from
      the narrowest at least as wide as it shows, without mipmaps. Seen at 110 % maximized against the old build:
      the hand's rules text readable where it was a blur, 44 % sharper by measure, the battlefield 24 %, the
      inspector and the hover picture as sharp as before.

Seen on Windows (Fury) on 2026-12-05 against the computer on the lab server, maximized and in the Standard window:
the opening hand, the hand, the hover picture, a land on the battlefield and the inspector with both faces of
Shatterskull Smashing all sharp; the game in the Standard window at 100 % with its seats whole; the Auto-pass buttons
row at the right of the title line maximized and on a line of its own in the Standard window. Found there and fixed:

- [x] In a window too narrow for them beside the steps, the game's buttons (Auto-pass, Cancel auto-pass, Hold
      priority, Full control, Game actions) took a line of their own at the left in reverse order, Game actions
      first; since 0.2.0-rc.1, and their width was measured a frame late. Now their width is counted from their
      labels, and on a line of their own they sit at the right in the same order as beside the steps. Seen on
      Windows on 2026-12-05 in the Standard window and maximized, with the Auto-pass menu and with the Auto-pass
      buttons (four buttons, under the skips' row).

Reported by the owner after 0.2.0-rc.3 (2026-12-05) and fixed:

- [x] Cards still a little fuzzy, also in the hover picture and the inspector (his settings: 100 %, Full HD window,
      Fit to window). A card drawn from the next of the fixed widths was shrunk by the graphics card, which blends
      neighbouring pixels. Each card is now drawn from a copy made for exactly the pixels it covers, on whole
      pixels; a card changing size shows the nearest copy until it has kept its size for 0.12 seconds. Seen on
      archvillain on 2026-12-06 at 100 % with Fit to window, maximized (shown at 97 %): the hand, the battlefield,
      a tapped card, the hover picture's small print, the inspector and the deck editor sharp; frames took at most
      3.4 ms. Seen on Windows on 2026-12-06 with the owner's settings (100 %, Full HD window, Fit to window):
      the opening hand, a tapped card, the hover picture, the cast reveal and the inspector sharp, flavour text
      and the small print readable.
- [x] One card in two printings: an opponent's Blood Moon showed in one printing as it was cast and in another on
      the battlefield. The cast reveal, the game log's hover and the game's choice hints took the catalogue's
      printing by name; they now show the printing the game plays, kept for every card the game has shown, and
      the reveal waits up to 0.7 seconds for the game to show the spell. Seen on archvillain on 2026-12-06 against
      the computer playing Wilds of Eldraine's Blood Moon, Tenth Edition's Goblin Piker and Shock (the catalogue
      prefers Ninth Edition, Magic 2012 and Marvel's Spider-Man): the reveal, the stack, the log's hover before
      and after it resolved, the battlefield and the inspector all in the game's printing. Not yet seen: a choice
      naming a card (its hint picture). Seen on Windows on 2026-12-06 as well: Wilds of Eldraine's Blood Moon in
      the reveal, the stack, the log's hover, the battlefield and the inspector, Shock in Tenth Edition.
- [x] Window off the screen (found while checking the above on Windows): the Full HD window opened at (338, 338)
      on a 2560 × 1440 screen, so its bottom ran under the taskbar, because the system grows a window from its
      top-left corner. A window resized now keeps its centre and stays on the screen it is on, and the size is
      applied only once the window has been measured and Fit to window's zoom has stopped changing (before that
      egui sizes windows in a zoom about to change: the first attempts put the window at (1488, 1188), then made
      it 296 × 197). Seen on Windows on 2026-12-06: a start with Full HD at (0, 22), Full HD to Standard at
      (400, 182), Standard at (260, 260) to Full HD at (0, 100), QHD maximized, Full HD from maximized at
      (312, 145). Seen on archvillain (KDE Wayland, which gives no window positions): a start with Full HD on its
      1920 × 1080 screen maximized.

Reported by the owner after 0.2.0-rc.4 (2026-12-06) and fixed:

- [x] The enlarged picture where the pointer rests was blurred for some cards (Raucous Theater, Wrenn and Six)
      and sharp for others (Garden of Freyalise). It borrowed the copy made for the card on the table and
      stretched it: his screenshot matched a copy about 160 pixels wide stretched to 240 and measured less than
      half as sharp as the picture made for 240. The ones that looked sharp lay on the table at about the
      enlarged size. The enlarged picture, the game log's and the inspector's now have copies of their own,
      asked for as soon as the pointer is on a card; a picture saved by hand in the catalogue, drawn from the
      whole picture squeezed into a box of another shape, is drawn from a copy made for its pixels too. Seen on
      archvillain on 2026-12-06 at 100 % with Fit to window, maximized, measured against the same picture
      resized to the same pixels: the opponent's Mountain 14.5 against 12.4, Blaze in the hand 12.7 against
      11.0 (stretched from the hand's copy, as 0.2.0-rc.4 drew it, 5.5), the saved picture 11.9 against 10.9;
      the inspector and the log's Shock sharp to the eye. Seen on Windows on 2026-12-06 with the owner's settings
      (100 %, Full HD window, card text after 0.1 s, Scryfall's large size), each aligned with the same picture
      made for its pixels: Karplusan Forest's hover from the hand 19.5 against 18.2 (0.2.0-rc.4 would stretch
      the hand's copy: 6.4), the Forest on the battlefield (a copy 188 pixels wide) 11.6 against 10.9 (7.0),
      the inspector 320 pixels wide matching the made copy almost pixel for pixel, 11.2 against 10.2.
- [x] The owner's rule, 2026-12-06: whichever picture size a player chose, everything shows crystal clear. A
      picture narrower than the card on screen (Scryfall's small size, Gatherer's, the normal size on a large
      or high-resolution screen, the stock client's folder) is now fetched at Scryfall's narrowest size that
      covers it and kept in its place. Seen on archvillain on 2026-12-06 with the small size chosen and the
      game's core-set pictures removed from the store: the opening hand's Mountain (M10), Rolling Thunder,
      Banefire and Fireball were kept at 488 × 680, and the opponent's Mountain enlarged measured 14.5 against
      12.4 for the picture made for its size (stretched from the small picture: 7.2). At 200 % with German
      pictures and the small size, Blaze's German picture was kept at 672 × 936 for the catalogue's details.
      With Gatherer as the source, Blaze came at 744 × 1039 (Gatherer's pictures are no longer small), so
      nothing larger was fetched. Found: Scryfall's German pictures of Tenth Edition, Magic 2010 and Murders at
      Karlov Manor are marked low-resolution scans; the large size of one measured less than half as sharp as
      the English one. The owner's answer, 2026-12-06: show a language's picture only when it is sharp, else
      English. Now the client reads Scryfall's entry for the printing in the language and takes its picture only
      when it is a high-resolution scan; pictures in other languages kept by earlier clients are removed once.
      Seen on archvillain with German chosen: the 11 kept before were removed at the first start; Spider-Man's
      Shock kept and shown in German, Tenth Edition's Blaze and Tempest's Shocker noted as having no sharp
      German picture and shown in English. On Windows the same day the large size was kept and nothing larger
      needed. The PNG size, seen on archvillain the same day at 150 % with Fit to window off on a 2560 × 1600
      screen at 200 %: the catalogue's details drew Tenth Edition's Blaze 825 pixels wide, and the client
      fetched and kept Scryfall's PNG (745 × 1040) in place of the normal picture it had; it measured as sharp
      as the PNG resized straight to 825 pixels, 9.3 against 9.3 (from the large size it would be 8.2, from
      the normal 5.7). Found there: the details popup kept its 760 points in a window narrower than that and
      was cut off on the left; it now narrows to the window, its picture and text with it.

- [x] Found reading the picture code after the owner asked whether the fix holds, 2026-12-06: one worker both
      downloaded pictures and made the copies of pictures already kept, so a copy (the enlarged picture, the
      details) could wait behind other cards' downloads and show stretched meanwhile: seconds at a game start,
      30 seconds after Scryfall's rate limit. Copies now have a worker of their own; a picture that needs the
      network is handed to the one that downloads. Seen on archvillain: with a page of 43 pictures downloading,
      Fog's details sharp within 2 seconds (14.7, as after 40 seconds); Fog kept only 146 pixels wide was
      fetched at 488 and shown sharp within 2 seconds.

- [x] A review of the whole code by two reviewers (Codex and a Fable agent), at the owner's request on 2026-12-06,
      and five re-reviews of the fixes until both approved. Fixed, each with a test: a picture copy kept after its card left the
      screen in the same frame, a new size waiting for a frame that never came, a copy stretched for want of a
      larger picture never made again, results asked for in the old language (or before a picture was saved by
      hand) replacing the new ones, a compact card at a fraction of a pixel drawn one pixel off its copy, the
      details placeholder for tokens and per-face pictures, the localized pictures purge running before older
      pictures moved in, a moved catalogue losing the changes made before the restart (and the copy left behind
      removed when the second copy failed or was cut short), the Commander and Brawl leader check (Grist, legendary
      Vehicles and Spacecraft with power and toughness in Commander only, partners of the same kind only), an object stream naming fields without limit, a URL decoder reading past a multibyte
      character, an import read whole before its size check, a popular deck's format saved under the wrong deck,
      a replay or file save replacing a file without asking, the draft cleared by another table's start, Play vs
      computer starting another table (also after the server refused it or the session ended), a tournament lost
      while restoring (and a match sideboarding meanwhile kept, with its editor),
      smart stops on lands with other abilities, the other face's name in the deck count, Auto-pay taking a dual
      whose other colour was needed, and the picture store's limit checked only at the end of a download.
      Seen on Windows on 2026-12-06 at 125 % with Fit to window (Full HD window), each measured against the
      same picture resized to its pixels: the hover 8.4 against 8.4, a compact land untapped 9.5 against 9.5 and
      tapped 8.6 against 8.6, a small compact creature 12.5 against 12.5, the opponent's tapped attacker 10.1
      against 10.1, the stack 13.5 and 13.8 against the same, the cast reveal 6.3 against 6.3, the inspector
      10.6 against 10.6; with full battlefield cards a creature 18.0 against 18.0 and a tapped land 9.6 against
      9.6; with German pictures (Foundations' Arcanis, Scryfall's only sharp German scans in the set) the
      catalogue 24.0, the details 20.2 and in a 900-pixel window 23.6, the deck editor 24.9, each against the
      same; the game's printings, whose German scans are all low-resolution, stayed English. Seen on archvillain
      the same day at 70 % with Fit to window: the stack 18.1 against 18.1, a full tapped land 15.8 against
      15.8, compact cards tapped 14.8 against 14.8 and untapped 11.7 against 11.7 (the stock client's picture),
      the hover 11.3 against 11.3. Seen on archvillain after the last fixes, with the catalogue refreshed: the
      Formats badges legal in Commander for Parhelion II, The Seriema, Toothy with Pir and Rose Tyler with The
      Tenth Doctor, Parhelion II refused as a brawler, Toothy with Vial Smasher refused as a pair; the picture
      language switched to German (the catalogue's sharp German pictures shown, the rest English) and back,
      every picture English again.

Found after 0.2.0-rc.5 (2026-12-07) and fixed:

- [x] A picture folder chosen, then a catalogue folder chosen before the restart: the catalogue's move kept
      the pictures' folder in use then and dropped the choice, so the pictures stayed where they were and
      their copy went unused (found in a test on macOS Tahoe; the same code runs on every system). A folder
      already chosen now stays chosen; a test moves both in one run in either order. Seen on archvillain on
      2026-12-07: with 0.2.0-rc.5 the same steps left the pictures in their old folder; with the fix both
      moved, the old copies were removed at the restart and the catalogue showed its pictures. Seen the same
      day with the fixed build on mactest (macOS) and on wintest (Windows 11, in an RDP session): pictures'
      folder chosen first, then the catalogue's, before the restart; the new catalogue kept the chosen
      pictures' folder, and after the restart both files were opened in their new folders. On wintest the
      old copies were removed and the card catalogue showed the downloaded pictures. After the review fixes, seen
      again on archvillain with the final build, and the other case too: the pictures' folder missing at the start
      (moved away), pictures downloaded into the catalogue's folder meanwhile, the catalogue moved; after the
      restart those 60 pictures were still in use and the old catalogue was removed.

- [x] Found while running the tests on wintest and mactest, 2026-12-07: two tests wrote a pointer into the
      player's own folder (`%LOCALAPPDATA%\xmage-rust`, `~/Library/Application Support/xmage-rust`,
      `~/.local/share/xmage-rust`) leading to a temporary folder, so a client started there afterwards found
      its catalogue missing. The tests now keep a user folder of their own; a test checks the player's
      pointer stays as it was. Repaired on mactest (the pointer from Codex's snapshot of the morning), wintest
      and Fury's WSL (pointers only the tests had made, removed). The installed clients were not affected
      while running, and no catalogue, picture or deck was touched.

0.2.0-rc.6 seen on mactest (macOS Tahoe 26.7.3, an x86_64 virtual machine), 2026-12-07:

- [x] The update: 0.2.0-rc.5 showed "Version 0.2.0-rc.6 is out". The rc.6 download is a universal app (x86_64 and
      arm64); it started showing 0.2.0-rc.6 and no update notice.
- [x] The player's own data: 117,442 printings with pictures in the card catalogue, a sharp picture in the card
      details, the deck "mac vm smoke test" opened in the deck editor, a test hand of 7 with 53 left.
- [x] Folders: pictures' folder then catalogue folder chosen before one restart, and the other order; both moved
      each time and the old copies were removed. The pictures' folder moved away: the client fell back to the
      catalogue's folder and downloaded 60 pictures there; after the catalogue moved and a restart those pictures
      were still in use.
- [x] XMage Beta's lobby as a guest, with its live tables. Play vs computer is greyed there, as Beta offers no
      computer players.
- [x] A game against the computer on the lab server (archvillain's XMage 1.4.63-V2, reached from the Mac through
      an SSH tunnel as "This computer"): Two Player Duel, Modern, the player's deck. Play first, a mulligan with
      one card put on the bottom, a Mountain played, Lightning Bolt cast at the computer, its target chosen and
      paid with Auto-pay; the computer went to 17 and the game log said so. The computer took its turn (drew,
      played a Mountain). Conceded from Game actions: the result showed the loss on turn 2 and the match stats,
      and Close match went back to the lobby, still connected.

The automatic update is checked at the next XMage release.

Thorough testing on mactest, 2026-12-07 (the owner's order: several games with different decks, then macOS out of
beta). A build of the working tree ran as "XMage Rust dev.app" against the lab server; every fix below was built
again and seen on the Mac before it was ticked:
- [x] Jund against UB control, a best of three won 2-0: Counterspell on a spell on the stack, scry both ways, a
      discard, the result and match history. GW creatures: Pacifism, Glorious Anthem, summoning sickness, Draw
      first and Play first, wins required, the computer's deck chosen.
- [x] Jund against the computer, won on turn 19 and on turn 16: Blightning, Terminate, Shivan Dragon paid land by
      land, Rancor, Kolaghan's Command with two modes and its targets, Rampant Growth and Terramorphic Expanse
      searching the library, Bloodbraid Elf's cascade (Terminate revealed, declined, put on the bottom), trample
      damage assigned to a blocker, concede. Match stats checked against the game each time (damage dealt 22 and
      21, life lost 10 and 12, spells cast 5 and 6, creatures died, the star).
- [x] A multi-target burn deck (Fireball, Rolling Thunder, Forked Bolt and others) against the computer: Fireball
      at one target and at two (X 4, 2 damage each, the extra target's cost in the payment) with a single Done,
      Rolling Thunder and Forked Bolt divided between a creature and the player, X chosen with the stepper,
      Fireball taken back at its payment, concede; the stats again (damage dealt 4, spells cast 4, 3 creatures).
- [x] The deck combo box in Create match and beside Play vs computer opens, closes and picks on every click (a
      frame log showed each click toggling it); the quick-play deck is remembered over a restart.
- [x] Fixed after these games and seen on the Mac: the recap told spells cast in your own turn while you
      auto-passed, your line last ("Computer 1 played Swamp, cast Kolaghan's Command", then "You lost 2 life (18
      now)") and an aura last in its list; Fireball's second question after Done answered for you; creatures
      killed in the phase they were cast in counted as died; More below and a visible scroll bar where the dock's
      question is longer than the dock (trample damage, the value for X in the smallest window); no Cancel for a
      number, which XMage asks again until it gets one.
- [x] Reviewed by Codex and Fable (Fable approved, Codex blocked on one finding), and fixed: a spell seen on the
      stack while you were asked was told again; the recap now shows at your turn's first question, so a spell
      cast in your upkeep while you passed is told; a stolen creature is told ("Computer 1 took Grizzly Bears",
      "You lost Grizzly Bears"); a spell still on the stack at your last question is told with its damage; each
      new question in the dock starts from its top. Both re-reviews approved. Seen on the Mac with the final
      build, a game with Jund: the recap at the first question of turns 4, 6 and 8 ("Computer 1 played 2 × Swamp,
      cast Rampant Growth"; "Computer 1 played Mountain, cast Kolaghan's Command" and "You lost 2 life (18
      now)"; "Computer 1 played Mountain"), your own spells not told. The computer never cast a spell in my turn
      and never stole a creature, so those two cases rest on their tests.
- [x] The test suite on the Mac (263 passed, 1 ignored), on Windows (wintest, the test program built for Windows:
      262 passed, 1 ignored) and on Linux (264 passed, 1 ignored); the counts differ by platform-only tests.
- Not changed: Auto-pay isn't offered for a cost that needs a three-colour land such as Savage Lands (the guide
  says so); such lands are tapped by hand, then Auto-pay pays the rest.

Found after 0.2.0-rc.7 (2026-12-07, the owner's reports) and fixed:
- [x] My decks put every deck box in one row, past the window's edge: egui's wrapping row never wraps a column,
      whose size it learns only after placing it. The owner's rule: "everything should be like the Card catalogue,
      tiled up or auto-wrapped", "it tiles up and wraps when needed to min of 4 per row". One grid
      (`theme::tile_grid`) now lays out the catalogue's pictures, My decks, the deck editor's columns and sideboard,
      the test hand, a draft's pack, the Limited deck builder's and sideboarding's columns, and Match history's
      record: as many to a row as fit, the rest in rows below, and below four to a row narrower instead. The
      Limited areas scroll down only now, as their columns no longer run past the edge. Seen on archvillain
      at 100 % without Fit to window: My decks 4 to a row in the 1120-point window, 8 maximised, 4 narrower at
      760; the catalogue 4 at 760; the deck editor's six type columns in one row maximised, 4 and 2 at 760; the test
      hand 4 and 3 at 760; a Sealed pool's columns 5 and 2; Match history's three record columns side by side at
      760, where before the third and the match list's Result column ran past the edge.
- [x] The catalogue's result list ran a long name under its set's symbol when the sidebar was narrowed
      ("1997 World Championships Ad"): the symbol has a place of its own in the row now, and the name wraps before
      it. Seen on archvillain with the sidebar narrowed.
- [x] Found while checking: at 760 points the deck editor's **Import** and **Export** stood a letter a line, as
      a button inside an area that disables it squeezed into the rest of its row; such a button now starts the
      next row when it doesn't fit (`theme::wrap_before_button`), seen whole on archvillain. The booster set
      fields of Create tournament and the server's request buttons wrap the same way.
- [x] Tests: the grid's sizing, the grid drawn at three widths and inside an area scrolling sideways (fails on
      the old layout: a tile past the edge), the result row's symbol clear of its text at three widths, and the
      menu button on a full row (fails without the fix). 268 passed, 1 ignored on Linux; clippy for Linux and
      Windows clean.
- [x] Reviewed by Codex (BLOCK, one finding) and Fable (APPROVE, five small ones), all fixed:
      - Codex: in a 760×560 window a test hand of nine cards, four to a row, pushed **New hand**, **Draw a
        card**, **Mulligan** and **Close** off the window. The cards scroll in the room the window leaves
        and the buttons stay under them. Test: nine cards at 760×560 keep the whole dialog in the window (fails
        on the old layout: the dialog ran from −66 to 626). Seen on archvillain at 760×560: seven cards
        already scroll, nine reach the third row by scrolling, and the buttons are in sight throughout.
      - Fable: a stacked card's ×N badge was cut where the columns narrow, as the strip each card shows
        narrowed with it. The strip now never goes under the badge. Seen on archvillain with the deck editor's
        columns narrowed at 760: every ×2 to ×11 whole.
      - Fable: no test drew My decks itself. Test: nine decks at 760 lie four to a row within the window (fails
        on the code before the grid fix: a box past the edge).
      - Fable: `tile_layout` gave NaN or panicked for an unusable room or width; now it gives a 1-point tile
        (tested). A fallback for an endless room was removed instead of corrected: egui 0.33.3 gives the
        contents of a sideways scroll area the visible width, so it could never run. The grid test now also
        tries 420 points inside such an area.
      - Fable: a doc line had slipped from `theme::pill` onto `LEAST_ACROSS`; moved back.
      270 passed, 1 ignored on Linux; clippy for Linux and Windows clean.
- [x] Second round: Codex APPROVE, no findings; Fable APPROVE with one: once a long hand scrolls, the scroll
      bar's room left six cards to a row in a window wide enough for seven. The dialog is wider by the bar now.
      Seen on archvillain maximised: 29 cards seven to a row, scrolled to the last, the bar clear of the
      cards; a mulligan's card clicked to the bottom, and at 760×560 a card reached by scrolling clicked to the
      bottom (the clicks Codex noted the tests don't cover).
- Not changed: with **Fit to window** on, the client lays out as in a Full HD window and scales it to the window,
  so a smaller window shows the same screen smaller rather than rearranged; that is what the setting does.
- Not seen live: a draft's pack, sideboarding between games and the server's request buttons (each uses the
  same grid or wrapping, covered by the grid's tests).

Found after 0.2.0-rc.8 (2026-12-07) and fixed:
- [x] **Fit to window** shrank the Full HD screen with the window down to 30 %, so a small window showed it
      too small to read (40 % at 760 × 560, text about 5 pixels). The owner chose a floor: it shrinks no
      further than in the standard window, 1120 × 760 (58 %), and a smaller window rearranges its screens
      instead, as without Fit to window. Test: Full HD, QHD, the standard window, smaller and short windows,
      one between, and a game's room in a window too small for it (fails without the floor). Seen on
      archvillain at 100 % with Fit to window: the 1120 × 760 window "shown at 58 %" as before, and 760 × 560
      now also at 58 %, with Preferences' notes wrapping and the deck editor rearranged, six type columns to a
      row, readable.
- [x] Review (Codex BLOCK, Fable APPROVE with two wording notes): Ctrl and + from a size shown at 87.5 % (150 %
      with Fit to window at 760 × 560, now that the floor holds it there) stepped to 100 %, and the client took
      a zoom of exactly 100 % for Ctrl and 0, so the size went back to 100 % instead of up to 171 %. It could
      happen before at other sizes too. The client now notes which key came, as egui takes it at the end of the
      frame, so Ctrl and 0 is told from a step that lands on 100 %; it also returns to 100 % where the zoom
      already was 100 % (150 % in a game shown at 100 % for its room), where it did nothing. Test: Ctrl and +,
      0 and − as key presses through egui at 760 × 560 and 150 % (+ fails on the old rule), and the size rule's
      cases. Fable's notes: Preferences' wording reads without the seeming contradiction, and the guide says a
      Full HD window on a screen scaled above about 170 % (a Retina Mac at 200 %) rearranges too. Seen on
      archvillain at 760 × 560 with Fit to window: 150 % "shown at 88 %", Ctrl and + (the keypad's) made it
      171 % shown at 100 %, and Ctrl and 0 then 100 % shown at 58 %.
- [x] Second round: Codex APPROVE, no findings; Fable APPROVE with two small ones, both fixed: Ctrl and 0 where
      the zoom already is 100 % asks for the next frame at once (else it waited for the next input), and a held
      Ctrl and 0 saves the size only when it changes rather than on every repeat. 272 passed, 1 ignored on
      Linux; clippy for Linux and Windows clean.

The published 0.2.0-rc.9 was checked on archvillain on 2026-12-07: its checksum matched the release's, the
installed rc.5 announced it, and in it the floor and keys, the deck editor's, My decks' and the catalogue's rows
and a game against the computer (an X spell, its target, auto-pay, a concede) worked. Found there and fixed:

The following nine entries record the completed rc.10 dialog fixes and review rounds.
The original desktop checks and their exceptions are retained below. In the 2026-12-21
pass the long **Join** heading wrapped clear of the X on Windows and macOS, and the game
results did so on all three. The server-sent card list heading and stacked server dialogs
still rely on the layout tests.

- [x] A dialog whose heading is its widest line drew the heading under its close X, as the game result's "You
      lost the game on turn 3." in a 760 × 560 window (the X sits over the dialog's top-right corner, and the
      dialog is only as wide as its content). It was so before rc.9 too, at any window size. Every dialog's
      heading now keeps room as wide as the X at its end, and a long one wraps short of it. Test: the game
      result's heading in a dialog it sizes, and a long one in a dialog of a set width (both fail with a plain
      heading). Seen on archvillain at 760 × 560: the game result's heading clear of the X, and the Concede,
      Leave this match, Join from invite and Add basic lands dialogs as before. Review round 1: Fable BLOCK, two
      headings missed (a card list the server shows, and Join on a table with a long name), now the same. Not
      seen live: those two (a card list comes only when the server sends one, Join needs another player's
      table); both have a set width, as the test's second case.
- [x] Review round 1, Codex BLOCK (the same two headings, and): a dialog of a set width wider than the window
      (the file name dialog's 495 points with 380 to show them in, a 760 pixel window at 200 % without Fit to
      window) ran past the window's edge, and the X, kept in the window, sat over its heading. Such dialogs are
      now no wider than the window less 64 points, as the card details already were. Test: a 495 point dialog
      in a 380 point window stays in it with the X in its corner (fails without the limit); the test now reads
      the X where egui put it. Seen on archvillain: Import at 200 % without Fit to window in the standard
      window (560 points) 496 points wide with its X in the corner; Generate's popular decks at 760 × 560 and
      100 % without Fit to window 696 points wide, both columns readable.
- [x] Found on the way, fixed by the owner's choice (2026-12-07, "Both"): at a large interface size without
      Fit to window a window had fewer than 760 × 560 points, the least window at 100 %, and its screens no
      longer fit (200 % at 760 × 560: 380 × 280 points, the tabs ran off the bar and Preferences out of reach,
      the deck editor cut off); and Generate's popular decks at 760 × 560 and 100 % without Fit to window ran
      past the window's top and bottom, its heading and Cancel out of view. Now every screen keeps at least
      760 × 560 points, as a game keeps 1120 × 760: a larger size shows only as large as leaves that, and
      Preferences says so ("Now 200 %, shown at 100 %, the most this window has room for"); and a dialog taller
      than the window scrolls within it, as tall as the window less 32 points. Only such a dialog is put in a
      scroll area: with every dialog in one, a dialog sized by its text was held to its first frame's width and
      at 41 % the Concede dialog wrapped "loss." onto a line of its own (seen live, then fixed). Tests: the
      size rule (200 % at 760 × 560 shows at 100 %, 150 % at 1120 × 780 at 139 %, Fit's 58 % unchanged), a
      dialog of 60 lines stays in a 760 × 560 window at its full height with its heading (fails without the
      scroll area, and without the height kept from egui's last frame), and the Concede dialog keeps its text
      on one line at 41 % (fails with every dialog in a scroll area). Seen on archvillain: 200 % without Fit
      to window at 760 × 560 shown at 100 % with the tabs whole and the note as above; maximized, 188 %; back
      at 760 × 560, Ctrl and − 90 %, Ctrl and 0 100 %; Generate's popular decks at 760 × 560 and 100 % the window's
      height with a scroll bar, scrolled to Use this deck and Cancel, and Random deck back to its own size
      without one; at 70 % with Fit to window: Test hand, Add basic lands and its set list, Create match,
      Keyboard shortcuts, Concede, the game result and Leave this match as before, each on its lines.
- [x] Review round 2: Fable APPROVE with five small ones, Codex BLOCK on two of the same and a third. Fixed: the
      X covered the top of a scrolling dialog's bar, so a click on its top end closed the dialog (the bar now
      starts below the X); a dialog opened where the last one of its id had been scrolled to (a dialog now
      opens at its top); the guide said every dialog was within the window (only those of a set width
      narrow); the keys above read as stepping from 188 %. Not changed: a wheel over a list inside a
      scrolling dialog scrolls the list, as nested scrolling does. Tests: nothing to click lies under the X of
      a scrolling dialog (fails without the bar's rect), and a dialog scrolled down, closed and opened again
      shows its heading (fails without the reset). Seen on archvillain at 760 × 560 and 100 % without Fit to
      window: Generate's bar below its X, and scrolled to Cancel, closed and opened, at its top.
- [x] Review round 3, both BLOCK on the same two, asked to find every bug: the X of a dialog beneath another
      (Phase stops under a game message) showed over the upper one's backdrop and closed the lower dialog
      from underneath, which was so before rc.9 too (now only the topmost dialog has an X); and a game
      message after a scrolled tall one opened scrolled down, the queued messages sharing one dialog (each
      message is now its own). A dialog now scrolls from its top whenever its scroll area wasn't shown in the
      last pass (Fable's case of a dialog that fit a bigger window in between held already: egui sets the
      offset to 0 in the pass that finds it fits). Tests: two dialogs at once, the X only on the upper (fails
      without the check); two tall game messages, the second at its top after the first was scrolled down
      (fails with one dialog for both). Seen on archvillain at 70 % with Fit to window: Add basic lands with
      its X, which closes it. Not seen live: two dialogs at once (no way to have the server send a message
      while Phase stops is open on demand), resting on the test.
- [x] Review round 4: Fable APPROVE with three notes, Codex BLOCK on five. Fixed: two game messages of the same
      words in a row shared one dialog, so OK on the first seemed to do nothing and the second could open scrolled
      down (the next message's dialog is never the last one's; two take turns, so what egui keeps of them doesn't
      grow with every message); a list inside a dialog opened where it was left (the card details, Phase stops,
      the test hand, the Lands set list, the deck list, the game error, the card list, Generate's popular decks
      and a deck's cards, and the match form's lists, its set searches among them, now start at their top each
      time their dialog opens); the card details' bar ran under the X, so a click on its top end closed them (the
      card's name is now the heading above the scroll area). Not changed: in the pass a dialog opens over another,
      egui still counts the lower one as topmost, its X and Escape included, as for its own buttons; the new
      dialog is invisible in that pass, so a click or Escape then is for the dialog on screen. Still so from round
      2: a wheel over a list inside a scrolling dialog moves only the list. Tests: three tall game messages of the
      same words, each after the last was scrolled down, at its top (fails with one dialog for every message); a
      list in a dialog scrolled down, closed and opened again, at its top (fails without the reset). Seen on
      archvillain at 760 × 560 and 100 % without Fit to window: the card details of "Brims" Barone with the name
      above the bar, scrolled to Image download link with the name in view, closed with Escape and opened again at
      the top, and a click on the bar's top end keeps them open; at 70 %, opened from a row again after Escape.
- [x] Review round 5: Fable BLOCK on two. Fixed: a dialog opened again was offered the size its id last had, so a
      long game message after a short one, or the game result after a shorter one, wrapped to the old width (a
      dialog is now measured afresh each time it opens, as the first time); a list shown again inside its open
      dialog, as the Lands set list or a match rejection, kept its scroll (each list now starts at its top
      whenever it wasn't shown in the last pass, which covers its dialog opening too). Tests: a dialog showing
      "Draw." and then a message of one long line keeps that line whole (fails without the fresh measuring); the
      list test also hides and shows its list inside the open dialog (fails without the reset). Seen on
      archvillain at 70 % with Fit to window: Add basic lands, its set list scrolled to Duskmourn, closed with a
      click on From set and opened again at its top; the dialog closed with Escape and opened again at its size.
- [x] Review round 6: Codex BLOCK on three from round 5 (two already fixed above: the four lists in helpers, lists
      shown after their dialog opened), Fable APPROVE with two notes. Fixed: a dialog's contents had other ids in
      and out of its scroll area, so when the window's size made a dialog start or stop scrolling, a list in it
      went back to its top and a text field lost its focus (the contents now keep one id). Not changed: each
      opening has one pass in which the dialog is measured and not drawn, as its first opening always had, covered
      by its fade-in. Test: a list scrolled in a dialog that fits, the window made the least so the dialog
      scrolls, the list where it was (fails without the one id: 400 back to 0). Seen on archvillain at 100 %
      without Fit to window: Generate's popular decks scrolled to The Rock, the window maximized so the dialog
      stops scrolling, the list still at The Rock.
- [x] Review round 7: Codex and Fable both APPROVE the series, no findings.

## Files and folders

- [x] Stock XMage pictures on Windows: Preferences → Folders → Stock XMage pictures pointed at
      `D:\Stuff\xmage` (the reader was checked against those zips from Linux only). Seen by the owner on
      Windows, 2026-11-28.
- [x] With downloads off, the Arch catalogue showed a text tile for Enter the Infinite. Copied the loose GTC picture into the stock folder. Its picture appeared at the same size without a click or restart. The worker retries only local files for a stock miss.

- [x] Moving the catalogue to another folder (Preferences → Folders → Catalogue and settings). Seen by the
      owner on Windows, 2026-11-28: twice through Preferences and once by hand.
- [x] The deck editor's Save as… dialog. Seen by the owner on Windows: the deck saved as is listed in the
      deck editor.

## Games

- [x] Close game in a best of three: once the first game has ended, the **Close game** button in the game's header
      (not closing the client) closes that game, and the second game opens by itself. Owner, 2026-12-05: closing
      the client during a game warns that leaving can count as a loss, and after a lost connection the client
      reconnects and the game goes on. Seen on archvillain, 2026-12-05, against the computer: Close game returned
      to the lobby and game 2 opened by itself; with sideboarding, the result shows over the sideboard screen and
      Submit deck starts game 2 at once, also after a client restart during game 1.
- [x] All attack as the main button when declaring attackers, then Attack to confirm. Seen by the owner, 2026-12-05.
- [x] The "Lost" lines on changed cards. Seen by the owner, 2026-12-05.
- [x] Always yes / Always no answers. Seen by the owner, 2026-12-05.
- [x] Commander damage. Seen by the owner, 2026-12-05: works, shown as for planeswalkers.
- [x] Double-faced cards. Seen on archvillain, 2026-12-05: the inspector shows both faces of Kazandu Mammoth,
      Shatterskull Smashing and Reckless Waif; the land side is offered as "Play Kazandu Valley" and "Play
      Shatterskull, the Hammer Pass" (pay 3 life or enter tapped); Reckless Waif transformed into Merciless
      Predator on the computer's side.
- [x] The power/toughness triangles on a busy board. Seen by the owner, 2026-12-05.
- [x] The battlefield's sections, from the left with room between: creatures, then commanders, planeswalkers and
      battles, then artifacts and enchantments. Seen on archvillain, 2026-12-01, maximized, in a replay with Jace,
      Garruk, Howling Mine and Glorious Anthem; not yet with a commander in a real Commander game. Seen by the owner,
      2026-12-05.
- [x] Several arrows at once (attackers and blockers, a spell's targets): the pulses flow smoothly for four
      seconds and then fade into still arrows that don't jump when the clock ticks or the pointer moves. Seen on
      archvillain, 2026-12-02, with Shock's target arrow and the aiming arrow; not yet with several combat arrows
      or on Windows, where the stutter was reported. Seen by the owner, 2026-12-05.
- [x] Sounds on Windows still play at the right moments now that they play on a thread of their own. Seen by the
      owner, 2026-12-05.
- [x] Muting one player and ignoring them from their seat's … menu. Seen on archvillain, 2026-12-03, with two
      clients (Beta and Rude) on the lab server: Mute Rude hid Rude's "hi" and showed "Muted: Rude"; Ignore Rude
      on this server and Stop ignoring Rude got the server's added and removed replies.
- [x] Remove… in the waiting room. Seen on archvillain, 2026-12-03: Beta removed Rude, the table opened again with
      Rude gone and "Opened the table again without Rude" shown to Beta; Rude was back in the lobby, and joining
      the new table was refused with the added reason; a table created afterwards let Rude in.
- [x] Lands tapped for you pay with the best set: Urza's lands count their Tron amounts and lands with other
      abilities stay untapped. Seen on archvillain, 2026-12-03, against the computer with a Tron deck: with
      Tower, Mine and Power Plant out, Matter Reshaper ({2}{C}) tapped Urza's Tower alone.
- [x] Shift+click when casting pays that cost yourself. Seen on archvillain, 2026-12-03: Shift on Matter
      Reshaper left "Pay {2}{C}" waiting; after one land tapped by hand, "Pay {1}" stayed waiting until Auto-pay;
      the next cast without Shift was paid for me again.
- [x] The same land choices on Windows. With two-colour lands and hybrid costs seen on archvillain, 2026-12-05:
      Boggart Ram-Gang ({R/G}{R/G}{R/G}) paid by Kazandu Valley, Stomping Ground and a Mountain, Manamorphose by a
      Mountain and a Forest, and from floating mana by clicking the pool. Seen on
      Windows (Fury), 2026-12-05, against the computer on the lab server: Burning-Tree Emissary ({R/G}{R/G}) paid
      by Stomping Ground and a Mountain, Manamorphose paid from floating mana by clicking the pool, a game
      rejoined after a restart, and Shift on Huntmaster of the Fells left "Pay {2}{R}{G}" waiting; Stomping
      Ground tapped by hand for green left "Pay {2}{R}" until Auto-pay. Fixed on the way: a Shift (or Ctrl)
      let go within the same frame as the click was missed, so the cost was paid for you.
- [x] Typing a number in a number question's field and pressing Enter answers it once the total fits. Seen
      on Windows, 2026-12-05, before the fix: the first Enter only left the field and a second one answered.
      Seen fixed on archvillain the same day: Banefire's "Announce the value for X", 0 typed in the field and
      one Enter went straight on to "Select any target".
- [x] The match chat keeps the keyboard while the game goes on. Seen on archvillain, 2026-12-04, against the
      computer: "hello there" typed a letter a second through the computer's turn (smart stops answering for
      me) arrived whole, Enter sent it, and "ok" typed straight after went into the box.
- [x] Game actions and the seat menus keep their items. Seen on archvillain, 2026-12-04: Game actions lists
      Undo (greyed, its reason on hover), the four rollbacks, Concede game and Leave match…, also just after a
      pass; a computer's seat menu shows Mute and Ignore greyed.
- [x] The rollbacks greyed with their reason while another player has priority (the computer answers too fast
      to catch it). Seen by the owner while playing, as he recalls, 2026-12-05.
- [x] Delayed lobby and waiting-room replies on all three desktops. Enter kept focus and the next draft stayed separate after delivery. macOS VM input repeated an extra letter, so the exact clean-text checks used Arch and Windows. Also cut the Arch connection while a line was pending. Retry delivered that line and the next in order, and left the draft intact.
- [x] Repeated the best-of-three on the desktop with Windows watching game one. The Mac player won 2–0 again. Cut the Arch connection during game one with a chat message pending. The same hand, mute, draft and chat returned. The mute carried into game two and the old draft stayed in game one. The mute status pushed the latest message below the chat panel at 1120 × 760. A layout test reproduced the clipping and now checks that the last line fits. Replayed this case in a fourth live match with a per-player mute. All three desktops showed the fourth line in full. Mac won the one-game match against Arch with Windows watching. All six games finished normally.
- [x] **Remove…** at a three-human table. The owner reopened it without the Mac guest, Windows rejoined and the server rejected the removed guest.
- [x] Damage on a creature: the badge shows the toughness left in red (0/2 with 1 damage reads 0/1) and the
      printed toughness returns in the next turn. Seen on archvillain, 2026-11-30, in games against the
      computer: Shock on my own Wall of Stone read 0/6 in red, and 0/8 again in the next turn; Shock on an
      indestructible Darksteel Myr read 0/-1 in red, its text "0/-1 (0/1 with 2 damage marked)", and 0/1 again
      in the next turn; Shock on a Goblin Piker held it in place at 2/-1 in red before it flew to the graveyard.
- [x] A library search where no card qualifies (Boseiju's channel with only Wastes and nonbasic lands): no card is
      marked and only Cancel answers; with qualifying cards only those are marked. Unit-tested 2026-12-04. Seen by the
      owner, 2026-12-05: works, the qualifying land could be chosen.
- [x] The rings of selectable cards whole along every edge of the card window and the stack panel (seen whole in
      the hand on archvillain, 2026-12-04). Seen by the owner, 2026-12-05.

## Your hand

- [x] In a live game on Arch, Enter the Infinite drew the hand to 53 and left 52 after putting one card back. Scrolled by wheel and thumb, enlarged a hovered card, then dragged Show and Tell across the scrolled hand. Its neighbours moved and the new order held after the drop.

- [x] Sorting the hand by drag and drop: the other cards slide apart to open the dragged card's place, and it
      glides in on the drop. Seen on archvillain, 2026-11-30, moving a Shock to the front of a 7-card hand. Seen by
      the owner, 2026-12-05.

## Draft and sideboarding

- [x] Hovering a card on the sideboard screen, a draft pack, the picks and the deck-building lists shows its
      picture beside its text, as elsewhere. Seen on archvillain, 2026-11-29: the sideboard screen between games
      of a best of three. Seen by the owner, 2026-12-05.

## Connecting and Preferences

- [x] The connect screen's server choice on Windows: XMage Beta, This computer (with a server started from the
      XMage launcher), Another server. Seen on archvillain, 2026-11-29. Seen by the owner on Windows, 2026-12-05.
- [x] Preferences opens on Main (flag and avatar, then the look); card picture and catalogue settings under Cards
      and folders. Seen on archvillain, 2026-11-29, and again 2026-12-05. Seen by the owner, 2026-12-05.
- [x] Every dialog closes with its X, a click beside it, or Escape, and a click beside it does nothing else (a click
      beside the card inspector on Pass didn't pass). Seen on archvillain, 2026-11-29: Test hand, Lands, Join from
      invite, the card inspector; the catalogue's card details, 2026-12-04. Not yet seen: the others (match form,
      account, generator, import, unsaved deck, leave match, folders, picture download, shortcuts, phase stops,
      confirmations, game result, card lists). Seen by the owner, 2026-12-05.

- [x] Whisper and Ignore on another player's row in **Chat and players** (the test server had only one player,
      2026-12-04). Seen by the owner, 2026-12-05.
- [x] The number arrows in the lobby's match and tournament forms and the game's number questions; seen on
      archvillain, 2026-12-04, in Preferences and the deck editor's Lands dialog (clicks one step, holding by
      fives). Seen by the owner, 2026-12-05.
- [x] Sharp text on a card shown large: in the card inspector (right-click a card) and in the picture shown beside
      card text when you point at a card, the card's rules text reads as sharply as on Scryfall, not soft or
      blurred. The client draws cards on the table from a smaller copy of the picture and switches to the full
      downloaded picture for these large views; while the full one loads, the smaller copy shows for a moment.
      Seen by the owner, 2026-12-05: works, readable; some cards a little fuzzy.

- [x] Linux: the client's own icon and menu entry (`~/.local/share`), in the application menu and the taskbar. Seen
      on archvillain (KDE Plasma, Wayland), 2026-11-29: the client's icon in the title bar and taskbar. Seen by the
      owner, 2026-12-05.

## Releases

- [ ] A real automatic update for a new XMage release: the release watch's push to main and tag, the mirror
      carrying them, and the GitHub release (tried on 2026-11-29 on a test branch, without a tag).
- [x] The picture index attached at a release by build.yml, and mtg.eddinn.net taking it: seen with 0.1.1-beta on
      2026-11-29 (built and attached with its .sha256 after the packages; web1 took it on its next run).

## Decks

- [x] Importing a deck from the clipboard. Seen by the owner.
- [x] Found by the owner, 2026-12-08: no deck could be deleted. Pointed at, a box on My decks now shows Edit
      deck, which opens it, and Delete deck; the editor's buttons have Delete deck for the open deck, which
      returns to My decks. Each asks first, naming the deck's file; deleting removes the file with its format and
      deck box, a new deck opens in place of a deleted open one, and the lobby no longer chooses it anywhere.
      Reviewed by Fable and Codex (round 1 of da4703f, both BLOCK); their findings are fixed, each with a test
      that fails without the fix:
      - the store forgets the deck's format, cover, Play deck, last table's deck and the deck open last in one
        transaction that commits only once the file is gone: a file that can't be removed keeps them all, a
        new deck saved as the same file starts with none of them, another deck's cover and Play choice stay;
      - a link (to a folder or a file) on the way to the deck is refused, and the file outside it is kept;
      - a file gone though its settings couldn't be forgotten still counts as deleted in the editor, with the
        error told; a file that can't be removed changes nothing in the editor;
      - the dialog, run as on screen: Escape and Cancel close it with the file kept, Delete deck deletes and
        returns to My decks; an earlier error isn't shown in it;
      - the box's two buttons are there on every frame, shown only while the box is pointed at or one has the
        keyboard's focus: none show unpointed, both show pointed without moving anything, Tab focus shows them
        and Enter on Delete deck asks, and a click arriving with the pointer finds the button; in a window so
        narrow its boxes are 85 points wide they read Edit and Delete, uncut, apart and on the picture;
      - a deck deleted leaves open and sent Create match, Create tournament and Join forms, each choice (yours
        and the computers') staying on its deck; Play vs computer with the open deck unsaved, or its chosen
        deck gone, asks instead of playing another deck.
      Round 2 (7b156df): Fable found three more, fixed with tests that fail without them: Play vs computer took the
      deck opened last rather than the editor's (a new deck open, it played the old one); a commit that fails is
      now rolled back, not left open; a deck behind a link the store refuses is no longer counted as deleted.
      Codex's round 2 found those too, and more, fixed with tests that fail without them: on Linux and macOS
      the file is removed through folders opened without following links, so one swapped for a link between
      the check and the removal still can't lead outside (tested by removing through such a folder directly);
      a deleted emblem deck becomes No emblems in open forms and the remembered match, tournament and configs;
      a new deck you named Imported Deck keeps that name; Saved decks and the Play deck list read the folder
      each time they open (left open, closed, a file copied in and opened again lists it); in the narrowest
      boxes (62 points, beside the catalogue at its widest) the small labels fit, uncut and inside the box.
      Tests now drive Generate's own code, reach Delete deck with Tab presses, and run the dialog over My decks:
      Escape, Cancel and a click on the backdrop over another deck's box keep the file, the open deck's
      unsaved changes, its format and the Play deck. Not tested: the lobby's Play deck list rereading (the same
      code as Saved decks'), and the viewer telling the lobby the open deck (one line, read each frame).
      Round 3 (35a74d4): Fable approved; Codex found four more, fixed with tests that fail without them: on Linux
      the folders on the way are opened only as places (O_PATH), so a folder you may write in but not list still
      lets its deck go; on Windows the file is opened itself (not a link in its place), its real path checked to
      be that file in the decks folder, and that very file deleted through the handle; Saved decks and the Play
      deck list read the folder whenever their list was closed before the pass (closed with Escape and opened in
      the next pass included; the Play deck list now tested too); the narrowest boxes (310-point panel with the
      viewer's 22-point margins and a scrolling wall: about 52 points) put the small labels in buttons almost
      the picture's width, uncut.
      Round 4 (6820efa): Fable and Codex each found the Windows delete losing paths past 260 characters, and
      Codex four more; all fixed: on Windows each folder on the way and then the file are opened without
      following a link or junction, each checked to be right inside the folder opened before it, that folder's
      place compared exactly as Windows gives it (`\Device\…`, so a volume without a drive letter works, and
      a folder differing only in case, as in a case-sensitive folder, is not taken for it; tested on the check
      itself), and the file deleted as std deletes, a read-only one too; a failure to tell where a file is
      can't count as deleted (only a file really gone does); on macOS the folders are opened for search only
      (O_SEARCH, reading if refused), so a folder you may not list still lets its deck go (checked by clippy
      for aarch64-apple-darwin, the test not run: no Mac). Round 5 (1cca79c): Fable approved; Codex found the
      Windows folders opened asking to read their attributes (a decks folder in a folder you may only pass
      through refused) and the decks folder resolved to a drive letter (a volume without one refused); now the
      folders are opened asking for no access, as std does, and the decks folder is taken as given, made a
      `\\?\` path as std makes one (tested on the path itself). Round 6 (9135107): both approved, no findings.
      CI then found two test faults, fixed in a255828: run as root (Forgejo's container), a deck in a read-only
      folder is deleted anyway and the test now takes that deletion; on machines asking for reduced motion
      (GitHub's Windows and macOS), the deck editor tests' default look turned the glides off for the motion
      tests beside them, so tests now draw with Full animations and read the system as not reducing motion.
      A Windows test (e429198) runs on Windows: a junction to a folder outside refused, a deck in a folder, a
      read-only one and one past 260 characters deleted, a decks folder that is a junction working. The suite
      passed natively on wintest (291), mactest (293), GitHub's three systems and Forgejo as root (294).
      Seen 2026-12-08 with a255828: on wintest (Windows 11, the owner's RDP session), a read-only deck in a
      subfolder opened from Saved decks and deleted with the editor's Delete deck, its file gone, the other decks
      as before and the open-deck setting forgotten, and the owner saw a pointed box show Edit deck and Delete
      deck; on mactest (macOS Tahoe 26, Intel), a deck opened from a subfolder then made unlistable (0300) deleted
      with the editor's Delete deck ("Mac throwaway deleted."), and a pointed box showed Edit deck and Delete
      deck; on archvillain, at 200 % without Fit to window (shown at 136 %) and the catalogue at its widest
      (boxes about 69 points, the narrowest that window allows) Edit and Delete read uncut and apart and Delete
      asked, Cancel keeping the deck, and a deck copied into a subfolder showed in Saved decks once opened and
      was deleted by the editor's Delete deck, the other files as before. The smallest labels (boxes near 52
      points, a smaller window than the standard one) rest on their test.
      Seen on archvillain with 7b156df: no box shows buttons unpointed; Tron check pointed at showed Edit deck and
      Delete deck; at 150 % without Fit to window (four boxes about 97 points wide) Counter check showed Edit and
      Delete, apart on its picture; Delete asked, naming Counter check.dck, and Cancel kept it; the decks folder
      was as before.
      Seen on archvillain before the review (da4703f), maximized: Big hand check's box pointed at showed Edit deck
      and Delete deck, and Edit deck opened it; Delete deck on Delete test's box asked, naming Delete test.dck, and
      deleted it, its file gone; in the editor, Delete deck on Editor delete asked, Cancel kept the file, and
      Delete deck removed it and returned to My decks. The other decks' files were as before.
- [x] Found by the owner, 2026-12-08: a new deck named and then imported into asked to save or discard, and saving
      left an empty deck beside the imported one (two Elfballs, one with 0 cards). A new deck not yet saved and
      without cards now takes the import itself, under the name given it unless the list names its deck, keeping
      a format chosen for it; Generate… fills it the same way. Tests: Elfball and a list without a name stays
      Elfball with its format and nothing saved, a list named Elves renames it, and a deck with cards still asks
      (fails without the change); after review, an Elves.dck file naming itself Elves renames it and one without
      a NAME: line doesn't (the file's name doesn't count), a list naming itself Imported Deck keeps that name,
      generated and popular decks fill it, and Saved decks lists a deck file copied in once opened. Seen on
      archvillain before the review: New deck named Delete test, Paste or type a list with 4 Lightning Bolt and
      20 Mountain, imported without a question as Delete test with 24 cards, and saved once: one Delete test on
      My decks. The review's further cases (a file naming itself, Imported Deck, Generate) rest on their tests.

## Restarting during a game

Seen on 2026-11-28: a client restarted while a library search was open, and the game seemed
stuck afterwards. Traced the same day (`XMAGE_RUST_TRACE=1` writes every callback and reply to
stderr): on a new sign-in the stock server re-sends the game and answers the open question with
an empty reply on the player's behalf (`User.java`, `sendPlayerString(gameId, userId, "")`), so
the search found nothing, as in the stock client. Restarts at a priority question and during the
search were then passed through several turns with every answer taken; the stuck game did not
come back.

- [x] Watch for a game that stops answering after a restart or reconnect; run the client with
      `XMAGE_RUST_TRACE=1` and keep its output. 2026-12-05 on archvillain: the connection cut mid-game against the
      computer (`ss -K`), the client reconnected by itself, the game was restored and answered on (trace-62.log).
      Seen by the owner, 2026-12-05: reconnecting works.
