use std::collections::VecDeque;
use std::io::{BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::{self, JoinHandle, ScopedJoinHandle};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use flate2::read::GzDecoder;
use uuid::Uuid;

use crate::game::{GameEvent, GameResult, PlayerAction, StartedGame};
use crate::java::{Object, Reader, STREAM_HEADER, Value, write_utf};
use crate::jwrite::{self, Out};
use crate::tournament::{
    DraftProgress, DraftStart, PoolOffer, TournamentStart, TournamentView, optional_uuid,
};

const NETWORK_TIMEOUT: Duration = Duration::from_secs(8);
const REMOTING_VERSION: u8 = 22;
const TRANSPORT_ACK: u8 = 1;
const PING: u8 = 1;
const CREATE_CONTROL_SOCKET: u8 = 2;
const CREATE_CALLBACK_SOCKET: u8 = 4;
const MAX_CALLBACK_SOCKETS: usize = 8;

pub fn socket(address: SocketAddr) -> Result<TcpStream> {
    let socket = TcpStream::connect_timeout(&address, NETWORK_TIMEOUT)
        .with_context(|| format!("TCP connection to {address}"))?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(NETWORK_TIMEOUT))?;
    socket.set_write_timeout(Some(NETWORK_TIMEOUT))?;
    Ok(socket)
}

pub struct Wire {
    stream: TcpStream,
    input: Reader<BufReader<TcpStream>>,
}

impl Wire {
    pub fn open(mut stream: TcpStream) -> Result<Self> {
        stream.write_all(&STREAM_HEADER)?;
        let input = Reader::new(BufReader::new(stream.try_clone()?))
            .context("reading the Java serialization stream header")?;
        Ok(Self { stream, input })
    }

    /// Sets the read timeout on both of the wire's handles to the socket. Windows keeps socket
    /// timeouts per handle, so the clone the reader uses must be changed as well.
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> std::io::Result<()> {
        self.stream.set_read_timeout(timeout)?;
        self.input.get_ref().get_ref().set_read_timeout(timeout)
    }

    fn send_version(&mut self, byte: u8) -> Result<()> {
        self.stream.write_all(&[0x77, 1, byte])?;
        Ok(())
    }

    fn send(&mut self, message: Out<'_>) -> Result<()> {
        // JBoss 2.2 clears serialization handles at the start of every message.
        let mut bytes = vec![0x77, 1, REMOTING_VERSION, 0x79];
        message.write(&mut bytes)?;
        self.stream.write_all(&bytes)?;
        Ok(())
    }

    pub fn request(&mut self, message: Out<'_>) -> Result<Object> {
        self.send(message)?;
        let version = self.input.read_transport_byte()?;
        ensure!(
            version == REMOTING_VERSION,
            "unexpected remoting response version {version}"
        );
        self.input.read_object()
    }
}

