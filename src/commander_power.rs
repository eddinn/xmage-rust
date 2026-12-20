//! The stock deck editor's Commander badges (`DeckLegalityPanel` of XMage 1.4.63): the deck's
//! "EDH Power Level" (`AbstractCommander.getEdhPowerLevel`) and Brackets 1 to 5
//! (`BracketLegalityLabel`), ported rule for rule and name for name, quirks included: the power
//! level counts the main deck's cards and scores the sideboard as commanders; the brackets look
//! at every card of both, a copy at a time.
//!
//! The two-card combos are XMage's list (`Mage/src/main/resources/brackets/infinite-combos.txt`),
//! which XMage generates from Commander Spellbook (commanderspellbook.com).

use std::collections::HashSet;
use std::sync::OnceLock;

/// What the power level and the brackets read of a card.
pub struct PowerCard<'a> {
    pub name: &'a str,
    pub rules: &'a [String],
    pub mana_cost: &'a str,
    pub planeswalker: bool,
}

/// The deck's stock EDH power level, with each card's reason as stock's tooltip lists them.
pub struct PowerLevel {
    pub level: u32,
    /// The names of the cards that scored, a copy at a time.
    pub cards: Vec<String>,
    /// "+12 from Name (saltiest card 12)", highest first.
    pub info: Vec<String>,
}

/// Stock's per-card rules, in its order: what a rules line must hold, and the score.
#[allow(clippy::type_complexity)]
const RULES: &[(&str, fn(&str) -> bool, u32)] = &[
    ("extraTurns", |s| s.contains("extra turn"), 7),
    ("buyback", |s| s.contains("buyback"), 6),
    (
        "tutor",
        |s| s.contains("search your library") && !s.contains("basic land"),
        6,
    ),
    ("annihilator", |s| s.contains("annihilator"), 5),
    (
        "cantUntap",
        |s| s.contains("can't untap") || s.contains("don't untap"),
        5,
    ),
    (
        "costLessEach",
        |s| s.contains("cost") || s.contains("less") || s.contains("each"),
        5,
    ),
    ("infect", |s| s.contains("infect"), 5),
    ("overload", |s| s.contains("overload"), 5),
    (
        "twiceAs",
        |s| s.contains("twice that many") || s.contains("twice as much"),
        5,
    ),
    ("cascade", |s| s.contains("cascade"), 4),
    (
        "doesntUntap",
        |s| s.contains("doesn't untap") || s.contains("don't untap"),
        4,
    ),
    ("each", |s| s.contains("each"), 4),
    (
        "exileAll",
        |s| s.contains("exile") && s.contains(" all "),
        4,
    ),
    ("flash", |s| s.contains("flash"), 4),
    ("flashback", |s| s.contains("flashback"), 4),
    (
        "flicker",
        |s| s.contains("exile") && s.contains("return") && s.contains("to the battlefield under"),
        4,
    ),
    ("gainControl", |s| s.contains("gain control"), 4),
    ("lifeTotalBecomes", |s| s.contains("life total becomes"), 4),
    (
        "mayCastForFree",
        |s| s.contains("may cast") && s.contains("without paying"),
        4,
    ),
    (
        "preventDamage",
        |s| s.contains("prevent") && s.contains("all") && s.contains("damage"),
        4,
    ),
    ("proliferate", |s| s.contains("proliferate"), 4),
    ("protection", |s| s.contains("protection"), 4),
    (
        "putUnderYourControl",
        |s| s.contains("put") && s.contains("under your control"),
        4,
    ),
    (
        "returnFromYourGY",
        |s| s.contains("return") && s.contains("from your graveyard"),
        4,
    ),
    ("sacrifice", |s| s.contains("sacrifice"), 2),
    ("skip", |s| s.contains("skip"), 4),
    ("storm", |s| s.contains("storm"), 4),
    ("unblockable", |s| s.contains("can't be blocked"), 4),
    (
        "whenCounterThatSpell",
        |s| s.contains("when") && s.contains("counter that spell"),
        4,
    ),
    (
        "wheneverEnters",
        |s| s.contains("when") && s.contains("another") && s.contains("enters"),
        4,
    ),
    // xCost has its own place here, read from the costs below.
    ("youControlTarget", |s| s.contains("you control target"), 4),
    (
        "yourOpponentsControl",
        |s| s.contains("your opponents control"),
        4,
    ),
    (
        "whenYouCast",
        |s| s.contains("when you cast") || s.contains("whenever you cast"),
        4,
    ),
    ("anyNumberOfTarget", |s| s.contains("any number"), 3),
    (
        "createToken",
        |s| s.contains("create") && s.contains("token"),
        3,
    ),
    ("destroyAll", |s| s.contains("destroy all"), 3),
    ("dredge", |s| s.contains("dredge"), 3),
    ("hexproof", |s| s.contains("hexproof"), 3),
    ("shroud", |s| s.contains("shroud"), 3),
    ("undying", |s| s.contains("undying"), 3),
    ("persist", |s| s.contains("persist"), 3),
    ("cantBe", |s| s.contains("can't be"), 2),
    ("evoke", |s| s.contains("evoke"), 2),
    ("exile", |s| s.contains("exile"), 2),
    ("menace", |s| s.contains("menace"), 2),
    ("miracle", |s| s.contains("miracle"), 2),
    ("sliver", |s| s.contains("sliver"), 2),
    ("untapTarget", |s| s.contains("untap target"), 2),
    ("copy", |s| s.contains("copy"), 1),
    (
        "counter",
        |s| s.contains("counter") && s.contains("target"),
        1,
    ),
    ("destroy", |s| s.contains("destroy"), 1),
    ("drawCards", |s| s.contains("draw cards"), 1),
    ("exalted", |s| s.contains("exalted"), 1),
    ("retrace", |s| s.contains("retrace"), 1),
    ("trample", |s| s.contains("trample"), 1),
    (
        "tutorBasic",
        |s| s.contains("search your library") && s.contains("basic land"),
        1,
    ),
];

