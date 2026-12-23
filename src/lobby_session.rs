use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use eframe::egui;
use uuid::Uuid;

use crate::client::Client;
use crate::deck::Deck;
use crate::game::{
    Answer, CardList, CardSection, GameEvent, GamePreferences, GamePrompt, GameResult, GameUpdate,
    GameView, PlayerAction, StartedGame, TextAction,
};
use crate::lobby::{FinishedMatch, LobbySnapshot, MatchOptions, RoomRoster, Table, WaitingTable};
use crate::server_replay::{Command as ReplayCommand, Response as ReplayResponse, Sessions};
use crate::tournament::{
    DraftCard, DraftProgress, DraftStart, PoolOffer, TournamentOptions, TournamentStart,
    TournamentView, offer_extends_pool, validate_limited_pool,
};
use crate::wire::{Callback, ChatEvent, JoinedTable, UserRequest};

const LOBBY_REFRESH: Duration = Duration::from_secs(4);
/// How often the tournament standings are read again, as the stock tournament screen does.
const TOURNAMENT_REFRESH: Duration = Duration::from_secs(2);
const SEAT_REFRESH: Duration = Duration::from_millis(1400);
const WORKER_TICK: Duration = Duration::from_millis(100);
// Final standings can overtake a queued END_GAME_INFO on reconnect.
const RESULT_GRACE: Duration = Duration::from_millis(500);
const START_TIMEOUT: Duration = Duration::from_secs(15);

pub enum Request {
    Create(MatchOptions, Deck),
    CreateTournament(Box<TournamentOptions>, Option<Deck>),
    Join {
        table: Uuid,
        password: String,
        deck: Deck,
    },
    JoinTournament {
        table: Uuid,
        password: String,
        deck: Option<Deck>,
    },
    Refresh,
    RefreshPlayers,
    RefreshHistory,
    Replay(Uuid, ReplayCommand),
    LobbyChat(String),
    /// A message to the waiting room of one of your tables.
    TableChat(Uuid, String),
    SwapSeats {
        table: Uuid,
        first: i32,
        second: i32,
    },
    /// Leave one of the tables you wait at.
    Leave(Uuid),
    /// XMage has no way to take one player off a table, so a match you created here is
    /// removed and created again with the same settings, `without` that player banned from it.
    Reopen {
        table: Uuid,
        without: String,
    },
    /// Start the match or tournament of a table you host.
    StartMatch(Uuid),
    WatchMatch(Uuid),
    ShowFinishedTournament(Uuid),
    WatchPairing(Uuid, Uuid),
    TournamentChat(Uuid, String),
    RefreshTournament(Uuid),
    /// Dismiss standings without withdrawing, even before TournamentOver arrives.
    CloseTournament(Uuid),
    QuitTournament(Uuid),
    PickDraft {
        draft: Uuid,
        position: (i64, i64),
        card: Uuid,
        /// Picks hidden on the draft screen, kept in the sideboard for deck building.
        hidden: Vec<Uuid>,
    },
    /// The card XMage takes for you if the pick timer runs out.
    MarkDraft {
        draft: Uuid,
        position: (i64, i64),
        card: Uuid,
    },
    /// `pool` is the pool XMage first offered, as the editor kept it; after a client restart
    /// XMage offers the deck as last saved, which already holds any basics added.
    SaveLimitedDeck {
        save: Uuid,
        table: Uuid,
        deck: Deck,
        pool: Deck,
    },
    SubmitLimitedDeck {
        table: Uuid,
        deck: Deck,
        pool: Deck,
    },
    Answer {
        game: Uuid,
        message_id: i64,
        answer: Answer,
    },
    GameAction {
        game: Uuid,
        action: PlayerAction,
    },
    /// A player action with text, then optionally an answer to the current prompt, as the
    /// stock client sends a remembered answer together with the answer itself.
    GameTextAction {
        game: Uuid,
        action: TextAction,
        text: String,
        answer: Option<(i64, Answer)>,
    },
    /// A player action followed by an answer, such as "always put this trigger first".
    GameActionThenAnswer {
        game: Uuid,
        action: PlayerAction,
        message_id: i64,
        answer: Answer,
    },
    AnswerDialog {
        game: Uuid,
        message_id: i64,
        button: usize,
    },
    GamePreferences(GamePreferences),
    GameChat {
        game: Uuid,
        message: String,
    },
    /// The stock cheat button, for a server in test mode.
    Cheat {
        game: Uuid,
    },
    SubmitSideboard {
        game: Uuid,
        deck: Deck,
    },
    /// Leave a match you play in, or stop watching a game.
    QuitMatch(Uuid),
    /// Forget a spectator tab after GAME_OVER. There is no live watch to stop.
    CloseFinishedWatch(Uuid),
    Reconnect,
    /// End the connection. With `keep_games`, the stock "Wait for me": your tables, games
    /// and tournament stay as they are, and XMage keeps your session a few minutes for a
    /// reconnect, from this run or the next (CLIENT_EXIT_KEEP_GAMES).
    Disconnect {
        keep_games: bool,
    },
}

#[derive(Clone, Copy)]
pub enum ChatRoom {
    Lobby,
    Table(Uuid),
    Tournament(Uuid),
    Game(Uuid),
}

impl Request {
    /// A tab needs an answer even if its request races a restore.
    fn reject_during_restore(&self, games: &[ActiveGame], emit: &impl Fn(Event)) {
        if let Self::SubmitLimitedDeck { table, .. } = self {
            // Rejecting a queued second click tells us nothing about the first
            // submission. Keep its uncertainty until XMage confirms this seat.
            let uncertain = games
                .iter()
                .any(|g| g.start.table == *table && g.submission_uncertain);
            emit(Event::LimitedInterrupted(
                *table,
                if uncertain {
                    LimitedRecovery::Unconfirmed
                } else {
                    LimitedRecovery::Retry
                },
            ));
        } else if let Some(room) = self.chat_room() {
            emit(Event::ChatFailed(
                room,
                "Wait for XMage to restore your tables, then retry the message.".into(),
            ));
        }
    }

