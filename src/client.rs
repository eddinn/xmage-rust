use std::collections::VecDeque;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use uuid::Uuid;

use crate::deck::{Deck, Zone};
use crate::game::{Answer, GamePreferences, PlayerAction, TextAction};
use crate::java::{Object, Value};
use crate::jwrite::{self, CallbackLocator, Out};
use crate::lobby::{FinishedMatch, LobbySnapshot, MatchOptions, RoomRoster, Table, WaitingTable};
use crate::tournament::{DraftPick, TournamentOptions, TournamentView};
use crate::wire::{self, Callback, CallbackListener, ChatEvent, JoinedTable, Wire};

const STRING: &str = "java.lang.String";
const UUID: &str = "java.util.UUID";
const JOIN_CALLBACK_TIMEOUT: Duration = Duration::from_secs(8);
const REJECTION_NOTICE_TIMEOUT: Duration = Duration::from_millis(700);
const MAGE_SERVER: &str = "MAGE.INTERFACES.MAGESERVER";
const CALLBACK: &str = "CALLBACK";
const INVOCATION_RESPONSE: &str = "org.jboss.remoting.InvocationResponse";
pub const VERSION: &str = "1.4.63-V2";

pub enum Listen {
    UntilDisconnected,
    For(Duration),
    FirstMessage(Duration),
}

pub enum AccountAction {
    Register {
        username: String,
        email: String,
    },
    SendResetCode {
        email: String,
    },
    ResetPassword {
        email: String,
        code: String,
        password: String,
    },
}

pub struct Client {
    rpc: Remote,
    callback: CallbackListener,
    locator: CallbackLocator,
    server_state: Object,
    room: Uuid,
    renew_interval: Duration,
    renew_at: Instant,
    ping_at: Instant,
    chat_id: Option<Uuid>,
    deferred: VecDeque<Callback>,
}

struct Remote {
    wire: Wire,
    rpc_id: String,
    session_id: String,
    invoker_id: String,
    lease_id: String,
    listener_id: String,
    lease_period: i64,
    /// The last pings' round trips, newest last, as stock keeps them for its ping info.
    pings: VecDeque<Duration>,
}

/// XMage answered the RPC with an exception. The transport is still usable.
#[derive(Debug)]
struct ServerRejection(String);

impl std::fmt::Display for ServerRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ServerRejection {}

fn response_result(response: &Value) -> Result<Object> {
    ensure!(
        response.class_name() == INVOCATION_RESPONSE,
        "expected a JBoss invocation response"
    );
    let result = response.object_field("result")?;
    if response.field("isException")?.integer()? != 0 {
        let message = result
            .field("detailMessage")
            .and_then(Value::text)
            .unwrap_or("");
        bail!(ServerRejection(format!(
            "XMage rejected the request ({}): {}",
            result.class_name(),
            message.escape_debug()
        )));
    }
    Ok(result.clone())
}

fn succeeded(result: &Value) -> Result<bool> {
    ensure!(
        result.class_name() == "java.lang.Boolean",
        "expected a boolean XMage response"
    );
    Ok(result.field("value")?.integer()? != 0)
}

/// Refusals affect this watch alone. Retry the connection on lost transport.
fn watch_response(response: Result<Object>) -> Result<bool> {
    match response {
        Ok(value) => succeeded(&value),
        Err(error) if error.is::<ServerRejection>() => Ok(false),
        Err(error) => Err(error),
    }
}

impl Remote {
    fn new(wire: Wire) -> Self {
        let id = || Uuid::new_v4().to_string();
        Self {
            wire,
            rpc_id: id(),
            session_id: id(),
            invoker_id: id(),
            lease_id: id(),
            listener_id: id(),
            lease_period: 0,
            pings: VecDeque::new(),
        }
    }

    fn begin_lease(&mut self) -> Result<()> {
        let timestamp = timestamp()?;
        let reply = self.wire.request(jwrite::request(
            Out::Text("$PING$"),
            Out::Null,
            jwrite::hashmap(vec![
                ("timeStamp", Out::Text(&timestamp)),
                ("leasePingerId", Out::Text(&self.lease_id)),
                ("timeout", Out::Text("8000")),
            ]),
            jwrite::hashmap(Vec::new()),
            Some(&self.invoker_id),
            None,
        ))?;
        let lease = response_result(&reply)?;
        ensure!(
            succeeded(response_result(&lease)?.as_ref())?,
            "XMage server refused the remoting lease"
        );
        let period = lease
            .field("payload")?
            .map_value("clientLeasePeriod")?
            .field("value")?
            .integer()?;
        ensure!(
            period >= 100,
            "invalid XMage remoting lease period {period}"
        );
        self.lease_period = period;
        self.renew_lease()
    }

    fn renew_lease(&mut self) -> Result<()> {
        let timestamp = timestamp()?;
        let holders = jwrite::hashmap(vec![(
            &self.session_id,
            jwrite::client_holder(&self.session_id, self.lease_period),
        )]);
        let reply = self.wire.request(jwrite::request(
            Out::Text("$PING$"),
            Out::Null,
            jwrite::hashmap(vec![
                ("ClientHolderKey", holders),
                ("leasePingerId", Out::Text(&self.lease_id)),
                ("timeStamp", Out::Text(&timestamp)),
            ]),
            Out::Null,
            Some(&self.invoker_id),
            None,
        ))?;
        let lease = response_result(&reply)?;
        ensure!(
            succeeded(response_result(&lease)?.as_ref())?,
            "XMage server rejected the lease renewal"
        );
        Ok(())
    }