pub fn read_uuid(value: &Value) -> Result<Uuid> {
    ensure!(
        value.class_name() == "java.util.UUID",
        "expected UUID, got {}",
        value.class_name()
    );
    Ok(Uuid::from_u64_pair(
        value.field("mostSigBits")?.integer()? as u64,
        value.field("leastSigBits")?.integer()? as u64,
    ))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ChatEvent {
    pub room: Uuid,
    pub message_id: i64,
    pub kind: String,
    pub sender: String,
    pub message: String,
    /// The sound the stock client plays for the message, such as `PlayerLeft`.
    pub sound: Option<String>,
    /// When it was said, as the local time "14:05", as the stock chat stamps its lines.
    #[serde(default)]
    pub time: Option<String>,
    /// The game's turn when it was said ("T3"), for a game's chat.
    #[serde(default)]
    pub turn: Option<String>,
    /// The colour XMage asks for the words (`MessageColor`, such as "ORANGE"), if any.
    #[serde(default)]
    pub colour: Option<String>,
}

impl ChatEvent {
    /// Who the line is from, as the stock chat names it: "Whisper from" or "Whisper to" a
    /// player for whispers, the sender otherwise.
    pub fn speaker(&self) -> String {
        match self.kind.as_str() {
            "WHISPER_FROM" => format!("Whisper from {}", self.sender),
            "WHISPER_TO" => format!("Whisper to {}", self.sender),
            _ => self.sender.clone(),
        }
    }
}

#[derive(Debug)]
pub struct JoinedTable {
    pub room: Uuid,
    pub table: Uuid,
    pub message_id: i64,
    pub tournament: bool,
}

/// XMage's compressed object (`CompressUtil.compress`).
const ZIPPED: &str = "mage.remote.traffic.ZippedObjectImpl";

/// What XMage compressed, read out, as `CompressUtil.decompress` does.
pub fn unzipped(value: &Value) -> Result<crate::java::Object> {
    if value.class_name() != ZIPPED {
        bail!(
            "expected a compressed XMage object, got {}",
            value.class_name()
        );
    }
    let Value::Bytes(bytes) = value.field("data")? else {
        bail!("compressed XMage object has no byte array");
    };
    Reader::new(BufReader::new(GzDecoder::new(bytes.as_slice())))?.read_object()
}

/// A question XMage asks one player for another user, such as a rollback or a request to see
/// their hand. Each button sends its player action, or nothing for a plain refusal.
#[derive(Clone, Debug)]
pub struct UserRequest {
    pub game: Uuid,
    pub message_id: i64,
    pub title: String,
    pub requester: String,
    pub message: String,
    pub buttons: Vec<(String, Option<PlayerAction>)>,
}

impl UserRequest {
    pub fn is_rollback(&self) -> bool {
        self.buttons.iter().any(|(_, action)| {
            matches!(
                action,
                Some(PlayerAction::ApproveRollback | PlayerAction::DenyRollback)
            )
        })
    }

    /// Keep the worker's answerable buttons and the desktop's dialogs in sync.
    /// GameController has one rollback vote per game. A retry replaces it even
    /// when the turn changes, and the reply carries no request ID on the wire.
    pub fn enqueue(self, queue: &mut VecDeque<Self>) {
        if let Some(old) = queue.iter_mut().find(|r| r.message_id == self.message_id) {
            *old = self;
            return;
        }
        if self.is_rollback() {
            queue.retain(|r| !r.is_rollback());
        }
        queue.push_back(self);
    }
}

#[derive(Debug)]
pub enum Callback {
    Replay(Uuid, crate::server_replay::Response),
    Chat(ChatEvent),
    Joined(JoinedTable),
    Started(StartedGame),
    TournamentStarted(TournamentStart),
    TournamentView(TournamentView),
    TournamentOver {
        id: Uuid,
        message: String,
    },
    DraftStarted(DraftStart),
    DraftProgress(DraftProgress),
    DraftOver(Uuid),
    Construct(PoolOffer),
    Sideboard(PoolOffer),
    Request(UserRequest),
    Game(GameEvent),
    GameIssue {
        game: Uuid,
        message: String,
    },
    GameError {
        game: Uuid,
        message: String,
    },
    GameResult(GameResult),
    DeckView(PoolOffer),
    SideboardView {
        table: Uuid,
        game: Uuid,
        player: Uuid,
    },
    Notice {
        title: String,
        message: String,
    },
    Closed(String),
}

pub struct CallbackListener {
    socket: TcpStream,
    worker: Option<JoinHandle<()>>,
    events: Option<Receiver<Callback>>,
}

fn identify_socket(socket: &mut TcpStream, command: u8, listener_id: &str) -> Result<()> {
    let mut identity = vec![command];
    write_utf(&mut identity, listener_id)?;
    socket.write_all(&identity)?;
    Ok(())
}

impl CallbackListener {
    pub fn start(mut control: TcpStream, address: SocketAddr, listener_id: String) -> Result<Self> {
        identify_socket(&mut control, CREATE_CONTROL_SOCKET, &listener_id)?;
        control.set_read_timeout(Some(Duration::from_secs(30)))?;
        let socket = control.try_clone()?;
        let (send, events) = sync_channel(128);
        let worker = thread::Builder::new()
            .name("xmage-bisocket-control".into())
            .spawn(move || {
                if let Err(error) = listen_control(control, address, &listener_id, &send) {
                    let _ = send.send(Callback::Closed(format!("{error:#}")));
                }
            })?;
        Ok(Self {
            socket,
            worker: Some(worker),
            events: Some(events),
        })
    }

    pub fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> std::result::Result<Callback, RecvTimeoutError> {
        self.events
            .as_ref()
            .ok_or(RecvTimeoutError::Disconnected)?
            .recv_timeout(timeout)
    }
}

impl Drop for CallbackListener {
    fn drop(&mut self) {
        drop(self.events.take());
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct CallbackSockets<'scope>(Vec<(TcpStream, ScopedJoinHandle<'scope, ()>)>);

impl Drop for CallbackSockets<'_> {
    fn drop(&mut self) {
        for (socket, _) in &self.0 {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

fn listen_control(
    mut control: TcpStream,
    address: SocketAddr,
    listener_id: &str,
    events: &SyncSender<Callback>,
) -> Result<()> {
    thread::scope(|scope| {
        let mut workers = CallbackSockets(Vec::new());
        loop {
            let mut command = [0];
            control
                .read_exact(&mut command)
                .context("Bisocket control channel closed")?;
            match command[0] {
                PING => {}
                CREATE_CALLBACK_SOCKET => {
                    workers.0.retain(|(_, worker)| !worker.is_finished());
                    ensure!(
                        workers.0.len() < MAX_CALLBACK_SOCKETS,
                        "too many Bisocket callback sockets"
                    );
                    let mut stream = socket(address).context("opening Bisocket callback socket")?;
                    identify_socket(&mut stream, CREATE_CALLBACK_SOCKET, listener_id)?;
                    let handle = stream.try_clone()?;
                    let worker = scope.spawn(move || {
                        if let Err(error) = receive_callbacks(stream, events) {
                            // EOF on a data socket is normal when JBoss evicts an idle pooled connection.
                            if !error.downcast_ref::<std::io::Error>().is_some_and(|err| {
                                matches!(
                                    err.kind(),
                                    std::io::ErrorKind::UnexpectedEof
                                        | std::io::ErrorKind::ConnectionReset
                                )
                            }) {
                                let _ = events.send(Callback::Closed(format!("{error:#}")));
                            }
                        }
                    });
                    workers.0.push((handle, worker));
                }
                byte => bail!("unexpected Bisocket control command {byte}"),
            }
        }
    })
}

fn receive_callbacks(stream: TcpStream, events: &SyncSender<Callback>) -> Result<()> {
    let mut wire = Wire::open(stream)?;
    // Callbacks can be minutes apart, so this socket waits without a timeout.
    wire.set_read_timeout(None)?;
    loop {
        let version = wire.input.read_transport_byte()?;
        if version == TRANSPORT_ACK {
            wire.send_version(TRANSPORT_ACK)?;
            continue;
        }
        if version == 254 {
            return Ok(());
        }
        ensure!(
            version == REMOTING_VERSION,
            "unexpected callback remoting version {version}"
        );
        let request = wire.input.read_object()?;
        ensure!(
            request.class_name() == "org.jboss.remoting.InvocationRequest",
            "expected a callback invocation"
        );
        let arg = request.field("arg")?;
        let wrapped = arg.class_name() == "org.jboss.remoting.invocation.OnewayInvocation";
        let invocation = if wrapped { first_parameter(arg)? } else { arg };
        if !wrapped {
            let payload = request.field("requestPayload")?;
            if payload.map_value("oneway").and_then(Value::text).ok() == Some("true") {
                wire.send_version(REMOTING_VERSION)?;
            } else {
                wire.send(jwrite::response(request.field("sessionId")?.text().ok()))?;
            }
        }
        if invocation.field("methodName")?.text()? == "handleCallback" {
            let callback = first_parameter(invocation)?.field("arg")?;
            if let Some(event) = decode_callback(callback)? {
                events
                    .send(event)
                    .context("callback event queue unavailable")?;
            }
        }
    }
}

fn first_parameter(invocation: &Value) -> Result<&Value> {
    invocation
        .field("params")?
        .items()?
        .first()
        .map(|value| value.as_ref())
        .context("callback invocation has no parameter")
}

/// Whether callbacks and replies are written to stderr, for tracking down a protocol problem
/// (`XMAGE_RUST_TRACE=1`).
pub(crate) fn trace() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("XMAGE_RUST_TRACE").is_some())
}

pub(crate) fn decode_callback(callback: &Value) -> Result<Option<Callback>> {
    ensure!(
        callback.class_name() == "mage.interfaces.callback.ClientCallback",
        "unexpected XMage callback type"
    );
    let method = callback.field("method")?.text()?;
    if trace() {
        let id = callback
            .field("messageId")
            .and_then(Value::integer)
            .unwrap_or(-1);
        eprintln!("[trace] in  {method} #{id}");
    }
    let is_game_view = matches!(
        method,
        "GAME_INIT"
            | "GAME_UPDATE"
            | "GAME_UPDATE_AND_INFORM"
            | "GAME_TARGET"
            | "GAME_ASK"
            | "GAME_SELECT"
            | "GAME_CHOOSE_ABILITY"
            | "GAME_CHOOSE_PILE"
            | "GAME_CHOOSE_CHOICE"
            | "GAME_PLAY_MANA"
            | "GAME_PLAY_XMANA"
            | "GAME_GET_AMOUNT"
            | "GAME_GET_MULTI_AMOUNT"
            | "GAME_INFORM_PERSONAL"
            | "GAME_OVER"
    );
    if !is_game_view
        && !matches!(
            method,
            "REPLAY_GAME"
                | "REPLAY_INIT"
                | "REPLAY_UPDATE"
                | "REPLAY_DONE"
                | "CHATMESSAGE"
                | "JOINED_TABLE"
                | "START_GAME"
                | "WATCHGAME"
                | "START_TOURNAMENT"
                | "SHOW_TOURNAMENT"
                | "TOURNAMENT_INIT"
                | "TOURNAMENT_UPDATE"
                | "TOURNAMENT_OVER"
                | "START_DRAFT"
                | "DRAFT_INIT"
                | "DRAFT_PICK"
                | "DRAFT_UPDATE"
                | "DRAFT_OVER"
                | "CONSTRUCT"
                | "SIDEBOARD"
                | "USER_REQUEST_DIALOG"
                | "SERVER_MESSAGE"
                | "SHOW_USERMESSAGE"
                | "GAME_ERROR"
                | "END_GAME_INFO"
                | "VIEW_LIMITED_DECK"
                | "VIEW_SIDEBOARD"
        )
    {
        return Ok(None);
    }
    let payload = callback.field("data")?;
    let decompressed;
    let payload = if payload.class_name() == ZIPPED {
        decompressed = unzipped(payload)?;
        decompressed.as_ref()
    } else {
        payload
    };
    if method.starts_with("REPLAY_") {
        use crate::server_replay::Response;
        let game = read_uuid(callback.field("objectId")?)?;
        let response = match method {
            "REPLAY_GAME" => Response::Ready,
            "REPLAY_DONE" => Response::Done(payload.text().unwrap_or("Replay ended").to_owned()),
            _ => match crate::game::GameView::decode(payload) {
                Ok(view) if method == "REPLAY_INIT" => Response::Initial(view.into()),
                Ok(view) => Response::Update(view.into()),
                Err(error) => Response::Failed(format!("Could not read the replay. {error:#}")),
            },
        };
        return Ok(Some(Callback::Replay(game, response)));
    }
    if is_game_view {
        let game = read_uuid(callback.field("objectId")?)?;
        let message_id = callback.field("messageId")?.integer()?;
        let event = match GameEvent::decode(method, game, message_id, payload) {
            Ok(view) => {
                if trace() {
                    // Damage marked on permanents, to tell which views show it.
                    for card in view.view.players.iter().flat_map(|seat| &seat.battlefield) {
                        if card.damage > 0 {
                            eprintln!(
                                "[trace]     {} {} with {} damage",
                                card.name, card.stats, card.damage
                            );
                        }
                    }
                }
                Callback::Game(view)
            }
            Err(error) => Callback::GameIssue {
                game,
                message: format!("{method}: {error:#}"),
            },
        };
        return Ok(Some(event));
    }
    if method == "GAME_ERROR" {
        return Ok(Some(Callback::GameError {
            game: read_uuid(callback.field("objectId")?)?,
            message: payload
                .text()
                .unwrap_or("XMage reported a game error without details.")
                .to_owned(),
        }));
    }
    if method == "END_GAME_INFO" {
        let game = read_uuid(callback.field("objectId")?)?;
        return Ok(Some(match GameResult::decode(game, payload) {
            Ok(result) => Callback::GameResult(result),
            Err(error) => Callback::GameIssue {
                game,
                message: format!("{method}: {error:#}"),
            },
        }));
    }
    if method == "VIEW_LIMITED_DECK" {
        let table = read_uuid(callback.field("objectId")?)?;
        return Ok(Some(match PoolOffer::decode(payload, false) {
            Ok(offer) if offer.table == table => Callback::DeckView(offer),
            Ok(_) => Callback::Notice {
                title: "Deck view".into(),
                message: "XMage sent a deck for a different table.".into(),
            },
            Err(error) => Callback::Notice {
                title: "Deck view".into(),
                message: format!("XMage sent a deck this client could not read. {error:#}"),
            },
        }));
    }
    if method == "VIEW_SIDEBOARD" {
        ensure!(
            payload.class_name() == "mage.view.TableClientMessage",
            "unexpected sideboard-view payload"
        );
        return Ok(Some(Callback::SideboardView {
            table: read_uuid(callback.field("objectId")?)?,
            game: read_uuid(payload.field("gameId")?)?,
            player: read_uuid(payload.field("playerId")?)?,
        }));
    }
    if method == "USER_REQUEST_DIALOG" {
        if payload.class_name() != "mage.view.UserRequestMessage" {
            return Ok(None);
        }
        let game = read_uuid(callback.field("objectId")?)?;
        if game != read_uuid(payload.field("gameId")?)? {
            return Ok(None);
        }
        let related_user = payload
            .field("relatedUserId")
            .ok()
            .filter(|value| !matches!(value, Value::Null))
            .map(read_uuid)
            .transpose()?;
        let mut buttons = Vec::new();
        for index in 1..=3 {
            let label = text_or_empty(payload, &format!("button{index}Text"));
            if label.is_empty() {
                continue;
            }
            // XMage names a button's action as a `PlayerAction` constant, or none for a refusal.
            let action = match payload.field(&format!("button{index}Action")) {
                Ok(Value::Null) | Err(_) => None,
                Ok(value) => match (value.text()?, related_user) {
                    ("ADD_PERMISSION_TO_ROLLBACK_TURN", _) => Some(PlayerAction::ApproveRollback),
                    ("DENY_PERMISSION_TO_ROLLBACK_TURN", _) => Some(PlayerAction::DenyRollback),
                    ("ADD_PERMISSION_TO_SEE_HAND_CARDS", Some(user)) => {
                        Some(PlayerAction::AllowHand(user))
                    }
                    // A request this client can't answer faithfully is left unanswered.
                    _ => return Ok(None),
                },
            };
            buttons.push((label.to_owned(), action));
        }
        if buttons.is_empty() {
            return Ok(None);
        }
        return Ok(Some(Callback::Request(UserRequest {
            game,
            message_id: callback.field("messageId")?.integer()?,
            title: text_or_empty(payload, "title").to_owned(),
            requester: text_or_empty(payload, "relatedUserName").to_owned(),
            message: payload.field("message")?.text()?.to_owned(),
            buttons,
        })));
    }
    if matches!(method, "START_GAME" | "WATCHGAME") {
        ensure!(
            payload.class_name() == "mage.view.TableClientMessage",
            "unexpected match-start payload"
        );
        let game = read_uuid(callback.field("objectId")?)?;
        let player = if method == "START_GAME" {
            ensure!(
                game == read_uuid(payload.field("gameId")?)?,
                "match-start callback identifiers disagree"
            );
            Some(read_uuid(payload.field("playerId")?)?)
        } else {
            None
        };
        return Ok(Some(Callback::Started(StartedGame {
            table: read_uuid(payload.field("currentTableId")?)?,
            parent_table: optional_uuid(payload, "parentTableId")?,
            game,
            player,
        })));
    }
    let id = || read_uuid(callback.field("objectId")?);
    if matches!(method, "START_TOURNAMENT" | "SHOW_TOURNAMENT") {
        return Ok(Some(Callback::TournamentStarted(TournamentStart {
            table: read_uuid(payload.field("currentTableId")?)?,
            id: id()?,
            player: optional_uuid(payload, "playerId")?,
        })));
    }
    if matches!(method, "TOURNAMENT_INIT" | "TOURNAMENT_UPDATE") {
        return Ok(Some(Callback::TournamentView(TournamentView::decode(
            id()?,
            payload,
        )?)));
    }
    if method == "TOURNAMENT_OVER" {
        return Ok(Some(Callback::TournamentOver {
            id: id()?,
            message: payload.text().unwrap_or("Tournament ended").into(),
        }));
    }
    if method == "START_DRAFT" {
        return Ok(Some(Callback::DraftStarted(DraftStart {
            table: read_uuid(payload.field("currentTableId")?)?,
            id: id()?,
            player: read_uuid(payload.field("playerId")?)?,
        })));
    }
    if matches!(method, "DRAFT_INIT" | "DRAFT_PICK" | "DRAFT_UPDATE") {
        return Ok(Some(Callback::DraftProgress(DraftProgress::decode(
            id()?,
            payload,
        )?)));
    }
    if method == "DRAFT_OVER" {
        return Ok(Some(Callback::DraftOver(id()?)));
    }
    if matches!(method, "CONSTRUCT" | "SIDEBOARD") {
        let offer = PoolOffer::decode(payload, method == "CONSTRUCT")?;
        ensure!(offer.table == id()?, "deck callback identifiers disagree");
        return Ok(Some(if method == "CONSTRUCT" {
            Callback::Construct(offer)
        } else {
            Callback::Sideboard(offer)
        }));
    }
    if method == "JOINED_TABLE" {
        ensure!(
            payload.class_name() == "mage.view.TableClientMessage",
            "unexpected joined-table payload"
        );
        let table = read_uuid(payload.field("currentTableId")?)?;
        ensure!(
            table == read_uuid(callback.field("objectId")?)?,
            "joined-table callback identifiers disagree"
        );
        return Ok(Some(Callback::Joined(JoinedTable {
            room: read_uuid(payload.field("roomId")?)?,
            table,
            message_id: callback.field("messageId")?.integer()?,
            tournament: payload.field("flag")?.integer()? != 0,
        })));
    }
    if method == "SHOW_USERMESSAGE" {
        let mut parts = payload.list_items()?;
        let title = parts
            .next()
            .context("XMage notice is missing its title")?
            .text()?
            .to_owned();
        let message = parts
            .next()
            .context("XMage notice is missing its message")?
            .text()?
            .to_owned();
        return Ok(Some(Callback::Notice { title, message }));
    }
    if method == "SERVER_MESSAGE" {
        return Ok(if matches!(payload, Value::Null) {
            None
        } else {
            Some(Callback::Notice {
                title: "Server message".into(),
                message: payload.field("message")?.text()?.to_owned(),
            })
        });
    }
    ensure!(
        payload.class_name() == "mage.view.ChatMessage",
        "unexpected lobby chat payload"
    );
    let sender = payload.field("username")?;
    Ok(Some(Callback::Chat(ChatEvent {
        room: read_uuid(callback.field("objectId")?)?,
        message_id: callback.field("messageId")?.integer()?,
        kind: payload.field("messageType")?.text()?.to_owned(),
        sender: if matches!(sender, Value::Null) {
            String::new()
        } else {
            sender.text()?.to_owned()
        },
        message: payload.field("message")?.text()?.to_owned(),
        sound: payload
            .field("soundToPlay")
            .ok()
            .and_then(|sound| sound.text().ok())
            .map(str::to_owned),
        time: payload
            .field("time")
            .ok()
            .and_then(|time| time.date_millis().ok())
            .and_then(crate::clock::local_time),
        turn: payload
            .field("turnInfo")
            .ok()
            .and_then(|turn| turn.text().ok())
            .filter(|turn| !turn.is_empty())
            .map(str::to_owned),
        colour: payload
            .field("color")
            .ok()
            .and_then(|colour| colour.text().ok())
            .map(str::to_owned),
    })))
}

/// A string field, or empty when it is missing or null.
fn text_or_empty<'a>(value: &'a Value, field: &str) -> &'a str {
    value
        .field(field)
        .ok()
        .and_then(|value| value.text().ok())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whispers_name_both_ends_as_the_stock_chat_does() {
        let event = |kind: &str| ChatEvent {
            room: Uuid::nil(),
            message_id: 1,
            kind: kind.into(),
            sender: "bob".into(),
            message: "hi".into(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        };
        assert_eq!(event("WHISPER_FROM").speaker(), "Whisper from bob");
        assert_eq!(event("WHISPER_TO").speaker(), "Whisper to bob");
        assert_eq!(event("TALK").speaker(), "bob");
    }
    use std::net::TcpListener;

    #[test]
    fn clearing_the_timeout_reaches_the_reading_handle() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let server = thread::spawn(move || -> std::io::Result<()> {
            let (mut peer, _) = listener.accept()?;
            peer.write_all(&STREAM_HEADER)?;
            // A pause longer than the socket's original timeout, as between callbacks.
            thread::sleep(Duration::from_millis(900));
            peer.write_all(&[0x77, 1, REMOTING_VERSION])
        });
        let stream = TcpStream::connect(address)?;
        stream.set_read_timeout(Some(Duration::from_millis(300)))?;
        let mut wire = Wire::open(stream)?;
        wire.set_read_timeout(None)?;
        assert_eq!(wire.input.read_transport_byte()?, REMOTING_VERSION);
        server.join().expect("test server thread")?;
        Ok(())
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;
    use crate::server_replay::Response;

    #[test]
    fn replay_callbacks_carry_the_game_id_and_bare_game_views() -> Result<()> {
        let callback = |method: &str, data: Value| {
            let game = Value::test_object(
                "java.util.UUID",
                None,
                vec![
                    ("mostSigBits", Value::Integer(0)),
                    ("leastSigBits", Value::Integer(81)),
                ],
                vec![],
            );
            let message = Value::test_object(
                "mage.interfaces.callback.ClientCallback",
                None,
                vec![
                    ("method", Value::Enum(method.into())),
                    ("objectId", game),
                    ("data", data),
                ],
                vec![],
            );
            let Some(Callback::Replay(game, response)) = decode_callback(&message)? else {
                anyhow::bail!("missing {method}")
            };
            assert_eq!(game, Uuid::from_u128(81));
            Ok(response)
        };
        let view = || {
            let mut fields = vec![
                ("myPlayerId", Value::Null),
                ("myHand", Value::Null),
                ("stack", Value::Null),
                ("canPlayObjects", Value::Null),
                ("turn", Value::Integer(4)),
            ];
            for key in [
                "players",
                "combat",
                "exiles",
                "revealed",
                "lookedAt",
                "companion",
            ] {
                fields.push((
                    key,
                    Value::test_object(
                        "java.util.ArrayList",
                        None,
                        vec![("size", Value::Integer(0))],
                        vec![],
                    ),
                ));
            }
            Value::test_object("mage.view.GameView", None, fields, vec![])
        };
        assert!(matches!(
            callback("REPLAY_GAME", Value::Null)?,
            Response::Ready
        ));
        assert!(matches!(callback("REPLAY_INIT",view())?,Response::Initial(v) if v.turn == 4));
        assert!(matches!(callback("REPLAY_UPDATE",view())?,Response::Update(v) if v.turn == 4));
        assert!(
            matches!(callback("REPLAY_DONE",Value::Text("game ended".into()))?,Response::Done(s) if s=="game ended")
        );
        Ok(())
    }
}
