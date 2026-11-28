# How MTG Arena plays: notes from a watched game

Watched on 2026-11-28 through screenshots while he played a ranked best-of-one on his main screen
(about forty captures, a few a second apart to catch movement). These are patterns of layout and
interaction to build in our own style on XMage's data, not Arena's look: no art, frames, sounds or
visual identity of Arena's are copied. Some go against rules set earlier for this client; they are
marked **rule**, and both were decided on 2026-11-28 in favour of the existing rules.

## The table

- **One table, two halves, nothing around it.** Your side at the bottom, the opponent's at the top,
  no panels beside the board. Each side has its player's portrait in the middle of its edge with the
  life total in a disc under it; the portrait glows when that player acts.
- **Where permanents go.** Lands in a row at the left of each side, creatures in the middle (moving
  toward the centre line when they attack), other permanents (artifacts, equipment, sagas) at the
  right. Your library and graveyard sit as small card piles in your bottom-left corner, the
  opponent's at their top-right; the top card of a graveyard shows face up.
- **Tapped cards stay upright**, greyed, with a large circular tap mark over the art, instead of
  turning sideways; rows keep their width. **rule** (tapped cards turn sideways), kept on
  2026-11-28: tapped cards stay sideways.
- **Attachments.** An equipped creature shows the equipment tucked behind it, its edge peeking out.
- **Attackers** step forward and carry a chevron in the attacker's colour (orange for yours, red
  for theirs) pointing at the defender.

## The hand

- **Tucked under the bottom edge.** Your hand is a row of cards whose top half shows above the
  bottom edge of the screen, in the middle; it takes no space from the table. **rule** (hand whole
  in the dock under the boards), kept on 2026-11-28: the hand stays in the dock.
- **Playable cards glow** in a cool colour along their edges; the rest don't.
- **The opponent's hand** is a row of card backs peeking down from the top edge.
- **A drawn card** shows large at the side for a moment, then joins the hand.

## Casting and the stack

- **A cast spell shows large at the right edge, readable** (name, type, rules text), while it is on
  the stack; the same for the opponent's spells. When something responds, the new object stacks on
  top of the earlier one, which peeks out behind it, so the stack reads as a pile of cards with the
  top one whole.
- **Triggered abilities are cards too**: the source's name and art, the word "Ability", and the
  trigger's text ("Prowess", "When this artifact enters, exile target card from a graveyard"). A thin
  curved line runs from the ability on the stack to the permanent it comes from.
- **Targets**: while a spell is cast, curved arcs run from it to what it targets; the opponent's
  removal drew arcs from their side to the creature.
- **A permanent resolving** drops onto its spot with a short burst of light.

## Prompts and the main button

- **The main button names what happens next**: "Next" with "To Combat" under it; during
  declarations two buttons ("No Attacks" and "All Attack"). It sits at the bottom right, with the
  pass-everything button and the auto-passing toggle under it.
- **Short instructions float in the middle of the table** ("Choose attackers."), not in a panel.
- **Phase stops are small icons at the bottom right**; hovering one explains it ("Stop at Upkeep and
  Draw").
- **Turn changes** show a large banner across the middle for a moment ("Your Turn", "Opponent's
  Turn").
- **Full-screen choices dim the table**: scry lays the cards between BOTTOM and TOP to drag,
  with the spell that caused it beside, a Done button, and **View Battlefield** to peek underneath.
  The mulligan lays the hand large across the table with "Mulligan" and "Keep 7", says who goes
  first and what a mulligan costs ("You will return 1 card to the bottom of your library").
- **Results are announced** as a small bubble over the player's portrait ("Scry: 0 top, 1 bottom."),
  so both players see what was chosen.
- **Hovering the opponent's portrait** offers Mute.

## What we already have

Board rows for lands and other permanents, card images, tapped rotation, arrows from sources to
targets, attackers and blockers marked, the stack as a pile in the right column (built 2026-11-28:
the newest object in front, older ones peeking above it, abilities as cards with a line to their
source), another player's
spell shown large for two seconds, a primary button naming the action with Space, a phase bar with
stop marks, Victory and Defeat banners, a big mulligan hand, hand drag and reorder, Arena keys,
playable cards marked.

## Ideas to build, our way

| Idea | Change | Notes |
| --- | --- | --- |
| Stack as a pile on the right edge | The top object large and readable, earlier ones peeking behind it; abilities as cards with their source's name and a line to the source | Built 2026-11-28 in the stack column |
| Source lines for abilities | A thin curve from each ability on the stack to its permanent | Built 2026-11-28: a green line, always shown |
| Main button with the next step | "Next · To Combat", "Pass · End turn" | Built 2026-11-28: a small line under **Pass** ("To attack", "End turn") and under **Resolve** (what resolves) |
| Instructions on the table | "Choose attackers." in the middle of the table | Built 2026-11-28: attackers, blockers, targets, payments and hand choices float in the middle of the table, the answers stay in the dock |
| Turn banner | A short banner when the turn passes | Built 2026-11-28: "Your turn" or "Computer 1's turn" with the turn's number, beside another player's revealed spell when one shows |
| Announcements over portraits | Scry results, choices, mulligans as a bubble over the player's seat | Built 2026-11-28 from XMage's log lines (`src/announce.rs`): a bubble beside the player's name and life for five seconds |
| Scry and surveil as top and bottom | Two labelled areas to drag between, the cause beside, a way to peek at the table | Built 2026-11-28: the card window splits into **Stay on top** and **To the bottom** (or **Into your graveyard**), a click moves a card across, **Done** finishes; the window's fold arrow peeks at the table. XMage chooses the order of cards kept on top itself |
| Drawn card shown large briefly | The new card enlarged at the side before joining the hand | Built 2026-11-28: cards drawn from the library show large at the right of the table for 1.6 seconds (up to three) |
| Resolution drop | A short glow where a permanent lands | Built 2026-11-28: a flash over the card and a gold ring that grows and fades in 0.8 seconds |
| Attack chevrons | A chevron over each attacker toward its defender | Built 2026-11-28 our way: attackers step out of their row toward the defender, beside the red ring and the arrow |
| Upright tapped cards | Greyed with a tap mark, as an option | Decided 2026-11-28: tapped cards stay sideways |
| Hand under the edge | The hand as a row of half-shown cards over the table | Decided 2026-11-28: the hand stays whole in the dock |
| Opponent's hand as backs | A row of backs along their edge, known cards face up | Built 2026-11-28: backs peek in from the top of each other player's seat; cards you've been shown show their tops |
