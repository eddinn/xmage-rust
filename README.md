# XMage Rust

A desktop client for [XMage](https://github.com/magefree/mage), the free Magic: The Gathering rules engine and game server.

XMage Rust is a front end: XMage's server runs the games and all of Magic's rules, and this client is the window you play in. It connects to any XMage **1.4.63-V2** server, the public ones included, and plays alongside the stock XMage client. It is a single program for Windows, macOS and Linux, with nothing else to install (no Java).

![A game against the computer: both players' seats with life and zones, your Vampire Nighthawk on the stack in the right column, and your hand along the bottom](docs/screenshots/game.jpg)

| Deck editor | Card catalogue | A surveil choice |
| --- | --- | --- |
| ![The deck editor showing the deck as card pictures by mana value under its mana curve and format badges](docs/screenshots/deck-editor.jpg) | ![The card catalogue searching all sets for dragons](docs/screenshots/catalogue.jpg) | ![A surveil choice: keep the card on top or put it into the graveyard](docs/screenshots/surveil.jpg) |

## Install

Download the package for your system from the [releases page](https://github.com/eddinn/xmage-rust/releases). The current release is **0.2.0-rc.21**, a release candidate for testing.

- **Windows**: unzip and open `xmage-rust.exe`.
- **macOS**: unzip and move **XMage Rust** to Applications. The app isn't notarized, so macOS blocks it the first time: try to open it, then go to **System Settings** → **Privacy & Security**, click **Open Anyway**, and confirm with **Open**. Apple's steps: [Safely open apps on your Mac](https://support.apple.com/en-us/102445). Control-click and **Open** no longer works from macOS 15 Sequoia on ([Apple's note](https://developer.apple.com/news/?id=saqachfa)); it still does on macOS 14 and earlier. Games were played on an Intel Mac (macOS Tahoe 26); on Apple silicon, each release's build runs the test suite and starts the app.
- **Linux**: unpack and run `xmage-rust`; the [guide](docs/guide.md#install) shows how to add it to the menu.

The builds aren't signed yet, so Windows and macOS may warn about an unknown publisher. On the first start, the client asks where to keep its files: beside the program, in your user folder, or anywhere you choose.

**Upgrading from an earlier candidate?** Close the old client and keep your data folder. If you store data beside the executable, back up that folder, unpack the new build elsewhere, then copy the program files into the existing folder. Keep using that folder for your decks and catalogue. See the [upgrade instructions](docs/guide.md#upgrade) and [package test results](docs/testing-backlog.md#published-packages).

## Features

- **Play** on any XMage 1.4.63-V2 server, as a guest, or with an account on a server that has accounts turned on: matches against people or the computer, and Constructed, Draft, Sealed and Jumpstart tournaments.
- **One-click Play vs computer** with your chosen deck.
- **A modern game table**: card pictures, tapped cards turned sideways, arrows for attacks and targets, a hand dock with one main button (Space), and smooth animations.
- **Helpers**: auto-pay for mana, phase stops, full control, keyboard shortcuts, a turn recap, a deck tracker and the odds of your next draw.
- **Replays** let you rewind a game, save your own view as `.xreplay` or watch a readable recording from **Match history**.
- **Several games and tournaments at once**, played or watched, each in its own tab.
- **Chat with cards and links**: write `[[Scute Swarm]]` in any chat to show the card on hover, and click links to open them in your browser.
- **Card catalogue** with XMage custom sets, Scryfall downloads, search and filters.
- **Card pictures** from Scryfall and the stock client's other sources, in 11 languages. A stock XMage install's pictures can be read as they are, without downloading them again.
- **Deck editor**: checks for 15 formats, a mana curve, a test hand, and land suggestions.
- **Decks** as XMage `.dck` files, imported from every format the stock client reads and from MTG Arena lists.
- **Popular decks** from recent tournaments and Commander precons, and a random deck generator.
- **Draft help**: XMage's pick suggestions, your picks by colour and curve, and draft logs.
- **Your setup**: dark and light themes, interface size, table colours, the stock client's sounds, flags and avatars, rebindable keys, and a chat filter.

## More

- [The full guide](docs/guide.md): every feature in detail, building from source, and how each was checked.
- [What's still being tested](docs/testing-backlog.md).
- Found a bug or have an idea? [Open an issue](https://github.com/eddinn/xmage-rust/issues).

## Thanks

XMage Rust exists because of **XMage** and the many people who have built it over the years: its rules engine, its thousands of cards, its servers and its client. Thank you to the [XMage developers and contributors](https://github.com/magefree/mage/graphs/contributors) for a free, open game that anyone can play and build on. This client speaks XMage's own protocol, follows the stock client's behaviour, and uses its sounds, flags, avatars, card data and picture tables under XMage's MIT licence.

Thanks also to:

- [XMage Nexus](https://github.com/Adamychen/xmage-nexus), whose ideas inspired several features here.
- [Scryfall](https://scryfall.com/) for card data and pictures.
- [MTGJSON](https://mtgjson.com/) for the Commander precon lists.

## Licence

XMage Rust is released under the [MIT licence](LICENSE).

XMage Rust is unofficial Fan Content permitted under the Fan Content Policy. Not approved/endorsed by Wizards. Portions of the materials used are property of Wizards of the Coast. ©Wizards of the Coast LLC.