    fn end_lease(&mut self) -> Result<()> {
        let reply = self.wire.request(jwrite::request(
            Out::Text("$DISCONNECT$"),
            Out::Null,
            Out::Null,
            Out::Null,
            Some(&self.invoker_id),
            None,
        ))?;
        response_result(&reply)?;
        Ok(())
    }

    fn secondary_port(&mut self) -> Result<u16> {
        let reply = self.wire.request(jwrite::request(
            jwrite::internal("getSecondaryInvokerLocator"),
            Out::Null,
            Out::Null,
            Out::Null,
            None,
            None,
        ))?;
        let locator = response_result(&reply)?;
        ensure!(
            locator.class_name() == "org.jboss.remoting.InvokerLocator",
            "expected the Bisocket secondary locator"
        );
        let port = u16::try_from(locator.field("port")?.integer()?)
            .context("invalid Bisocket secondary port")?;
        ensure!(port != 0, "empty Bisocket secondary port");
        Ok(port)
    }

    fn listener_command(&mut self, command: &str, locator: &CallbackLocator) -> Result<()> {
        let port = locator.port.to_string();
        let reply = self.wire.request(jwrite::request(
            jwrite::internal(command),
            locator.object(&port),
            locator.metadata(&port, Some(&self.listener_id)),
            Out::Null,
            Some(&self.session_id),
            Some(CALLBACK),
        ))?;
        response_result(&reply)?;
        Ok(())
    }

    fn initialize_callback_session(&mut self) -> Result<()> {
        let reply = self.wire.request(jwrite::request(
            Out::Null,
            Out::Null,
            Out::Null,
            Out::Null,
            Some(&self.session_id),
            Some(CALLBACK),
        ))?;
        response_result(&reply)?;
        Ok(())
    }

    fn call(&mut self, method: &str, args: Vec<(&str, Out<'_>)>) -> Result<Object> {
        let reply = self
            .wire
            .request(jwrite::request(
                jwrite::call(method, args),
                Out::Null,
                Out::Null,
                Out::Null,
                Some(&self.rpc_id),
                Some(MAGE_SERVER),
            ))
            .with_context(|| format!("XMage call {method}"))?;
        response_result(&reply).with_context(|| format!("XMage call {method}"))
    }

    fn sign_in(
        &mut self,
        username: &str,
        password: &str,
        restore: &str,
        callback: &CallbackListener,
        preferences: GamePreferences,
    ) -> Result<Object> {
        let session_id = self.session_id.clone();
        let identity = format!("xmage-rust:{}", Uuid::new_v4());
        let login = self.call(
            "connectUser",
            vec![
                (STRING, Out::Text(username)),
                (STRING, Out::Text(password)),
                (STRING, Out::Text(&session_id)),
                (STRING, Out::Text(restore)),
                ("mage.utils.MageVersion", jwrite::version()),
                (STRING, Out::Text(&identity)),
            ],
        )?;
        check_acceptance(&login, callback, "XMage declined sign-in")?;
        let state = self.server_state()?;

        let updated = self.call(
            "connectSetUserData",
            vec![
                (STRING, Out::Text(&session_id)),
                (
                    "mage.players.net.UserData",
                    jwrite::guest_preferences(preferences),
                ),
                (STRING, Out::Text(VERSION)),
                (STRING, Out::Text(&identity)),
            ],
        )?;
        ensure!(
            succeeded(&updated)?,
            "XMage declined the session preferences"
        );
        Ok(state)
    }

    fn server_state(&mut self) -> Result<Object> {
        let state = self.call("getServerState", Vec::new())?;
        let version = state.field("version")?;
        let actual = format!(
            "{}.{}.{}-{}",
            version.field("major")?.integer()?,
            version.field("minor")?.integer()?,
            version.field("release")?.integer()?,
            version.field("releaseInfo")?.text()?,
        );
        ensure!(
            actual == VERSION,
            "XMage server reported {actual}. This client supports {VERSION}"
        );
        Ok(state)
    }

    fn main_room(&mut self) -> Result<Uuid> {
        let room = self.call("serverGetMainRoomId", Vec::new())?;
        wire::read_uuid(&room)
    }

    fn join_chat(&mut self, lookup: &str, guest: &str, scope: Uuid) -> Result<Option<Uuid>> {
        let chat = self.call(lookup, vec![(UUID, jwrite::uuid(scope))])?;
        if matches!(chat.as_ref(), Value::Null) {
            return Ok(None);
        }
        let chat = wire::read_uuid(&chat)?;
        let session_id = self.session_id.clone();
        self.call(
            "chatJoin",
            vec![
                (UUID, jwrite::uuid(chat)),
                (STRING, Out::Text(&session_id)),
                (STRING, Out::Text(guest)),
            ],
        )?;
        Ok(Some(chat))
    }

    /// Stock's ping: it carries the last ping's time and the average of the last ten, which
    /// XMage shows other players in its players list ("28ms (avg: 30ms)"), as the stock client
    /// sends them (`SessionImpl.ping`). Until 2026-12-12 it was sent empty, and others saw no
    /// ping for a player of this client.
    fn ping_xmage(&mut self) -> Result<()> {
        let session_id = self.session_id.clone();
        let info = ping_info(&self.pings);
        let started = Instant::now();
        let active = self.call(
            "ping",
            vec![(STRING, Out::Text(&session_id)), (STRING, Out::Text(&info))],
        )?;
        self.pings.push_back(started.elapsed());
        while self.pings.len() > PING_CYCLES {
            self.pings.pop_front();
        }
        ensure!(succeeded(&active)?, "XMage ended the session");
        Ok(())
    }
}

/// How many pings stock averages (`SessionImpl.PING_CYCLES`).
const PING_CYCLES: usize = 10;

/// Stock's ping info from the pings so far, newest last: "28ms (avg: 30ms)", "<1ms" for one
/// under a millisecond; empty before the first.
fn ping_info(pings: &VecDeque<Duration>) -> String {
    let Some(last) = pings.back() else {
        return String::new();
    };
    let shown = |time: Duration| match time.as_millis() {
        0 => "<1ms".to_owned(),
        ms => format!("{ms}ms"),
    };
    let sum: Duration = pings.iter().sum();
    let average = sum / u32::try_from(pings.len()).unwrap_or(u32::MAX);
    format!("{} (avg: {})", shown(*last), shown(average))
}

impl Client {
    pub fn connect(server: &str, guest: &str) -> Result<Self> {
        Self::connect_as(server, guest, "", "", GamePreferences::default())
    }