/// Whether the card's mana cost, or the cost of one of its abilities, has an X.
fn x_cost(card: &PowerCard) -> bool {
    card.mana_cost.contains("{X}")
        || card.rules.iter().any(|line| {
            line.split_once(':')
                .is_some_and(|(cost, _)| cost.contains("{X}"))
        })
}

/// Stock `AbstractCommander.getEdhPowerLevel`: each main-deck card's highest score, each
/// sideboard card's commander score, and 18 for each combo piece.
pub fn power_level(main: &[PowerCard], commanders: &[PowerCard]) -> PowerLevel {
    let mut level = 0;
    let mut cards = Vec::new();
    let mut info = Vec::new();
    let mut pieces = 0;
    for card in main {
        let stock = crate::stock_cards::find(card.name);
        let rules = stock.map_or(card.rules, |c| &c.rules);
        let lines: Vec<String> = rules.iter().map(|line| line.to_lowercase()).collect();
        let mut states = Vec::new();
        let mut power = 0;
        let mut note = |state: &str, score: u32, shown: u32| {
            power = power.max(score);
            states.push(format!("{state} {shown}"));
        };
        for (state, test, score) in RULES {
            if lines.iter().any(|line| test(line)) {
                // Stock writes 4 for anyNumberOfTarget while scoring it 3.
                let shown = if *state == "anyNumberOfTarget" {
                    4
                } else {
                    *score
                };
                note(state, *score, shown);
            }
            if *state == "wheneverEnters" && stock.map_or_else(|| x_cost(card), |c| c.x) {
                note("xCost", 4, 4);
            }
        }
        if card.planeswalker {
            note("isPlaneswalker", 6, 6);
        }
        let name = card.name.to_lowercase();
        let named = |list: &[&str]| list.contains(&name.as_str());
        if named(SALTIEST_CARDS) {
            note("saltiest card", 12, 12);
        }
        if named(COMBO_PIECES) {
            note("infinite combo", 15, 15);
            pieces += 1;
        }
        if named(POWER_GAME_CHANGERS) {
            note("game changer", 20, 20);
        }
        if !states.is_empty() {
            info.push(format!(
                "+{power} from {} ({})",
                card.name,
                states.join(", ")
            ));
            cards.push(card.name.to_owned());
        }
        level += power;
    }
    for commander in commanders {
        let name = commander.name.to_lowercase();
        let mut states = Vec::new();
        let mut power = 0;
        if NOT_FUN_COMMANDERS.contains(&name.as_str()) {
            power = power.max(25);
            states.push("not fun commander (+25)".to_owned());
        }
        if SALTIEST_COMMANDERS.contains(&name.as_str()) {
            power = power.max(20);
            states.push("saltiest commander (+20)".to_owned());
        }
        if !states.is_empty() {
            info.push(format!(
                "+{power} from {} ({})",
                commander.name,
                states.join(", ")
            ));
            cards.push(commander.name.to_owned());
        }
        level += power;
    }
    if pieces > 0 {
        level += pieces * 18;
        info.push(format!(
            "+{} from {}",
            pieces * 18,
            crate::theme::counted(pieces as u64, "infinite piece", "infinite pieces")
        ));
    }
    // Highest first, then by text, as stock's tooltip sorts them.
    let score = |line: &str| -> u32 {
        line.strip_prefix('+')
            .and_then(|rest| rest.split(' ').next())
            .and_then(|number| number.parse().ok())
            .unwrap_or(0)
    };
    info.sort_by(|a, b| score(b).cmp(&score(a)).then_with(|| a.cmp(b)));
    PowerLevel { level, cards, info }
}

