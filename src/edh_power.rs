//! The stock "EDH power" sort for card lists (`CardViewEDHPowerLevelComparator` of XMage
//! 1.4.63, which the stock draft picks and deck editor offer): a rough score from words in the
//! card's rules, 6 for a planeswalker, and three lists of named cards. Ported rule for rule and
//! name for name, including its quirks: any rules line with "cost", "less" or "each" scores 5,
//! and its X-cost rule is never set.

/// The card's stock EDH power level, 0 to 20.
pub fn power_level(name: &str, rules: &[String], planeswalker: bool) -> u32 {
    let mut power = 0;
    for line in rules {
        let s = line.to_lowercase();
        for (matches, score) in [
            // annihilator
            (s.contains("annihilator"), 5),
            // anyNumberOfTarget
            (s.contains("any number"), 3),
            // buyback
            (s.contains("buyback"), 6),
            // cantBe
            (s.contains("can't be"), 2),
            // cantUntap
            (s.contains("can't untap") || s.contains("don't untap"), 5),
            // cascade
            (s.contains("cascade"), 4),
            // copy
            (s.contains("copy"), 1),
            // costLessEach
            (
                s.contains("cost") || s.contains("less") || s.contains("each"),
                5,
            ),
            // counter
            (s.contains("counter") && s.contains("target"), 1),
            // createToken
            (s.contains("create") && s.contains("token"), 3),
            // destroy
            (s.contains("destroy"), 1),
            // destroyAll
            (s.contains("destroy all"), 3),
            // doesntUntap
            (s.contains("doesn't untap"), 4),
            // doesntUntap
            (s.contains("don't untap"), 4),
            // drawCards
            (s.contains("draw cards"), 1),
            // dredge
            (s.contains("dredge"), 3),
            // each
            (s.contains("each"), 4),
            // evoke
            (s.contains("evoke"), 2),
            // exalted
            (s.contains("exalted"), 1),
            // exile
            (s.contains("exile"), 2),
            // exileAll
            (s.contains("exile") && s.contains(" all "), 4),
            // extraTurns
            (s.contains("extra turn"), 7),
            // flicker
            (
                s.contains("exile")
                    && s.contains("return")
                    && s.contains("to the battlefield under"),
                4,
            ),
            // flash
            (s.contains("flash"), 4),
            // flashback
            (s.contains("flashback"), 4),
            // gainControl
            (s.contains("gain control"), 4),
            // hexproof
            (s.contains("hexproof"), 3),
            // infect
            (s.contains("infect"), 5),
            // lifeTotalBecomes
            (s.contains("life total becomes"), 4),
            // mayCastForFree
            (s.contains("may cast") && s.contains("without paying"), 4),
            // menace
            (s.contains("menace"), 2),
            // miracle
            (s.contains("miracle"), 2),
            // overload
            (s.contains("overload"), 5),
            // persist
            (s.contains("persist"), 3),
            // preventDamage
            (
                s.contains("prevent") && s.contains("all") && s.contains("damage"),
                4,
            ),
            // proliferate
            (s.contains("proliferate"), 4),
            // protection
            (s.contains("protection"), 4),
            // putUnderYourControl
            (s.contains("put") && s.contains("under your control"), 4),
            // retrace
            (s.contains("retrace"), 1),
            // returnFromYourGY
            (s.contains("return") && s.contains("from your graveyard"), 4),
            // sacrifice
            (s.contains("sacrifice"), 4),
            // shroud
            (s.contains("shroud"), 3),
            // skip
            (s.contains("skip"), 4),
            // sliver
            (s.contains("sliver"), 2),
            // storm
            (s.contains("storm"), 4),
            // trample
            (s.contains("trample"), 1),
            // tutor
            (
                s.contains("search your library") && !s.contains("basic land"),
                6,
            ),
            // tutorBasic
            (
                s.contains("search your library") && s.contains("basic land"),
                1,
            ),
            // twiceAs
            (
                s.contains("twice that many") || s.contains("twice as much"),
                5,
            ),
            // unblockable
            (s.contains("can't be blocked"), 4),
            // undying
            (s.contains("undying"), 3),
            // untapTarget
            (s.contains("untap target"), 2),
            // whenCounterThatSpell
            (s.contains("when") && s.contains("counter that spell"), 4),
            // wheneverEnters
            (
                s.contains("when") && s.contains("another") && s.contains("enters"),
                4,
            ),
            // youControlTarget
            (s.contains("you control target"), 4),
            // yourOpponentsControl
            (s.contains("your opponents control"), 4),
            // whenYouCast
            (
                s.contains("when you cast") || s.contains("whenever you cast"),
                4,
            ),
        ] {
            if matches {
                power = power.max(score);
            }
        }
    }
    if planeswalker {
        power = power.max(6);
    }
    let name = name.to_lowercase();
    for (names, score) in [(STRONG, 12), (COMBO_PIECES, 15), (GAME_CHANGERS, 20)] {
        if names.contains(&name.as_str()) {
            power = power.max(score);
        }
    }
    power
}

/// Strong cards, 12.
const STRONG: &[&str] = &[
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
    "grim monolith",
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

/// Parts of infinite combos, 15.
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

/// Game changers, 20.
const GAME_CHANGERS: &[&str] = &[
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_score_as_the_stock_edh_power_sort() {
        let rules = |lines: &[&str]| {
            lines
                .iter()
                .map(|line| (*line).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(power_level("Grizzly Bears", &[], false), 0);
        assert_eq!(
            power_level(
                "Lightning Bolt",
                &rules(&["Lightning Bolt deals 3 damage to any target."]),
                false
            ),
            0
        );
        assert_eq!(
            power_level("Shock", &rules(&["Destroy target creature."]), false),
            1
        );
        assert_eq!(
            power_level(
                "Ponder",
                &rules(&["Search your library for a card."]),
                false
            ),
            6
        );
        assert_eq!(
            power_level(
                "Rampant Growth",
                &rules(&["Search your library for a basic land card."]),
                false
            ),
            1
        );
        assert_eq!(
            power_level(
                "Time Walk",
                &rules(&["Take an extra turn after this one."]),
                false
            ),
            7
        );
        assert_eq!(power_level("Ajani", &[], true), 6);
        assert_eq!(power_level("Armageddon", &[], false), 12);
        assert_eq!(
            power_level("Worldgorger Dragon", &[], false),
            15,
            "on two lists, the higher counts"
        );
        assert_eq!(
            power_level(
                "Vampiric Tutor",
                &rules(&["Search your library for a card."]),
                false
            ),
            20
        );
        // The stock quirk: "cost" anywhere scores 5.
        assert_eq!(
            power_level("Mind Stone", &rules(&["This spell costs {1} more."]), false),
            5
        );
    }
}
