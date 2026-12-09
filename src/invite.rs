//! Invite links, as MTG Arena's challenges to a friend: `xmage://join/<server>/<table>` names a
//! server and a table on it. The host copies one from their waiting table; a player who opens
//! it gets the server filled in to connect to, and the table's Join once the lobby lists it.
//! Nothing connects or joins by itself, and a link never carries a password.
//!
//! A link reaches the client as its first argument, as the system passes it once the client
//! is registered for `xmage:` links (Preferences → Game, on Windows and Linux), or pasted into
//! Join from invite. A second client started with a link hands it to the one already running,
//! over a socket on this computer only, and exits.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui;
use uuid::Uuid;

/// The local port a running client takes links on.
const PORT: u16 = 47_171;
/// What a client says before the link it hands over, and the answer that it was taken.
const GREETING: &str = "xmage-rust invite ";
const TAKEN: &str = "ok";
/// XMage's port when an address names none.
const DEFAULT_PORT: &str = "17171";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invite {
    /// Host and port, as the lobby's Server field takes them.
    pub server: String,
    pub table: Uuid,
}

impl Invite {
    pub fn link(&self) -> String {
        format!("xmage://join/{}/{}", self.server, self.table)
    }

    /// Whether this is the server at `address`: the same host, in any case, and the same port,
    /// XMage's own when either leaves it out.
    pub fn is_on(&self, address: &str) -> bool {
        let normal = |address: &str| {
            let address = address.trim().to_ascii_lowercase();
            if address.contains(':') {
                address
            } else {
                format!("{address}:{DEFAULT_PORT}")
            }
        };
        normal(&self.server) == normal(address)
    }
}

/// The invite a link names; none for anything else. The server is a host name or IPv4
/// address with an optional port, so a link can't smuggle anything else into the Server field.
pub fn parse(text: &str) -> Option<Invite> {
    let rest = text.trim().strip_prefix("xmage://join/")?;
    let (server, table) = rest.trim_end_matches('/').split_once('/')?;
    let (host, port) = match server.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (server, None),
    };
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && !host.starts_with(['.', '-']);
    let port_ok = port.is_none_or(|port| port.parse::<u16>().is_ok_and(|port| port > 0));
    if !host_ok || !port_ok {
        return None;
    }
    Some(Invite {
        server: server.to_owned(),
        table: Uuid::parse_str(table).ok()?,
    })
}

/// Hands the invite to a client already running on this computer; true when it took it.
pub fn hand_off(invite: &Invite) -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, PORT));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(400)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    if writeln!(stream, "{GREETING}{}", invite.link()).is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).is_ok() && answer.trim() == TAKEN
}

/// Whether a client already runs on this computer: one takes invite links on the port.
pub fn listening() -> bool {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, PORT));
    TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok()
}

/// Takes links from clients started after this one, until the client ends; none when another
/// program holds the port, as when another client already runs.
pub fn listen(context: egui::Context) -> Option<Receiver<Invite>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)).ok()?;
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("invite-links".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else {
                    // Out of file handles or the like: wait rather than spin.
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                };
                // Each caller on a thread of its own, so one that connects and says nothing
                // keeps no other waiting; a few at a time, each for a second at most, so
                // callers that trickle bytes can't pile threads up.
                if HANDLERS.fetch_add(1, Ordering::AcqRel) >= MAX_HANDLERS {
                    HANDLERS.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let sender = sender.clone();
                let context = context.clone();
                let spawned = std::thread::Builder::new()
                    .name("invite-link".into())
                    .spawn(move || {
                        let line = read_line_by(&stream, Instant::now() + Duration::from_secs(1));
                        if let Some(invite) = line
                            .as_deref()
                            .and_then(|line| line.strip_prefix(GREETING))
                            .and_then(parse)
                            && sender.send(invite).is_ok()
                        {
                            let _ = writeln!(&stream, "{TAKEN}");
                            context.request_repaint();
                        }
                        HANDLERS.fetch_sub(1, Ordering::AcqRel);
                    });
                if spawned.is_err() {
                    HANDLERS.fetch_sub(1, Ordering::AcqRel);
                }
            }
        })
        .ok()?;
    Some(receiver)
}

/// Callers being read now, and the most read at once.
static HANDLERS: AtomicUsize = AtomicUsize::new(0);
const MAX_HANDLERS: usize = 8;

/// One line from the stream, read by `deadline` and no longer than a link can be; none when it
/// doesn't come whole in time.
fn read_line_by(mut stream: &TcpStream, deadline: Instant) -> Option<String> {
    let mut line = Vec::new();
    let mut byte = [0_u8; 1];
    while line.len() < 512 {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream
            .set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => return String::from_utf8(line).ok(),
            Ok(1) => line.push(byte[0]),
            _ => return None,
        }
    }
    None
}

/// Whether this system can be set to open `xmage:` links with the client.
pub fn can_register() -> bool {
    cfg!(any(windows, all(unix, not(target_os = "macos"))))
}