/// A bracket's four groups, as stock's tooltip lists them.
pub const GROUPS: [&str; 4] = [
    "Game Changers",
    "Early-game 2-Card Combos",
    "Mass Land Destruction",
    "Extra Turns",
];

/// How many of each group a bracket allows, for brackets 1 to 5; 99 is any.
const LIMITS: [[u32; 6]; 4] = [
    [0, 0, 0, 3, 99, 99],
    [0, 0, 0, 0, 99, 99],
    [0, 0, 0, 0, 99, 99],
    [0, 0, 0, 3, 99, 99],
];

/// The cards of each group found in the deck, a copy at a time, sorted.
pub struct BracketCards {
    pub groups: [Vec<String>; 4],
}

/// What stock's label for a bracket says.
pub struct Bracket {
    pub good: bool,
    /// Each group's cards found and the bracket's limit, `None` for any.
    pub groups: Vec<(&'static str, usize, Option<u32>)>,
    /// The cards that break it, for selecting them.
    pub bad: Vec<String>,
}

fn combos() -> &'static HashSet<(String, String)> {
    static COMBOS: OnceLock<HashSet<(String, String)>> = OnceLock::new();
    COMBOS.get_or_init(|| {
        include_str!("brackets/infinite-combos.txt")
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let (first, second) = line.split_once('@')?;
                (!second.contains('@')).then(|| pair(first, second))
            })
            .collect()
    })
}

fn pair(first: &str, second: &str) -> (String, String) {
    if first <= second {
        (first.to_owned(), second.to_owned())
    } else {
        (second.to_owned(), first.to_owned())
    }
}