    pub fn chat_room(&self) -> Option<ChatRoom> {
        Some(match self {
            Self::LobbyChat(_) => ChatRoom::Lobby,
            Self::TableChat(table, _) => ChatRoom::Table(*table),
            Self::TournamentChat(id, _) => ChatRoom::Tournament(*id),
            Self::GameChat { game, .. } => ChatRoom::Game(*game),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitedRecovery {
    /// XMage may already have the deck. Never infer acceptance from the opponent.
    Unconfirmed,
    /// Our seat is still sideboarding. Save the edits and let the player submit again.
    Retry,
}

pub enum Event {
    ChatFailed(ChatRoom, String),
    Connected(LobbySnapshot),
    /// The XMage session this connection holds, to give back to restore it after a restart.
    Session(String),
    ConnectionLost(String),
    Reconnected,
    Tables(Vec<Table>),
    LobbyChatReady(bool),
    LobbyChat(ChatEvent),
    LobbyChatSent,
    /// A line in the waiting room chat of one of your tables.
    TableChat(Uuid, ChatEvent),
    TableChatSent(Uuid),
    /// You no longer wait at a table: you left, or XMage closed it or didn't restore it.
    LeftTable {
        table: Uuid,
        message: Option<String>,
    },
    SeatsReordered,
    Players(RoomRoster),
    History(Vec<FinishedMatch>),
    ReplayFrame(Uuid, Arc<GameView>),
    ReplayDone(Uuid, String),
    Joined {
        seat: JoinedTable,
        owner: bool,
        chat_enabled: bool,
    },
    Seats(WaitingTable),
    OpenTournament {
        start: TournamentStart,
        chat_enabled: bool,
    },
    TournamentView(TournamentView),
    TournamentChat(Uuid, ChatEvent),
    TournamentChatSent(Uuid),
    TournamentOver(Uuid, String),
    TournamentClosed(Uuid),
    OpenDraft(DraftStart),
    DraftProgress {
        view: DraftProgress,
        deadline: Option<Instant>,
    },
    DraftPicked {
        draft: Uuid,
        position: (i64, i64),
        picks: Option<Vec<DraftCard>>,
    },
    DraftOver(Uuid),
    LimitedBuild {
        tournament: Uuid,
        table: Uuid,
        deadline: Instant,
        deck: Deck,
        sideboarding: bool,
    },
    LimitedSaved(Uuid),
    LimitedInterrupted(Uuid, LimitedRecovery),
    LimitedSubmitted(Uuid),
    LimitedClosed(Uuid),
    VerifiedDeck(StartedGame, Box<Deck>),
    OpenGame {
        start: StartedGame,
        deck: Option<Box<Deck>>,
        chat_enabled: bool,
        title: Option<String>,
    },
    Game(GameEvent),
    GameError(Uuid, String),
    GameResult(GameResult),
    CardList(Uuid, CardList),
    Answered(Uuid, i64),
    ActionSent(Uuid, PlayerAction),
    Request(UserRequest),
    RequestReplied(Uuid, i64),
    TextActionSent,
    PreferencesSent,
    ChatSent(Uuid),
    GameChat(Uuid, ChatEvent),
    Sideboard {
        game: Uuid,
        deadline: Instant,
        deck: Deck,
    },
    SideboardSubmitted(Uuid),
    /// A game closed: you left it, stopped watching it, or XMage didn't restore it. A
    /// tournament's own screen takes over again when `to_tournament` is set.
    GameClosed {
        game: Uuid,
        to_tournament: Option<Uuid>,
    },
    /// Back in the lobby, with a notice; `tournament_gone` when the connection no longer
    /// holds a tournament (a spectator view that didn't open leaves yours as it is).
    Returned {
        message: Option<String>,
        tournament_gone: bool,
    },
    Rejected(String),
    Notice(String),
    /// A message the server sends you (`SERVER_MESSAGE`, `SHOW_USERMESSAGE`): its title and
    /// words, shown until closed as the stock client's message dialog.
    ServerMessage {
        title: String,
        message: String,
    },
    Ended(Option<String>),
}

pub struct Session {
    commands: Sender<Request>,
    events: Receiver<Event>,
}

enum Place {
    Lobby,
    WaitingForWatch {
        table: Uuid,
        tournament: bool,
        deadline: Instant,
    },
}

/// Where the user is in the lobby, a running tournament, and every game open at once: games
/// played and watched run beside the lobby, so another table can be joined or watched.
struct Location {
    place: Place,
    /// Every table you wait at for its match or tournament to start, as the stock client keeps
    /// a waiting window open for each.
    waiting: Vec<WaitingSeat>,
    tournaments: Vec<RunningTournament>,
    games: Vec<ActiveGame>,
    /// Matches you left between their games, which XMage has no call for.
    left_between_games: LeftBetweenGames,
}

/// Matches left between their games. Every game XMage starts at such a table afterwards is
/// joined and quit as soon as it has begun, as Leave match does in a game, and never opens.
/// Quitting it earlier, while XMage still waits to start it, would only leave that game
/// (stock `GameSessionPlayer.quitGame` calls `Player.leave`, which leaves the match going);
/// once it has begun, `Player.quit` ends the match for you. The tables stay listed for the
/// session, so a match that goes on to another game is quit there too.
#[derive(Default)]
struct LeftBetweenGames {
    tables: Vec<Uuid>,
    /// Games joined to be quit at their first update, the first sign they began.
    games: Vec<Uuid>,
    /// Games whose quit failed once and was said so: it is tried again at each update, and
    /// said only once.
    failed: Vec<Uuid>,
}

impl LeftBetweenGames {
    fn forget(&mut self, game: Uuid) {
        self.games.retain(|kept| *kept != game);
        self.failed.retain(|kept| *kept != game);
    }
}

/// What a game joined only to be quit does with an update from it.
#[derive(Debug, PartialEq)]
enum LeavingStep {
    /// Not begun yet: XMage sends the game's first state as you join, before it starts it.
    Wait,
    /// Begun: a quit now ends the match for you.
    Quit,
    /// Over before it could be quit.
    Forget,
}

impl LeavingStep {
    fn after(update: &GameUpdate) -> Self {
        match update {
            // Updates, questions and what XMage tells the players while one of them is asked
            // (stock GameController.informOthers and informPersonal) come from a game that
            // has begun.
            GameUpdate::View
            | GameUpdate::Prompt(_)
            | GameUpdate::Status(_)
            | GameUpdate::Personal(_) => Self::Quit,
            GameUpdate::End(_) => Self::Forget,
            GameUpdate::Init => Self::Wait,
        }
    }
}

/// A table you wait at.
struct WaitingSeat {
    table: Uuid,
    start_deadline: Option<Instant>,
    deck: Option<Deck>,
    chat: Option<Uuid>,
    tournament: bool,
    /// Whether XMage seated you here again after a reconnect.
    restored: bool,
    /// How you created this match here, to open it again without a player.
    created: Option<Box<(MatchOptions, Deck)>>,
}

/// Where in the list you wait at the table.
fn seat_at(waiting: &[WaitingSeat], table: Uuid) -> Option<usize> {
    waiting.iter().position(|seat| seat.table == table)
}

/// Stops waiting at a table: it leaves the list, and its chat is left.
fn drop_seat(
    client: &mut Client,
    waiting: &mut Vec<WaitingSeat>,
    table: Uuid,
) -> Option<WaitingSeat> {
    let seat = waiting.remove(seat_at(waiting, table)?);
    if let Some(chat) = seat.chat {
        let _ = client.leave_chat(chat);
    }
    Some(seat)
}

struct RunningTournament {
    start: TournamentStart,
    deck: Option<Deck>,
    draft: Option<RunningDraft>,
    building: Option<PoolBuild>,
    chat: Option<Uuid>,
    ended: bool,
    /// Waiting, after a reconnect, for XMage to announce it again.
    restoring: bool,
}

struct RunningDraft {
    id: Uuid,
    last_booster: (i64, i64),
    available: Vec<Uuid>,
}

struct PoolBuild {
    table: Uuid,
    deadline: Instant,
    original: Deck,
}

impl RunningTournament {
    fn finish(&mut self) {
        self.ended = true;
        self.restoring = false;
        self.draft = None;
        self.building = None;
    }

    /// Tournament pairings aren't registered as room seats. On reconnect
    /// XMage may repeat only the standings, especially after submission.
    /// Never create an offer or extend a deadline from the standings.
    fn confirm_sideboards(
        &self,
        games: &mut [ActiveGame],
        guest: &str,
        view: &TournamentView,
        emit: &impl Fn(Event),
    ) {
        if self.ended || self.restoring || self.start.player.is_none() || view.id != self.start.id {
            return;
        }
        for game in games {
            let Some(status) = game.sideboard else {
                continue;
            };
            let interrupted = status == MatchSideboard::Limited && game.submission_uncertain;
            if !(game.restoring || interrupted)
                || !game.ended
                || game.start.player.is_none()
                || game.start.parent_table != Some(self.start.table)
            {
                continue;
            }
            let Some(seat) = view.sideboard_seat(
                game.start.table,
                (!game.is_between_games()).then_some(game.start.game),
                guest,
            ) else {
                continue;
            };
            // A lost submission may still be pending. In that case the server
            // still expects our deck, even if it did not repeat SIDEBOARD.
            if interrupted && seat.editing {
                game.submission_uncertain = false;
                emit(Event::LimitedInterrupted(
                    game.start.table,
                    LimitedRecovery::Retry,
                ));
            }
            if (seat.editing && status != MatchSideboard::Submitted)
                || (seat.opponent_editing
                    && (status == MatchSideboard::Submitted || game.submission_uncertain))
            {
                game.restoring = false;
            }
        }
    }

    fn publish_view(&mut self, view: TournamentView, emit: &impl Fn(Event)) {
        // XMage can send final standings without a separate TournamentOver.
        // Keep the tab, but never wait for the server to rejoin a finished event.
        if view.finished() {
            self.finish();
        }
        emit(Event::TournamentView(view));
    }

    fn begin_build(
        &mut self,
        offer: PoolOffer,
        sideboarding: bool,
        emit: &impl Fn(Event),
    ) -> Result<()> {
        let deck = offer.deck()?;
        let deadline = Instant::now() + Duration::from_secs(u64::from(offer.seconds));
        self.building = Some(PoolBuild {
            table: offer.table,
            deadline,
            original: deck.clone(),
        });
        self.draft = None;
        emit(Event::LimitedBuild {
            tournament: self.start.id,
            table: offer.table,
            deadline,
            deck,
            sideboarding,
        });
        Ok(())
    }

    fn draft_progress(
        &mut self,
        client: &mut Client,
        view: DraftProgress,
        emit: &impl Fn(Event),
    ) -> Result<()> {
        let Some(draft) = self.draft.as_mut().filter(|draft| draft.id == view.id) else {
            return Ok(());
        };
        let mut deadline = None;
        if let Some(pick) = &view.pick {
            if pick.picking && !pick.booster.is_empty() {
                if view.position <= draft.last_booster {
                    return Ok(());
                }
                client.booster_loaded(view.id)?;
                draft.last_booster = view.position;
                draft.available = pick.booster.iter().map(|card| card.id).collect();
                if pick.seconds > 0 {
                    deadline = Some(Instant::now() + Duration::from_secs(u64::from(pick.seconds)));
                }
            } else if view.position <= draft.last_booster {
                return Ok(());
            }
        }
        emit(Event::DraftProgress { view, deadline });
        Ok(())
    }

    fn pick(
        &mut self,
        client: &mut Client,
        draft_id: Uuid,
        position: (i64, i64),
        card: Uuid,
        hidden: &[Uuid],
        emit: &impl Fn(Event),
    ) -> Result<()> {
        let draft = self
            .draft
            .as_mut()
            .filter(|draft| draft.id == draft_id)
            .context("there is no active draft")?;
        ensure!(
            position == draft.last_booster && draft.available.contains(&card),
            "XMage has moved on from this booster"
        );
        let reply = client.pick_draft_card(draft_id, card, hidden)?;
        draft.available.clear();
        emit(Event::DraftPicked {
            draft: draft_id,
            position,
            picks: reply.map(|pick| pick.picks),
        });
        Ok(())
    }

    fn mark(
        &mut self,
        client: &mut Client,
        draft_id: Uuid,
        position: (i64, i64),
        card: Uuid,
    ) -> Result<()> {
        let draft = self
            .draft
            .as_ref()
            .filter(|draft| draft.id == draft_id)
            .context("there is no active draft")?;
        // A mark for a pack XMage has moved on from no longer matters.
        if position == draft.last_booster && draft.available.contains(&card) {
            client.mark_draft_card(draft_id, card)?;
        }
        Ok(())
    }

    fn save_deck(
        &mut self,
        client: &mut Client,
        table: Uuid,
        deck: Deck,
        pool: &Deck,
        submit: bool,
        emit: &impl Fn(Event),
    ) -> Result<()> {
        let build = self
            .building
            .as_ref()
            .filter(|building| building.table == table)
            .context("XMage is no longer accepting this deck")?;
        ensure!(
            Instant::now() < build.deadline,
            "the deck-building timer has expired"
        );
        ensure!(
            deck.section(crate::deck::Zone::Main).total()
                + deck.section(crate::deck::Zone::Sideboard).total()
                <= 2_000,
            "XMage accepts at most 2,000 cards per deck"
        );
        // After a restart XMage offers the deck as last saved: the first pool plus added
        // basics. The editor's first pool is then the one to keep; any other pool is not.
        let original = if offer_extends_pool(&build.original, pool) {
            pool
        } else {
            &build.original
        };
        validate_limited_pool(original, &deck)?;
        if submit {
            ensure!(
                deck.section(crate::deck::Zone::Main).total() >= 40,
                "a Limited deck needs at least 40 cards in its main deck"
            );
            let sent = client.submit_deck(table, &deck);
            // Stock saves the deck once it is sent, whatever the server answers.
            if let Some(Err(error)) = crate::auto_saves::save_limited_deck(&deck) {
                eprintln!("The submitted deck wasn't saved: {error}");
            }
            sent?;
            // A pairing's edits apply to that match. Keep the tournament's
            // registered deck for round one and later pairings.
            if table == self.start.table {
                self.deck = Some(deck);
            }
            self.building = None;
            emit(Event::LimitedSubmitted(table));
        } else {
            client.save_limited_deck(table, &deck)?;
        }
        Ok(())
    }
}

/// A submitted sideboard is still an open seat, but must never be resubmitted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MatchSideboard {
    Pending(Instant),
    /// The tournament owns the Limited pool, timer and submit action.
    Limited,
    Submitted,
}

struct ActiveGame {
    start: StartedGame,
    last_prompt: Option<i64>,
    last_request: Option<i64>,
    /// The open user requests, oldest first, as the game screen queues them, each with the
    /// action behind each of its buttons.
    pending_requests: VecDeque<UserRequest>,
    prompt: Option<(i64, GamePrompt, Arc<GameView>)>,
    view: Option<Arc<GameView>>,
    view_id: Option<i64>,
    chat: Option<Uuid>,
    deck: Option<Deck>,
    sideboard: Option<MatchSideboard>,
    /// An interrupted deckSubmit can have reached XMage. Never infer the
    /// accepted split from a player's marker, which clears before validation.
    submission_uncertain: bool,
    ended: bool,
    /// A completed match tab can stay open while a later round is in play.
    /// GAME_OVER alone also occurs before sideboarding.
    finished_match: bool,
    /// First time the callback queue drained with the tournament already over.
    final_standings_at: Option<Instant>,
    /// After a reconnect, until XMage announces the game again.
    restoring: bool,
}

impl ActiveGame {
    /// The action behind a button of an open request, any of them: they wait in a queue, and
    /// the screen shows the oldest first.
    fn request_answer(&self, message_id: i64, button: usize) -> Result<Option<PlayerAction>> {
        let request = self
            .pending_requests
            .iter()
            .find(|r| r.message_id == message_id)
            .context("the request is no longer open")?;
        request
            .buttons
            .get(button)
            .map(|(_, action)| *action)
            .context("that answer is not offered")
    }

    fn close_request(&mut self, message_id: i64) {
        self.pending_requests.retain(|r| r.message_id != message_id);
    }

    /// A match XMage restored while it is sideboarding, between games: XMage keeps no game of
    /// it, so this stands for the next one (its id is the table's) until that one starts.
    fn between_games(table: Uuid, parent_table: Option<Uuid>) -> Self {
        let mut game = Self::new(Self::sideboard_start(table, parent_table), None, None);
        game.ended = true;
        game
    }

    fn sideboard_start(table: Uuid, parent_table: Option<Uuid>) -> StartedGame {
        StartedGame {
            table,
            game: table,
            player: Some(Uuid::nil()),
            parent_table,
        }
    }

    fn is_between_games(&self) -> bool {
        self.start.game == self.start.table
    }

    fn new(start: StartedGame, chat: Option<Uuid>, deck: Option<Deck>) -> Self {
        Self {
            start,
            last_prompt: None,
            last_request: None,
            pending_requests: VecDeque::new(),
            prompt: None,
            view: None,
            view_id: None,
            chat,
            deck,
            sideboard: None,
            submission_uncertain: false,
            ended: false,
            finished_match: false,
            final_standings_at: None,
            restoring: false,
        }
    }

    fn end_game(&mut self) {
        self.ended = true;
        self.prompt = None;
        self.pending_requests.clear();
    }

    fn sideboarding(&mut self) {
        // A drop can hide GAME_OVER. An offer confirms the game is over,
        // even though the match will continue at the same table.
        self.end_game();
        self.submission_uncertain = false;
        self.restoring = false;
    }

    fn record_submission(&mut self, sent: &Result<()>) {
        match sent {
            Ok(()) => {
                self.submission_uncertain = false;
                self.sideboard = Some(MatchSideboard::Submitted);
            }
            Err(error) if error.is::<std::io::Error>() => self.submission_uncertain = true,
            Err(_) => {}
        }
    }

    /// XMage can restore a live game and announce the other table without
    /// repeating its SIDEBOARD. Only confirm an existing editor for our seat.
    /// Keep its deadline and submission state. A later offer still takes precedence.
    fn confirm_sideboard(&mut self, table: Uuid, state: &str, seated: bool) {
        if self.restoring
            && self.start.table == table
            && self.start.player.is_some()
            && self.ended
            && self.sideboard.is_some()
            && seated
            && state == "SIDEBOARDING"
        {
            self.restoring = false;
        }
    }

    fn prepare_restore(&mut self) {
        self.chat = None;
        self.prompt = None;
        self.restoring = !self.finished_match;
        self.final_standings_at = None;
    }

    fn received_result(&mut self, match_over: bool) {
        self.finished_match = match_over;
        if match_over {
            self.restoring = false;
        }
    }

    fn update(&mut self, event: GameEvent, emit: &impl Fn(Event)) {
        if event.game != self.start.game || self.ended {
            return;
        }
        if event.view.player != self.start.player {
            emit(Event::Notice(
                "XMage sent a game view for a different player.".into(),
            ));
            return;
        }
        if self.view_id.is_none_or(|id| event.message_id >= id) {
            if self
                .prompt
                .as_ref()
                .is_some_and(|(_, kind, asked)| kind.priority_expired(asked, &event.view))
            {
                self.prompt = None;
            }
            self.view = Some(Arc::clone(&event.view));
            self.view_id = Some(event.message_id);
        }
        match &event.kind {
            GameUpdate::Prompt(prompt) => {
                if self
                    .last_prompt
                    .is_some_and(|latest| event.message_id <= latest)
                {
                    if crate::wire::trace() {
                        eprintln!(
                            "[trace] prompt #{} passed over: #{:?} seen",
                            event.message_id, self.last_prompt
                        );
                    }
                    return;
                }
                self.last_prompt = Some(event.message_id);
                if self
                    .view
                    .as_ref()
                    .is_some_and(|now| prompt.priority_expired(&event.view, now))
                {
                    return;
                }
                self.prompt = Some((event.message_id, prompt.clone(), Arc::clone(&event.view)));
            }
            GameUpdate::End(_) => self.end_game(),
            _ => {}
        }
        emit(Event::Game(event));
    }

    fn answer(&mut self, client: &mut Client, message_id: i64, answer: Answer) -> Result<()> {
        let player = self
            .start
            .player
            .context("spectators cannot answer game prompts")?;
        if crate::wire::trace() {
            eprintln!(
                "[trace] answer #{message_id} {answer:?}; open: {:?}",
                self.prompt.as_ref().map(|(id, _, _)| *id)
            );
        }
        let (current_id, prompt, view) = self
            .prompt
            .as_ref()
            .context("XMage has no game prompt to answer")?;
        ensure!(
            *current_id == message_id && prompt.accepts(&answer, view, player),
            "XMage has updated the game prompt or the response is unavailable"
        );
        client.answer_game(self.start.game, player, answer)?;
        self.prompt = None;
        Ok(())
    }

    fn action(&mut self, client: &mut Client, action: PlayerAction) -> Result<()> {
        ensure!(!self.ended, "the game has ended");
        // Players and spectators alike may ask another player to show their hand; XMage asks
        // people and lets computers agree at once.
        if let PlayerAction::RequestHand(target) = action {
            let view = self
                .view
                .as_ref()
                .context("XMage has not initialized the game")?;
            ensure!(
                Some(target) != self.start.player
                    && view
                        .players
                        .iter()
                        .any(|entry| entry.id == target && !entry.left),
                "only another player still in the game can be asked to show their hand"
            );
            client.game_action(self.start.game, action)?;
            return Ok(());
        }
        let player = self
            .start
            .player
            .context("spectators cannot act in the game")?;
        let view = self
            .view
            .as_ref()
            .context("XMage has not initialized the game")?;
        match action {
            PlayerAction::Undo => ensure!(
                view.stack.is_empty()
                    && view
                        .players
                        .iter()
                        .any(|entry| entry.id == player && entry.undo_available),
                "XMage is not offering undo"
            ),
            PlayerAction::Rollback(turns) => ensure!(
                view.rollback_allowed
                    && view
                        .players
                        .iter()
                        .any(|entry| entry.id == player && entry.priority)
                    && (0..=3).contains(&turns),
                "the requested rollback is unavailable"
            ),
            PlayerAction::ApproveRollback
            | PlayerAction::DenyRollback
            | PlayerAction::AllowHand(_) => {
                anyhow::bail!("respond to the open request instead")
            }
            // XMage shows a deck or sideboard only for the requester's own seat or a computer.
            PlayerAction::ViewDeck(target) | PlayerAction::ViewSideboard(target) => ensure!(
                view.players
                    .iter()
                    .any(|entry| entry.id == target && (target == player || !entry.human)),
                "XMage shows decks only for your own seat and computer players"
            ),
            _ => {}
        }
        client.game_action(self.start.game, action)
    }
}

impl Session {
    pub fn start(
        context: egui::Context,
        server: String,
        guest: String,
        password: String,
        restore: String,
        preferences: GamePreferences,
    ) -> Result<Self> {
        let (commands, requests) = mpsc::channel();
        let (sender, events) = mpsc::channel();
        thread::Builder::new()
            .name("xmage-session".into())
            .spawn(move || {
                let emit = |event| {
                    let _ = sender.send(event);
                    context.request_repaint();
                };
                let result = run(
                    &server,
                    &guest,
                    &password,
                    &restore,
                    preferences,
                    &requests,
                    &emit,
                );
                emit(Event::Ended(result.err().map(|error| format!("{error:#}"))));
            })?;
        Ok(Self { commands, events })
    }

    /// A session with no server behind it, for tests that drive the lobby by its events: the
    /// sender passes events in as the connection would, the receiver takes what it asks.
    #[cfg(test)]
    pub fn detached() -> (Self, Sender<Event>, Receiver<Request>) {
        let (commands, requests) = mpsc::channel();
        let (sender, events) = mpsc::channel();
        (Self { commands, events }, sender, requests)
    }

    pub fn send(&self, request: Request) -> Result<()> {
        self.commands
            .send(request)
            .map_err(|_| anyhow::anyhow!("The XMage connection worker has stopped."))
    }

    pub fn next(&self) -> Result<Option<Event>> {
        match self.events.try_recv() {
            Ok(event) => Ok(Some(event)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                anyhow::bail!("The XMage connection worker ended unexpectedly.")
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    server: &str,
    guest: &str,
    password: &str,
    restore: &str,
    mut preferences: GamePreferences,
    requests: &Receiver<Request>,
    emit: &impl Fn(Event),
) -> Result<()> {
    // The session of a run that ended with Wait for me, which XMage may still hold: given
    // back, XMage restores its tables and games (stock MagePreferences restore sessions).
    let mut client = Client::connect_as(server, guest, password, restore, preferences)?;
    emit(Event::Session(client.restore_id().to_owned()));
    let mut location = Location {
        place: Place::Lobby,
        waiting: Vec::new(),
        tournaments: Vec::new(),
        games: Vec::new(),
        left_between_games: LeftBetweenGames::default(),
    };
    let mut restoring = false;
    let keep_games = loop {
        let mut error = match run_connected(
            &mut client,
            guest,
            requests,
            emit,
            &mut location,
            &mut preferences,
            restoring,
        ) {
            Ok(keep_games) => break keep_games,
            Err(error) => error,
        };
        let previous_session = client.restore_id().to_owned();
        // Leave the game and table attached to the server-side user until it restores them.
        drop(client);
        client = loop {
            emit(Event::ConnectionLost(format!("{error:#}")));
            loop {
                match requests.recv() {
                    Ok(Request::Reconnect) => break,
                    Ok(Request::CloseFinishedWatch(id)) => {
                        forget_finished_watch(&mut location.games, id);
                    }
                    Ok(Request::Disconnect { .. }) | Err(_) => return Ok(()),
                    Ok(request @ Request::SubmitLimitedDeck { .. }) => {
                        request.reject_during_restore(&location.games, emit)
                    }
                    Ok(_) => {}
                }
            }
            match Client::connect_as(server, guest, password, &previous_session, preferences) {
                Ok(client) => break client,
                Err(failed) => error = failed,
            }
        };
        emit(Event::Session(client.restore_id().to_owned()));
        restoring = true;
    };
    if keep_games {
        // Wait for me: nothing is left and the lease isn't ended, so XMage keeps the user,
        // their tables and games until its reconnect time runs out, as when the stock
        // client hides its session from the server on leaving.
        drop(client);
        return Ok(());
    }
    let Location {
        waiting,
        tournaments,
        games,
        ..
    } = location;
    let mut leave = Ok(());
    for seat in &waiting {
        if let Err(error) = client.leave_table(seat.table) {
            leave = Err(error);
        }
        if let Some(chat) = seat.chat {
            let _ = client.leave_chat(chat);
        }
    }
    for game in &games {
        if game.start.player.is_none() {
            let _ = client.stop_watching(game.start.game);
        }
        if let Some(chat) = game.chat {
            let _ = client.leave_chat(chat);
        }
    }
    for chat in tournaments.iter().filter_map(|event| event.chat) {
        let _ = client.leave_chat(chat);
    }
    let disconnect = client.disconnect();
    leave.and(disconnect)
}

/// What a connection keeps between rounds of its loop, besides where you are.
struct Connection {
    replays: Sessions,
    /// The lobby as last read.
    snapshot: LobbySnapshot,
    /// The lobby's chat room, once joined.
    lobby_chat: Option<Uuid>,
    refresh_at: Instant,
    seats_refresh_at: Instant,
    tournament_refresh_at: Instant,
    /// Views of games XMage hasn't announced yet, kept until it does.
    early_views: VecDeque<GameEvent>,
    /// Draft picks that came before their draft's start.
    early_draft: VecDeque<DraftProgress>,
    /// While XMage restores what you had open after a reconnect: when to stop waiting for it.
    restore_deadline: Option<Instant>,
}

impl Location {
    /// Where you are, as the request and callback handlers take it.
    fn here(&mut self) -> Where<'_> {
        Where {
            place: &mut self.place,
            waiting: &mut self.waiting,
            tournaments: &mut self.tournaments,
            games: &mut self.games,
            left_between_games: &mut self.left_between_games,
        }
    }
}

fn run_connected(
    client: &mut Client,
    guest: &str,
    requests: &Receiver<Request>,
    emit: &impl Fn(Event),
    location: &mut Location,
    preferences: &mut GamePreferences,
    restoring: bool,
) -> Result<bool> {
    let snapshot = client.lobby_snapshot()?;
    emit(Event::Connected(snapshot.clone()));
    let lobby_chat = match client.join_lobby(guest) {
        Ok(chat) => Some(chat),
        Err(error) => {
            emit(Event::Notice(format!(
                "Could not join lobby chat. {error:#}"
            )));
            None
        }
    };
    emit(Event::LobbyChatReady(lobby_chat.is_some()));
    let mut state = Connection {
        replays: Sessions::default(),
        snapshot,
        lobby_chat,
        refresh_at: Instant::now() + LOBBY_REFRESH,
        seats_refresh_at: Instant::now() + SEAT_REFRESH,
        tournament_refresh_at: Instant::now() + TOURNAMENT_REFRESH,
        early_views: VecDeque::new(),
        early_draft: VecDeque::new(),
        restore_deadline: None,
    };
    if restoring {
        begin_restore(client, emit, location.here(), &mut state)?;
    }

    loop {
        client.keepalive()?;
        // A tournament may finish after the first reconnect lookup, without
        // another callback. Keep polling standings during the restore too.
        if Instant::now() >= state.tournament_refresh_at {
            refresh_tournaments(
                &mut location.tournaments,
                Some((&mut location.games, guest)),
                |id| client.tournament_view(id),
                emit,
            )?;
            state.tournament_refresh_at = Instant::now() + TOURNAMENT_REFRESH;
        }

        for _ in 0..16 {
            let Some(event) = client.next_callback(Duration::ZERO)? else {
                if state.restore_deadline.is_some() {
                    retire_final_pairings(location, Instant::now(), emit);
                }
                break;
            };
            on_callback(client, guest, emit, location.here(), &mut state, event)?;
        }

        // A callback can restore one table while the others are still pending.
        // Only release the UI once, after processing all kinds of callbacks.
        finish_restore(location, &mut state.restore_deadline, emit);
        for game in state.replays.expired(Instant::now()) {
            finish_replay(
                client,
                &mut state.replays,
                emit,
                game,
                "XMage did not answer the replay request.".into(),
                true,
            );
        }
        let request = match requests.recv_timeout(WORKER_TICK) {
            Ok(Request::Disconnect { keep_games }) => {
                for game in state.replays.games() {
                    let _ = client.replay(game, ReplayCommand::Stop);
                }
                return Ok(keep_games);
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(false),
            Ok(request) => Some(request),
            Err(RecvTimeoutError::Timeout) => None,
        };
        if let Some(request) = request {
            // A replay has its own cursor and timeout. Dropping Open or a seek while
            // live tables restore would leave the tab waiting for a callback forever.
            if let Request::Replay(game, command) = request {
                send_replay(client, &mut state.replays, emit, game, command);
                continue;
            }
            if let Request::CloseFinishedWatch(id) = request {
                if let Some(chat) = forget_finished_watch(&mut location.games, id) {
                    let _ = client.leave_chat(chat);
                }
                continue;
            }
            if state.restore_deadline.is_some() {
                request.reject_during_restore(&location.games, emit);
                continue;
            }
            if matches!(request, Request::Reconnect) {
                continue;
            }
            let submitting_limited = matches!(request, Request::SubmitLimitedDeck { .. });
            let room = request.chat_room();
            let updated = match &request {
                Request::GamePreferences(updated) => Some(*updated),
                _ => None,
            };
            let result = handle_request(
                client,
                guest,
                &state.snapshot,
                location.here(),
                emit,
                request,
            );
            if let Err(error) = result {
                // An older standings update may still be queued on the separate
                // callback socket. Never use it to authorize writes after a lost
                // submit reply. Rejoin before looking at another update.
                if submitting_limited && error.is::<std::io::Error>() {
                    return Err(error);
                }
                let message = format!("{error:#}");
                emit(match room {
                    Some(room) => Event::ChatFailed(room, message),
                    None => Event::Rejected(message),
                });
            } else if let Some(updated) = updated {
                *preferences = updated;
            }
            state.refresh_at = Instant::now();
            state.seats_refresh_at = Instant::now();
        }

        match state.restore_deadline {
            Some(deadline) => {
                if Instant::now() >= deadline {
                    end_restore(client, emit, location.here(), &mut state);
                }
            }
            None => {
                if Instant::now() >= state.seats_refresh_at && !location.waiting.is_empty() {
                    refresh_seats(client, emit, &mut location.waiting)?;
                    state.seats_refresh_at = Instant::now() + SEAT_REFRESH;
                }
                if Instant::now() >= state.refresh_at {
                    refresh_place(client, emit, location.here(), &mut state)?;
                }
            }
        }
    }
}

fn refresh_tournaments(
    tournaments: &mut [RunningTournament],
    mut seats: Option<(&mut [ActiveGame], &str)>,
    mut lookup: impl FnMut(Uuid) -> Result<Option<TournamentView>>,
    emit: &impl Fn(Event),
) -> Result<()> {
    for event in tournaments.iter_mut().filter(|event| !event.ended) {
        if let Some(view) = lookup(event.start.id)? {
            // The first standings lookup can race the sideboard notification.
            if let Some((games, guest)) = &mut seats {
                event.confirm_sideboards(games, guest, &view, emit);
            }
            event.publish_view(view, emit);
        }
    }
    Ok(())
}

/// A spectator request that XMage already rejected cannot produce a start callback.
/// Remove just that tab before deciding whether to wait for any other tables.
fn restore_tournaments(
    tournaments: &mut Vec<RunningTournament>,
    mut watch: impl FnMut(Uuid) -> Result<bool>,
    emit: &impl Fn(Event),
) -> Result<()> {
    let mut i = 0;
    while i < tournaments.len() {
        let event = &mut tournaments[i];
        event.chat = None;
        event.restoring = !event.ended;
        if event.restoring && event.start.player.is_none() && !watch(event.start.table)? {
            emit(Event::TournamentClosed(event.start.id));
            emit(Event::Notice(
                "XMage declined the request to reopen tournament standings.".into(),
            ));
            tournaments.remove(i);
        } else {
            event.draft = None;
            i += 1;
        }
    }
    Ok(())
}

/// Closing a result must not watch the following game on the next reconnect.
/// Only an ended spectator tab can be removed this way, never a player's match.
fn forget_finished_watch(games: &mut Vec<ActiveGame>, id: Uuid) -> Option<Uuid> {
    let index = games
        .iter()
        .position(|g| g.start.game == id && g.ended && g.start.player.is_none())?;
    games.remove(index).chat
}

/// A spectator can still be watching a best-of-three between games. Only
/// a definitive refusal retires a watch. Propagate transport errors so
/// the next reconnect can try the same watches again.
fn restore_games(
    games: &mut Vec<ActiveGame>,
    mut watch: impl FnMut(Uuid) -> Result<bool>,
    emit: &impl Fn(Event),
) -> Result<()> {
    let mut i = 0;
    while i < games.len() {
        let game = &mut games[i];
        game.prepare_restore();
        if game.restoring && game.start.player.is_none() && !watch(game.start.table)? {
            game.restoring = false;
            // Watchers receive GAME_OVER but no match summary. Keep an
            // ended view and retry next time. XMage also declines watches
            // during sideboarding, before the next game starts.
            if !game.ended {
                emit(Event::GameClosed {
                    game: game.start.game,
                    to_tournament: None,
                });
                emit(Event::Notice(
                    "XMage declined the request to reopen a watched game.".into(),
                ));
                games.remove(i);
                continue;
            }
        }
        i += 1;
    }
    Ok(())
}

/// A player can have only one pairing in a tournament round. A new
/// pairing proves a prior one ended even if the outage hid its result.
/// Retire that stale screen without sending a quit or inventing a score.
fn retire_previous_pairing(
    games: &mut Vec<ActiveGame>,
    start: &StartedGame,
    emit: &impl Fn(Event),
) {
    let Some(parent) = start.parent_table.filter(|id| !id.is_nil()) else {
        return;
    };
    if start.player.is_none() {
        return;
    }
    games.retain(|game| {
        if game.restoring
            && game.start.player.is_some()
            && game.start.parent_table == Some(parent)
            && game.start.table != start.table
        {
            emit(Event::GameClosed {
                game: game.start.game,
                to_tournament: None,
            });
            return false;
        }
        true
    });
}

/// Reopen watches and wait only for tables that can still be active.
fn begin_restore(
    client: &mut Client,
    emit: &impl Fn(Event),
    here: Where<'_>,
    state: &mut Connection,
) -> Result<()> {
    let Where {
        place,
        waiting,
        tournaments,
        games,
        ..
    } = here;
    // An event may have finished while offline. Check for final standings
    // before requesting a watch or waiting for a player session to resume.
    refresh_tournaments(tournaments, None, |id| client.tournament_view(id), emit)?;
    restore_tournaments(
        tournaments,
        |table| client.request_watch_tournament(table),
        emit,
    )?;
    restore_games(games, |table| client.request_watch_table(table), emit)?;
    // Every table you wait at waits for XMage to seat you again.
    for seat in waiting.iter_mut() {
        seat.start_deadline = None;
        seat.chat = None;
        seat.restored = false;
    }
    resume_watch(place, tournaments.is_empty(), emit, |table, tournament| {
        if tournament {
            client.request_watch_tournament(table)
        } else {
            client.request_watch_table(table)
        }
    })?;
    state.restore_deadline = Some(Instant::now() + START_TIMEOUT);
    Ok(())
}

fn retire_final_pairings(location: &mut Location, now: Instant, emit: &impl Fn(Event)) {
    // A player can miss both GAME_OVER and END_GAME_INFO. Final standings
    // prove the pairing is gone. Close only its stale screen without
    // quitting or inventing a game summary. Earlier results stay readable.
    location.games.retain_mut(|game| {
        if game.restoring
            && game.start.player.is_some()
            && let Some(parent) = game.start.parent_table.filter(|id| !id.is_nil())
            && let Some(event) = location
                .tournaments
                .iter()
                .find(|event| event.ended && event.start.table == parent)
        {
            let since = *game.final_standings_at.get_or_insert(now);
            if now.duration_since(since) < RESULT_GRACE {
                return true;
            }
            emit(Event::GameClosed {
                game: game.start.game,
                to_tournament: Some(event.start.id),
            });
            return false;
        }
        true
    });
}

fn finish_restore(location: &Location, deadline: &mut Option<Instant>, emit: &impl Fn(Event)) {
    if deadline.is_some()
        && matches!(location.place, Place::Lobby)
        && location.waiting.iter().all(|seat| seat.restored)
        && all_restored(&location.games, &location.tournaments)
    {
        *deadline = None;
        emit(Event::Reconnected);
    }
}

/// The restore's deadline passed: games XMage didn't announce again are gone, and the others
/// keep running.
fn end_restore(
    client: &mut Client,
    emit: &impl Fn(Event),
    here: Where<'_>,
    state: &mut Connection,
) {
    let Where {
        place,
        waiting,
        tournaments,
        games,
        ..
    } = here;
    for game in games
        .iter()
        .filter(|g| g.restoring && g.start.player.is_some() && g.sideboard.is_some())
    {
        // A Limited editor belongs to the event even when its finished
        // game panel was already closed, or the player restarted between games.
        if let Some(event) = tournaments
            .iter_mut()
            .find(|e| Some(e.start.table) == game.start.parent_table)
        {
            if event
                .building
                .as_ref()
                .is_some_and(|pool| pool.table == game.start.table)
            {
                event.building = None;
            }
            emit(Event::LimitedClosed(game.start.table));
        }
    }
    let lost: Vec<Uuid> = games
        .iter()
        .filter(|game| game.restoring)
        .map(|game| game.start.game)
        .collect();
    games.retain(|game| !game.restoring);
    for game in lost {
        emit(Event::GameClosed {
            game,
            to_tournament: None,
        });
        emit(Event::Notice("XMage did not restore a game.".into()));
    }
    let lost: Vec<Uuid> = waiting
        .iter()
        .filter(|seat| !seat.restored)
        .map(|seat| seat.table)
        .collect();
    for table in lost {
        drop_seat(client, waiting, table);
        emit(Event::LeftTable {
            table,
            message: Some("XMage did not restore a table you waited at.".into()),
        });
    }
    let lost = tournament_lost(tournaments);
    if !matches!(place, Place::Lobby) || lost {
        *place = Place::Lobby;
        if lost {
            tournaments.retain(|event| {
                if event.restoring {
                    emit(Event::TournamentClosed(event.start.id));
                }
                !event.restoring
            });
        }
        emit(Event::Returned {
            message: Some("XMage did not restore the active table.".into()),
            tournament_gone: tournaments.is_empty(),
        });
    }
    state.restore_deadline = None;
    state.early_views.clear();
    emit(Event::Reconnected);
}

/// Only tournaments still awaiting their own callback are lost at the deadline.
fn tournament_lost(tournaments: &[RunningTournament]) -> bool {
    tournaments.iter().any(|event| event.restoring)
}

/// Every open game and tournament must come back before the restore can finish.
fn all_restored(games: &[ActiveGame], tournaments: &[RunningTournament]) -> bool {
    games.iter().all(|game| !game.restoring) && !tournament_lost(tournaments)
}

/// Each table you wait at: its seats, or that XMage closed it.
fn refresh_seats(
    client: &mut Client,
    emit: &impl Fn(Event),
    waiting: &mut Vec<WaitingSeat>,
) -> Result<()> {
    let mut closed = Vec::new();
    for seat in waiting.iter_mut() {
        if seat
            .start_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            seat.start_deadline = None;
            emit(Event::Rejected(
                "The match-start callback has not arrived. Waiting for XMage.".into(),
            ));
        }
        match client
            .waiting_table(seat.table)
            .context("refreshing table seats")?
        {
            Some(table) => emit(Event::Seats(table)),
            None if seat.start_deadline.is_none() => closed.push(seat.table),
            None => {}
        }
    }
    for table in closed {
        drop_seat(client, waiting, table);
        emit(Event::LeftTable {
            table,
            message: Some("XMage closed the table.".into()),
        });
    }
    Ok(())
}

/// The lobby's tables, or the end of the wait for a spectator view.
fn refresh_place(
    client: &mut Client,
    emit: &impl Fn(Event),
    here: Where<'_>,
    state: &mut Connection,
) -> Result<()> {
    let Where { place, waiting, .. } = here;
    match place {
        Place::Lobby => {
            // Views of a game starting at a table you wait at may come before XMage
            // announces the game; they are kept until it does.
            if waiting.is_empty() {
                state.early_views.clear();
            }
            client
                .refresh_lobby(&mut state.snapshot)
                .context("refreshing the lobby")?;
            emit(Event::Tables(state.snapshot.tables.clone()));
            state.refresh_at = Instant::now() + LOBBY_REFRESH;
        }
        Place::WaitingForWatch { deadline, .. } => {
            if Instant::now() >= *deadline {
                *place = Place::Lobby;
                emit(Event::Rejected(
                    "XMage did not open the requested spectator view.".into(),
                ));
            } else {
                state.refresh_at = *deadline;
            }
        }
    }
    Ok(())
}

fn finish_replay(
    client: &mut Client,
    sessions: &mut Sessions,
    emit: &impl Fn(Event),
    game: Uuid,
    message: String,
    stop: bool,
) {
    if sessions.request(game, ReplayCommand::Stop) {
        if stop {
            let _ = client.replay(game, ReplayCommand::Stop);
        }
        emit(Event::ReplayDone(game, message));
    }
}

fn send_replay(
    client: &mut Client,
    sessions: &mut Sessions,
    emit: &impl Fn(Event),
    game: Uuid,
    command: ReplayCommand,
) {
    if sessions.request(game, command)
        && let Err(error) = client.replay(game, command)
    {
        let message = format!("Replay failed. {error:#}");
        if command == ReplayCommand::Stop {
            emit(Event::Notice(message));
        } else {
            finish_replay(
                client,
                sessions,
                emit,
                game,
                message,
                command != ReplayCommand::Open,
            );
        }
    }
}

/// One callback from XMage.
fn on_callback(
    client: &mut Client,
    guest: &str,
    emit: &impl Fn(Event),
    here: Where<'_>,
    state: &mut Connection,
    event: Callback,
) -> Result<()> {
    let Where {
        place,
        waiting,
        tournaments,
        games,
        left_between_games,
    } = here;
    match event {
        Callback::Replay(game, response) => match response {
            ReplayResponse::Ready => {
                send_replay(client, &mut state.replays, emit, game, ReplayCommand::Start)
            }
            ReplayResponse::Initial(view) if state.replays.frame(game, true) => {
                emit(Event::ReplayFrame(game, view))
            }
            ReplayResponse::Update(view) if state.replays.frame(game, false) => {
                emit(Event::ReplayFrame(game, view))
            }
            ReplayResponse::Done(message) => {
                finish_replay(client, &mut state.replays, emit, game, message, false)
            }
            ReplayResponse::Failed(message) => {
                finish_replay(client, &mut state.replays, emit, game, message, true)
            }
            _ => {}
        },
        Callback::Notice { title, message } => emit(Event::ServerMessage { title, message }),
        // XMage also announces each tournament pairing's table this way; those aren't seats to
        // wait at. A restored seat comes before its tournament (User.onReconnect: tables first).
        Callback::Joined(seat)
            if (state.restore_deadline.is_some()
                && (seat_at(waiting, seat.table).is_some()
                    || games.iter().any(|g| {
                        g.restoring && g.start.table == seat.table && g.sideboard.is_some()
                    })))
                || (matches!(place, Place::Lobby) && tournaments.is_empty()) =>
        {
            let Some(details) = client.waiting_table(seat.table)? else {
                return Ok(());
            };
            if state.restore_deadline.is_some() && details.table.id == seat.table {
                let seated = details.players.iter().flatten().any(|name| name == guest);
                for game in games.iter_mut() {
                    game.confirm_sideboard(seat.table, &details.table.state, seated);
                }
            }
            if !details.table.is_waiting() {
                return Ok(());
            }
            let deck = seat_at(waiting, seat.table).and_then(|index| waiting[index].deck.take());
            enter_waiting(client, guest, waiting, seat, deck, emit);
            emit(Event::Seats(details));
        }
        Callback::TournamentStarted(start)
            if seat_at(waiting, start.table).is_some()
                || matches!(place, Place::WaitingForWatch { table, .. } if start.player.is_none() && start.table == *table)
                || (state.restore_deadline.is_some()
                    && tournaments.iter().any(|event| event.start.id == start.id))
                || (start.player.is_some()
                    && !tournaments.iter().any(|event| event.start.id == start.id)
                    && matches!(place, Place::Lobby)) =>
        {
            tournament_started(
                client,
                guest,
                emit,
                Where {
                    place,
                    waiting,
                    tournaments,
                    games,
                    left_between_games,
                },
                start,
            )?;
        }
        Callback::TournamentView(view) => {
            if let Some(event) = tournaments
                .iter_mut()
                .find(|event| event.start.id == view.id)
            {
                event.confirm_sideboards(games, guest, &view, emit);
                event.publish_view(view, emit);
            }
        }
        Callback::TournamentOver { id, message } => {
            if let Some(event) = tournaments.iter_mut().find(|event| event.start.id == id) {
                event.finish();
                emit(Event::TournamentOver(id, message));
            }
        }
        Callback::DraftStarted(start) => {
            if let Some(event) = tournaments.iter_mut().find(|event| {
                event.start.table == start.table && event.start.player == Some(start.player)
            }) {
                event.restoring = false;
                client.join_draft(start.id)?;
                event.draft = Some(RunningDraft {
                    id: start.id,
                    last_booster: (0, 0),
                    available: Vec::new(),
                });
                emit(Event::OpenDraft(start));
                for _ in 0..state.early_draft.len() {
                    let view = state.early_draft.pop_front().unwrap();
                    if view.id == start.id {
                        event.draft_progress(client, view, emit)?;
                    } else {
                        state.early_draft.push_back(view);
                    }
                }
            }
        }
        Callback::DraftProgress(view) => {
            if let Some(event) = tournaments.iter_mut().find(|event| {
                event
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.id == view.id)
            }) {
                event.draft_progress(client, view, emit)?;
            } else if state.early_draft.len() < 12 {
                state.early_draft.push_back(view);
            }
        }
        Callback::DraftOver(id) => {
            if let Some(event) = tournaments
                .iter_mut()
                .find(|event| event.draft.as_ref().is_some_and(|draft| draft.id == id))
            {
                event.draft = None;
                emit(Event::DraftOver(id));
            }
        }
        Callback::Construct(offer) => {
            if let Some(event) = tournaments
                .iter_mut()
                .find(|event| event.start.player.is_some() && event.start.table == offer.table)
            {
                event.begin_build(offer, false, emit)?;
            }
        }
        Callback::Started(start)
            if start.player.is_some() && left_between_games.tables.contains(&start.table) =>
        {
            // A game of a match you left between its games: joined, so XMage starts it, and
            // quit once it has begun.
            if left_between_games.games.contains(&start.game) {
                return Ok(());
            }
            match client.join_game(start.game) {
                Ok(()) => left_between_games.games.push(start.game),
                Err(error) => emit(Event::Notice(format!(
                    "Could not leave the match's next game: {error:#}"
                ))),
            }
        }
        Callback::Game(event) if left_between_games.games.contains(&event.game) => {
            match LeavingStep::after(&event.kind) {
                LeavingStep::Wait => {}
                // Kept until the quit is sent, so the next update tries again if it fails.
                LeavingStep::Quit => match client.quit_match(event.game) {
                    Ok(()) => left_between_games.forget(event.game),
                    Err(error) if !left_between_games.failed.contains(&event.game) => {
                        left_between_games.failed.push(event.game);
                        emit(Event::Notice(format!(
                            "Could not leave the match's next game: {error:#}"
                        )));
                    }
                    Err(_) => {}
                },
                LeavingStep::Forget => left_between_games.forget(event.game),
            }
        }
        Callback::Started(start) if accepts_start(place, waiting, tournaments, games, &start) => {
            game_started(
                client,
                guest,
                emit,
                Where {
                    place,
                    waiting,
                    tournaments,
                    games,
                    left_between_games,
                },
                state,
                start,
            )?;
        }
        Callback::Game(event) => {
            match games
                .iter_mut()
                .find(|game| game.start.game == event.game && !game.restoring)
            {
                Some(game) => game.update(event, emit),
                None => {
                    if state.early_views.len() >= 16 {
                        state.early_views.pop_front();
                    }
                    state.early_views.push_back(event);
                }
            }
        }
        Callback::GameIssue { game, message }
            if games.iter().any(|active| active.start.game == game) =>
        {
            emit(Event::Notice(message));
        }
        Callback::GameError { game, message }
            if games.iter().any(|active| active.start.game == game) =>
        {
            emit(Event::GameError(game, message));
        }
        Callback::GameResult(result) => {
            if let Some(game) = games.iter_mut().find(|g| g.start.game == result.game) {
                game.received_result(result.match_over());
                emit(Event::GameResult(result));
            }
        }
        Callback::DeckView(offer) => deck_view(games, guest, emit, offer),
        Callback::SideboardView {
            table,
            game: game_id,
            player,
        } => {
            if let Some(game) = games
                .iter()
                .find(|game| game.start.table == table && game.start.game == game_id)
                && let Some(seat) = game
                    .view
                    .as_ref()
                    .and_then(|view| view.players.iter().find(|seat| seat.id == player))
            {
                emit(Event::CardList(
                    game.start.game,
                    CardList::sideboard(seat, game.start.player == Some(player)),
                ));
            }
        }
        Callback::Chat(event) if games.iter().any(|game| game.chat == Some(event.room)) => {
            if let Some(game) = games.iter().find(|game| game.chat == Some(event.room)) {
                emit(Event::GameChat(game.start.game, event));
            }
        }
        Callback::Chat(event) if waiting.iter().any(|seat| seat.chat == Some(event.room)) => {
            if let Some(seat) = waiting.iter().find(|seat| seat.chat == Some(event.room)) {
                emit(Event::TableChat(seat.table, event));
            }
        }
        Callback::Chat(event) if Some(event.room) == state.lobby_chat => {
            emit(Event::LobbyChat(event))
        }
        Callback::Chat(message)
            if tournaments
                .iter()
                .any(|event| event.chat == Some(message.room)) =>
        {
            let event = tournaments
                .iter()
                .find(|event| event.chat == Some(message.room))
                .unwrap();
            emit(Event::TournamentChat(event.start.id, message));
        }
        Callback::Request(request) => {
            if let Some(game) = games
                .iter_mut()
                .find(|game| game.start.game == request.game)
                && !game.ended
                && game.start.player.is_some()
                && game.last_request.is_none_or(|id| request.message_id > id)
            {
                game.last_request = Some(request.message_id);
                request.clone().enqueue(&mut game.pending_requests);
                emit(Event::Request(request));
            }
        }
        Callback::Sideboard(offer)
            if left_between_games.tables.contains(&offer.table)
                && !games.iter().any(|game| game.start.table == offer.table) =>
        {
            // Left before XMage offered the sideboard: the offered deck goes in at once, so
            // the next game, quit once it begins, doesn't wait out the timer.
            if let Err(error) = offer
                .deck()
                .and_then(|deck| client.submit_sideboard(offer.table, &deck))
            {
                emit(Event::Notice(format!(
                    "Could not leave the match's next game: {error:#}"
                )));
            }
        }
        Callback::Sideboard(offer) => sideboard_offer(
            emit,
            Where {
                place,
                waiting,
                tournaments,
                games,
                left_between_games,
            },
            offer,
        )?,
        _ => {}
    }
    Ok(())
}

/// A tournament you joined, watch or had open before a reconnect starts: its screen opens,
/// with the deck you joined with.
fn tournament_started(
    client: &mut Client,
    guest: &str,
    emit: &impl Fn(Event),
    here: Where<'_>,
    start: TournamentStart,
) -> Result<()> {
    let Where {
        place,
        waiting,
        tournaments,
        games,
        ..
    } = here;
    // Keep the seat, standings and pending watch available for retry until
    // the chat RPC succeeds, even if the connection drops a second time.
    let previous = tournaments
        .iter()
        .position(|event| event.start.id == start.id);
    if let Some(index) = previous
        && let Some(chat) = tournaments[index].chat.take()
    {
        let _ = client.leave_chat(chat);
    }
    let chat = client.join_tournament_chat(start.id, guest)?;
    let mut deck = drop_seat(client, waiting, start.table).and_then(|seat| seat.deck);
    let mut building = None;
    if let Some(index) = previous {
        let old = tournaments.remove(index);
        deck = deck.or(old.deck);
        // Keep only a pairing's pool until its seat is checked below.
        building = old.building.filter(|pool| {
            games.iter().any(|g| {
                g.start.table == pool.table
                    && g.start.parent_table == Some(start.table)
                    && g.sideboard == Some(MatchSideboard::Limited)
            })
        });
    }
    if matches!(place, Place::WaitingForWatch {table,..} if *table == start.table) {
        *place = Place::Lobby;
    }
    tournaments.push(RunningTournament {
        start,
        deck,
        draft: None,
        building,
        chat,
        ended: false,
        restoring: false,
    });
    emit(Event::OpenTournament {
        start,
        chat_enabled: chat.is_some(),
    });
    if start.player.is_some() {
        client.join_tournament_session(start.id)?;
    }
    let event = tournaments.last_mut().unwrap();
    if let Some(view) = client.tournament_view(start.id)? {
        event.confirm_sideboards(games, guest, &view, emit);
        event.publish_view(view, emit);
    }
    Ok(())
}

/// A game starts that you play or watch: it opens with its chat and the deck it was joined
/// with, taking any views that came before it.
fn game_started(
    client: &mut Client,
    guest: &str,
    emit: &impl Fn(Event),
    here: Where<'_>,
    state: &mut Connection,
    start: StartedGame,
) -> Result<()> {
    let Where {
        place,
        waiting,
        tournaments,
        games,
        ..
    } = here;
    // A match's next game replaces its finished one at the same table.
    let previous = games.iter().position(|game| {
        game.start.table == start.table && game.start.player.is_some() == start.player.is_some()
    });
    // The table you waited at gives the deck, and you no longer wait there.
    let seated = drop_seat(client, waiting, start.table);
    // A Limited timer can run out after an interrupted submit. Only the
    // server knows which autosave made it into a game without an acknowledgement.
    let verify = previous.is_some_and(|i| {
        games[i].submission_uncertain || games[i].sideboard == Some(MatchSideboard::Limited)
    });
    let deck = if verify || start.player.is_none() {
        None
    } else {
        seated
            .and_then(|seat| seat.deck)
            .or_else(|| previous.and_then(|i| games[i].deck.clone()))
            .or_else(|| {
                tournaments
                    .iter()
                    .find(|event| Some(event.start.table) == start.parent_table)
                    .and_then(|event| event.deck.clone())
            })
    };
    let from_place = matches!(place, Place::WaitingForWatch { table, .. } if *table == start.table);
    if let Some(chat) = previous.and_then(|index| games[index].chat) {
        let _ = client.leave_chat(chat);
    }
    let chat = match client.join_game_chat(start.game, guest) {
        Ok(chat) => chat,
        Err(error) => {
            emit(Event::Notice(format!(
                "Could not join match chat: {error:#}"
            )));
            None
        }
    };
    if start.player.is_none() {
        if !client.watch_game(start.game)? {
            if let Some(chat) = chat {
                let _ = client.leave_chat(chat);
            }
            if from_place {
                *place = Place::Lobby;
            }
            if let Some(index) = previous {
                let lost = games.remove(index);
                emit(Event::GameClosed {
                    game: lost.start.game,
                    to_tournament: None,
                });
            }
            if from_place && state.restore_deadline.is_some() {
                emit(Event::Returned {
                    message: None,
                    tournament_gone: tournaments.is_empty(),
                });
            }
            emit(Event::Rejected(
                "XMage declined the game watch request".into(),
            ));
            return Ok(());
        }
    } else {
        client
            .join_game(start.game)
            .context("joining the game announced by XMage")?;
    }
    let game_parent = start.parent_table;
    let mut game = ActiveGame::new(start, chat, deck);
    game.submission_uncertain = verify;
    emit(Event::OpenGame {
        start,
        // The worker has the accepted deck for this seat, including any sideboarding.
        deck: game.deck.clone().map(Box::new),
        chat_enabled: chat.is_some(),
        title: state
            .snapshot
            .tables
            .iter()
            .find(|table| table.id == start.table)
            .map(|table| table.display_name().to_owned()),
    });
    let (own, others): (VecDeque<_>, VecDeque<_>) = state
        .early_views
        .drain(..)
        .partition(|event: &GameEvent| event.game == start.game);
    state.early_views = others;
    for event in own {
        game.update(event, emit);
    }
    match previous {
        Some(index) => {
            let replaced = std::mem::replace(&mut games[index], game);
            // The stand-in of a restored sideboarding has no screen; its sideboarding ends.
            if replaced.is_between_games() {
                emit(Event::GameClosed {
                    game: replaced.start.game,
                    to_tournament: None,
                });
            }
        }
        None => games.push(game),
    }
    if from_place {
        *place = Place::Lobby;
    }
    retire_previous_pairing(games, &start, emit);
    // A game of the tournament shows the tournament is still there.
    if let Some(event) = tournaments
        .iter_mut()
        .find(|event| Some(event.start.table) == game_parent)
    {
        event.restoring = false;
        if start.player.is_some() {
            event.draft = None;
            event.building = None;
        }
    }
    if verify
        && let Some(player) = start.player
        && let Err(error) = client.game_action(start.game, PlayerAction::ViewDeck(player))
    {
        emit(Event::Notice(format!(
            "Could not verify the submitted deck. Use View deck. {error:#}"
        )));
    }
    Ok(())
}

/// A deck XMage shows from a game: yours or another player's, as a card list.
fn deck_view(games: &mut [ActiveGame], guest: &str, emit: &impl Fn(Event), offer: PoolOffer) {
    let Some(game) = games
        .iter_mut()
        .find(|game| game.start.table == offer.table)
    else {
        return;
    };
    if game.submission_uncertain
        && !game.ended
        && game.start.player.is_some()
        && offer.name.eq_ignore_ascii_case(guest)
        && let Ok(deck) = offer.deck()
    {
        game.submission_uncertain = false;
        game.deck = Some(deck.clone());
        emit(Event::VerifiedDeck(game.start, Box::new(deck)));
        return;
    }
    // XMage names the viewed deck after its player.
    let own = game.start.player.is_some_and(|player| {
        game.view.as_ref().is_some_and(|view| {
            view.players
                .iter()
                .any(|seat| seat.id == player && seat.name == offer.name)
        })
    });
    let [main, sideboard] = offer.pool.map(|cards| {
        cards
            .into_iter()
            .map(|card| (String::new(), card.set, card.number))
    });
    let mut list = CardList::new(
        if own {
            "Your deck".into()
        } else {
            format!("Deck · {}", offer.name)
        },
        vec![
            CardSection::new("Main deck", main),
            CardSection::new("Sideboard", sideboard),
        ],
    );
    list.deck_name = Some(format!("{}'s deck", offer.name));
    emit(Event::CardList(game.start.game, list));
}

/// Sideboarding: a limited tournament's deck building between rounds, or a match's
/// sideboarding between games.
fn sideboard_offer(emit: &impl Fn(Event), here: Where<'_>, offer: PoolOffer) -> Result<()> {
    let Where {
        place,
        tournaments,
        games,
        ..
    } = here;
    if offer.limited
        && let Some(event) = tournaments
            .iter_mut()
            .find(|event| Some(event.start.table) == offer.parent && event.start.player.is_some())
    {
        event.restoring = false;
        let pairing = ActiveGame::sideboard_start(offer.table, offer.parent);
        event.begin_build(offer, true, emit)?;
        // A Limited build is held by the tournament, but it also confirms the
        // player's match at this table when no game-start callback is sent.
        let index = games
            .iter()
            .position(|g| {
                g.start.table == pairing.table
                    && g.start.player.is_some()
                    && g.start.parent_table == pairing.parent_table
            })
            .unwrap_or_else(|| {
                games.push(ActiveGame::between_games(
                    pairing.table,
                    pairing.parent_table,
                ));
                games.len() - 1
            });
        games[index].sideboarding();
        games[index].sideboard = Some(MatchSideboard::Limited);
        retire_previous_pairing(games, &pairing, emit);
        return Ok(());
    }
    // Restored after Wait for me while the match was sideboarding: XMage restores no game of
    // it, only this offer, as stock's client shows it; the sideboarding opens all the same.
    if matches!(place, Place::Lobby) && !games.iter().any(|game| game.start.table == offer.table) {
        games.push(ActiveGame::between_games(offer.table, offer.parent));
    }
    if let Some(game) = games
        .iter_mut()
        .find(|game| game.start.table == offer.table)
    {
        let deck = match &game.deck {
            Some(previous) => {
                let printings = offer.pool.clone().map(|cards| {
                    cards
                        .into_iter()
                        .map(|card| (card.set, card.number))
                        .collect()
                });
                previous.with_match_view(offer.name.clone(), printings)
            }
            // A client started again since the match began no longer holds the deck it
            // submitted: XMage's offer lists the cards, named from the catalogue on screen.
            None => offer.deck(),
        };
        match deck {
            Ok(deck) => {
                // XMage restores a match that is sideboarding without starting its game; one of
                // the tournament shows the tournament is still there.
                game.sideboarding();
                let parent = game.start.parent_table;
                if let Some(event) = tournaments
                    .iter_mut()
                    .find(|event| Some(event.start.table) == parent)
                {
                    event.restoring = false;
                }
                game.deck.get_or_insert_with(|| deck.clone());
                let deadline = Instant::now() + Duration::from_secs(u64::from(offer.seconds));
                game.sideboard = Some(MatchSideboard::Pending(deadline));
                emit(Event::Sideboard {
                    game: game.start.game,
                    deadline,
                    deck,
                });
                let pairing = game.start;
                retire_previous_pairing(games, &pairing, emit);
            }
            Err(error) => emit(Event::Notice(format!("{error:#}"))),
        }
    }
    Ok(())
}

/// A watch interrupted before its first callback has no game or tournament tab yet.
fn resume_watch(
    place: &mut Place,
    tournament_gone: bool,
    emit: &impl Fn(Event),
    watch: impl FnOnce(Uuid, bool) -> Result<bool>,
) -> Result<()> {
    if let Place::WaitingForWatch {
        table, tournament, ..
    } = place
        && !watch(*table, *tournament)?
    {
        *place = Place::Lobby;
        emit(Event::Returned {
            message: Some("XMage declined the request to reopen the spectator view.".into()),
            tournament_gone,
        });
    }
    Ok(())
}

fn handle_request(
    client: &mut Client,
    guest: &str,
    snapshot: &LobbySnapshot,
    here: Where<'_>,
    emit: &impl Fn(Event),
    request: Request,
) -> Result<()> {
    let Where {
        place,
        waiting,
        tournaments,
        games,
        left_between_games,
    } = here;
    match request {
        Request::Refresh => {}
        Request::RefreshPlayers => emit(Event::Players(client.lobby_roster()?)),
        Request::RefreshHistory => emit(Event::History(client.match_history()?)),
        Request::LobbyChat(message) => {
            // Beside your tournament too, as the stock lobby chat stays open.
            ensure!(
                matches!(place, Place::Lobby),
                "return to the lobby to send lobby chat"
            );
            client.send_lobby_chat(guest, &message)?;
            emit(Event::LobbyChatSent);
        }
        Request::TableChat(table, message) => {
            let chat = seat_at(waiting, table)
                .and_then(|index| waiting[index].chat)
                .context("waiting room chat is unavailable")?;
            client.send_chat(chat, guest, &message)?;
            emit(Event::TableChatSent(table));
        }
        Request::SwapSeats {
            table,
            first,
            second,
        } => {
            ensure!(
                seat_at(waiting, table).is_some(),
                "join a waiting table before reordering seats"
            );
            let room = client
                .waiting_table(table)?
                .context("XMage closed the table")?;
            let seats = 0..i32::try_from(room.players.len())?;
            ensure!(
                room.table.is_waiting()
                    && seats.contains(&first)
                    && seats.contains(&second)
                    && first != second,
                "choose two seats in an open waiting room"
            );
            client.swap_seats(table, first, second)?;
            emit(Event::SeatsReordered);
        }
        Request::Leave(table) => {
            ensure!(
                seat_at(waiting, table).is_some(),
                "there is no waiting table to leave"
            );
            client.leave_table(table)?;
            drop_seat(client, waiting, table);
            emit(Event::LeftTable {
                table,
                message: None,
            });
        }
        Request::Reopen { table, without } => {
            let index = seat_at(waiting, table).context("there is no waiting table to reopen")?;
            let (mut options, deck) = waiting[index].created.as_deref().cloned().context(
                "only a match created in this session can be reopened; leave it and create \
                     it again",
            )?;
            let room = client
                .waiting_table(table)?
                .context("XMage closed the table")?;
            ensure!(
                room.table.is_waiting(),
                "the match is starting; a player can't be removed now"
            );
            let computers: Vec<String> = (1..=options.computers.len())
                .map(|number| format!("Computer {number}"))
                .collect();
            ensure!(
                !computers.iter().any(|name| name == &without),
                "{without} is a computer seat; create a new table for other computers"
            );
            reopen_without(&mut options, &without);
            // XMage removes a waiting table when its owner leaves it.
            client.leave_table(table)?;
            drop_seat(client, waiting, table);
            emit(Event::LeftTable {
                table,
                message: None,
            });
            let seat = client.create_and_join(&options, &deck, guest)?;
            let table = seat.table;
            enter_waiting(client, guest, waiting, seat, Some(deck.clone()), emit);
            if let Some(index) = seat_at(waiting, table) {
                waiting[index].created = Some(Box::new((options, deck)));
            }
            // After the new waiting room, which clears older notices.
            emit(Event::Notice(format!(
                "Opened the table again without {without}; the other players join again."
            )));
        }
        Request::StartMatch(table) => {
            let WaitingSeat {
                start_deadline,
                tournament: is_tournament,
                ..
            } = seat_at(waiting, table)
                .map(|index| &mut waiting[index])
                .context("join a waiting table before starting a match")?;
            let table = &table;
            ensure!(
                start_deadline.is_none(),
                "XMage is already starting the match"
            );
            let details = client
                .waiting_table(*table)?
                .context("XMage closed the table")?;
            ensure!(
                details.table.state == "READY TO START",
                "all seats must be filled before the host can start"
            );
            if *is_tournament {
                client.start_tournament(*table)?;
            } else {
                client.start_match(*table)?;
            }
            *start_deadline = Some(Instant::now() + START_TIMEOUT);
        }
        Request::WatchMatch(table) => {
            ensure!(
                matches!(place, Place::Lobby),
                "return to the lobby before watching"
            );
            let entry = snapshot
                .tables
                .iter()
                .find(|entry| entry.id == table && entry.can_watch())
                .context("the table is no longer accepting spectators")?;
            // The stock lobby's Show for a tournament, Watch for a match.
            if entry.tournament {
                client.watch_tournament(table)?;
            } else {
                client.watch_table(table)?;
            }
            *place = Place::WaitingForWatch {
                table,
                tournament: entry.tournament,
                deadline: Instant::now() + START_TIMEOUT,
            };
        }
        Request::ShowFinishedTournament(table) => {
            ensure!(
                matches!(place, Place::Lobby),
                "already opening a spectator view"
            );
            // TablesPanel uses roomWatchTable for a completed tournament. It no longer
            // appears in the list of open tables and has a separate history entry.
            client.watch_table(table)?;
            *place = Place::WaitingForWatch {
                table,
                tournament: false,
                deadline: Instant::now() + START_TIMEOUT,
            };
        }
        Request::WatchPairing(id, table) => {
            let event = tournaments
                .iter()
                .find(|event| event.start.id == id)
                .context("open a tournament before watching a pairing")?;
            ensure!(
                matches!(place, Place::Lobby) && event.draft.is_none() && event.building.is_none(),
                "finish the current activity before watching another pairing"
            );
            let view = client
                .tournament_view(event.start.id)?
                .context("XMage closed the tournament")?;
            ensure!(
                view.watching_allowed
                    && view
                        .pairings
                        .iter()
                        .any(|pairing| pairing.watchable_table() == Some(table)),
                "the pairing is no longer accepting spectators"
            );
            client.watch_table(table)?;
            *place = Place::WaitingForWatch {
                table,
                tournament: false,
                deadline: Instant::now() + START_TIMEOUT,
            };
        }
        Request::PickDraft {
            draft,
            position,
            card,
            hidden,
        } => {
            tournaments
                .iter_mut()
                .find(|e| e.draft.as_ref().is_some_and(|d| d.id == draft))
                .context("there is no active tournament")?
                .pick(client, draft, position, card, &hidden, emit)?;
        }
        Request::MarkDraft {
            draft,
            position,
            card,
        } => {
            tournaments
                .iter_mut()
                .find(|e| e.draft.as_ref().is_some_and(|d| d.id == draft))
                .context("there is no active tournament")?
                .mark(client, draft, position, card)?;
        }
        Request::SaveLimitedDeck {
            save,
            table,
            deck,
            pool,
        } => {
            // Do not write over a submission that may already be accepted.
            if games
                .iter()
                .any(|g| g.start.table == table && g.submission_uncertain)
            {
                return Ok(());
            }
            tournaments
                .iter_mut()
                .find(|e| e.building.as_ref().is_some_and(|b| b.table == table))
                .context("there is no active tournament")?
                .save_deck(client, table, deck, &pool, false, emit)?;
            emit(Event::LimitedSaved(save));
        }
        Request::SubmitLimitedDeck { table, deck, pool } => {
            let event = tournaments
                .iter_mut()
                .find(|e| e.building.as_ref().is_some_and(|b| b.table == table))
                .context("there is no active tournament")?;
            let sent = event.save_deck(client, table, deck.clone(), &pool, true, emit);
            if let Some(game) = games
                .iter_mut()
                .find(|g| g.start.table == table && g.sideboard == Some(MatchSideboard::Limited))
            {
                game.record_submission(&sent);
                if sent.is_ok() {
                    game.deck = Some(deck);
                } else if game.submission_uncertain {
                    emit(Event::LimitedInterrupted(
                        table,
                        LimitedRecovery::Unconfirmed,
                    ));
                }
            }
            sent?;
        }
        Request::RefreshTournament(id) => {
            let event = tournaments
                .iter_mut()
                .find(|event| event.start.id == id)
                .context("there is no active tournament")?;
            let view = client
                .tournament_view(event.start.id)?
                .context("XMage has closed the tournament standings")?;
            event.publish_view(view, emit);
        }
        Request::TournamentChat(id, message) => {
            let chat = tournaments
                .iter()
                .find(|event| event.start.id == id)
                .and_then(|event| event.chat)
                .context("tournament chat is unavailable")?;
            client.send_chat(chat, guest, &message)?;
            emit(Event::TournamentChatSent(id));
        }
        Request::CloseTournament(id) | Request::QuitTournament(id) => {
            let event = tournaments
                .iter()
                .find(|event| event.start.id == id)
                .context("there is no active tournament")?;
            if matches!(request, Request::QuitTournament(_))
                && event.start.player.is_some()
                && !event.ended
            {
                // From a draft, the stock draft screen's own call.
                match &event.draft {
                    Some(draft) => client.quit_draft(draft.id)?,
                    None => client.quit_tournament(event.start.id)?,
                }
            }
            // The tournament's own games close with it.
            let table = event.start.table;
            let (closing, kept): (Vec<_>, Vec<_>) = games
                .drain(..)
                .partition(|game| game.start.parent_table == Some(table));
            *games = kept;
            for game in closing {
                if game.start.player.is_none() {
                    client.stop_watching(game.start.game)?;
                }
                if let Some(chat) = game.chat {
                    let _ = client.leave_chat(chat);
                }
                emit(Event::GameClosed {
                    game: game.start.game,
                    to_tournament: None,
                });
            }
            if let Some(chat) = event.chat {
                let _ = client.leave_chat(chat);
            }
            tournaments.retain(|e| e.start.id != id);
            emit(Event::TournamentClosed(id));
            emit(Event::Returned {
                message: None,
                tournament_gone: tournaments.is_empty(),
            });
        }
        Request::Answer {
            game,
            message_id,
            answer,
        } => {
            open_game(games, game)?.answer(client, message_id, answer)?;
            emit(Event::Answered(game, message_id));
        }
        Request::GameAction { game, action } => {
            open_game(games, game)?.action(client, action)?;
            emit(Event::ActionSent(game, action));
        }
        Request::AnswerDialog {
            game,
            message_id,
            button,
        } => {
            let active = open_game(games, game)?;
            if let Some(action) = active.request_answer(message_id, button)? {
                client.game_action(game, action)?;
            }
            active.close_request(message_id);
            emit(Event::RequestReplied(game, message_id));
        }
        Request::GameTextAction {
            game,
            action,
            text,
            answer,
        } => {
            let active = open_game(games, game)?;
            ensure!(
                active.start.player.is_some() && !active.ended,
                "only a player in a running game can do that"
            );
            client.game_text_action(game, action, &text)?;
            emit(Event::TextActionSent);
            if let Some((message_id, answer)) = answer {
                active.answer(client, message_id, answer)?;
                emit(Event::Answered(game, message_id));
            }
        }
        Request::GameActionThenAnswer {
            game,
            action,
            message_id,
            answer,
        } => {
            let active = open_game(games, game)?;
            active.action(client, action)?;
            emit(Event::ActionSent(game, action));
            active.answer(client, message_id, answer)?;
            emit(Event::Answered(game, message_id));
        }
        Request::GamePreferences(preferences) => {
            client.set_game_preferences(preferences)?;
            emit(Event::PreferencesSent);
        }
        Request::Cheat { game } => {
            let player = open_game(games, game)?
                .start
                .player
                .context("only a player can use the cheat button")?;
            client.cheat_show(game, player)?;
            emit(Event::TextActionSent);
        }
        Request::GameChat { game, message } => {
            let chat = open_game(games, game)?
                .chat
                .context("match chat is unavailable")?;
            client.send_chat(chat, guest, &message)?;
            emit(Event::ChatSent(game));
        }
        Request::SubmitSideboard { game, deck } => {
            let active = open_game(games, game)?;
            let Some(MatchSideboard::Pending(deadline)) = active.sideboard else {
                anyhow::bail!("XMage is not accepting a sideboard submission");
            };
            ensure!(Instant::now() < deadline, "the sideboard timer has expired");
            ensure!(
                active
                    .deck
                    .as_ref()
                    .is_some_and(|original| original.same_pool(&deck)),
                "sideboarding must keep the submitted card pool"
            );
            let sent = client.submit_sideboard(active.start.table, &deck);
            active.record_submission(&sent);
            sent?;
            active.deck = Some(deck);
            emit(Event::SideboardSubmitted(game));
        }
        Request::QuitMatch(game) => {
            let index = games
                .iter()
                .position(|active| active.start.game == game)
                .context("there is no match to leave")?;
            let active = games.remove(index);
            if active.start.player.is_some() && active.ended {
                // Between games XMage holds no game to quit. The deck goes in now, as XMage
                // itself submits it for a player who leaves while sideboarding, so the next
                // game starts without waiting for the timer; that game is quit once it begins.
                if let (Some(deck), Some(MatchSideboard::Pending(deadline))) =
                    (&active.deck, active.sideboard)
                    && !active.submission_uncertain
                    && Instant::now() < deadline
                {
                    let _ = client.submit_sideboard(active.start.table, deck);
                }
                if !left_between_games.tables.contains(&active.start.table) {
                    left_between_games.tables.push(active.start.table);
                }
            } else if active.start.player.is_some() {
                client.quit_match(game)?;
            } else {
                client.stop_watching(game)?;
            }
            if let Some(chat) = active.chat
                && let Err(error) = client.leave_chat(chat)
            {
                emit(Event::Notice(format!(
                    "Could not leave match chat: {error:#}"
                )));
            }
            emit(Event::GameClosed {
                game,
                to_tournament: tournaments
                    .iter()
                    .find(|e| Some(e.start.table) == active.start.parent_table)
                    .map(|e| e.start.id),
            });
        }
        Request::Replay(..)
        | Request::Reconnect
        | Request::CloseFinishedWatch(_)
        | Request::Disconnect { .. } => {
            unreachable!("handled before other requests")
        }
        match_request => {
            ensure!(
                matches!(place, Place::Lobby),
                "leave your current table before taking another seat"
            );
            let created = match &match_request {
                Request::Create(options, deck) => Some(Box::new((options.clone(), deck.clone()))),
                _ => None,
            };
            let (seat, deck) = join(client, guest, snapshot, match_request)?;
            let table = seat.table;
            enter_waiting(client, guest, waiting, seat, deck, emit);
            if let Some(index) = seat_at(waiting, table) {
                waiting[index].created = created;
            }
        }
    }
    Ok(())
}

/// The parts of the session's location a request may change.
struct Where<'a> {
    place: &'a mut Place,
    waiting: &'a mut Vec<WaitingSeat>,
    tournaments: &'a mut Vec<RunningTournament>,
    games: &'a mut Vec<ActiveGame>,
    left_between_games: &'a mut LeftBetweenGames,
}

/// An open game by ID, unless it is waiting to be restored.
fn open_game(games: &mut [ActiveGame], game: Uuid) -> Result<&mut ActiveGame> {
    games
        .iter_mut()
        .find(|active| active.start.game == game && !active.restoring)
        .context("that game is no longer open")
}

/// Whether to open a game XMage announces: one started from a table you wait at, a
/// tournament's next match, the next game of an open match, one being restored after a
/// reconnect, a game you asked to watch, or one XMage starts for you in the lobby.
fn accepts_start(
    place: &Place,
    waiting: &[WaitingSeat],
    tournaments: &[RunningTournament],
    games: &[ActiveGame],
    start: &StartedGame,
) -> bool {
    let same_seat = |game: &ActiveGame| {
        game.start.table == start.table && game.start.player.is_some() == start.player.is_some()
    };
    let known = games.iter().find(|game| same_seat(game));
    if known.is_some_and(|game| game.restoring || game.start.game != start.game) {
        return true;
    }
    let fresh = games.iter().all(|game| game.start.game != start.game);
    if start.player.is_some() {
        fresh
            && (seat_at(waiting, start.table).is_some()
                // A match of no tournament, also one played beside yours (restored after a
                // restart, XMage announces the tournament first).
                || (matches!(place, Place::Lobby)
                    && (tournaments.is_empty() || start.parent_table.is_none()))
                || tournaments.iter().any(|event| Some(event.start.table) == start.parent_table))
    } else {
        fresh && matches!(place, Place::WaitingForWatch { table, .. } if *table == start.table)
    }
}

/// The match's settings with `without` banned from it, once.
pub(crate) fn reopen_without(options: &mut MatchOptions, without: &str) {
    let banned = &mut options.rules.banned;
    if !banned.iter().any(|name| name.eq_ignore_ascii_case(without)) {
        banned.push(without.to_owned());
    }
}

fn enter_waiting(
    client: &mut Client,
    guest: &str,
    waiting: &mut Vec<WaitingSeat>,
    seat: JoinedTable,
    deck: Option<Deck>,
    emit: &impl Fn(Event),
) {
    let owner = client.is_table_owner(seat.table);
    let chat = client.join_table_chat(seat.table, guest);
    let chat_id = chat.as_ref().ok().copied().flatten();
    // Seated again after a reconnect, the table keeps its place in the list.
    let entry = WaitingSeat {
        table: seat.table,
        start_deadline: None,
        deck,
        chat: chat_id,
        tournament: seat.tournament,
        restored: true,
        created: None,
    };
    match seat_at(waiting, seat.table) {
        Some(index) => waiting[index] = entry,
        None => waiting.push(entry),
    }
    emit(Event::Joined {
        seat,
        owner: matches!(owner, Ok(true)),
        chat_enabled: chat_id.is_some(),
    });
    for error in [owner.err(), chat.err()].into_iter().flatten() {
        emit(Event::Notice(format!("{error:#}")));
    }
}

fn join(
    client: &mut Client,
    guest: &str,
    snapshot: &LobbySnapshot,
    request: Request,
) -> Result<(JoinedTable, Option<Deck>)> {
    match request {
        Request::Create(options, deck) => {
            snapshot.validate_match(&options)?;
            let seat = client.create_and_join(&options, &deck, guest)?;
            Ok((seat, Some(deck)))
        }
        Request::CreateTournament(options, deck) => {
            snapshot.validate_tournament(&options, deck.as_ref())?;
            let seat = client.create_tournament(&options, deck.as_ref(), guest)?;
            Ok((seat, deck))
        }
        Request::JoinTournament {
            table,
            password,
            deck,
        } => {
            let table = snapshot
                .tables
                .iter()
                .find(|entry| entry.id == table && entry.tournament)
                .context("the tournament is no longer in the lobby")?;
            ensure!(table.can_join(), "the tournament has no open seat");
            ensure!(
                table.limited || deck.is_some(),
                "choose a saved deck to join constructed"
            );
            let seat = client.join_tournament(table.id, deck.as_ref(), guest, &password)?;
            Ok((seat, deck))
        }
        Request::Join {
            table,
            password,
            deck,
        } => {
            let table = snapshot
                .tables
                .iter()
                .find(|entry| entry.id == table)
                .context("the table is no longer in the lobby")?;
            ensure!(
                table.can_join() && !table.tournament,
                "the table no longer has an open match seat"
            );
            let seat = client.join_match(table.id, &deck, guest, &password)?;
            Ok((seat, Some(deck)))
        }
        _ => unreachable!("non-join request handled in the worker"),
    }
}

#[cfg(test)]
mod tests {
    /// A game joined only to be quit is quit once it has begun, never before: XMage would
    /// only leave a game it hasn't started, and the match would go on without you.
    #[test]
    fn a_left_match_is_quit_once_its_game_has_begun() {
        use super::{GameUpdate, LeavingStep};
        assert_eq!(LeavingStep::after(&GameUpdate::Init), LeavingStep::Wait);
        assert_eq!(
            LeavingStep::after(&GameUpdate::Status("x".into())),
            LeavingStep::Quit
        );
        assert_eq!(
            LeavingStep::after(&GameUpdate::Personal("x".into())),
            LeavingStep::Quit
        );
        assert_eq!(LeavingStep::after(&GameUpdate::View), LeavingStep::Quit);
        assert_eq!(
            LeavingStep::after(&GameUpdate::End("x".into())),
            LeavingStep::Forget
        );
    }

    use super::*;

    fn start(table: u64, game: u64, player: bool) -> StartedGame {
        StartedGame {
            table: Uuid::from_u64_pair(1, table),
            game: Uuid::from_u64_pair(2, game),
            player: player.then(|| Uuid::from_u64_pair(3, 1)),
            parent_table: None,
        }
    }

    #[test]
    fn rollback_expires_priority_even_without_a_new_prompt() {
        let start = start(1, 1, true);
        let phase = |message_id, step: &str, kind| GameEvent {
            game: start.game,
            message_id,
            view: Arc::new(GameView {
                player: start.player,
                step: step.into(),
                turn: 6,
                ..Default::default()
            }),
            kind,
            links: vec![],
        };
        let priority = || {
            GameUpdate::Prompt(GamePrompt::Select {
                message: "Play instants and activated abilities".into(),
                combat: None,
                special: None,
            })
        };
        let mut game = ActiveGame::new(start, None, None);
        let ignored = |_| {};
        game.update(phase(10, "DECLARE_ATTACKERS", priority()), &ignored);
        game.update(phase(11, "DECLARE_ATTACKERS", GameUpdate::View), &ignored);
        game.update(phase(9, "UPKEEP", GameUpdate::View), &ignored);
        assert!(
            game.prompt.is_some(),
            "same-step Undo and older views preserve priority"
        );
        game.update(phase(13, "UPKEEP", GameUpdate::View), &ignored);
        assert!(game.prompt.is_none());
        game.update(phase(12, "DECLARE_ATTACKERS", priority()), &|_| {
            panic!("delayed pre-rollback priority must not reach the UI")
        });
        assert!(game.prompt.is_none());
        game.update(phase(14, "UPKEEP", priority()), &ignored);
        assert_eq!(game.prompt.as_ref().unwrap().0, 14);
    }

    #[test]
    fn reconnect_only_waits_for_live_pairings_and_unfinished_matches() {
        let mut finished = ActiveGame::new(start(1, 1, true), Some(Uuid::nil()), None);
        finished.ended = true;
        finished.finished_match = true;
        let mut live = ActiveGame::new(start(2, 2, true), None, None);
        finished.prepare_restore();
        live.prepare_restore();
        assert!(finished.chat.is_none());
        assert!(all_restored(std::slice::from_ref(&finished), &[]));
        assert!(live.restoring);
        live.restoring = false;
        assert!(all_restored(&[finished, live], &[]));

        // GAME_OVER precedes both END_GAME_INFO and a possible sideboard offer.
        let mut between = ActiveGame::new(start(3, 3, true), None, None);
        between.ended = true;
        between.prepare_restore();
        assert!(between.restoring);
        let mut stand_in = ActiveGame::between_games(between.start.table, None);
        stand_in.prepare_restore();
        assert!(stand_in.restoring);
    }

    #[test]
    fn a_verified_sideboarding_seat_recovers_only_its_existing_editor_without_a_repeat_offer() {
        let start = start(1, 1, true);
        let mut game = ActiveGame::new(start, None, Some(Deck::new("Duel".into())));
        game.sideboarding();
        game.prepare_restore();
        game.confirm_sideboard(start.table, "SIDEBOARDING", true);
        assert!(game.restoring, "a table cannot create a missing offer");
        for status in [
            MatchSideboard::Pending(Instant::now() + Duration::from_secs(30)),
            MatchSideboard::Submitted,
        ] {
            game.sideboard = Some(status);
            game.prepare_restore();
            game.confirm_sideboard(Uuid::nil(), "SIDEBOARDING", true);
            game.confirm_sideboard(start.table, "DUELING", true);
            game.confirm_sideboard(start.table, "SIDEBOARDING", false);
            assert!(game.restoring, "wrong table, state or player");
            game.confirm_sideboard(start.table, "SIDEBOARDING", true);
            assert!(!game.restoring);
            assert_eq!(game.sideboard, Some(status));
            game.prepare_restore();
            assert!(game.restoring, "each reconnect requires confirmation");
        }
    }

    #[test]
    fn a_second_disconnect_keeps_all_unconfirmed_watches_for_retry() {
        let mut games: Vec<_> = (1..=3)
            .map(|n| ActiveGame::new(start(n, n, false), None, None))
            .collect();
        games[1].ended = true;
        let emit = |_| panic!("a network failure is not a refusal");
        let failure = restore_games(
            &mut games,
            |table| {
                ensure!(table != start(2, 2, false).table, "connection reset");
                Ok(true)
            },
            &emit,
        );
        assert!(failure.is_err());
        assert_eq!(games.len(), 3);
        let mut retried = vec![];
        restore_games(
            &mut games,
            |t| {
                retried.push(t);
                Ok(true)
            },
            &emit,
        )
        .unwrap();
        assert_eq!(retried.len(), 3);
        assert!(games.iter().all(|g| g.restoring && !g.finished_match));
    }

    #[test]
    fn closing_a_finished_watch_does_not_restore_it_or_leave_a_player_match() {
        let mut games: Vec<_> = (1..=3)
            .map(|n| ActiveGame::new(start(n, n, n == 3), Some(Uuid::from_u128(n.into())), None))
            .collect();
        games[0].end_game();
        games[2].end_game();
        for n in 1..=3 {
            let removed_chat = forget_finished_watch(&mut games, start(n, n, n == 3).game);
            assert_eq!(removed_chat, (n == 1).then_some(Uuid::from_u128(1)));
        }
        let mut asked = vec![];
        restore_games(
            &mut games,
            |table| {
                asked.push(table);
                Ok(true)
            },
            &|_| panic!(),
        )
        .unwrap();
        assert_eq!(asked, [start(2, 2, false).table]);
        assert_eq!(games.len(), 2);
        assert!(games[1].restoring);
    }

    #[test]
    fn declined_watches_dont_block_a_reconnect_or_discard_a_completed_view() {
        let mut games: Vec<_> = (1..=3)
            .map(|n| ActiveGame::new(start(n, n, false), None, None))
            .collect();
        games[0].ended = true;
        games[2].ended = true;
        let mut asked = vec![];
        let closed = std::cell::RefCell::new(Vec::new());
        let emit = |event| {
            if let Event::GameClosed { game, .. } = event {
                closed.borrow_mut().push(game)
            }
        };
        restore_games(
            &mut games,
            |table| {
                asked.push(table);
                Ok(table == start(3, 3, false).table)
            },
            &emit,
        )
        .unwrap();
        assert_eq!(asked.len(), 3);
        assert_eq!(closed.borrow().as_slice(), [start(2, 2, false).game]);
        assert_eq!(games.len(), 2);
        assert!(all_restored(&games[..1], &[]));
        assert!(
            games[1].restoring,
            "the watched table can still have another game"
        );
        // On the next reconnect the first table can be playing game two.
        asked.clear();
        restore_games(
            &mut games,
            |table| {
                asked.push(table);
                Ok(table == start(1, 1, false).table)
            },
            &emit,
        )
        .unwrap();
        assert_eq!(asked, [start(1, 1, false).table, start(3, 3, false).table]);
        assert!(games[0].restoring && !games[1].restoring);
        assert_eq!(games.len(), 2);
    }

    #[test]
    fn a_new_pairing_retires_only_the_missing_player_game_in_that_tournament() {
        let pairing = |n, parent, player| {
            let mut s = start(n, n, player);
            s.parent_table = Some(Uuid::from_u128(parent));
            let mut g = ActiveGame::new(s, None, None);
            g.prepare_restore();
            g
        };
        let mut games = vec![
            pairing(1, 10, true),
            pairing(2, 20, true),
            pairing(3, 10, false),
            pairing(4, 10, true),
            pairing(5, 10, true),
        ];
        games[4].restoring = false;
        let mut next = games[3].start;
        let closed = std::cell::RefCell::new(Vec::new());
        let emit = |event| {
            if let Event::GameClosed { game, .. } = event {
                closed.borrow_mut().push(game)
            }
        };
        retire_previous_pairing(&mut games, &start(6, 6, true), &emit);
        let watched = pairing(7, 10, false).start;
        retire_previous_pairing(&mut games, &watched, &emit);
        assert!(closed.borrow().is_empty());
        next.game = Uuid::from_u128(42);
        retire_previous_pairing(&mut games, &next, &emit);
        assert_eq!(closed.into_inner(), [start(1, 1, true).game]);
        assert_eq!(games.len(), 4);
        assert!(!all_restored(&games, &[]));
    }

    #[test]
    fn games_open_beside_each_other_and_a_match_moves_to_its_next_game() {
        let lobby = Place::Lobby;
        let mut games = vec![ActiveGame::new(start(1, 1, true), None, None)];
        // A game XMage starts for you in the lobby opens beside the one you play.
        assert!(accepts_start(&lobby, &[], &[], &games, &start(2, 2, true)));
        // The same game again is a duplicate, unless it is being restored.
        assert!(!accepts_start(&lobby, &[], &[], &games, &start(1, 1, true)));
        games[0].restoring = true;
        assert!(accepts_start(&lobby, &[], &[], &games, &start(1, 1, true)));
        games[0].restoring = false;
        // The match's next game at the same table replaces the finished one.
        assert!(accepts_start(&lobby, &[], &[], &games, &start(1, 3, true)));
        // A game to watch opens only when asked for.
        assert!(!accepts_start(
            &lobby,
            &[],
            &[],
            &games,
            &start(4, 4, false)
        ));
        let watching = Place::WaitingForWatch {
            tournament: false,
            table: Uuid::from_u64_pair(1, 4),
            deadline: Instant::now(),
        };
        assert!(accepts_start(
            &watching,
            &[],
            &[],
            &games,
            &start(4, 4, false)
        ));
        // With a tournament running: games of the tables you wait at, and of no other tournaments.
        let seat = |table: u64| WaitingSeat {
            table: Uuid::from_u64_pair(1, table),
            start_deadline: None,
            deck: None,
            chat: None,
            tournament: false,
            restored: true,
            created: None,
        };
        let waiting = [seat(5), seat(6)];
        assert_eq!(seat_at(&waiting, Uuid::from_u64_pair(1, 6)), Some(1));
        let running = RunningTournament {
            start: crate::tournament::TournamentStart {
                table: Uuid::from_u64_pair(9, 9),
                id: Uuid::from_u64_pair(9, 8),
                player: None,
            },
            deck: None,
            draft: None,
            building: None,
            chat: None,
            ended: false,
            restoring: false,
        };
        assert!(accepts_start(
            &lobby,
            &waiting,
            std::slice::from_ref(&running),
            &games,
            &start(6, 7, true)
        ));
        // A match played beside the tournament comes back after a restart; a game of
        // another tournament doesn't open.
        assert!(accepts_start(
            &lobby,
            &waiting,
            std::slice::from_ref(&running),
            &games,
            &start(8, 8, true)
        ));
        let other_tournament = StartedGame {
            parent_table: Some(Uuid::from_u64_pair(7, 7)),
            ..start(8, 9, true)
        };
        assert!(!accepts_start(
            &lobby,
            &waiting,
            std::slice::from_ref(&running),
            &games,
            &other_tournament
        ));
        // After a reconnect: lost at the deadline only while XMage hasn't announced it again.
        assert!(!tournament_lost(std::slice::from_ref(&running)));
        let waiting_for_xmage = RunningTournament {
            restoring: true,
            ..running
        };
        assert!(tournament_lost(std::slice::from_ref(&waiting_for_xmage)));
        assert!(!tournament_lost(&[]));
        // Games coming back don't end the restore while the tournament hasn't.
        assert!(!all_restored(
            &games,
            std::slice::from_ref(&waiting_for_xmage)
        ));
        assert!(all_restored(&games, &[]));
    }

    #[test]
    fn queued_limited_sideboard_submit_preserves_only_its_own_uncertainty() {
        let mut game = ActiveGame::new(start(11, 12, true), None, None);
        game.sideboard = Some(MatchSideboard::Limited);
        let table = game.start.table;
        let other = Uuid::from_u128(77);
        let request = |table| Request::SubmitLimitedDeck {
            table,
            deck: Deck::new("edited".into()),
            pool: Deck::new("pool".into()),
        };
        game.record_submission(&Err(std::io::Error::from(
            std::io::ErrorKind::ConnectionReset,
        )
        .into()));
        let games = [game];
        let (send, received) = std::sync::mpsc::channel();
        let emit = |e| send.send(e).unwrap();
        request(table).reject_during_restore(&games, &emit);
        request(other).reject_during_restore(&games, &emit);
        assert!(
            matches!(received.try_recv(), Ok(Event::LimitedInterrupted(t, LimitedRecovery::Unconfirmed)) if t == table)
        );
        assert!(
            matches!(received.try_recv(), Ok(Event::LimitedInterrupted(t, LimitedRecovery::Retry)) if t == other)
        );
    }

    #[test]
    fn chat_submitted_during_restore_is_returned_to_its_room() {
        let table = Uuid::from_u128(42);
        let (send, received) = std::sync::mpsc::channel();
        Request::TableChat(table, "hello".into())
            .reject_during_restore(&[], &|e| send.send(e).unwrap());
        assert!(
            matches!(received.try_recv(), Ok(Event::ChatFailed(ChatRoom::Table(id), _)) if id == table)
        );
        Request::Refresh.reject_during_restore(&[], &|_| panic!("not chat"));
    }

    fn running_tournament(n: u128, player: Option<Uuid>) -> RunningTournament {
        let id = Uuid::from_u128;
        RunningTournament {
            start: TournamentStart {
                id: id(n),
                table: id(n + 10),
                player,
            },
            deck: None,
            draft: None,
            building: None,
            chat: Some(id(99)),
            ended: false,
            restoring: false,
        }
    }

    #[test]
    fn interrupted_sideboard_submission_checks_the_players_own_deck_at_the_same_table() {
        let mut game = ActiveGame::new(start(44, 44, true), None, None);
        game.submission_uncertain = true;
        let mut games = [game];
        let offer = |n, name: &str| PoolOffer {
            table: start(n, n, true).table,
            name: name.into(),
            pool: [
                vec![crate::tournament::PrintingRef {
                    set: "ZNR".into(),
                    number: "189".into(),
                }],
                vec![],
            ],
            seconds: 0,
            limited: false,
            parent: None,
        };
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |event| events.borrow_mut().push(event);
        deck_view(&mut games, "Anna", &emit, offer(43, "Anna"));
        deck_view(&mut games, "Anna", &emit, offer(44, "Ann"));
        assert!(games[0].submission_uncertain && games[0].deck.is_none());
        events.borrow_mut().clear();
        deck_view(&mut games, "Anna", &emit, offer(44, "Anna"));
        assert!(!games[0].submission_uncertain && games[0].deck.is_some());
        assert!(matches!(
            events.into_inner().as_slice(),
            [Event::VerifiedDeck(..)]
        ));
    }

    #[test]
    fn standings_confirm_only_the_active_sideboarding_pair_in_each_tournament() {
        use crate::tournament::{Pairing, TournamentPlayer};
        let blue = running_tournament(1, Some(Uuid::from_u128(31)));
        let amber = running_tournament(2, Some(Uuid::from_u128(32)));
        let seat = |n, event: &RunningTournament, status| {
            let mut start = start(n, n, true);
            start.parent_table = Some(event.start.table);
            let mut game = ActiveGame::new(start, None, None);
            game.sideboarding();
            game.sideboard = Some(status);
            game.prepare_restore();
            game
        };
        let deadline = Instant::now() + Duration::from_secs(90);
        let mut games = [
            seat(1, &blue, MatchSideboard::Submitted),
            seat(2, &amber, MatchSideboard::Pending(deadline)),
        ];
        let player = |name: &str, editing| TournamentPlayer {
            quit: false,
            name: name.into(),
            state: if editing {
                "Dueling (sideboarding)"
            } else {
                "Dueling"
            }
            .into(),
            record: String::new(),
            points: 0,
            flag: String::new(),
            history: String::new(),
        };
        let pairing = |n| Pairing {
            round: 1,
            table: Some(start(n, n, true).table),
            game: Some(start(n, n, true).game),
            state: "Finished (00:01:02)".into(),
            players: "Anna - Bob".into(),
            result: String::new(),
        };
        let mut view = TournamentView::for_test(blue.start.id, "Dueling");
        view.pairings.push(pairing(1));
        view.players = vec![
            player("Ann", true),
            player("Anna", false),
            player("Bob", false),
        ];
        blue.confirm_sideboards(&mut games, "Ann", &view, &|_| {});
        blue.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(games.iter().all(|g| g.restoring), "unrelated sideboard");
        view.players[2] = player("Bob", true);
        blue.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(!games[0].restoring && games[1].restoring);
        assert_eq!(games[0].sideboard, Some(MatchSideboard::Submitted));

        view.id = amber.start.id;
        view.pairings[0] = pairing(2);
        amber.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(
            games[1].restoring,
            "opponent alone cannot confirm pending edits"
        );
        let lost = Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset).into());
        games[1].record_submission(&lost);
        amber.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(!games[1].restoring && games[1].submission_uncertain);
        assert_eq!(games[1].sideboard, Some(MatchSideboard::Pending(deadline)));
        games[1].sideboarding();
        assert!(!games[1].submission_uncertain);
        games[1].prepare_restore();
        view.players[1] = player("Anna", true);
        blue.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(games[1].restoring);
        amber.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(!games[1].restoring);
        assert_eq!(games[1].sideboard, Some(MatchSideboard::Pending(deadline)));

        // A missing submit can also be followed by only the opponent's marker.
        // Keep autosaves blocked until XMage confirms our own seat is editing.
        games[1].sideboard = Some(MatchSideboard::Limited);
        games[1].record_submission(&lost);
        games[1].prepare_restore();
        view.players[1] = player("Anna", false);
        let updates = std::cell::RefCell::new(Vec::new());
        let emit = |e| updates.borrow_mut().push(e);
        amber.confirm_sideboards(&mut games, "Anna", &view, &emit);
        assert!(updates.borrow().is_empty());
        assert!(!games[1].restoring && games[1].submission_uncertain);
        view.players[1] = player("Anna", true);
        amber.confirm_sideboards(&mut games, "Anna", &view, &emit);
        amber.confirm_sideboards(&mut games, "Anna", &view, &emit);
        assert!(!games[1].submission_uncertain);
        assert!(matches!(updates.into_inner().as_slice(),
            [Event::LimitedInterrupted(table, LimitedRecovery::Retry)] if *table == games[1].start.table));
        assert_eq!(games[0].sideboard, Some(MatchSideboard::Submitted));

        games[1].prepare_restore();
        games[1].sideboard = Some(MatchSideboard::Limited);
        view.pairings.push(Pairing {
            game: Some(Uuid::from_u128(77)),
            ..pairing(2)
        });
        amber.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(games[1].restoring, "the table has advanced to another game");
        view.pairings.pop();
        games[1].start.player = None;
        amber.confirm_sideboards(&mut games, "Anna", &view, &|_| {});
        assert!(games[1].restoring, "a spectator has no seat");
        games[1].start.player = amber.start.player;
        let mut next = Some(view);
        refresh_tournaments(
            &mut [amber],
            Some((&mut games, "Anna")),
            |_| Ok(next.take()),
            &|_| {},
        )
        .unwrap();
        assert!(!games[1].restoring);
    }

    #[test]
    fn final_standings_retire_only_the_player_pairing_that_missed_its_result() {
        let id = Uuid::from_u128;
        let mut event = running_tournament(1, Some(id(3)));
        event.restoring = true;
        let pairing = |n, player| {
            let mut s = start(n, n, player);
            s.parent_table = Some(id(11));
            ActiveGame::new(s, None, None)
        };
        let mut earlier = pairing(1, true);
        earlier.end_game();
        earlier.finished_match = true;
        let mut other = pairing(4, true);
        other.start.parent_table = Some(id(12));
        let mut location = Location {
            place: Place::Lobby,
            waiting: vec![],
            tournaments: vec![event],
            games: vec![earlier, pairing(2, true), pairing(3, false), other],
            left_between_games: LeftBetweenGames::default(),
        };
        let mut deadline = Some(Instant::now() + START_TIMEOUT);
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |e| events.borrow_mut().push(e);
        restore_games(&mut location.games, |_| Ok(true), &emit).unwrap();
        let now = Instant::now();
        retire_final_pairings(&mut location, now, &emit);
        assert!(events.borrow().is_empty());
        location.tournaments[0].publish_view(TournamentView::for_test(id(1), "Finished"), &emit);
        retire_final_pairings(&mut location, now, &emit);
        assert_eq!(location.games.len(), 4);
        retire_final_pairings(&mut location, now + RESULT_GRACE, &emit);
        finish_restore(&location, &mut deadline, &emit);
        assert!(deadline.is_some());
        assert_eq!(location.games.len(), 3);
        assert!(location.games[0].finished_match);
        assert!(location.games[1].restoring && location.games[2].restoring);
        location.games[1].restoring = false;
        location.games[2].restoring = false;
        finish_restore(&location, &mut deadline, &emit);
        assert!(deadline.is_none());
        assert!(matches!(events.into_inner().as_slice(),
            [Event::TournamentView(_), Event::GameClosed { game, to_tournament: Some(t) }, Event::Reconnected]
                if *game == start(2,2,true).game && *t == id(1)
        ));
    }

    #[test]
    fn a_late_match_result_after_final_standings_keeps_the_game_open() {
        let mut event = running_tournament(1, Some(Uuid::from_u128(3)));
        event.finish();
        let mut pairing = start(1, 1, true);
        pairing.parent_table = Some(event.start.table);
        let mut game = ActiveGame::new(pairing, None, None);
        game.prepare_restore();
        let mut location = Location {
            place: Place::Lobby,
            waiting: vec![],
            tournaments: vec![event],
            games: vec![game],
            left_between_games: LeftBetweenGames::default(),
        };
        let now = Instant::now();
        let no_close = |_| panic!("lost a result");
        retire_final_pairings(&mut location, now, &no_close);
        location.games[0].received_result(true);
        retire_final_pairings(&mut location, now + RESULT_GRACE, &no_close);
        assert!(location.games[0].finished_match);
        assert!(all_restored(&location.games, &location.tournaments));
    }

    #[test]
    fn final_standings_without_tournament_over_survive_reconnect() {
        let id = Uuid::from_u128;
        let mut events = vec![
            running_tournament(1, Some(id(11))),
            running_tournament(2, None),
        ];
        // A player saw final standings just before losing the connection.
        events[0].publish_view(TournamentView::for_test(id(1), "Finished"), &|_| {});
        // The watched event ended while offline, before its state label caught up.
        events[1].restoring = true;
        let delivered = std::cell::Cell::new(false);
        refresh_tournaments(
            &mut events,
            None,
            |tournament| {
                assert_eq!(tournament, id(2));
                let mut view = TournamentView::for_test(tournament, "Dueling");
                view.end = Some(1234);
                Ok(Some(view))
            },
            &|e| delivered.set(matches!(e, Event::TournamentView(v) if v.finished())),
        )
        .unwrap();
        assert!(delivered.get());
        assert!(events.iter().all(|e| e.ended && !e.restoring));
        restore_tournaments(
            &mut events,
            |_| panic!("rewatched a finished event"),
            &|_| panic!("closed a finished tab"),
        )
        .unwrap();
        assert_eq!(events.len(), 2);
        assert!(all_restored(&[], &events));
    }

    #[test]
    fn rejected_spectator_restores_close_only_the_rejected_tab() {
        let id = Uuid::from_u128;
        let mut completed = running_tournament(4, Some(id(44)));
        completed.ended = true;
        let mut tournaments = vec![
            running_tournament(1, None),
            running_tournament(2, Some(id(22))),
            running_tournament(3, None),
            completed,
        ];
        let closed = std::cell::RefCell::new(Vec::new());
        let mut watched = Vec::new();
        let failure = restore_tournaments(
            &mut tournaments,
            |_| anyhow::bail!("connection reset"),
            &|_| panic!("premature close"),
        );
        assert!(failure.is_err());
        assert_eq!(tournaments.len(), 4);
        restore_tournaments(
            &mut tournaments,
            |table| {
                watched.push(table);
                Ok(table != id(11))
            },
            &|event| {
                if let Event::TournamentClosed(id) = event {
                    closed.borrow_mut().push(id);
                }
            },
        )
        .unwrap();
        assert_eq!(watched, [id(11), id(13)]);
        assert_eq!(closed.into_inner(), [id(1)]);
        assert_eq!(tournaments.len(), 3);
        assert!(
            tournaments
                .iter()
                .all(|e| e.restoring != e.ended && e.chat.is_none())
        );
        assert!(tournaments[2].ended);
        assert!(all_restored(&[], &tournaments[2..]));
        for e in &mut tournaments {
            e.restoring = false;
        }
        assert!(all_restored(&[], &tournaments));
    }

    fn user_request(id: i64, actions: &[Option<PlayerAction>]) -> UserRequest {
        UserRequest {
            game: Uuid::from_u128(1),
            message_id: id,
            title: String::new(),
            requester: "A".into(),
            message: String::new(),
            buttons: actions
                .iter()
                .map(|action| (String::new(), *action))
                .collect(),
        }
    }

    #[test]
    fn only_the_current_rollback_vote_can_be_answered() {
        let mut game = ActiveGame::new(start(1, 1, true), None, None);
        let vote = [
            Some(PlayerAction::ApproveRollback),
            Some(PlayerAction::DenyRollback),
        ];
        user_request(7, &vote).enqueue(&mut game.pending_requests);
        user_request(8, &[None]).enqueue(&mut game.pending_requests);
        user_request(9, &vote).enqueue(&mut game.pending_requests);

        assert!(game.request_answer(7, 0).is_err());
        assert_eq!(game.request_answer(8, 0).unwrap(), None);
        assert_eq!(game.request_answer(9, 0).unwrap(), vote[0]);
        assert_eq!(game.request_answer(9, 1).unwrap(), vote[1]);
        game.close_request(9);
        assert_eq!(game.pending_requests.len(), 1);
        assert_eq!(game.pending_requests[0].message_id, 8);
    }

    #[test]
    fn every_open_request_can_be_answered_in_turn() {
        let mut game = ActiveGame::new(start(1, 1, true), None, None);
        let hand = Some(PlayerAction::HandRequests(true));
        user_request(7, &[hand, None]).enqueue(&mut game.pending_requests);
        user_request(8, &[None]).enqueue(&mut game.pending_requests);
        // The older request, shown first, still answers after a newer one came.
        assert_eq!(game.request_answer(7, 0).unwrap(), hand);
        assert!(game.request_answer(7, 2).is_err(), "not offered");
        game.close_request(7);
        assert!(game.request_answer(7, 0).is_err(), "answered");
        assert_eq!(game.request_answer(8, 0).unwrap(), None);
    }

    #[test]
    fn limited_sideboarding_confirms_the_pairing_but_cannot_complete_a_pending_watch() {
        let parent = Uuid::from_u128(42);
        let mut start = start(1, 1, true);
        start.parent_table = Some(parent);
        let mut game = ActiveGame::new(start, None, None);
        user_request(7, &[None]).enqueue(&mut game.pending_requests);
        game.prepare_restore();
        let event = RunningTournament {
            start: TournamentStart {
                id: Uuid::from_u128(43),
                table: parent,
                player: start.player,
            },
            deck: None,
            draft: None,
            building: None,
            chat: None,
            ended: false,
            restoring: true,
        };
        let watch = Uuid::from_u128(50);
        let mut location = Location {
            place: Place::WaitingForWatch {
                table: watch,
                tournament: true,
                deadline: Instant::now(),
            },
            waiting: vec![],
            games: vec![game],
            tournaments: vec![event],
            left_between_games: LeftBetweenGames::default(),
        };
        let mut deadline = Some(Instant::now() + START_TIMEOUT);
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |event| events.borrow_mut().push(event);
        let offer = || PoolOffer {
            table: start.table,
            parent: Some(parent),
            seconds: 180,
            name: "Limited".into(),
            pool: [
                vec![crate::tournament::PrintingRef {
                    set: "ZNR".into(),
                    number: "189".into(),
                }],
                vec![],
            ],
            limited: true,
        };
        sideboard_offer(&emit, location.here(), offer()).unwrap();
        assert!(location.games[0].ended && location.games[0].pending_requests.is_empty());
        assert!(all_restored(&location.games, &location.tournaments));
        finish_restore(&location, &mut deadline, &emit);
        assert!(deadline.is_some());
        assert!(
            resume_watch(&mut location.place, false, &emit, |_, _| anyhow::bail!(
                "reset"
            ))
            .is_err()
        );
        resume_watch(&mut location.place, false, &emit, |table, tournament| {
            assert!(tournament);
            assert_eq!(table, watch);
            Ok(false)
        })
        .unwrap();
        finish_restore(&location, &mut deadline, &emit);
        finish_restore(&location, &mut deadline, &emit);
        assert!(deadline.is_none());
        // A restart while between games has no old panel or active game.
        location.games.clear();
        sideboard_offer(&|_| {}, location.here(), offer()).unwrap();
        let game = &mut location.games[0];
        assert!(game.is_between_games());
        assert_eq!(game.sideboard, Some(MatchSideboard::Limited));
        game.record_submission(&Ok(()));
        assert_eq!(game.sideboard, Some(MatchSideboard::Submitted));
        assert!(matches!(
            events.into_inner().as_slice(),
            [
                Event::LimitedBuild {
                    sideboarding: true,
                    ..
                },
                Event::Returned { .. },
                Event::Reconnected
            ]
        ));
    }

    #[test]
    fn a_sideboard_offer_after_a_restart_is_built_from_xmages_list() {
        // Restored after the client started again: the game is open, its submitted deck gone.
        let mut place = Place::Lobby;
        let mut waiting = Vec::new();
        let mut tournaments = Vec::new();
        let mut games = vec![ActiveGame::new(start(1, 1, true), None, None)];
        games[0].restoring = true;
        let printing = |set: &str, number: &str| crate::tournament::PrintingRef {
            set: set.into(),
            number: number.into(),
        };
        let offer = PoolOffer {
            table: Uuid::from_u64_pair(1, 1),
            parent: None,
            seconds: 180,
            name: "DFC check".into(),
            pool: [
                vec![printing("ZNR", "189"), printing("ZNR", "189")],
                vec![printing("SHM", "211")],
            ],
            limited: false,
        };
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |event| events.borrow_mut().push(event);
        let here = Where {
            place: &mut place,
            waiting: &mut waiting,
            tournaments: &mut tournaments,
            games: &mut games,
            left_between_games: &mut LeftBetweenGames::default(),
        };
        sideboard_offer(&emit, here, offer).expect("the offer is taken");
        let events = events.into_inner();
        let [Event::Sideboard { game, deck, .. }] = events.as_slice() else {
            panic!("the sideboard screen opens, and nothing else is said");
        };
        assert_eq!(*game, Uuid::from_u64_pair(2, 1));
        let counts = |entries: &[crate::deck::Entry]| -> Vec<(String, String, u16)> {
            entries
                .iter()
                .map(|entry| (entry.set_code.clone(), entry.number.clone(), entry.quantity))
                .collect()
        };
        assert_eq!(
            counts(&deck.section(crate::deck::Zone::Main).entries),
            [("ZNR".into(), "189".into(), 2)]
        );
        assert_eq!(
            counts(&deck.section(crate::deck::Zone::Sideboard).entries),
            [("SHM".into(), "211".into(), 1)]
        );
        // The deck is kept, so the submission is checked against the same cards.
        assert!(
            games[0]
                .deck
                .as_ref()
                .is_some_and(|kept| kept.same_pool(deck))
        );
        assert!(matches!(
            games[0].sideboard,
            Some(MatchSideboard::Pending(_))
        ));
        // XMage restored the match without starting its game: it is no longer lost.
        assert!(games[0].ended && !games[0].restoring);

        // An offer at one table must not unlock an unrelated game still being restored.
        let mut other = ActiveGame::new(start(8, 8, true), None, None);
        other.prepare_restore();
        // Restored between games: XMage gives no game back, only the offer. The sideboarding
        // opens all the same, held by a stand-in that the next game replaces.
        let parent = Uuid::from_u128(42);
        let mut previous = ActiveGame::new(start(6, 6, true), None, None);
        previous.start.parent_table = Some(parent);
        previous.prepare_restore();
        let stale = previous.start.game;
        let mut games = vec![other, previous];
        let events = std::cell::RefCell::new(Vec::new());
        let emit = |event| events.borrow_mut().push(event);
        let table = Uuid::from_u64_pair(1, 7);
        let offer = PoolOffer {
            table,
            parent: Some(parent),
            seconds: 180,
            name: "Between games".into(),
            pool: [vec![printing("ZNR", "189")], Vec::new()],
            limited: false,
        };
        let here = Where {
            place: &mut place,
            waiting: &mut waiting,
            tournaments: &mut tournaments,
            games: &mut games,
            left_between_games: &mut LeftBetweenGames::default(),
        };
        sideboard_offer(&emit, here, offer).expect("the offer is taken");
        let events = events.into_inner();
        let [
            Event::Sideboard { game, .. },
            Event::GameClosed { game: old, .. },
        ] = events.as_slice()
        else {
            panic!("open the sideboard and retire only the previous pairing");
        };
        assert_eq!(*old, stale);
        assert_eq!(games.len(), 2);
        assert_eq!(*game, table);
        assert!(!all_restored(&games, &tournaments));
        assert!(games.remove(0).restoring);
        assert!(games[0].is_between_games() && games[0].ended);
        assert!(
            games[0].deck.is_some()
                && matches!(games[0].sideboard, Some(MatchSideboard::Pending(_)))
        );
        // The match's next game at that table takes its place.
        assert!(accepts_start(
            &Place::Lobby,
            &[],
            &[],
            &games,
            &StartedGame {
                table,
                game: Uuid::from_u64_pair(2, 9),
                player: Some(Uuid::from_u64_pair(3, 1)),
                parent_table: Some(parent),
            }
        ));
    }
}