    pub fn connect_as(
        server: &str,
        username: &str,
        password: &str,
        restore: &str,
        preferences: GamePreferences,
    ) -> Result<Self> {
        validate_login_name(username)?;
        let (mut rpc, callback, locator) = connect_transport(server)?;
        let connected = rpc
            .sign_in(username, password, restore, &callback, preferences)
            .and_then(|state| rpc.main_room().map(|room| (state, room)));
        let (server_state, room) = match connected {
            Ok(connected) => connected,
            Err(error) => {
                let _ = rpc.listener_command("removeListener", &locator);
                let _ = rpc.end_lease();
                return Err(error);
            }
        };
        let renew_interval = Duration::from_millis((rpc.lease_period / 2).clamp(50, 2500) as u64);
        let now = Instant::now();
        Ok(Self {
            rpc,
            callback,
            locator,
            server_state,
            room,
            renew_interval,
            renew_at: now + renew_interval,
            ping_at: now + Duration::from_secs(4),
            chat_id: None,
            deferred: VecDeque::new(),
        })
    }

    pub fn restore_id(&self) -> &str {
        &self.rpc.session_id
    }

    fn table_list(&mut self) -> Result<Object> {
        self.rpc
            .call("roomGetAllTables", vec![(UUID, jwrite::uuid(self.room))])
    }

    pub fn lobby_snapshot(&mut self) -> Result<LobbySnapshot> {
        let tables = self.table_list()?;
        LobbySnapshot::decode(&self.server_state, &tables)
    }

    pub fn refresh_lobby(&mut self, snapshot: &mut LobbySnapshot) -> Result<()> {
        snapshot.update_tables(self.table_list()?.as_ref())
    }

    pub fn lobby_roster(&mut self) -> Result<RoomRoster> {
        let value = self
            .rpc
            .call("roomGetUsers", vec![(UUID, jwrite::uuid(self.room))])?;
        RoomRoster::decode(&value)
    }

    pub fn match_history(&mut self) -> Result<Vec<FinishedMatch>> {
        let value = self.rpc.call(
            "roomGetFinishedMatches",
            vec![(UUID, jwrite::uuid(self.room))],
        )?;
        FinishedMatch::decode(&value)
    }

    pub fn send_lobby_chat(&mut self, guest: &str, message: &str) -> Result<()> {
        let chat = self.chat_id.context("lobby chat is unavailable")?;
        self.send_chat(chat, guest, message)
    }

    pub fn waiting_table(&mut self, table: Uuid) -> Result<Option<WaitingTable>> {
        let result = self.rpc.call(
            "roomGetTableById",
            vec![(UUID, jwrite::uuid(self.room)), (UUID, jwrite::uuid(table))],
        )?;
        WaitingTable::decode(result)
    }

    pub fn is_table_owner(&mut self, table: Uuid) -> Result<bool> {
        let session = self.rpc.session_id.clone();
        let result = self.rpc.call(
            "tableIsOwner",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
            ],
        )?;
        succeeded(&result)
    }

