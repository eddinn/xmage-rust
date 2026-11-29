# Testing backlog

Features built and covered by unit tests but not yet seen working in a real game or on the
player's own system. Each is checked off when it has been seen; anything that fails becomes a
fix. Kept since 2026-11-28.

## Files and folders

- [x] Stock XMage pictures on Windows: Preferences → Folders → Stock XMage pictures pointed at
      `D:\Stuff\xmage` (the reader was checked against those zips from Linux only). Seen by the owner on
      Windows, 2026-11-28.
- [ ] A picture the stock client saves as a loose file shows without a restart (set folders are
      listed again every 3 seconds since 2026-11-28).
- [x] Moving the catalogue to another folder (Preferences → Folders → Catalogue and settings). Seen by the
      owner on Windows, 2026-11-28: twice through Preferences and once by hand.
- [x] The deck editor's Save as… dialog. Seen by the owner on Windows: the deck saved as is listed in the
      deck editor.

## Games

- [ ] Close game in a best of three: the next game opens by itself.
- [ ] All attack as the main button when declaring attackers, then Attack to confirm.
- [ ] The "Lost" lines on changed cards.
- [ ] Always yes / Always no answers.
- [ ] Commander damage.
- [ ] Double-faced cards.
- [ ] The power/toughness triangles on a busy board.

## Decks

- [x] Importing a deck from the clipboard. Seen by the owner.

## Restarting during a game

Seen on 2026-11-28: a client restarted while a library search was open, and the game seemed
stuck afterwards. Traced the same day (`XMAGE_RUST_TRACE=1` writes every callback and reply to
stderr): on a new sign-in the stock server re-sends the game and answers the open question with
an empty reply on the player's behalf (`User.java`, `sendPlayerString(gameId, userId, "")`), so
the search found nothing, as in the stock client. Restarts at a priority question and during the
search were then passed through several turns with every answer taken; the stuck game did not
come back.

- [ ] Watch for a game that stops answering after a restart or reconnect; run the client with
      `XMAGE_RUST_TRACE=1` and keep its output.
