//! Outbound class descriptors from the XMage 1.4.63-V2 distribution.
use anyhow::{Context, Result, ensure};

use crate::deck::{Deck, Section, Zone};
use crate::game::{GamePreferences, ManaColor, PlayerAction, STOPS, TextAction};
use crate::java::{write_string, write_utf};
use crate::lobby::{
    Attack, CLOCK_BUFFER, CLOCK_MINUTES, ComputerKind, MULLIGANS, MatchOptions, Range, SKILL_LEVELS,
};
use crate::tournament::{DraftTiming, TournamentOptions};

pub struct Class {
    name: &'static str,
    uid: u64,
    parent: Option<&'static Class>,
    flags: u8,
    fields: &'static [(&'static str, &'static str)],
}

macro_rules! class {
    ($id:ident, $name:literal, $uid:literal, $parent:expr, $flags:literal, {$($field:literal : $kind:literal),* $(,)?}) => {
        const $id: Class = Class { name: $name, uid: $uid, parent: $parent, flags: $flags, fields: &[$(($field, $kind)),*] };
    };
}

class!(REQUEST, "org.jboss.remoting.InvocationRequest", 0xa2be531645d79c37, None, 2, {
    "arg": "Ljava/lang/Object;", "locator": "Lorg/jboss/remoting/InvokerLocator;",
    "requestPayload": "Ljava/util/Map;", "returnPayload": "Ljava/util/Map;",
    "sessionId": "Ljava/lang/String;", "subsystem": "Ljava/lang/String;",
});
class!(RESPONSE, "org.jboss.remoting.InvocationResponse", 0x12619533746de295, None, 2, {
    "isException": "Z", "payload": "Ljava/util/Map;", "result": "Ljava/lang/Object;", "sessionId": "Ljava/lang/String;",
});
class!(REMOTE, "org.jboss.remoting.invocation.RemoteInvocation", 0xb4c7c3284a38b7c4, None, 2, {
    "methodName": "Ljava/lang/String;", "params": "[Ljava/lang/Object;",
});
class!(
    INTERNAL,
    "org.jboss.remoting.invocation.InternalInvocation",
    0x247e6a9d8a5c88e0,
    Some(&REMOTE),
    2,
    {}
);
class!(RPC, "org.jboss.remoting.invocation.NameBasedInvocation", 0xa5b1e8e135d3a1c9, Some(&REMOTE), 2, {
    "sig": "[Ljava/lang/String;",
});
class!(LOCATOR, "org.jboss.remoting.InvokerLocator", 0xbaebef030b02bba7, None, 2, {
    "port": "I", "connectHomes": "Ljava/util/ArrayList;", "homeInUse": "Lorg/jboss/remoting/Home;",
    "homes": "Ljava/util/ArrayList;", "host": "Ljava/lang/String;", "originalURL": "Ljava/lang/String;",
    "parameters": "Ljava/util/Map;", "path": "Ljava/lang/String;", "protocol": "Ljava/lang/String;",
    "query": "Ljava/lang/String;", "uri": "Ljava/lang/String;",
});
class!(HOME, "org.jboss.remoting.Home", 0x72bd33e8b854d433, None, 2, {
    "port": "I", "host": "Ljava/lang/String;",
});
class!(CLIENT, "org.jboss.remoting.ClientHolder", 0x8600bf194d3d389c, None, 2, {
    "leasePeriod": "J", "config": "Ljava/util/Map;", "sessionId": "Ljava/lang/String;",
});
class!(MAP, "java.util.HashMap", 0x0507dac1c31660d1, None, 3, { "loadFactor": "F", "threshold": "I" });
class!(LIST, "java.util.ArrayList", 0x7881d21d99c7619d, None, 3, { "size": "I" });
class!(
    STRINGS,
    "[Ljava.lang.String;",
    0xadd256e7e91d7b47,
    None,
    2,
    {}
);
class!(
    OBJECTS,
    "[Ljava.lang.Object;",
    0x90ce589f1073296c,
    None,
    2,
    {}
);
class!(UUID, "java.util.UUID", 0xbc9903f7986d852f, None, 2, { "leastSigBits": "J", "mostSigBits": "J" });
class!(VERSION, "mage.utils.MageVersion", 0xae80b8064eee7c19, None, 2, {
    "major": "I", "minor": "I", "release": "I", "buildTime": "Ljava/lang/String;", "releaseInfo": "Ljava/lang/String;",
});
class!(PREFERENCES, "mage.players.net.UserData", 0x5018ebbcbf54a116, None, 2, {
    "allowRequestShowHandCards": "Z", "askMoveToGraveOrder": "Z", "autoOrderTrigger": "Z",
    "autoTargetLevel": "I", "avatarId": "I", "confirmEmptyManaPool": "Z", "constructedRating": "I",
    "generalRating": "I", "groupId": "I", "limitedRating": "I", "manaPoolAutomatic": "Z",
    "manaPoolAutomaticRestricted": "Z", "matchQuitRatio": "I", "passPriorityActivation": "Z",
    "passPriorityCast": "Z", "tourneyQuitRatio": "I", "useFirstManaAbility": "Z",
    "useSameSettingsForReplacementEffects": "Z", "flagName": "Ljava/lang/String;",
    "matchHistory": "Ljava/lang/String;", "requestedHandPlayersList": "Ljava/util/Map;",
    "tourneyHistory": "Ljava/lang/String;", "userIdStr": "Ljava/lang/String;",
    "userSkipPrioritySteps": "Lmage/players/net/UserSkipPrioritySteps;",
});
class!(USER_STEPS, "mage.players.net.UserSkipPrioritySteps", 0xbae510f8d968af8d, None, 2, {
    "stopOnAllEndPhases": "Z", "stopOnAllMainPhases": "Z", "stopOnDeclareAttackers": "Z",
    "stopOnDeclareBlockersWithAnyPermanents": "Z", "stopOnDeclareBlockersWithZeroPermanents": "Z",
    "stopOnStackNewObjects": "Z", "opponentTurn": "Lmage/players/net/SkipPrioritySteps;",
    "yourTurn": "Lmage/players/net/SkipPrioritySteps;",
});
class!(STEPS, "mage.players.net.SkipPrioritySteps", 0x4c349ab0f97bfafd, None, 2, {
    "beforeCombat": "Z", "draw": "Z", "endOfCombat": "Z", "endOfTurn": "Z", "main1": "Z", "main2": "Z", "upkeep": "Z",
});