/// Stock's `BracketLegalityLabel.collectAll` over every copy in the main deck and sideboard.
pub fn bracket_cards(cards: &[PowerCard]) -> BracketCards {
    let mut changers: Vec<String> = cards
        .iter()
        .filter(|card| BRACKET_GAME_CHANGERS.contains(&card.name))
        .map(|card| card.name.to_owned())
        .collect();
    changers.sort();
    // Every copy that makes a listed pair with another copy.
    let combos = combos();
    let mut in_combo: Vec<String> = cards
        .iter()
        .enumerate()
        .filter(|(index, card)| {
            cards.iter().enumerate().any(|(other, partner)| {
                other != *index && combos.contains(&pair(card.name, partner.name))
            })
        })
        .map(|(_, card)| card.name.to_owned())
        .collect();
    in_combo.sort();
    let any_line = |card: &PowerCard, test: &dyn Fn(&str) -> bool| {
        card.rules.iter().any(|line| test(&line.to_lowercase()))
    };
    let names = |test: &dyn Fn(&str) -> bool| -> Vec<String> {
        let mut found: Vec<String> = cards
            .iter()
            .filter(|card| any_line(card, test))
            .map(|card| card.name.to_owned())
            .collect();
        found.sort();
        found
    };
    let land_destruction = names(&|s| {
        (s.contains("destroy") || s.contains("sacrifice"))
            && (s.contains("all") || s.contains("x target") || s.contains("{x} target"))
            && ["lands", "plains", "island", "swamp", "mountain", "forest"]
                .iter()
                .any(|land| s.contains(land))
    });
    let extra_turns = names(&|s| s.contains("extra turn"));
    BracketCards {
        groups: [changers, in_combo, land_destruction, extra_turns],
    }
}

impl BracketCards {
    /// Whether the deck suits bracket `level` (1 to 5), and why not.
    pub fn bracket(&self, level: usize) -> Bracket {
        let mut bad = Vec::new();
        let mut groups = Vec::new();
        for (index, found) in self.groups.iter().enumerate() {
            let limit = LIMITS[index][level];
            if found.len() > limit as usize {
                bad.extend(found.iter().cloned());
            }
            groups.push((GROUPS[index], found.len(), (limit != 99).then_some(limit)));
        }
        Bracket {
            good: bad.is_empty(),
            groups,
            bad,
        }
    }
}