/// Sets this system to open `xmage:` links with this client, for this user only. Returns what
/// was done, to show.
pub fn register() -> Result<String> {
    // Tests never change which program opens links on the system running them.
    anyhow::ensure!(!cfg!(test), "tests don't register link handlers");
    let program = std::env::current_exe()?;
    register_program(&program)
}

#[cfg(windows)]
fn register_program(program: &std::path::Path) -> Result<String> {
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
    let set = |path: &str, name: Option<&str>, value: &str| -> Result<()> {
        let path = wide(path);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: the strings are NUL-terminated UTF-16 that outlive the call, and `key` is a
        // valid place for the opened key.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                std::ptr::null(),
                &raw mut key,
                std::ptr::null_mut(),
            )
        };
        anyhow::ensure!(
            status == 0,
            "Windows refused the registry key (error {status})"
        );
        let name = name.map(wide);
        let value = wide(value);
        let bytes = u32::try_from(value.len() * 2)?;
        // SAFETY: `key` was opened above; the name and value are NUL-terminated UTF-16 and
        // `bytes` is the value's size including its terminator.
        let status = unsafe {
            RegSetValueExW(
                key,
                name.as_ref().map_or(std::ptr::null(), |name| name.as_ptr()),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                bytes,
            )
        };
        // SAFETY: `key` is open and closed once.
        unsafe {
            RegCloseKey(key);
        }
        anyhow::ensure!(
            status == 0,
            "Windows refused the registry value (error {status})"
        );
        Ok(())
    };
    let class = r"Software\Classes\xmage";
    set(class, None, "URL:XMage invite")?;
    set(class, Some("URL Protocol"), "")?;
    set(
        &format!(r"{class}\shell\open\command"),
        None,
        &format!("\"{}\" \"%1\"", program.display()),
    )?;
    Ok("xmage: links now open with this client.".to_owned())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn register_program(program: &std::path::Path) -> Result<String> {
    use anyhow::Context;
    let data = crate::linux_desktop::local_data()?;
    let applications = data.join("applications");
    std::fs::create_dir_all(&applications)?;
    let name = "xmage-rust-invite.desktop";
    std::fs::write(applications.join(name), desktop_entry(program))?;
    let status = std::process::Command::new("xdg-mime")
        .args(["default", name, "x-scheme-handler/xmage"])
        .status()
        .context("running xdg-mime, which sets the program for a kind of link")?;
    anyhow::ensure!(
        status.success(),
        "xdg-mime couldn't set the program for xmage: links"
    );
    Ok("xmage: links now open with this client.".to_owned())
}

#[cfg(target_os = "macos")]
fn register_program(_program: &std::path::Path) -> Result<String> {
    anyhow::bail!(
        "macOS hands links to an app as a system event this client can't take yet; paste the \
         link into Join from invite"
    )
}

/// The desktop entry that opens `xmage:` links with `program`, its path quoted as the Desktop
/// Entry Specification asks: inside the quotes `"`, `` ` ``, `$` and `\` take a backslash; then,
/// as in any string value, each backslash is written twice; and `%` is written `%%`, so it isn't
/// read as a field code.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
fn desktop_entry(program: &std::path::Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=XMage Rust\nExec={} %u\n\
         NoDisplay=true\nMimeType=x-scheme-handler/xmage;\n",
        quoted_exec(program)
    )
}

/// A program's path for a desktop entry's Exec line, quoted as [`desktop_entry`] describes.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) fn quoted_exec(program: &std::path::Path) -> String {
    let mut quoted = String::new();
    for c in program.display().to_string().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    let quoted = quoted.replace('\\', "\\\\").replace('%', "%%");
    format!("\"{quoted}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_name_a_server_and_a_table_and_nothing_else() {
        let table = Uuid::from_u128(7);
        let invite = Invite {
            server: "xmage.example.org:17171".to_owned(),
            table,
        };
        assert_eq!(parse(&invite.link()), Some(invite.clone()));
        assert_eq!(
            parse(&format!(" {}/ ", invite.link())),
            Some(invite.clone())
        );
        assert!(invite.is_on("XMAGE.example.org:17171"));
        assert!(invite.is_on("xmage.example.org"), "XMage's own port");
        assert!(!invite.is_on("xmage.example.org:17172"));
        let bare = parse(&format!("xmage://join/localhost/{table}")).unwrap();
        assert!(bare.is_on("localhost:17171"));
        for bad in [
            format!("https://join/host/{table}"),
            format!("xmage://join/host:0/{table}"),
            format!("xmage://join/host:99999/{table}"),
            format!("xmage://join/user@host/{table}"),
            format!("xmage://join/-host/{table}"),
            format!("xmage://join/host?password=x/{table}"),
            "xmage://join/host/not-a-table".to_owned(),
            "xmage://join/host".to_owned(),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn the_desktop_entry_quotes_the_program() {
        let entry = desktop_entry(std::path::Path::new("/opt/x mage/$bin/100%/xmage-rust"));
        assert!(
            entry.contains("Exec=\"/opt/x mage/\\\\$bin/100%%/xmage-rust\" %u\n"),
            "{entry}"
        );
        assert!(entry.contains("MimeType=x-scheme-handler/xmage;"));
    }
}