class!(ENUM, "java.lang.Enum", 0, None, 18, {});
class!(
    PLAYER_ACTION,
    "mage.constants.PlayerAction",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(MANA_TYPE, "mage.constants.ManaType", 0, Some(&ENUM), 18, {});
class!(
    DRAFT_TIMING,
    "mage.game.draft.DraftOptions$TimingOption",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(TOURNAMENT_OPTIONS, "mage.game.tournament.TournamentOptions", 0xd7d69a702f319570, None, 2, {
    "minimumRating": "I", "numberRounds": "I", "planeChase": "Z", "quitRatio": "I",
    "watchingAllowed": "Z", "limitedOptions": "Lmage/game/tournament/LimitedOptions;",
    "matchOptions": "Lmage/game/match/MatchOptions;", "name": "Ljava/lang/String;",
    "password": "Ljava/lang/String;", "playerTypes": "Ljava/util/List;",
    "tournamentType": "Ljava/lang/String;",
});
class!(LIMITED_OPTIONS, "mage.game.tournament.LimitedOptions", 0x21d2d168aff0ffcf, None, 2, {
    "constructionTime": "I", "isJumpstart": "Z", "isRandom": "Z", "isReshuffled": "Z",
    "isRichMan": "Z", "numberBoosters": "I", "cubeFromDeck": "Lmage/cards/decks/Deck;",
    "draftCube": "Lmage/game/draft/DraftCube;", "draftCubeName": "Ljava/lang/String;",
    "jumpstartPacks": "Ljava/lang/String;", "sets": "Ljava/util/List;",
});
class!(DRAFT_OPTIONS, "mage.game.draft.DraftOptions", 0x74b606f6a63fbceb, Some(&LIMITED_OPTIONS), 2, {
    "timing": "Lmage/game/draft/DraftOptions$TimingOption;",
});
class!(
    PLAYER_TYPE,
    "mage.players.PlayerType",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(
    ATTACK,
    "mage.constants.MultiplayerAttackOption",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(
    RANGE,
    "mage.constants.RangeOfInfluence",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(
    BUFFER_TIME,
    "mage.constants.MatchBufferTime",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(
    TIME_LIMIT,
    "mage.constants.MatchTimeLimit",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(SKILL, "mage.constants.SkillLevel", 0, Some(&ENUM), 18, {});
class!(
    MULLIGAN,
    "mage.game.mulligan.MulliganType",
    0,
    Some(&ENUM),
    18,
    {}
);
class!(BOOLEAN, "java.lang.Boolean", 0xcd207280d59cfaee, None, 2, { "value": "Z" });
class!(NUMBER, "java.lang.Number", 0x86ac951d0b94e08b, None, 2, {});
class!(INTEGER, "java.lang.Integer", 0x12e2a0a4f7818738, Some(&NUMBER), 2, { "value": "I" });
class!(
    EMPTY_SET,
    "java.util.Collections$EmptySet",
    0x15f5721db403cb28,
    None,
    2,
    {}
);

class!(MATCH_OPTIONS, "mage.game.match.MatchOptions", 0xa52b0ce5e5f1cc4a, None, 2, {
    "customStartHandSize": "I", "customStartHandSizeEnabled": "Z",
    "customStartLife": "I", "customStartLifeEnabled": "Z", "edhPowerLevel": "I",
    "freeMulligans": "I", "limited": "Z", "minimumRating": "I", "multiPlayer": "Z",
    "planeChase": "Z", "quitRatio": "I", "rated": "Z", "rollbackTurnsAllowed": "Z",
    "spectatorsAllowed": "Z", "winsNeeded": "I",
    "attackOption": "Lmage/constants/MultiplayerAttackOption;", "bannedUsers": "Ljava/util/Set;",
    "deckType": "Ljava/lang/String;", "gameType": "Ljava/lang/String;",
    "globalEmblemCards": "Ljava/util/Collection;",
    "matchBufferTime": "Lmage/constants/MatchBufferTime;",
    "matchTimeLimit": "Lmage/constants/MatchTimeLimit;",
    "mulliganType": "Lmage/game/mulligan/MulliganType;",
    "name": "Ljava/lang/String;", "password": "Ljava/lang/String;",
    "perPlayerEmblemCards": "Ljava/util/Collection;", "playerTypes": "Ljava/util/List;",
    "range": "Lmage/constants/RangeOfInfluence;", "skillLevel": "Lmage/constants/SkillLevel;",
});
class!(DECK_LISTS, "mage.cards.decks.DeckCardLists", 0xaa8ea37a265d91bb, None, 2, {
    "author": "Ljava/lang/String;", "cardLayout": "Lmage/cards/decks/DeckCardLayout;",
    "cards": "Ljava/util/List;", "name": "Ljava/lang/String;",
    "sideboard": "Ljava/util/List;", "sideboardLayout": "Lmage/cards/decks/DeckCardLayout;",
});
class!(DECK_CARD, "mage.cards.decks.DeckCardInfo", 0xefdb51fa76aaa5ac, None, 2, {
    "amount": "I", "cardName": "Ljava/lang/String;", "cardNumber": "Ljava/lang/String;",
    "setCode": "Ljava/lang/String;",
});

class!(CUBE_DECK, "mage.cards.decks.Deck", 7603560771746445647, None, 2, {
    "cards": "Ljava/util/Set;", "name": "Ljava/lang/String;", "sideboard": "Ljava/util/Set;",
});
// CubeFromDeck only reads printing identities from these serializable classes.
class!(MAGE_OBJECT, "mage.MageObjectImpl", 0xcdd0db8936c086cd, None, 2, {
    "cardNumber": "Ljava/lang/String;", "expansionSetCode": "Ljava/lang/String;",
    "name": "Ljava/lang/String;", "objectId": "Ljava/util/UUID;",
});
class!(
    CARD_IMPL,
    "mage.cards.CardImpl",
    1,
    Some(&MAGE_OBJECT),
    2,
    {}
);
class!(
    MOCK_CARD,
    "mage.cards.mock.MockCard",
    0xe44aa23762c631fe,
    Some(&CARD_IMPL),
    2,
    {}
);
class!(
    HASH_SET,
    "java.util.HashSet",
    0xba44859596b8b734,
    None,
    3,
    {}
);

pub enum Out<'a> {
    Null,
    Text(&'a str),
    Bool(bool),
    Int(i32),
    Long(i64),
    Record(&'static Class, Vec<(&'static str, Out<'a>)>, Vec<Out<'a>>),
    Array(&'static Class, Vec<Out<'a>>),
    Enum(&'static Class, &'static str),
    Block(Vec<u8>),
}

use Out::{Bool, Int, Long, Null, Text};

impl Out<'_> {
    pub fn write(&self, stream: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::Null => stream.push(0x70),
            Self::Text(value) => write_string(stream, value),
            Self::Bool(value) => stream.push(u8::from(*value)),
            Self::Int(value) => stream.extend(value.to_be_bytes()),
            Self::Long(value) => stream.extend(value.to_be_bytes()),
            Self::Record(class, fields, custom) => {
                stream.push(0x73);
                class.write_descriptor(stream)?;
                class.write_fields(stream, fields)?;
                if class.flags & 1 != 0 {
                    for value in custom {
                        value.write(stream)?;
                    }
                    stream.push(0x78);
                }
            }
            Self::Array(class, values) => {
                stream.push(0x75);
                class.write_descriptor(stream)?;
                stream.extend(i32::try_from(values.len())?.to_be_bytes());
                for value in values {
                    value.write(stream)?;
                }
            }
            Self::Enum(class, name) => {
                stream.push(0x7e);
                class.write_descriptor(stream)?;
                Text(name).write(stream)?;
            }
            Self::Block(bytes) => {
                stream.extend([0x77, u8::try_from(bytes.len())?]);
                stream.extend(bytes);
            }
        }
        Ok(())
    }
}

impl Class {
    fn write_descriptor(&self, stream: &mut Vec<u8>) -> Result<()> {
        stream.push(0x72);
        write_utf(stream, self.name)?;
        stream.extend(self.uid.to_be_bytes());
        stream.push(self.flags);
        stream.extend(u16::try_from(self.fields.len())?.to_be_bytes());
        for (name, kind) in self.fields {
            stream.push(kind.as_bytes()[0]);
            write_utf(stream, name)?;
            if kind.len() > 1 {
                Text(kind).write(stream)?;
            }
        }
        stream.push(0x78);
        if let Some(parent) = self.parent {
            parent.write_descriptor(stream)?;
        } else {
            stream.push(0x70);
        }
        Ok(())
    }

    fn write_fields(&self, stream: &mut Vec<u8>, fields: &[(&str, Out<'_>)]) -> Result<()> {
        if let Some(parent) = self.parent {
            parent.write_fields(stream, fields)?;
        }
        for (name, _) in self.fields {
            let (_, value) = fields
                .iter()
                .find(|(key, _)| key == name)
                .with_context(|| format!("missing outgoing Java field {}.{name}", self.name))?;
            value.write(stream)?;
        }
        Ok(())
    }
}

fn record<'a>(class: &'static Class, fields: Vec<(&'static str, Out<'a>)>) -> Out<'a> {
    Out::Record(class, fields, Vec::new())
}

fn array(values: Vec<Out<'_>>) -> Out<'_> {
    if values.is_empty() {
        Null
    } else {
        Out::Array(&OBJECTS, values)
    }
}

fn array_list(values: Vec<Out<'_>>) -> Out<'_> {
    let size = values.len() as i32;
    let mut custom = vec![Out::Block(size.to_be_bytes().to_vec())];
    custom.extend(values);
    Out::Record(&LIST, vec![("size", Int(size))], custom)
}

pub fn request<'a>(
    arg: Out<'a>,
    locator: Out<'a>,
    payload: Out<'a>,
    return_payload: Out<'a>,
    session: Option<&'a str>,
    subsystem: Option<&'a str>,
) -> Out<'a> {
    record(
        &REQUEST,
        vec![
            ("arg", arg),
            ("locator", locator),
            ("requestPayload", payload),
            ("returnPayload", return_payload),
            ("sessionId", session.map_or(Null, Text)),
            ("subsystem", subsystem.map_or(Null, Text)),
        ],
    )
}

pub fn response(session: Option<&str>) -> Out<'_> {
    record(
        &RESPONSE,
        vec![
            ("isException", Bool(false)),
            ("payload", Null),
            ("result", Null),
            ("sessionId", session.map_or(Null, Text)),
        ],
    )
}

pub fn internal<'a>(method: &'a str) -> Out<'a> {
    record(
        &INTERNAL,
        vec![("methodName", Text(method)), ("params", Null)],
    )
}

pub fn call<'a>(method: &'a str, pairs: Vec<(&'a str, Out<'a>)>) -> Out<'a> {
    let (types, values) = pairs
        .into_iter()
        .map(|(kind, value)| (Text(kind), value))
        .unzip();
    record(
        &RPC,
        vec![
            ("methodName", Text(method)),
            ("params", array(values)),
            ("sig", Out::Array(&STRINGS, types)),
        ],
    )
}