/// Stock's "saltiest cards (edhrec)": 12.
const SALTIEST_CARDS: &[&str] = &[
    "acid rain",
    "agent of treachery",
    "anafenza, the foremost",
    "animar, soul of element",
    "animate artifact",
    "apocalypse",
    "archaeomancer",
    "arcum dagsson",
    "armageddon",
    "ashnod's altar",
    "atraxa, praetors' voice",
    "aura flux",
    "aura shards",
    "avacyn, angel of hope",
    "azami, lady of scrolls",
    "azusa, lost but seeking",
    "back to basics",
    "bane of progress",
    "basalt monolith",
    "bend or break",
    "blightsteel collossus",
    "blightsteel colossus",
    "blood moon",
    "boil",
    "boiling seas",
    "brago, king eternal",
    "braids, cabal minion",
    "bribery",
    "burning sands",
    "cabal coffers",
    "candelabra of tawnos",
    "captain sisay",
    "cataclysm",
    "catastrophe",
    "celestial dawn",
    "cephalid aristocrat",
    "cephalid illusionist",
    "changeling berserker",
    "child of alara",
    "chulane, teller of tales",
    "cinderhaze wretch",
    "coalition relic",
    "confusion in the ranks",
    "consecrated sphinx",
    "contamination",
    "craterhoof behemoth",
    "cryptic gateway",
    "deadeye navigator",
    "death cloud",
    "decree of annihilation",
    "decree of silence",
    "deepglow skate",
    "demonic consultation",
    "derevi, empyrial tactician",
    "devastation",
    "dictate of erebos",
    "dig through time",
    "divine intervention",
    "dockside extortionist",
    "doomsday",
    "doubling season",
    "drannith magistrate",
    "dross scorpion",
    "earthcraft",
    "edgar markov",
    "edric, spymaster of trest",
    "elesh norn, grand cenobite",
    "elesh norn, mother of machines",
    "embargo",
    "emrakul, the promised end",
    "enter the infinite",
    "entomb",
    "epicenter",
    "erratic portal",
    "exquisite blood",
    "fall of the thran",
    "farewell",
    "flashfires",
    "food chain",
    "force of negation",
    "future sight",
    "gaddock teeg",
    "genesis chamber",
    "ghave, guru of spores",
    "gilded drake",
    "glenn, the voice of calm",
    "global ruin",
    "golos, tireless pilgrim",
    "grave pact",
    "grave titan",
    "great whale",
    "gregor, shrewd magistrate",
    "greymond, avacyn's stalwart",
    "grip of chaos",
    "gush",
    "hellkite charger",
    "hermit druid",
    "hokori, dust drinker",
    "humility",
    "impending disaster",
    "intruder alarm",
    "invoke prejudice",
    "iona, shield of emeria",
    "jeweled lotus",
    "jin-gitaxias, progress tyrant",
    "jokulhaups",
    "kaalia of the vast",
    "karador, ghost chieftain",
    "karakas",
    "karn, silver golem",
    "karn, the great creator",
    "kataki, war's wage",
    "keldon firebombers",
    "kiki-jiki, mirror breaker",
    "knowledge pool",
    "koma, cosmos serpent",
    "korvold, fae-cursed king",
    "kozilek, butcher of truth",
    "krark-clan ironworks",
    "krenko, mob boss",
    "krosan restorer",
    "laboratory maniac",
    "land equilibrium",
    "leonin relic-warder",
    "leovold, emissary of trest",
    "leyline of the void",
    "linvala, keeper of silence",
    "living death",
    "llawan, cephalid empress",
    "loyal retainers",
    "maelstrom wanderer",
    "magister sphinx",
    "malfegor",
    "malik, grim manipulator",
    "mana breach",
    "mana crypt",
    "mana drain",
    "mana vortex",
    "master of cruelties",
    "memnarch",
    "meren of clan nel toth",
    "michiko konda, truth seeker",
    "mikaeus the unhallowed",
    "mikaeus, the unhallowed",
    "mindcrank",
    "mindslaver",
    "minion reflector",
    "mycosynth lattice",
    "myr turbine",
    "nadu, winged wisdom",
    "narset, enlightened master",
    "narset, parter of veils",
    "nath of the gilt-leaf",
    "natural order",
    "necrotic ooze",
    "negan, the cold-blooded",
    "nekusar, the mindrazer",
    "nether void",
    "nexus of fate",
    "nicol bolas",
    "norin the wary",
    "notion thief",
    "numot, the devastator",
    "oath of druids",
    "obliterate",
    "oko, thief of crowns",
    "oloro, ageless ascetic",
    "omniscience",
    "opalescence",
    "oppression",
    "orcish bowmasters",
    "ornithopter",
    "overwhelming splendor",
    "palinchron",
    "paradox engine",
    "pattern of rebirth",
    "peregrine drake",
    "planar portal",
    "possessed portal",
    "power artifact",
    "price of glory",
    "prossh, skyraider of kher",
    "protean hulk",
    "purphoros, god of the forge",
    "ravages of war",
    "reclamation sage",
    "rick, steadfast leader",
    "rings of brighthearth",
    "rising waters",
    "rite of replication",
    "ruination",
    "sanguine bond",
    "scrambleverse",
    "seedborn muse",
    "sen triplets",
    "sensei's divining top",
    "sheoldred, the apocalypse",
    "sheoldred, whispering one",
    "sire of insanity",
    "skithiryx, the blight dragon",
    "smokestack",
    "sol ring",
    "sorin markov",
    "splinter twin",
    "spore frog",
    "stasis",
    "static orb",
    "stony silence",
    "storage matrix",
    "storm cauldron",
    "strip mine",
    "sunder",
    "tainted aether",
    "tangle wire",
    "tectonic break",
    "teferi's protection",
    "teferi's puzzle box",
    "teferi, mage of zhalfir",
    "teferi, master of time",
    "teferi, time raveler",
    "temporal manipulation",
    "tezzeret the seeker",
    "the chain veil",
    "thieves' auction",
    "thoughts of ruin",
    "thrasios, triton hero",
    "time sieve",
    "time stretch",
    "time warp",
    "tinker",
    "tooth and nail",
    "torment of hailfire",
    "torpor orb",
    "toxrill, the corrosive",
    "training grounds",
    "treasure cruise",
    "triskelavus",
    "triskelion",
    "triumph of the hordes",
    "turnabout",
    "ugin, the spirit dragon",
    "ulamog, the ceaseless hunger",
    "ulamog, the defiler",
    "ulamog, the infinite gyre",
    "umbral mantle",
    "urabrask the hidden",
    "uyo, silent prophet",
    "void winnower",
    "voltaic key",
    "vorinclex, monstrous raider",
    "wake of destruction",
    "warp world",
    "winter moon",
    "winter orb",
    "workhorse",
    "worldfire",
    "worldgorger dragon",
    "worthy cause",
    "xanathar, guild kingpin",
    "yawgmoth's will",
    "zealous conscripts",
    "zur the enchanter",
];