    pub fn swap_seats(&mut self, table: Uuid, first: i32, second: i32) -> Result<()> {
        ensure!(
            self.is_table_owner(table)?,
            "only the table host can reorder seats"
        );
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "tableSwapSeats",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
                ("int", jwrite::integer(first)),
                ("int", jwrite::integer(second)),
            ],
        )?;
        Ok(())
    }

    pub fn start_match(&mut self, table: Uuid) -> Result<()> {
        self.start_table(table, "matchStart")
    }

    pub fn start_tournament(&mut self, table: Uuid) -> Result<()> {
        self.start_table(table, "tournamentStart")
    }

    fn start_table(&mut self, table: Uuid, method: &str) -> Result<()> {
        ensure!(self.is_table_owner(table)?, "only the table host can start");
        let session = self.rpc.session_id.clone();
        let result = self.rpc.call(
            method,
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
            ],
        )?;
        ensure!(succeeded(&result)?, "XMage declined to start the table");
        Ok(())
    }

    pub fn join_tournament_session(&mut self, tournament: Uuid) -> Result<()> {
        self.session_call("tournamentJoin", tournament)
    }

    pub fn quit_tournament(&mut self, tournament: Uuid) -> Result<()> {
        self.session_call("tournamentQuit", tournament)
    }

    /// Quits a tournament from its draft, as the stock draft screen does (`draftQuit`).
    pub fn quit_draft(&mut self, draft: Uuid) -> Result<()> {
        self.session_call("draftQuit", draft)
    }

    pub fn tournament_view(&mut self, tournament: Uuid) -> Result<Option<TournamentView>> {
        let view = self
            .rpc
            .call("tournamentFindById", vec![(UUID, jwrite::uuid(tournament))])?;
        if matches!(view.as_ref(), Value::Null) {
            return Ok(None);
        }
        TournamentView::decode(tournament, &view).map(Some)
    }

    pub fn join_draft(&mut self, draft: Uuid) -> Result<()> {
        self.session_call("draftJoin", draft)
    }

    pub fn booster_loaded(&mut self, draft: Uuid) -> Result<()> {
        self.session_call("draftSetBoosterLoaded", draft)
    }

    fn session_call(&mut self, method: &str, id: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            method,
            vec![(UUID, jwrite::uuid(id)), (STRING, Out::Text(&session))],
        )?;
        Ok(())
    }

    /// Picks a card. `hidden` are the picks hidden on the draft screen, which XMage keeps in
    /// the sideboard when the deck is built; it replaces the set sent before.
    pub fn pick_draft_card(
        &mut self,
        draft: Uuid,
        card: Uuid,
        hidden: &[Uuid],
    ) -> Result<Option<DraftPick>> {
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "sendDraftCardPick",
            vec![
                (UUID, jwrite::uuid(draft)),
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(card)),
                ("java.util.Set", jwrite::uuid_set(hidden)),
            ],
        )?;
        if matches!(response.as_ref(), Value::Null) {
            return Ok(None);
        }
        DraftPick::decode(&response).map(Some)
    }

    /// Marks the card XMage picks for you if time runs out, as the stock draft grid does
    /// when a card is selected.
    pub fn mark_draft_card(&mut self, draft: Uuid, card: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "sendDraftCardMark",
            vec![
                (UUID, jwrite::uuid(draft)),
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(card)),
            ],
        )?;
        Ok(())
    }

    pub fn join_game(&mut self, game: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "gameJoin",
            vec![(UUID, jwrite::uuid(game)), (STRING, Out::Text(&session))],
        )?;
        Ok(())
    }

    pub fn watch_table(&mut self, table: Uuid) -> Result<()> {
        ensure!(
            self.request_watch_table(table)?,
            "XMage declined the request to watch this table"
        );
        Ok(())
    }

    pub fn request_watch_table(&mut self, table: Uuid) -> Result<bool> {
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "roomWatchTable",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
            ],
        );
        watch_response(response)
    }

    /// Shows a tournament, as the stock lobby's Show does (`roomWatchTournament`).
    pub fn watch_tournament(&mut self, table: Uuid) -> Result<()> {
        ensure!(
            self.request_watch_tournament(table)?,
            "XMage declined the request to show this tournament"
        );
        Ok(())
    }

    pub fn request_watch_tournament(&mut self, table: Uuid) -> Result<bool> {
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "roomWatchTournament",
            vec![(STRING, Out::Text(&session)), (UUID, jwrite::uuid(table))],
        );
        watch_response(response)
    }

    pub fn watch_game(&mut self, game: Uuid) -> Result<bool> {
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "gameWatchStart",
            vec![(UUID, jwrite::uuid(game)), (STRING, Out::Text(&session))],
        );
        watch_response(response)
    }

    /// The six void methods in MageServer, including the stock Skip Forward's ten moves.
    pub fn replay(&mut self, game: Uuid, command: crate::server_replay::Command) -> Result<()> {
        let session = self.rpc.session_id.clone();
        let mut args = vec![(UUID, jwrite::uuid(game)), (STRING, Out::Text(&session))];
        if command == crate::server_replay::Command::Skip {
            args.push(("int", jwrite::integer(crate::server_replay::SKIP_MOVES)));
        }
        self.rpc.call(command.method(), args)?;
        Ok(())
    }

    pub fn stop_watching(&mut self, game: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "gameWatchStop",
            vec![(UUID, jwrite::uuid(game)), (STRING, Out::Text(&session))],
        )?;
        Ok(())
    }

    pub fn answer_game(&mut self, game: Uuid, player: Uuid, answer: Answer) -> Result<()> {
        if crate::wire::trace() {
            eprintln!("[trace] out {answer:?}");
        }
        let session = self.rpc.session_id.clone();
        let game = (UUID, jwrite::uuid(game));
        if let Answer::Mana(color) = answer {
            self.rpc.call(
                "sendPlayerManaType",
                vec![
                    game,
                    (UUID, jwrite::uuid(player)),
                    (STRING, Out::Text(&session)),
                    ("mage.constants.ManaType", jwrite::mana_type(color)),
                ],
            )?;
            return Ok(());
        }
        let (method, reply) = match &answer {
            Answer::Choose(id) => ("sendPlayerUUID", (UUID, jwrite::uuid(*id))),
            Answer::Refresh => ("sendPlayerUUID", (UUID, Out::Null)),
            Answer::Boolean(value) => (
                "sendPlayerBoolean",
                ("java.lang.Boolean", jwrite::boolean(*value)),
            ),
            Answer::Integer(value) => (
                "sendPlayerInteger",
                ("java.lang.Integer", jwrite::integer(*value)),
            ),
            Answer::Text(value) => (
                "sendPlayerString",
                (STRING, value.as_deref().map_or(Out::Null, Out::Text)),
            ),
            Answer::Mana(_) => unreachable!(),
        };
        self.rpc
            .call(method, vec![game, (STRING, Out::Text(&session)), reply])?;
        Ok(())
    }

    /// The stock cheat button (`cheatShow`): a server in test mode then offers, at the player's
    /// next priority, the groups of cards in its `config/init.txt`.
    pub fn cheat_show(&mut self, game: Uuid, player: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "cheatShow",
            vec![
                (UUID, jwrite::uuid(game)),
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(player)),
            ],
        )?;
        Ok(())
    }

    pub fn game_action(&mut self, game: Uuid, action: PlayerAction) -> Result<()> {
        if crate::wire::trace() {
            eprintln!("[trace] out action {action:?}");
        }
        let session = self.rpc.session_id.clone();
        let data = match action {
            PlayerAction::Rollback(turns) => jwrite::integer(turns),
            PlayerAction::ViewDeck(player)
            | PlayerAction::ViewSideboard(player)
            | PlayerAction::RequestHand(player)
            | PlayerAction::AllowHand(player)
            | PlayerAction::TriggerFirst(player)
            | PlayerAction::TriggerLast(player) => jwrite::uuid(player),
            _ => Out::Null,
        };
        self.rpc.call(
            "sendPlayerAction",
            vec![
                ("mage.constants.PlayerAction", jwrite::player_action(action)),
                (UUID, jwrite::uuid(game)),
                (STRING, Out::Text(&session)),
                ("java.lang.Object", data),
            ],
        )?;
        Ok(())
    }

    /// A player action whose data is text, such as a remembered answer.
    pub fn game_text_action(&mut self, game: Uuid, action: TextAction, text: &str) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "sendPlayerAction",
            vec![
                ("mage.constants.PlayerAction", jwrite::text_action(action)),
                (UUID, jwrite::uuid(game)),
                (STRING, Out::Text(&session)),
                ("java.lang.Object", Out::Text(text)),
            ],
        )?;
        Ok(())
    }

    pub fn set_game_preferences(&mut self, preferences: GamePreferences) -> Result<()> {
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "connectSetUserData",
            vec![
                (STRING, Out::Text(&session)),
                (
                    "mage.players.net.UserData",
                    jwrite::guest_preferences(preferences),
                ),
                (STRING, Out::Null),
                (STRING, Out::Null),
            ],
        )?;
        ensure!(
            succeeded(&response)?,
            "XMage declined the updated game preferences"
        );
        Ok(())
    }

    pub fn submit_sideboard(&mut self, table: Uuid, deck: &Deck) -> Result<()> {
        self.submit_deck(table, deck)
    }

    pub fn submit_deck(&mut self, table: Uuid, deck: &Deck) -> Result<()> {
        validate_deck(deck)?;
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "deckSubmit",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(table)),
                ("mage.cards.decks.DeckCardLists", jwrite::deck_lists(deck)),
            ],
        )?;
        if succeeded(&response)? {
            return Ok(());
        }
        let deadline = Instant::now() + REJECTION_NOTICE_TIMEOUT;
        while Instant::now() < deadline {
            match receive_callback(
                &self.callback,
                deadline.saturating_duration_since(Instant::now()),
            )? {
                Some(Callback::Notice { title, message }) => bail!("{title}. {message}"),
                Some(event) if self.deferred.len() < 32 => self.deferred.push_back(event),
                Some(_) => {}
                None => break,
            }
        }
        bail!("XMage did not accept the deck submission")
    }

    pub fn join_game_chat(&mut self, game: Uuid, guest: &str) -> Result<Option<Uuid>> {
        self.rpc.join_chat("chatFindByGame", guest, game)
    }

    pub fn join_tournament_chat(
        &mut self,
        tournament: Uuid,
        username: &str,
    ) -> Result<Option<Uuid>> {
        self.rpc
            .join_chat("chatFindByTournament", username, tournament)
    }

    pub fn save_limited_deck(&mut self, table: Uuid, deck: &Deck) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "deckSave",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(table)),
                ("mage.cards.decks.DeckCardLists", jwrite::deck_lists(deck)),
            ],
        )?;
        Ok(())
    }

    pub fn join_table_chat(&mut self, table: Uuid, guest: &str) -> Result<Option<Uuid>> {
        self.rpc.join_chat("chatFindByTable", guest, table)
    }

    pub fn send_chat(&mut self, chat: Uuid, guest: &str, message: &str) -> Result<()> {
        let message = message.trim();
        ensure!(
            !message.is_empty() && message.chars().count() <= 500,
            "enter a message of up to 500 characters"
        );
        self.rpc.call(
            "chatSendMessage",
            vec![
                (UUID, jwrite::uuid(chat)),
                (STRING, Out::Text(guest)),
                (STRING, Out::Text(message)),
            ],
        )?;
        Ok(())
    }

    pub fn leave_chat(&mut self, chat: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "chatLeave",
            vec![(UUID, jwrite::uuid(chat)), (STRING, Out::Text(&session))],
        )?;
        Ok(())
    }

    pub fn quit_match(&mut self, game: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "matchQuit",
            vec![(UUID, jwrite::uuid(game)), (STRING, Out::Text(&session))],
        )?;
        Ok(())
    }

    pub fn create_and_join(
        &mut self,
        options: &MatchOptions,
        deck: &Deck,
        guest: &str,
    ) -> Result<JoinedTable> {
        validate_deck(deck)?;
        for seat in &options.computers {
            validate_deck(&seat.deck)?;
        }
        let session = self.rpc.session_id.clone();
        let result = self.rpc.call(
            "roomCreateTable",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (
                    "mage.game.match.MatchOptions",
                    jwrite::match_options(options),
                ),
            ],
        )?;
        ensure!(
            !matches!(result.as_ref(), Value::Null),
            "XMage did not create the table"
        );
        // Get the ID before any other decoding so even an unfamiliar TableView can be removed.
        let table = wire::read_uuid(result.field("tableId")?)?;
        let joined = (|| {
            Table::decode(&result)?;
            for (index, seat) in options.computers.iter().enumerate() {
                let name = format!("Computer {}", index + 1);
                let accepted = self.join_seat(
                    table,
                    &seat.deck,
                    &name,
                    "",
                    jwrite::computer_seat(seat.kind),
                    seat.skill,
                )?;
                if !accepted {
                    return self.await_join(table, false, false);
                }
            }
            self.join_match(table, deck, guest, &options.password)
        })();
        match joined {
            Ok(callback) => Ok(callback),
            Err(error) => {
                let cleanup = self.remove_table(table);
                match cleanup {
                    Ok(()) => Err(error),
                    Err(cleanup) => Err(error.context(format!(
                        "Could not confirm removal of new table {table}: {cleanup:#}"
                    ))),
                }
            }
        }
    }

    pub fn create_tournament(
        &mut self,
        options: &TournamentOptions,
        deck: Option<&Deck>,
        username: &str,
    ) -> Result<JoinedTable> {
        if let Some(deck) = deck {
            validate_deck(deck)?;
        }
        let session = self.rpc.session_id.clone();
        let result = self.rpc.call(
            "roomCreateTournament",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (
                    "mage.game.tournament.TournamentOptions",
                    jwrite::tournament_options(options),
                ),
            ],
        )?;
        ensure!(
            !matches!(result.as_ref(), Value::Null),
            "XMage did not create the tournament"
        );
        let table = wire::read_uuid(result.field("tableId")?)?;
        let joined = (|| {
            for (index, seat) in options.computers.iter().enumerate() {
                let name = format!("{} {}", seat.kind.label(), index + 1);
                if !self.join_tournament_seat(
                    table,
                    deck,
                    &name,
                    "",
                    jwrite::computer_seat(seat.kind),
                    seat.skill,
                )? {
                    return self.await_join(table, false, true);
                }
            }
            self.join_tournament(table, deck, username, &options.password)
        })();
        match joined {
            Ok(callback) => Ok(callback),
            Err(error) => match self.remove_table(table) {
                Ok(()) => Err(error),
                Err(cleanup) => Err(error.context(format!(
                    "Could not confirm removal of new tournament {table}: {cleanup:#}"
                ))),
            },
        }
    }

    pub fn join_tournament(
        &mut self,
        table: Uuid,
        deck: Option<&Deck>,
        username: &str,
        password: &str,
    ) -> Result<JoinedTable> {
        if let Some(deck) = deck {
            validate_deck(deck)?;
        }
        let accepted =
            self.join_tournament_seat(table, deck, username, password, jwrite::human_seat(), 1)?;
        let joined = self.await_join(table, accepted, true);
        if accepted && joined.is_err() {
            let _ = self.leave_table(table);
        }
        joined
    }

    fn join_tournament_seat(
        &mut self,
        table: Uuid,
        deck: Option<&Deck>,
        name: &str,
        password: &str,
        kind: Out<'static>,
        skill: i32,
    ) -> Result<bool> {
        let session = self.rpc.session_id.clone();
        let response = self.rpc.call(
            "roomJoinTournament",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
                (STRING, Out::Text(name)),
                ("mage.players.PlayerType", kind),
                ("int", jwrite::integer(skill)),
                (
                    "mage.cards.decks.DeckCardLists",
                    deck.map_or(Out::Null, jwrite::deck_lists),
                ),
                (STRING, Out::Text(password)),
            ],
        )?;
        succeeded(&response)
    }

    pub fn join_match(
        &mut self,
        table: Uuid,
        deck: &Deck,
        guest: &str,
        password: &str,
    ) -> Result<JoinedTable> {
        validate_deck(deck)?;
        let accepted = self.join_seat(table, deck, guest, password, jwrite::human_seat(), 1);
        match accepted {
            Ok(true) => {
                let joined = self.await_join(table, true, false);
                if joined.is_err()
                    && let Err(error) = self.leave_table(table)
                {
                    return joined.context(format!(
                        "Could not release the unconfirmed seat at {table}: {error:#}"
                    ));
                }
                joined
            }
            Ok(false) => self.await_join(table, false, false),
            Err(error) => Err(error),
        }
    }

    fn join_seat(
        &mut self,
        table: Uuid,
        deck: &Deck,
        name: &str,
        password: &str,
        kind: Out<'static>,
        skill: i32,
    ) -> Result<bool> {
        let session = self.rpc.session_id.clone();
        let reply = self.rpc.call(
            "roomJoinTable",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
                (STRING, Out::Text(name)),
                ("mage.players.PlayerType", kind),
                ("int", jwrite::integer(skill)),
                ("mage.cards.decks.DeckCardLists", jwrite::deck_lists(deck)),
                (STRING, Out::Text(password)),
            ],
        )?;
        succeeded(&reply)
    }

    fn await_join(&mut self, table: Uuid, accepted: bool, tournament: bool) -> Result<JoinedTable> {
        let deadline = Instant::now()
            + if accepted {
                JOIN_CALLBACK_TIMEOUT
            } else {
                REJECTION_NOTICE_TIMEOUT
            };
        while Instant::now() < deadline {
            self.keepalive()?;
            let wake = deadline.min(self.renew_at).min(self.ping_at);
            match receive_callback(
                &self.callback,
                wake.saturating_duration_since(Instant::now()),
            )? {
                Some(Callback::Joined(joined))
                    if accepted
                        && joined.room == self.room
                        && joined.table == table
                        && joined.tournament == tournament =>
                {
                    return Ok(joined);
                }
                Some(Callback::Notice { title, message }) if !accepted => {
                    bail!("{}", refusal(&title, &message))
                }
                Some(
                    event @ (Callback::Started(_)
                    | Callback::Game(_)
                    | Callback::GameIssue { .. }
                    | Callback::TournamentStarted(_)
                    | Callback::DraftStarted(_)
                    | Callback::DraftProgress(_)
                    | Callback::Construct(_)),
                ) => {
                    ensure!(
                        self.deferred.len() < 32,
                        "too many game callbacks before the seat was confirmed"
                    );
                    self.deferred.push_back(event);
                }
                Some(event @ (Callback::Chat(_) | Callback::Notice { .. }))
                    if accepted && self.deferred.len() < 16 =>
                {
                    self.deferred.push_back(event);
                }
                _ => {}
            }
        }
        if accepted {
            bail!("XMage accepted the seat but the waiting-room callback did not arrive");
        }
        bail!("XMage declined the seat");
    }

    fn remove_table(&mut self, table: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        self.rpc.call(
            "tableRemove",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
            ],
        )?;
        Ok(())
    }

    pub fn leave_table(&mut self, table: Uuid) -> Result<()> {
        let session = self.rpc.session_id.clone();
        let reply = self.rpc.call(
            "roomLeaveTableOrTournament",
            vec![
                (STRING, Out::Text(&session)),
                (UUID, jwrite::uuid(self.room)),
                (UUID, jwrite::uuid(table)),
            ],
        )?;
        ensure!(
            succeeded(&reply)?,
            "XMage did not release the seat. The match may have started."
        );
        Ok(())
    }

    pub fn keepalive(&mut self) -> Result<()> {
        if Instant::now() >= self.renew_at {
            self.rpc
                .renew_lease()
                .context("renewing the JBoss connection lease")?;
            self.renew_at = Instant::now() + self.renew_interval;
        }
        if Instant::now() >= self.ping_at {
            self.rpc.ping_xmage()?;
            self.ping_at = Instant::now() + Duration::from_secs(4);
        }
        Ok(())
    }

    pub fn next_callback(&mut self, timeout: Duration) -> Result<Option<Callback>> {
        if let Some(event) = self.deferred.pop_front() {
            return Ok(Some(event));
        }
        receive_callback(&self.callback, timeout)
    }

    pub fn join_lobby(&mut self, guest: &str) -> Result<Uuid> {
        let chat = self
            .rpc
            .join_chat("chatFindByRoom", guest, self.room)
            .context("joining the main lobby chat")?
            .context("XMage has no main lobby chat")?;
        self.chat_id = Some(chat);
        Ok(chat)
    }

    pub fn listen(
        &mut self,
        mode: Listen,
        mut on_chat: impl FnMut(ChatEvent) -> Result<()>,
    ) -> Result<()> {
        let chat_id = self.chat_id.context("join lobby chat before listening")?;
        let start = Instant::now();
        let limit = match mode {
            Listen::FirstMessage(duration) | Listen::For(duration) => Some(start + duration),
            Listen::UntilDisconnected => None,
        };
        loop {
            let now = Instant::now();
            if limit.is_some_and(|deadline| now >= deadline) {
                ensure!(
                    !matches!(mode, Listen::FirstMessage(_)),
                    "timed out waiting for a lobby callback"
                );
                return Ok(());
            }
            self.keepalive()?;
            let mut wake = self.renew_at.min(self.ping_at);
            if let Some(deadline) = limit {
                wake = wake.min(deadline);
            }
            if let Some(Callback::Chat(event)) =
                self.next_callback(wake.saturating_duration_since(Instant::now()))?
                && event.room == chat_id
            {
                on_chat(event)?;
                if matches!(mode, Listen::FirstMessage(_)) {
                    return Ok(());
                }
            }
        }
    }

    pub fn disconnect(mut self) -> Result<()> {
        let session_id = self.rpc.session_id.clone();
        let leave = if let Some(chat) = self.chat_id {
            self.rpc
                .call(
                    "chatLeave",
                    vec![(UUID, jwrite::uuid(chat)), (STRING, Out::Text(&session_id))],
                )
                .map(|_| ())
        } else {
            Ok(())
        };
        let remove = self.rpc.listener_command("removeListener", &self.locator);
        let end = self.rpc.end_lease();
        leave.and(remove).and(end)
    }
}