pub fn hashmap<'a>(pairs: Vec<(&'a str, Out<'a>)>) -> Out<'a> {
    let count = pairs.len() as i32;
    let block = [16i32.to_be_bytes(), count.to_be_bytes()].concat();
    let mut custom = vec![Out::Block(block)];
    for (key, value) in pairs {
        custom.extend([Text(key), value]);
    }
    Out::Record(
        &MAP,
        vec![
            ("loadFactor", Int(0.75f32.to_bits() as i32)),
            ("threshold", Int(if count == 0 { 0 } else { 12 })),
        ],
        custom,
    )
}

pub struct CallbackLocator {
    pub host: String,
    pub port: u16,
    query: String,
    uri: String,
}

impl CallbackLocator {
    pub fn new(addr: std::net::SocketAddr) -> Result<Self> {
        ensure!(
            addr.is_ipv4(),
            "this XMage profile requires an IPv4 callback address"
        );
        let host = addr.ip().to_string();
        let port = addr.port();
        let query = format!(
            "callbackServerHost={host}&callbackServerPort={port}&callbackServerProtocol=bisocket&isCallbackServer=true"
        );
        let uri = format!("bisocket://{addr}/callback?{query}");
        Ok(Self {
            host,
            port,
            query,
            uri,
        })
    }

    pub fn object<'a>(&'a self, port_text: &'a str) -> Out<'a> {
        let home = || {
            record(
                &HOME,
                vec![
                    ("port", Int(i32::from(self.port))),
                    ("host", Text(&self.host)),
                ],
            )
        };
        let homes = || array_list(vec![home()]);
        record(
            &LOCATOR,
            vec![
                ("port", Int(i32::from(self.port))),
                ("connectHomes", homes()),
                ("homeInUse", home()),
                ("homes", homes()),
                ("host", Text(&self.host)),
                ("originalURL", Text(&self.uri)),
                ("parameters", self.metadata(port_text, None)),
                ("path", Text("/callback")),
                ("protocol", Text("bisocket")),
                ("query", Text(&self.query)),
                ("uri", Text(&self.uri)),
            ],
        )
    }

    pub fn metadata<'a>(&'a self, port_text: &'a str, listener: Option<&'a str>) -> Out<'a> {
        let mut pairs = vec![
            ("callbackServerHost", Text(&self.host)),
            ("callbackServerPort", Text(port_text)),
            ("callbackServerProtocol", Text("bisocket")),
            ("isCallbackServer", Text("true")),
        ];
        if let Some(listener) = listener {
            pairs.push(("listenerId", Text(listener)));
        }
        hashmap(pairs)
    }
}

pub fn client_holder(session: &str, period: i64) -> Out<'_> {
    record(
        &CLIENT,
        vec![
            ("leasePeriod", Long(period)),
            ("config", hashmap(vec![("enableLease", Text("true"))])),
            ("sessionId", Text(session)),
        ],
    )
}

pub fn uuid(value: uuid::Uuid) -> Out<'static> {
    let (most, least) = value.as_u64_pair();
    record(
        &UUID,
        vec![
            ("leastSigBits", Long(least as i64)),
            ("mostSigBits", Long(most as i64)),
        ],
    )
}

/// Every class the client writes. `tools/xmage-release/drift.py` compares them with an XMage
/// release, since the server rejects a class whose serialization ID or fields changed.
const CLASSES: [&Class; 43] = [
    &REQUEST,
    &RESPONSE,
    &REMOTE,
    &INTERNAL,
    &RPC,
    &LOCATOR,
    &HOME,
    &CLIENT,
    &MAP,
    &LIST,
    &STRINGS,
    &OBJECTS,
    &UUID,
    &VERSION,
    &PREFERENCES,
    &USER_STEPS,
    &STEPS,
    &ENUM,
    &PLAYER_ACTION,
    &MANA_TYPE,
    &DRAFT_TIMING,
    &TOURNAMENT_OPTIONS,
    &LIMITED_OPTIONS,
    &DRAFT_OPTIONS,
    &PLAYER_TYPE,
    &ATTACK,
    &RANGE,
    &BUFFER_TIME,
    &TIME_LIMIT,
    &SKILL,
    &MULLIGAN,
    &BOOLEAN,
    &NUMBER,
    &INTEGER,
    &EMPTY_SET,
    &MATCH_OPTIONS,
    &DECK_LISTS,
    &DECK_CARD,
    &CUBE_DECK,
    &MAGE_OBJECT,
    &CARD_IMPL,
    &MOCK_CARD,
    &HASH_SET,
];

/// Classes the client writes with only the fields it needs, for cube decks; Java gives the
/// fields left out their default values. The drift check accepts new fields in these.
const PARTIAL: [&Class; 4] = [&CUBE_DECK, &MAGE_OBJECT, &CARD_IMPL, &MOCK_CARD];