/// Stock's "parts of infinite combos": 15, and 18 more for each in the deck.
const COMBO_PIECES: &[&str] = &[
    "animate artifact",
    "animar, soul of element",
    "archaeomancer",
    "ashnod's altar",
    "azami, lady of scrolls",
    "aura flux",
    "basalt monolith",
    "brago, king eternal",
    "candelabra of tawnos",
    "cephalid aristocrat",
    "cephalid illusionist",
    "changeling berserker",
    "consecrated sphinx",
    "cyclonic rift",
    "the chain veil",
    "cinderhaze wretch",
    "cryptic gateway",
    "deadeye navigator",
    "derevi, empyrial tactician",
    "doubling season",
    "dross scorpion",
    "earthcraft",
    "erratic portal",
    "enter the infinite",
    "omniscience",
    "exquisite blood",
    "future sight",
    "genesis chamber",
    "ghave, guru of spores",
    "grave pact",
    "grave titan",
    "great whale",
    "grim monolith",
    "gush",
    "hellkite charger",
    "intruder alarm",
    "helm of obedience",
    "hermit druid",
    "humility",
    "iona, shield of emeria",
    "karn, silver golem",
    "kiki-jiki, mirror breaker",
    "krark-clan ironworks",
    "krenko, mob boss",
    "krosan restorer",
    "laboratory maniac",
    "leonin relic-warder",
    "leyline of the void",
    "memnarch",
    "meren of clan nel toth",
    "mikaeus, the unhallowed",
    "mindcrank",
    "mindslaver",
    "minion reflector",
    "mycosynth lattice",
    "myr turbine",
    "narset, enlightened master",
    "nekusar, the mindrazer",
    "norin the wary",
    "notion thief",
    "opalescence",
    "ornithopter",
    "paradox engine",
    "purphoros, god of the forge",
    "peregrine drake",
    "palinchron",
    "planar portal",
    "power artifact",
    "rings of brighthearth",
    "rite of replication",
    "sanguine bond",
    "sensei's divining top",
    "splinter twin",
    "stony silence",
    "sunder",
    "storm cauldron",
    "teferi's puzzle box",
    "tangle wire",
    "teferi, mage of zhalfir",
    "tezzeret the seeker",
    "time stretch",
    "time warp",
    "training grounds",
    "triskelavus",
    "triskelion",
    "turnabout",
    "umbral mantle",
    "uyo, silent prophet",
    "voltaic key",
    "workhorse",
    "worldgorger dragon",
    "worthy cause",
    "yawgmoth's will",
    "zealous conscripts",
];

/// Stock's game changers of the power level (not the brackets' list): 20.
const POWER_GAME_CHANGERS: &[&str] = &[
    "ad nauseam",
    "ancient tomb",
    "bolas's citadel",
    "chrome mox",
    "cyclonic rift",
    "demonic tutor",
    "drannith magistrate",
    "enlightened tutor",
    "expropriate",
    "fierce guardianship",
    "force of will",
    "gaea's cradle",
    "glacial chasm",
    "grand arbiter augustin iv",
    "grim monolith",
    "imperial seal",
    "jeska's will",
    "jin-gitaxias, core augur",
    "kinnan, bonder prodigy",
    "lion's eye diamond",
    "mana vault",
    "mox diamond",
    "mystical tutor",
    "opposition agent",
    "rhystic study",
    "serra's sanctum",
    "smothering tithe",
    "survival of the fittest",
    "tergrid, god of fright",
    "thassa's oracle",
    "the one ring",
    "the tabernacle at pendrell vale",
    "trinisphere",
    "trouble in pairs",
    "underworld breach",
    "urza, lord high artificer",
    "vampiric tutor",
    "vorinclex, voice of hunger",
    "winota, joiner of forces",
    "yuriko, the tiger's shadow",
];