pub fn perform_account_action(server: &str, action: AccountAction) -> Result<()> {
    let (mut rpc, callback, locator) = connect_transport(server)?;
    let result = (|| {
        rpc.server_state()?;
        let session = rpc.session_id.clone();
        let mut args = vec![(STRING, Out::Text(&session))];
        let method = match &action {
            AccountAction::Register { username, email } => {
                validate_login_name(username)?;
                args.extend([
                    (STRING, Out::Text(username)),
                    (STRING, Out::Text("")),
                    (STRING, Out::Text(email)),
                ]);
                "authRegister"
            }
            AccountAction::SendResetCode { email } => {
                args.push((STRING, Out::Text(email)));
                "authSendTokenToEmail"
            }
            AccountAction::ResetPassword {
                email,
                code,
                password,
            } => {
                args.extend([
                    (STRING, Out::Text(email)),
                    (STRING, Out::Text(code)),
                    (STRING, Out::Text(password)),
                ]);
                "authResetPassword"
            }
        };
        let response = rpc.call(method, args)?;
        check_acceptance(&response, &callback, "XMage declined the account request")
    })();
    let _ = rpc.listener_command("removeListener", &locator);
    let _ = rpc.end_lease();
    result
}

fn connect_transport(server: &str) -> Result<(Remote, CallbackListener, CallbackLocator)> {
    let address = server
        .to_socket_addrs()
        .with_context(|| format!("resolving {server}"))?
        .find(SocketAddr::is_ipv4)
        .context("XMage server has no IPv4 address")?;
    let mut rpc = Remote::new(Wire::open(wire::socket(address)?)?);
    rpc.begin_lease()
        .context("establishing the JBoss connection lease")?;
    let port = rpc
        .secondary_port()
        .context("discovering the Bisocket callback port")?;
    // Use the connected server's IP with its advertised secondary port so NAT works.
    let secondary = SocketAddr::new(address.ip(), port);
    let control = wire::socket(secondary).context("opening the Bisocket control channel")?;
    let locator = CallbackLocator::new(control.local_addr()?)?;
    let callback = CallbackListener::start(control, secondary, rpc.listener_id.clone())?;
    rpc.listener_command("addListener", &locator)
        .context("registering the callback listener")?;
    if let Err(error) = rpc.initialize_callback_session() {
        let _ = rpc.listener_command("removeListener", &locator);
        let _ = rpc.end_lease();
        return Err(error.context("initializing the XMage callback session"));
    }
    Ok((rpc, callback, locator))
}