/// The enum constants the client can send for an enum class.
fn sent_constants(class: &Class) -> Vec<&'static str> {
    fn codes<T>(table: &[(T, &'static str)]) -> Vec<&'static str> {
        table.iter().map(|(_, code)| *code).collect()
    }
    match class.name {
        name if name == PLAYER_TYPE.name => std::iter::once("HUMAN")
            .chain(
                [
                    ComputerKind::Mad,
                    ComputerKind::MonteCarlo,
                    ComputerKind::DraftBot,
                ]
                .map(ComputerKind::protocol_name),
            )
            .collect(),
        // Every action the client sends; a new `PlayerAction` belongs here too.
        name if name == PLAYER_ACTION.name => [
            PlayerAction::NextTurn,
            PlayerAction::EndStep,
            PlayerAction::NextMain,
            PlayerAction::OwnTurn,
            PlayerAction::StackResolved,
            PlayerAction::BeforeOwnTurn,
            PlayerAction::CancelSkip,
            PlayerAction::HoldPriority,
            PlayerAction::ReleasePriority,
            PlayerAction::Undo,
            PlayerAction::Rollback(0),
            PlayerAction::ApproveRollback,
            PlayerAction::DenyRollback,
            PlayerAction::Concede,
            PlayerAction::ViewDeck(uuid::Uuid::nil()),
            PlayerAction::ViewSideboard(uuid::Uuid::nil()),
            PlayerAction::NextTurnSkipStack,
            PlayerAction::RequestHand(uuid::Uuid::nil()),
            PlayerAction::AllowHand(uuid::Uuid::nil()),
            PlayerAction::RevokeHand,
            PlayerAction::HandRequests(true),
            PlayerAction::HandRequests(false),
            PlayerAction::AutoPayment(true),
            PlayerAction::AutoPayment(false),
            PlayerAction::AutoPaymentRestricted(true),
            PlayerAction::AutoPaymentRestricted(false),
            PlayerAction::FirstManaAbility(true),
            PlayerAction::FirstManaAbility(false),
            PlayerAction::ResetReplacementChoices,
            PlayerAction::ResetTriggerOrder,
            PlayerAction::ResetAutoAnswers,
            PlayerAction::TriggerFirst(uuid::Uuid::nil()),
            PlayerAction::TriggerLast(uuid::Uuid::nil()),
        ]
        .map(PlayerAction::name)
        .into_iter()
        .chain(TextAction::ALL.map(TextAction::name))
        .collect(),
        name if name == MANA_TYPE.name => ManaColor::ALL.map(ManaColor::name).to_vec(),
        name if name == DRAFT_TIMING.name => {
            DraftTiming::ALL.map(DraftTiming::protocol_name).to_vec()
        }
        name if name == ATTACK.name => Attack::ALL.map(Attack::protocol_name).to_vec(),
        name if name == RANGE.name => Range::ALL.map(Range::protocol_name).to_vec(),
        name if name == BUFFER_TIME.name => codes(&CLOCK_BUFFER),
        name if name == TIME_LIMIT.name => codes(&CLOCK_MINUTES),
        name if name == SKILL.name => codes(&SKILL_LEVELS),
        name if name == MULLIGAN.name => codes(&MULLIGANS),
        _ => Vec::new(),
    }
}

/// The classes and enum constants the client writes, one item per line, in the format
/// `tools/xmage-release/Schema.java` prints for an XMage release.
pub fn protocol_schema() -> String {
    let mut lines = Vec::new();
    for class in CLASSES {
        lines.push(format!(
            "class {} {:016x} {} {}",
            class.name,
            class.uid,
            class.flags,
            class.parent.map_or("-", |parent| parent.name)
        ));
        if PARTIAL.iter().any(|partial| partial.name == class.name) {
            lines.push("partial".to_owned());
        }
        lines.extend(
            class
                .fields
                .iter()
                .map(|(name, kind)| format!("field {name} {kind}")),
        );
        lines.extend(
            sent_constants(class)
                .into_iter()
                .map(|constant| format!("sends {constant}")),
        );
    }
    lines.join("\n") + "\n"
}

pub fn human_seat() -> Out<'static> {
    Out::Enum(&PLAYER_TYPE, "HUMAN")
}

pub fn empty_set() -> Out<'static> {
    record(&EMPTY_SET, Vec::new())
}

/// A `java.util.HashSet` of IDs, written as `HashSet.writeObject` does: capacity, load factor
/// and size, then the elements. An empty set is the shared empty set, as before.
pub fn uuid_set(ids: &[uuid::Uuid]) -> Out<'static> {
    if ids.is_empty() {
        return empty_set();
    }
    let size = ids.len() as u32;
    let mut header = Vec::new();
    header.extend(size.max(16).to_be_bytes());
    header.extend(0.75_f32.to_be_bytes());
    header.extend(size.to_be_bytes());
    let mut custom = vec![Out::Block(header)];
    custom.extend(ids.iter().map(|id| uuid(*id)));
    Out::Record(&HASH_SET, Vec::new(), custom)
}

/// A `java.util.HashSet` of text, as `uuid_set` writes IDs.
pub fn text_set(values: &[String]) -> Out<'_> {
    if values.is_empty() {
        return empty_set();
    }
    let size = values.len() as u32;
    let mut header = Vec::new();
    header.extend(size.max(16).to_be_bytes());
    header.extend(0.75_f32.to_be_bytes());
    header.extend(size.to_be_bytes());
    let mut custom = vec![Out::Block(header)];
    custom.extend(values.iter().map(|value| Text(value)));
    Out::Record(&HASH_SET, Vec::new(), custom)
}

/// Emblem cards as the stock client sends them: one `DeckCardInfo` of amount 1 for each copy,
/// in a list (`Deck.prepareCardsOnlyDeck`); none as the empty set `MatchOptions` starts with.
fn emblem_cards(entries: &[crate::deck::Entry]) -> Out<'_> {
    if entries.is_empty() {
        return empty_set();
    }
    let mut cards = Vec::new();
    for entry in entries {
        for _ in 0..entry.quantity {
            cards.push(record(
                &DECK_CARD,
                vec![
                    ("amount", Int(1)),
                    ("cardName", Text(&entry.name)),
                    ("cardNumber", Text(&entry.number)),
                    ("setCode", Text(&entry.set_code)),
                ],
            ));
        }
    }
    array_list(cards)
}

pub fn computer_seat(kind: ComputerKind) -> Out<'static> {
    Out::Enum(&PLAYER_TYPE, kind.protocol_name())
}

pub fn player_action(action: PlayerAction) -> Out<'static> {
    Out::Enum(&PLAYER_ACTION, action.name())
}

pub fn text_action(action: TextAction) -> Out<'static> {
    Out::Enum(&PLAYER_ACTION, action.name())
}

pub fn mana_type(color: ManaColor) -> Out<'static> {
    Out::Enum(&MANA_TYPE, color.name())
}

pub fn boolean(value: bool) -> Out<'static> {
    record(&BOOLEAN, vec![("value", Bool(value))])
}

pub fn integer(value: i32) -> Out<'static> {
    record(&INTEGER, vec![("value", Int(value))])
}

pub fn match_options(options: &MatchOptions) -> Out<'_> {
    match_options_record(options, true, false)
}