/// Stock's "least fun commanders": 25.
const NOT_FUN_COMMANDERS: &[&str] = &[
    "animar, soul of element",
    "anafenza, the foremost",
    "arcum dagsson",
    "azami, lady of scrolls",
    "azusa, lost but seeking",
    "brago, king eternal",
    "braids, cabal minion",
    "captain sisay",
    "child of alara",
    "derevi, empyrial tactician",
    "edric, spymaster of trest",
    "elesh norn, grand cenobite",
    "gaddock teeg",
    "grand arbiter augustin iv",
    "hokori, dust drinker",
    "iona, shield of emeria",
    "jin-gitaxias, core augur",
    "kaalia of the vast",
    "karador, ghost chieftain",
    "leovold, emissary of trest",
    "linvala, keeper of silence",
    "llawan, cephalid empress",
    "maelstrom wanderer",
    "malfegor",
    "memnarch",
    "meren of clan nel toth",
    "michiko konda, truth seeker",
    "mikaeus the unhallowed",
    "narset, enlightened master",
    "nath of the gilt-leaf",
    "nekusar, the mindrazer",
    "norin the wary",
    "numot, the devastator",
    "prossh, skyraider of kher",
    "purphoros, god of the forge",
    "sen triplets",
    "sheoldred, whispering one",
    "teferi, mage of zhalfir",
    "urabrask the hidden",
    "vorinclex, voice of hunger",
    "zur the enchanter",
];

/// Stock's "saltiest commanders": 20.
const SALTIEST_COMMANDERS: &[&str] = &[
    "atraxa, praetors' voice",
    "avacyn, angel of hope",
    "chulane, teller of tales",
    "derevi, empyrial tactician",
    "elesh norn, grand cenobite",
    "emrakul, the promised end",
    "gaddock teeg",
    "glenn, the voice of calm",
    "golos, tireless pilgrim",
    "grand arbiter augustin iv",
    "hokori, dust drinker",
    "iona, shield of emeria",
    "jin-gitaxias, core augur",
    "kinnan, bonder prodigy",
    "kozilek, butcher of truth",
    "linvala, keeper of silence",
    "narset, enlightened master",
    "negan, the cold-blooded",
    "oko, thief of crowns",
    "oloro, ageless ascetic",
    "rick, steadfast leader",
    "sen triplets",
    "skithiryx, the blight dragon",
    "teferi, master of time",
    "teferi, time raveler",
    "thrasios, triton hero",
    "ulamog, the ceaseless hunger",
    "ulamog, the infinite gyre",
    "urza, lord high artificer",
    "vorinclex, voice of hunger",
    "xanathar, guild kingpin",
    "zur the enchanter",
];