fn check_acceptance(response: &Value, callback: &CallbackListener, fallback: &str) -> Result<()> {
    if succeeded(response)? {
        return Ok(());
    }
    let deadline = Instant::now() + REJECTION_NOTICE_TIMEOUT;
    while let Some(event) =
        receive_callback(callback, deadline.saturating_duration_since(Instant::now()))?
    {
        if let Callback::Notice { title, message } = event {
            bail!("{title}: {message}");
        }
        if Instant::now() >= deadline {
            break;
        }
    }
    bail!("{fallback}")
}

fn receive_callback(listener: &CallbackListener, timeout: Duration) -> Result<Option<Callback>> {
    match listener.recv_timeout(timeout) {
        Ok(Callback::Closed(error)) => bail!("XMage callback channel ended: {error}"),
        Ok(event) => Ok(Some(event)),
        Err(RecvTimeoutError::Timeout) => Ok(None),
        Err(RecvTimeoutError::Disconnected) => bail!("XMage callback worker disconnected"),
    }
}

pub fn validate_guest(guest: &str) -> Result<()> {
    ensure!(
        !guest.is_empty()
            && guest.len() <= 40
            && guest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
        "guest name must contain 1–40 ASCII letters, digits, or underscores",
    );
    Ok(())
}

pub fn validate_login_name(username: &str) -> Result<()> {
    ensure!(
        !username.is_empty()
            && username.encode_utf16().count() < 250
            && !username.chars().any(char::is_control),
        "enter an XMage username of fewer than 250 characters"
    );
    Ok(())
}