/// XMage's `MatchOptions`; `single_game` is a tournament's "play as single game".
fn match_options_record(options: &MatchOptions, use_seats: bool, single_game: bool) -> Out<'_> {
    let limited = options.deck_format.starts_with("Limited")
        || options.deck_format == "Variant Magic - Freeform Unlimited Commander";
    let rules = &options.rules;
    let clock = protocol_choice(&CLOCK_MINUTES, rules.clock_minutes, "MIN__25");
    let buffer = protocol_choice(&CLOCK_BUFFER, rules.buffer_seconds, "NONE");
    let skill = protocol_choice(&SKILL_LEVELS, rules.skill, "CASUAL");
    let mulligan = protocol_choice(&MULLIGANS, rules.mulligan, "GAME_DEFAULT");
    let count = if use_seats { options.seats } else { 0 };
    let mut seats = (0..count).map(|_| human_seat()).collect::<Vec<_>>();
    for (seat, computer) in seats.iter_mut().skip(1).zip(&options.computers) {
        *seat = computer_seat(computer.kind);
    }
    record(
        &MATCH_OPTIONS,
        vec![
            (
                "customStartHandSize",
                Int(rules.start_hand.unwrap_or_default()),
            ),
            (
                "customStartHandSizeEnabled",
                Bool(rules.start_hand.is_some()),
            ),
            ("customStartLife", Int(rules.start_life.unwrap_or_default())),
            ("customStartLifeEnabled", Bool(rules.start_life.is_some())),
            ("edhPowerLevel", Int(rules.commander_power)),
            ("freeMulligans", Int(rules.free_mulligans)),
            ("limited", Bool(limited)),
            ("minimumRating", Int(rules.minimum_rating)),
            ("multiPlayer", Bool(single_game)),
            ("planeChase", Bool(rules.planechase)),
            ("quitRatio", Int(rules.maximum_quit_ratio)),
            ("rated", Bool(rules.rated)),
            ("rollbackTurnsAllowed", Bool(options.rollbacks)),
            ("spectatorsAllowed", Bool(options.spectators)),
            ("winsNeeded", Int(options.wins)),
            (
                "attackOption",
                Out::Enum(&ATTACK, options.attack.protocol_name()),
            ),
            ("bannedUsers", text_set(&rules.banned)),
            ("deckType", Text(&options.deck_format)),
            ("gameType", Text(&options.game_mode)),
            ("globalEmblemCards", emblem_cards(&rules.emblem_cards[1])),
            ("matchBufferTime", Out::Enum(&BUFFER_TIME, buffer)),
            ("matchTimeLimit", Out::Enum(&TIME_LIMIT, clock)),
            ("mulliganType", Out::Enum(&MULLIGAN, mulligan)),
            ("name", Text(options.name.trim())),
            ("password", Text(&options.password)),
            ("perPlayerEmblemCards", emblem_cards(&rules.emblem_cards[0])),
            ("playerTypes", array_list(seats)),
            ("range", Out::Enum(&RANGE, options.range.protocol_name())),
            ("skillLevel", Out::Enum(&SKILL, skill)),
        ],
    )
}

fn cube_deck(deck: &Deck) -> Out<'_> {
    let section = deck.section(Zone::Main);
    let size = section.total() as u32;
    let mut header = Vec::new();
    header.extend(size.max(16).to_be_bytes());
    header.extend(0.75_f32.to_be_bytes());
    header.extend(size.to_be_bytes());
    let mut cards = vec![Out::Block(header)];
    for entry in &section.entries {
        for _ in 0..entry.quantity {
            cards.push(record(
                &MOCK_CARD,
                vec![
                    ("cardNumber", Text(&entry.number)),
                    ("expansionSetCode", Text(&entry.set_code)),
                    ("name", Text(&entry.name)),
                    ("objectId", uuid(uuid::Uuid::new_v4())),
                ],
            ));
        }
    }
    record(
        &CUBE_DECK,
        vec![
            ("cards", Out::Record(&HASH_SET, Vec::new(), cards)),
            ("name", Text(&deck.name)),
            ("sideboard", empty_set()),
        ],
    )
}

pub fn tournament_options(options: &TournamentOptions) -> Out<'_> {
    let mut limited = vec![
        (
            "constructionTime",
            Int(if options.mode.limited {
                options.construction_minutes * 60
            } else {
                0
            }),
        ),
        ("isJumpstart", Bool(options.mode.jumpstart)),
        (
            "isRandom",
            Bool(options.mode.pool == Some(crate::tournament::Pool::Random)),
        ),
        (
            "isReshuffled",
            Bool(options.mode.pool == Some(crate::tournament::Pool::Reshuffled)),
        ),
        (
            "isRichMan",
            Bool(options.mode.pool == Some(crate::tournament::Pool::RichMan)),
        ),
        ("numberBoosters", Int(0)),
        (
            "cubeFromDeck",
            if options.imports_cube() {
                options.cube_deck.as_ref().map_or(Null, cube_deck)
            } else {
                Null
            },
        ),
        ("draftCube", Null),
        (
            "draftCubeName",
            if options.mode.cube {
                Text(&options.cube)
            } else {
                Text("")
            },
        ),
        (
            "jumpstartPacks",
            if options.mode.imports_jumpstart() {
                options
                    .jumpstart_packs
                    .as_ref()
                    .map_or(Null, |packs| Text(&packs.text))
            } else {
                Null
            },
        ),
        (
            "sets",
            array_list(options.packs.iter().map(|pack| Text(pack)).collect()),
        ),
    ];
    let limited_class = if options.mode.draft {
        limited.push((
            "timing",
            Out::Enum(&DRAFT_TIMING, options.timing.protocol_name()),
        ));
        &DRAFT_OPTIONS
    } else {
        &LIMITED_OPTIONS
    };
    record(
        &TOURNAMENT_OPTIONS,
        vec![
            (
                "minimumRating",
                Int(options.match_rules.rules.minimum_rating),
            ),
            (
                "numberRounds",
                Int(if options.mode.elimination {
                    0
                } else {
                    options.rounds
                }),
            ),
            ("planeChase", Bool(options.match_rules.rules.planechase)),
            (
                "quitRatio",
                Int(options.match_rules.rules.maximum_quit_ratio),
            ),
            ("watchingAllowed", Bool(options.match_rules.spectators)),
            ("limitedOptions", record(limited_class, limited)),
            (
                "matchOptions",
                match_options_record(&options.match_rules, false, options.single_game),
            ),
            ("name", Text(options.name.trim())),
            ("password", Text(&options.password)),
            (
                "playerTypes",
                array_list(
                    std::iter::once(human_seat())
                        .chain(
                            options
                                .computers
                                .iter()
                                .map(|seat| computer_seat(seat.kind)),
                        )
                        .chain(std::iter::repeat_with(human_seat))
                        .take(options.seats as usize)
                        .collect(),
                ),
            ),
            ("tournamentType", Text(&options.mode.name)),
        ],
    )
}

fn protocol_choice<T: PartialEq>(
    choices: &[(T, &'static str)],
    value: T,
    default: &'static str,
) -> &'static str {
    choices
        .iter()
        .find(|(choice, _)| *choice == value)
        .map_or(default, |(_, code)| *code)
}

fn deck_section(section: &Section) -> Out<'_> {
    let mut entries = Vec::new();
    for entry in &section.entries {
        let mut remaining = entry.quantity;
        while remaining > 0 {
            let amount = remaining.min(99);
            entries.push(record(
                &DECK_CARD,
                vec![
                    ("amount", Int(i32::from(amount))),
                    ("cardName", Text(&entry.name)),
                    ("cardNumber", Text(&entry.number)),
                    ("setCode", Text(&entry.set_code)),
                ],
            ));
            remaining -= amount;
        }
    }
    array_list(entries)
}

