// On Windows the desktop app opens without a console window; terminal commands attach to the
// console they were started from.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod announce;
mod auto_saves;
mod autopay;
mod avatars;
mod board;
mod boosters;
mod card_images;
mod card_search;
mod card_sort;
mod catalogue;
mod chat_text;
mod client;
mod clock;
mod combo_box;
mod commander_power;
mod deck;
mod deck_editor;
mod deck_generator;
mod deck_grid;
mod deck_list;
mod deck_stats;
mod draft_log;
mod draft_reasons;
mod edh_power;
mod effects;
mod flags;
mod folders_ui;
mod frame_probe;
mod game;
mod game_ui;
mod ignore;
mod invite;
mod java;
mod jwrite;
mod keys;
mod keywords;
mod land_dialog;
mod lands;
mod legality;
#[cfg(all(unix, not(target_os = "macos")))]
mod linux_desktop;
mod lobby;
mod lobby_session;
mod lobby_ui;
mod locations;
mod mana;
mod mana_analyser;
mod match_stats;
mod motion;
mod music;
mod native_file;
mod notice;
mod picture_download;
mod popular_decks;
mod preferences_ui;
mod profanity;
mod ratings;
mod recap;
mod replay;
mod server_replay;
mod set_groups;
mod set_icons;
mod setup_ui;
mod sizes;
mod sounds;
mod stepper;
mod stock_cards;
mod stock_pictures;
mod theme;
mod tournament;
mod tournament_ui;
mod update;
mod viewer;
mod wire;

use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

use crate::client::{Client, Listen, VERSION};

const USAGE: &str = "Usage: xmage-rust --server HOST:PORT --guest NAME [--lobby | --once | --listen-seconds SECONDS]";

enum Command {
    Lobby,
    Listen(Listen),
}

struct Arguments {
    server: String,
    guest: String,
    command: Command,
}

fn arguments(mut args: impl Iterator<Item = String>) -> Result<Option<Arguments>> {
    let mut server = None;
    let mut guest = None;
    let mut command = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--server" if server.is_none() => {
                server = Some(args.next().context("--server needs HOST:PORT")?)
            }
            "--guest" if guest.is_none() => {
                guest = Some(args.next().context("--guest needs a username")?)
            }
            "--lobby" if command.is_none() => command = Some(Command::Lobby),
            "--once" if command.is_none() => {
                command = Some(Command::Listen(Listen::FirstMessage(Duration::from_secs(
                    30,
                ))))
            }
            "--listen-seconds" if command.is_none() => {
                let seconds: u64 = args
                    .next()
                    .context("--listen-seconds needs a value")?
                    .parse()?;
                ensure!(
                    (1..=86400).contains(&seconds),
                    "--listen-seconds must be between 1 and 86400"
                );
                command = Some(Command::Listen(Listen::For(Duration::from_secs(seconds))));
            }
            _ => bail!("unexpected or repeated argument {arg:?}"),
        }
    }
    let server = server.context("--server is required")?;
    let guest = guest.context("--guest is required")?;
    crate::client::validate_guest(&guest)?;
    Ok(Some(Arguments {
        server,
        guest,
        command: command.unwrap_or(Command::Listen(Listen::UntilDisconnected)),
    }))
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    // An invite link, as the system passes one to the program it opens xmage: links with.
    if args.next_if_eq("desktop").is_some()
        || args.peek().is_none_or(|arg| arg.starts_with("xmage://"))
    {
        return viewer::command(args, true);
    }
    if args.next_if_eq("catalogue").is_some() {
        return viewer::command(args, false);
    }
    // For tools/xmage-release/drift.py: the Java classes and enum names this client writes.
    if args.next_if_eq("protocol-schema").is_some() {
        ensure!(args.peek().is_none(), "protocol-schema takes no arguments");
        print!("{}", jwrite::protocol_schema());
        return Ok(());
    }
    let Some(args) = arguments(args).with_context(|| USAGE)? else {
        println!(
            "{USAGE}\n       {}\n       {}\n       xmage-rust protocol-schema",
            viewer::DESKTOP_USAGE,
            viewer::USAGE
        );
        return Ok(());
    };
    let mut client = Client::connect(&args.server, &args.guest)?;
    eprintln!(
        "Guest {} connected to {} ({VERSION})",
        args.guest, args.server
    );
    let mut output = io::stdout().lock();
    let result = match args.command {
        Command::Lobby => client
            .lobby_snapshot()
            .and_then(|snapshot| snapshot.write(&mut output)),
        Command::Listen(mode) => listen(&mut client, &args.guest, mode, &mut output),
    };
    if let Err(error) = client.disconnect() {
        eprintln!("XMage disconnect: {error:#}");
    }
    result
}

fn listen(client: &mut Client, guest: &str, mode: Listen, output: &mut impl Write) -> Result<()> {
    let chat = client.join_lobby(guest)?;
    eprintln!("Listening for XMage lobby callbacks in {chat}");
    client.listen(mode, |event| {
        write!(
            output,
            "CHATMESSAGE #{} [{}] ",
            event.message_id,
            event.kind.escape_debug()
        )?;
        if !event.sender.is_empty() {
            write!(output, "{}: ", event.sender.escape_debug())?;
        }
        writeln!(output, "{}", event.message.escape_debug())?;
        output.flush().context("writing lobby callback output")
    })
}

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    attach_console();
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Connects output to the terminal that started the program. Started from Explorer, there is
/// no such terminal and the call does nothing.
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: AttachConsole takes a process id and only changes which console this process
    // writes to; failure leaves the process as it was.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