fn validate_deck(deck: &Deck) -> Result<()> {
    let main = deck.section(Zone::Main).total();
    ensure!(
        main > 0,
        "add cards to the main deck and save it before joining"
    );
    ensure!(
        main + deck.section(Zone::Sideboard).total() <= 2000,
        "XMage accepts at most 2,000 cards per deck",
    );
    Ok(())
}

fn timestamp() -> Result<String> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .to_string())
}

/// XMage refuses a banned name with the same words it uses when no seat is
/// left for a person, so the likely reason is added.
fn refusal(title: &str, message: &str) -> String {
    if message.contains("Human player can't join this table") {
        format!(
            "{title}: {message} If seats are open, the host has removed you from this table or ignores you."
        )
    } else {
        format!("{title}: {message}")
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn exception_rejects_one_watch_but_a_lost_connection_is_retried() {
        let response = Value::test_object(
            INVOCATION_RESPONSE,
            None,
            vec![
                ("isException", Value::Integer(1)),
                (
                    "result",
                    Value::test_object("mage.MageException", None, vec![], vec![]),
                ),
            ],
            vec![],
        );
        let reply = response_result(&response).context("XMage call roomWatchTable");
        assert!(!watch_response(reply).unwrap());
        assert!(watch_response(Err(anyhow::anyhow!("socket closed"))).is_err());
        assert!(watch_response(response_result(&Value::Null)).is_err());
    }

    #[test]
    fn a_banned_join_says_why() {
        let text = refusal("Join Table", "A Human player can't join this table.");
        assert!(text.starts_with("Join Table: A Human player can't join this table."));
        assert!(text.contains("removed you"));
        assert_eq!(
            refusal("Join Table", "Wrong password."),
            "Join Table: Wrong password."
        );
    }
}

#[cfg(test)]
mod ping_tests {
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::ping_info;

    #[test]
    fn the_ping_carries_stocks_ping_info() {
        let mut pings = VecDeque::new();
        assert_eq!(ping_info(&pings), "", "before the first ping");
        pings.push_back(Duration::from_micros(400));
        assert_eq!(ping_info(&pings), "<1ms (avg: <1ms)");
        pings.push_back(Duration::from_millis(40));
        assert_eq!(ping_info(&pings), "40ms (avg: 20ms)");
    }
}