pub fn deck_lists(deck: &Deck) -> Out<'_> {
    record(
        &DECK_LISTS,
        vec![
            ("author", Text(&deck.author)),
            ("cardLayout", Null),
            ("cards", deck_section(deck.section(Zone::Main))),
            ("name", Text(&deck.name)),
            ("sideboard", deck_section(deck.section(Zone::Sideboard))),
            ("sideboardLayout", Null),
        ],
    )
}

/// The client's `MageVersion`, from `client::VERSION`. XMage compares major, minor, release and
/// release info and ignores the build time.
pub fn version() -> Out<'static> {
    let (major, minor, release, info) = version_parts(crate::client::VERSION);
    record(
        &VERSION,
        vec![
            ("major", Int(major)),
            ("minor", Int(minor)),
            ("release", Int(release)),
            ("buildTime", Text("")),
            ("releaseInfo", Text(info)),
        ],
    )
}

/// Splits "1.4.63-V2" into its numbers and release info.
fn version_parts(version: &'static str) -> (i32, i32, i32, &'static str) {
    let (numbers, info) = version
        .split_once('-')
        .expect("VERSION reads MAJOR.MINOR.RELEASE-INFO");
    let numbers: Vec<i32> = numbers
        .split('.')
        .map(|part| part.parse().expect("VERSION numbers are integers"))
        .collect();
    let [major, minor, release] = numbers[..] else {
        panic!("VERSION has three numbers");
    };
    (major, minor, release, info)
}