/// The stock brackets' Game Changers (`BracketLegalityLabel`), in its order.
const BRACKET_GAME_CHANGERS: &[&str] = &[
    "Ad Nauseam",
    "Ancient Tomb",
    "Aura Shards",
    "Biorhythm",
    "Bolas's Citadel",
    "Braids, Cabal Minion",
    "Demonic Tutor",
    "Drannith Magistrate",
    "Chrome Mox",
    "Coalition Victory",
    "Consecrated Sphinx",
    "Crop Rotation",
    "Cyclonic Rift",
    "Enlightened Tutor",
    "Farewell",
    "Field of the Dead",
    "Fierce Guardianship",
    "Force of Will",
    "Gaea's Cradle",
    "Gamble",
    "Gifts Ungiven",
    "Glacial Chasm",
    "Grand Arbiter Augustin IV",
    "Grim Monolith",
    "Humility",
    "Imperial Seal",
    "Intuition",
    "Jeska's Will",
    "Lion's Eye Diamond",
    "Mana Vault",
    "Mishra's Workshop",
    "Mox Diamond",
    "Mystical Tutor",
    "Narset, Parter of Veils",
    "Natural Order",
    "Necropotence",
    "Notion Thief",
    "Rhystic Study",
    "Opposition Agent",
    "Orcish Bowmasters",
    "Panoptic Mirror",
    "Seedborn Muse",
    "Serra's Sanctum",
    "Smothering Tithe",
    "Survival of the Fittest",
    "Teferi's Protection",
    "Tergrid, God of Fright",
    "Thassa's Oracle",
    "The One Ring",
    "The Tabernacle at Pendrell Vale",
    "Underworld Breach",
    "Vampiric Tutor",
    "Worldly Tutor",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn card<'a>(name: &'a str, rules: &'a [String], cost: &'a str) -> PowerCard<'a> {
        PowerCard {
            name,
            rules,
            mana_cost: cost,
            planeswalker: false,
        }
    }

    #[test]
    fn the_power_level_scores_as_stock_scores() {
        let none: Vec<String> = Vec::new();
        let turn = vec!["Take an extra turn after this one.".to_owned()];
        let altar = vec!["Sacrifice a creature: Add {C}{C}.".to_owned()];
        let fireball = vec!["Fireball deals X damage divided evenly, rounded down.".to_owned()];
        let main = [
            card("Time Walk", &turn, "{1}{U}"),
            // On the saltiest list (12) and a combo piece (15): 15, and 18 more at the end.
            card("Ashnod's Altar", &altar, "{3}"),
            card("Fireball", &fireball, "{X}{R}"),
            card("Grizzly Bears", &none, "{1}{G}"),
        ];
        let commanders = [card("Atraxa, Praetors' Voice", &none, "")];
        let power = power_level(&main, &commanders);
        // Time Walk 7, the altar 15, Fireball 5 (cost and each outrank xCost), Atraxa 20, one combo piece 18.
        assert_eq!(power.level, 7 + 15 + 5 + 20 + 18);
        assert_eq!(power.cards.len(), 4, "the bears score nothing");
        assert_eq!(
            power.info[0],
            "+20 from Atraxa, Praetors' Voice (saltiest commander (+20))"
        );
        assert!(
            power.info.contains(&"+18 from 1 infinite piece".to_owned()),
            "{:?}",
            power.info
        );
        assert!(
            power.info.contains(
                &"+15 from Ashnod's Altar (sacrifice 2, saltiest card 12, infinite combo 15)"
                    .to_owned()
            ),
            "{:?}",
            power.info
        );
    }

    #[test]
    fn brackets_follow_stocks_limits() {
        let none: Vec<String> = Vec::new();
        let turn = vec!["Take an extra turn after this one.".to_owned()];
        let armageddon = vec!["Destroy all lands.".to_owned()];
        let deck = [
            card("Demonic Tutor", &none, ""),
            card("Vampiric Tutor", &none, ""),
            card("Time Walk", &turn, ""),
            card("Basalt Monolith", &none, ""),
            card("Mesmeric Orb", &none, ""),
            card("Grizzly Bears", &none, ""),
        ];
        let found = bracket_cards(&deck);
        assert_eq!(found.groups[0], ["Demonic Tutor", "Vampiric Tutor"]);
        assert_eq!(found.groups[1], ["Basalt Monolith", "Mesmeric Orb"]);
        assert!(found.groups[2].is_empty());
        assert_eq!(found.groups[3], ["Time Walk"]);
        assert!(!found.bracket(1).good && !found.bracket(3).good, "a combo");
        assert!(found.bracket(4).good && found.bracket(5).good);
        assert_eq!(found.bracket(3).groups[0], ("Game Changers", 2, Some(3)));
        assert_eq!(found.bracket(4).groups[1].2, None, "any");
        // Bracket 3 allows the tutors and the turn; only the combo breaks it.
        assert_eq!(found.bracket(3).bad, ["Basalt Monolith", "Mesmeric Orb"]);
        let lands = [card("Armageddon", &armageddon, "")];
        assert_eq!(bracket_cards(&lands).groups[2], ["Armageddon"]);
    }
}