pub fn guest_preferences(preferences: GamePreferences) -> Out<'static> {
    let turn = |values: [bool; 7]| {
        record(
            &STEPS,
            STOPS
                .into_iter()
                .zip(values)
                .map(|((_, field), enabled)| (field, Bool(enabled)))
                .collect(),
        )
    };
    let steps = record(
        &USER_STEPS,
        vec![
            ("stopOnAllEndPhases", Bool(preferences.all_end_steps)),
            ("stopOnAllMainPhases", Bool(preferences.all_main_steps)),
            ("stopOnDeclareAttackers", Bool(preferences.stop_attackers)),
            (
                "stopOnDeclareBlockersWithAnyPermanents",
                Bool(preferences.stop_blockers),
            ),
            (
                "stopOnDeclareBlockersWithZeroPermanents",
                Bool(preferences.stop_no_blockers),
            ),
            ("stopOnStackNewObjects", Bool(preferences.stop_new_stack)),
            ("opponentTurn", turn(preferences.opponent_turn)),
            ("yourTurn", turn(preferences.own_turn)),
        ],
    );
    record(
        &PREFERENCES,
        vec![
            (
                "allowRequestShowHandCards",
                Bool(preferences.allow_hand_requests),
            ),
            ("askMoveToGraveOrder", Bool(preferences.graveyard_order)),
            ("autoOrderTrigger", Bool(preferences.auto_order_triggers)),
            (
                "autoTargetLevel",
                Int(i32::from(preferences.auto_target_level.min(2))),
            ),
            ("avatarId", Int(i32::from(preferences.avatar))),
            ("confirmEmptyManaPool", Bool(preferences.confirm_mana_loss)),
            ("constructedRating", Int(0)),
            ("generalRating", Int(0)),
            ("groupId", Int(2)),
            ("limitedRating", Int(0)),
            ("manaPoolAutomatic", Bool(preferences.automatic_mana)),
            (
                "manaPoolAutomaticRestricted",
                Bool(preferences.restricted_mana),
            ),
            ("matchQuitRatio", Int(0)),
            (
                "passPriorityActivation",
                Bool(preferences.pass_after_activation),
            ),
            ("passPriorityCast", Bool(preferences.pass_after_cast)),
            ("tourneyQuitRatio", Int(0)),
            ("useFirstManaAbility", Bool(preferences.first_mana_ability)),
            (
                "useSameSettingsForReplacementEffects",
                Bool(preferences.remember_replacements),
            ),
            ("flagName", Text(preferences.flag.code())),
            ("matchHistory", Text("")),
            ("requestedHandPlayersList", hashmap(Vec::new())),
            ("tourneyHistory", Text("")),
            ("userIdStr", Text("")),
            ("userSkipPrioritySteps", steps),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{Reader, STREAM_HEADER, Value};

    #[test]
    fn java_array_list_decodes_only_its_elements() {
        for expected in [&[][..], &["one", "two"][..]] {
            let mut bytes = STREAM_HEADER.to_vec();
            array_list(expected.iter().copied().map(Text).collect())
                .write(&mut bytes)
                .unwrap();
            let mut reader = Reader::new(bytes.as_slice()).unwrap();
            let list = reader.read_object().unwrap();
            let items = list
                .list_items()
                .unwrap()
                .map(Value::text)
                .collect::<Result<Vec<_>>>()
                .unwrap();
            assert_eq!(items, expected);
        }
    }
    #[test]
    fn hidden_picks_are_a_hash_set_of_ids() {
        let ids = [uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2)];
        let mut bytes = STREAM_HEADER.to_vec();
        uuid_set(&ids).write(&mut bytes).unwrap();
        let mut reader = Reader::new(bytes.as_slice()).unwrap();
        let set = reader.read_object().unwrap();
        assert_eq!(set.class_name(), "java.util.HashSet");
        let Value::Object { custom, .. } = &*set else {
            panic!("expected an object");
        };
        let read: Vec<uuid::Uuid> = custom
            .iter()
            .filter(|value| !matches!(value.as_ref(), Value::Block(_)))
            .map(|value| crate::wire::read_uuid(value).unwrap())
            .collect();
        assert_eq!(read, ids);
        let mut empty = STREAM_HEADER.to_vec();
        uuid_set(&[]).write(&mut empty).unwrap();
        let empty = Reader::new(empty.as_slice())
            .unwrap()
            .read_object()
            .unwrap();
        assert_eq!(empty.class_name(), "java.util.Collections$EmptySet");
    }

    #[test]
    fn match_request_keeps_seat_count_and_both_deck_sections() -> Result<()> {
        use crate::lobby::{Attack, ComputerKind, ComputerSeat, MatchRules, Range};

        let mut options = MatchOptions {
            name: "Rust local fixture".into(),
            game_mode: "Free For All".into(),
            deck_format: "Constructed - Freeform".into(),
            seats: 4,
            password: "fixture".into(),
            attack: Attack::Multiple,
            range: Range::Two,
            wins: 2,
            spectators: false,
            rollbacks: true,
            rules: MatchRules {
                clock_minutes: 5,
                buffer_seconds: 3,
                start_life: Some(35),
                banned: vec!["eve".into(), "mallory".into()],
                emblem_cards: [
                    vec![crate::deck::Entry {
                        set_code: "M21".into(),
                        number: "263".into(),
                        name: "Island".into(),
                        quantity: 2,
                    }],
                    Vec::new(),
                ],
                ..MatchRules::default()
            },
            computers: Vec::new(),
        };
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("fixture.dck");
        std::fs::write(
            &file,
            "NAME:Basics\n60 [M21:263] Island\nSB: 2 [M21:59] Opt\n",
        )?;
        let deck = Deck::read_dck(&file)?;
        options.computers.push(ComputerSeat {
            kind: ComputerKind::Mad,
            skill: 1,
            deck: deck.clone(),
        });
        let mut stream = STREAM_HEADER.to_vec();
        match_options(&options).write(&mut stream)?;
        deck_lists(&deck).write(&mut stream)?;

        let mut reader = Reader::new(stream.as_slice())?;
        let options = reader.read_object()?;
        assert_eq!(options.field("gameType")?.text()?, "Free For All");
        assert_eq!(options.field("range")?.text()?, "TWO");
        assert_eq!(options.field("matchTimeLimit")?.text()?, "MIN___5");
        assert_eq!(options.field("matchBufferTime")?.text()?, "SEC__03");
        assert_eq!(options.field("customStartLife")?.integer()?, 35);
        let seats = options
            .field("playerTypes")?
            .list_items()?
            .map(Value::text)
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(seats, ["HUMAN", "COMPUTER_MAD", "HUMAN", "HUMAN"]);
        let banned = options.field("bannedUsers")?;
        assert_eq!(banned.class_name(), "java.util.HashSet");
        let Value::Object { custom, .. } = banned else {
            panic!("expected a set");
        };
        let names: Vec<&str> = custom
            .iter()
            .filter_map(|value| value.text().ok())
            .collect();
        assert_eq!(names, ["eve", "mallory"], "the ignored players");
        let emblems = options
            .field("perPlayerEmblemCards")?
            .list_items()?
            .map(|card| {
                Ok((
                    card.field("cardName")?.text()?,
                    card.field("amount")?.integer()?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(emblems, [("Island", 1), ("Island", 1)], "one entry a copy");
        assert_eq!(
            options.field("globalEmblemCards")?.class_name(),
            "java.util.Collections$EmptySet"
        );

        let deck = reader.read_object()?;
        for (field, copies, number) in [("cards", 60, "263"), ("sideboard", 2, "59")] {
            let mut cards = deck.field(field)?.list_items()?;
            let card = cards.next().context("missing wire deck entry")?;
            assert_eq!(card.field("amount")?.integer()?, copies);
            assert_eq!(card.field("setCode")?.text()?, "M21");
            assert_eq!(card.field("cardNumber")?.text()?, number);
            assert!(cards.next().is_none());
        }
        Ok(())
    }

    class!(
        CALLBACK_METHOD,
        "mage.interfaces.callback.ClientCallbackMethod",
        0,
        Some(&ENUM),
        18,
        {}
    );
    class!(TEST_CALLBACK, "mage.interfaces.callback.ClientCallback", 1, None, 2, {
        "messageId": "I", "data": "Ljava/lang/Object;",
        "method": "Lmage/interfaces/callback/ClientCallbackMethod;", "objectId": "Ljava/util/UUID;",
    });
    class!(DATE, "java.util.Date", 0x686a81014b597419, None, 3, {});
    class!(TEST_PLAYER, "mage.view.PlayerView", 1, None, 2, {
        "controlled": "Z", "hasLeft": "Z", "life": "I", "wins": "I", "name": "Ljava/lang/String;",
    });
    class!(TEST_SEAT, "mage.view.PlayerView", 1, None, 2, {
        "handCount": "I", "hasLeft": "Z", "initiative": "Z", "isHuman": "Z", "libraryCount": "I",
        "life": "I", "monarch": "Z", "wins": "I", "winsNeeded": "I",
        "battlefield": "Ljava/util/Map;", "commandList": "Ljava/util/List;",
        "counters": "Ljava/util/List;", "designationNames": "Ljava/util/List;",
        "exile": "Lmage/view/CardsView;", "graveyard": "Lmage/view/CardsView;",
        "manaPool": "Lmage/view/ManaPoolView;", "name": "Ljava/lang/String;",
        "playerId": "Ljava/util/UUID;", "sideboard": "Lmage/view/CardsView;",
    });
    class!(TEST_COUNTER, "mage.view.CounterView", 1, None, 2, {
        "count": "I", "name": "Ljava/lang/String;",
    });
    class!(TEST_GAME_END, "mage.view.GameEndView", 1, None, 2, {
        "won": "Z", "wins": "I", "winsNeeded": "I", "additionalInfo": "Ljava/lang/String;",
        "endTime": "Ljava/util/Date;", "gameInfo": "Ljava/lang/String;",
        "matchInfo": "Ljava/lang/String;", "matchView": "Lmage/view/MatchView;",
        "players": "Ljava/util/List;", "startTime": "Ljava/util/Date;",
    });
    class!(TEST_MATCH_VIEW, "mage.view.MatchView", 1, None, 2, {
        "result": "Ljava/lang/String;", "startTime": "Ljava/util/Date;",
    });
    class!(TEST_USER_REQUEST, "mage.view.UserRequestMessage", 1, None, 2, {
        "button1Action": "Lmage/constants/PlayerAction;", "button1Text": "Ljava/lang/String;",
        "button2Action": "Lmage/constants/PlayerAction;", "button2Text": "Ljava/lang/String;",
        "gameId": "Ljava/util/UUID;", "message": "Ljava/lang/String;",
        "relatedUserId": "Ljava/util/UUID;", "relatedUserName": "Ljava/lang/String;",
        "title": "Ljava/lang/String;",
    });
    class!(TEST_TABLE_MESSAGE, "mage.view.TableClientMessage", 1, None, 2, {
        "gameId": "Ljava/util/UUID;", "playerId": "Ljava/util/UUID;",
    });

    fn decode_test_callback(
        method: &'static str,
        object: uuid::Uuid,
        data: Out<'_>,
    ) -> Result<crate::wire::Callback> {
        let callback = record(
            &TEST_CALLBACK,
            vec![
                ("messageId", Int(7)),
                ("data", data),
                ("method", Out::Enum(&CALLBACK_METHOD, method)),
                ("objectId", uuid(object)),
            ],
        );
        let mut bytes = STREAM_HEADER.to_vec();
        callback.write(&mut bytes)?;
        let value = Reader::new(bytes.as_slice())?.read_object()?;
        crate::wire::decode_callback(&value)?.context("callback was ignored")
    }

    #[test]
    fn a_message_may_hold_every_card_name() -> Result<()> {
        // "Choose a card name" sends XMage's whole list of names in one message.
        let names: Vec<String> = (0..40_000).map(|index| format!("Card {index}")).collect();
        let list = array_list(names.iter().map(|name| Text(name)).collect());
        let mut bytes = STREAM_HEADER.to_vec();
        list.write(&mut bytes)?;
        let value = Reader::new(bytes.as_slice())?.read_object()?;
        let items: Vec<_> = value
            .list_items()?
            .map(|item| item.text())
            .collect::<Result<_>>()?;
        assert_eq!(items.len(), 40_000);
        assert_eq!(items[39_999], "Card 39999");
        Ok(())
    }

    #[test]
    fn the_schema_export_lists_every_class_the_client_writes() {
        // Classes defined outside this test module, which all go on the wire.
        let source = include_str!("jwrite.rs");
        let outside_tests = &source[..source.find("#[cfg(test)]").expect("tests exist")];
        let defined = outside_tests.matches("\nclass!(").count();
        assert_eq!(defined, CLASSES.len());
        let schema = protocol_schema();
        assert_eq!(schema.matches("\nclass ").count() + 1, CLASSES.len());
        assert!(schema.contains("class mage.game.match.MatchOptions a52b0ce5e5f1cc4a 2 -\n"));
        assert!(schema.contains("sends PASS_PRIORITY_UNTIL_NEXT_TURN\n"));
        assert!(schema.contains("sends MIN__25\n"));
    }

    #[test]
    fn the_handshake_version_comes_from_the_client_version() {
        assert_eq!(version_parts("1.4.63-V2"), (1, 4, 63, "V2"));
        assert_eq!(
            version_parts(crate::client::VERSION).3,
            crate::client::VERSION
                .rsplit('-')
                .next()
                .unwrap_or_default()
        );
    }

    #[test]
    fn the_watched_xmage_release_is_the_one_the_client_speaks() {
        let known = include_str!("../tools/xmage-release/known.json");
        let tag = format!(
            "\"tag\": \"xmage_{}\"",
            crate::client::VERSION.replace('-', "")
        );
        assert!(known.contains(&tag), "{known} lacks {tag}");
    }

    #[test]
    fn a_request_to_see_your_hand_offers_accept_and_reject() -> Result<()> {
        use crate::wire::Callback;

        let game = uuid::Uuid::from_u64_pair(7, 8);
        let watcher = uuid::Uuid::from_u64_pair(9, 10);
        let request = record(
            &TEST_USER_REQUEST,
            vec![
                (
                    "button1Action",
                    Out::Enum(&PLAYER_ACTION, "ADD_PERMISSION_TO_SEE_HAND_CARDS"),
                ),
                ("button1Text", Text("Accept")),
                ("button2Action", Out::Null),
                ("button2Text", Text("Reject")),
                ("gameId", uuid(game)),
                (
                    "message",
                    Text("Allow user <b>Ann</b> to see your hand cards?"),
                ),
                ("relatedUserId", uuid(watcher)),
                ("relatedUserName", Text("Ann")),
                ("title", Text("User request")),
            ],
        );
        let Callback::Request(request) =
            decode_test_callback("USER_REQUEST_DIALOG", game, request)?
        else {
            anyhow::bail!("expected a user request");
        };
        assert_eq!(
            (request.title.as_str(), request.requester.as_str()),
            ("User request", "Ann")
        );
        assert_eq!(
            request.buttons,
            vec![
                ("Accept".to_owned(), Some(PlayerAction::AllowHand(watcher))),
                ("Reject".to_owned(), None),
            ]
        );
        Ok(())
    }

    #[test]
    fn player_views_carry_counters_designations_and_match_wins() -> Result<()> {
        let counter = |name, count| {
            record(
                &TEST_COUNTER,
                vec![("count", Int(count)), ("name", Text(name))],
            )
        };
        let seat = record(
            &TEST_SEAT,
            vec![
                ("handCount", Int(5)),
                ("hasLeft", Bool(false)),
                ("initiative", Bool(true)),
                ("isHuman", Bool(true)),
                ("libraryCount", Int(40)),
                ("life", Int(17)),
                ("monarch", Bool(true)),
                ("wins", Int(1)),
                ("winsNeeded", Int(2)),
                ("battlefield", Out::Null),
                ("commandList", array_list(Vec::new())),
                (
                    "counters",
                    array_list(vec![counter("poison", 3), counter("energy", 2)]),
                ),
                (
                    "designationNames",
                    array_list(vec![Text("City's Blessing")]),
                ),
                ("exile", Out::Null),
                ("graveyard", Out::Null),
                ("manaPool", Out::Null),
                ("name", Text("Host")),
                ("playerId", uuid(uuid::Uuid::from_u64_pair(5, 6))),
                ("sideboard", Out::Null),
            ],
        );
        let mut bytes = STREAM_HEADER.to_vec();
        seat.write(&mut bytes)?;
        let value = Reader::new(bytes.as_slice())?.read_object()?;
        let seat = crate::game::GamePlayer::decode(&value)?;
        assert_eq!(
            seat.counters,
            vec![("poison".to_owned(), 3), ("energy".to_owned(), 2)]
        );
        assert_eq!(seat.designations, vec!["City's Blessing".to_owned()]);
        assert!(seat.monarch && seat.initiative && !seat.left && seat.human);
        assert_eq!(
            (seat.wins, seat.wins_needed, seat.life, seat.hand_count),
            (1, 2, 17, 5)
        );
        Ok(())
    }

    #[test]
    fn end_game_info_decodes_the_result_summary_and_game_length() -> Result<()> {
        use crate::wire::Callback;

        let game = uuid::Uuid::from_u64_pair(3, 4);
        let date = |millis: i64| {
            Out::Record(
                &DATE,
                Vec::new(),
                vec![Out::Block(millis.to_be_bytes().to_vec())],
            )
        };
        let player = |name, life, wins, left, local| {
            record(
                &TEST_PLAYER,
                vec![
                    ("controlled", Bool(local)),
                    ("hasLeft", Bool(left)),
                    ("life", Int(life)),
                    ("wins", Int(wins)),
                    ("name", Text(name)),
                ],
            )
        };
        let summary = record(
            &TEST_GAME_END,
            vec![
                ("won", Bool(true)),
                ("wins", Int(1)),
                ("winsNeeded", Int(2)),
                ("additionalInfo", Text("Opponent has quit the match. ")),
                ("endTime", date(1_700_000_754_000)),
                ("gameInfo", Text("You won the game on turn 7.")),
                ("matchInfo", Text("You need one more win to win the match.")),
                (
                    "matchView",
                    record(
                        &TEST_MATCH_VIEW,
                        vec![
                            ("result", Text("Host: 1 - Guest: 0")),
                            ("startTime", date(1_699_999_000_000)),
                        ],
                    ),
                ),
                (
                    "players",
                    array_list(vec![
                        player("Host", 14, 1, false, true),
                        player("Guest", 0, 0, true, false),
                    ]),
                ),
                ("startTime", date(1_700_000_000_000)),
            ],
        );
        let Callback::GameResult(result) = decode_test_callback("END_GAME_INFO", game, summary)?
        else {
            anyhow::bail!("END_GAME_INFO did not decode to a game result");
        };
        assert_eq!(result.game, game);
        assert!(result.won);
        assert_eq!(result.game_info, "You won the game on turn 7.");
        assert_eq!(result.additional_info, "Opponent has quit the match.");
        assert_eq!((result.wins, result.wins_needed), (1, 2));
        assert_eq!(result.duration, Some(std::time::Duration::from_secs(754)));
        assert_eq!(
            result.game_times,
            Some((1_700_000_000_000, 1_700_000_754_000))
        );
        assert_eq!(result.score, "Host: 1 - Guest: 0");
        assert_eq!(
            result.match_times.map(|times| times.0),
            Some(1_699_999_000_000)
        );
        let players: Vec<_> = result
            .players
            .iter()
            .map(|player| {
                (
                    player.name.as_str(),
                    player.life,
                    player.wins,
                    player.left,
                    player.local,
                )
            })
            .collect();
        assert_eq!(
            players,
            [("Host", 14, 1, false, true), ("Guest", 0, 0, true, false)]
        );
        Ok(())
    }

    #[test]
    fn game_error_and_sideboard_view_callbacks_keep_their_identifiers() -> Result<()> {
        use crate::wire::Callback;

        let game = uuid::Uuid::from_u64_pair(5, 6);
        let table = uuid::Uuid::from_u64_pair(7, 8);
        let player = uuid::Uuid::from_u64_pair(9, 10);
        let error = decode_test_callback("GAME_ERROR", game, Text("Server error\n```trace```"))?;
        assert!(matches!(
            error,
            Callback::GameError { game: id, ref message } if id == game && message == "Server error\n```trace```"
        ));
        let message = record(
            &TEST_TABLE_MESSAGE,
            vec![("gameId", uuid(game)), ("playerId", uuid(player))],
        );
        let view = decode_test_callback("VIEW_SIDEBOARD", table, message)?;
        assert!(matches!(
            view,
            Callback::SideboardView { table: t, game: g, player: p } if (t, g, p) == (table, game, player)
        ));
        Ok(())
    }
}
