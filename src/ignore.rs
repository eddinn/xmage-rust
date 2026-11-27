//! The stock client's ignore list (`IgnoreList`, `LocalCommands`): names kept per server on
//! this device. Ignored players' talk and whispers don't show, and the lobby hides tables they
//! host. `/ignore name` and `/unignore name` in any chat change the list, and `/ignore` alone
//! shows it; the commands stay on this device.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The setting key of the ignore list.
pub const SETTING: &str = "ignore-list";
/// The stock client's limit.
const MAX_IGNORED: usize = 500;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IgnoreList {
    servers: BTreeMap<String, BTreeSet<String>>,
}

impl IgnoreList {
    pub fn names(&self, server: &str) -> impl Iterator<Item = &String> {
        self.servers.get(server).into_iter().flatten()
    }

    pub fn is_ignored(&self, server: &str, name: &str) -> bool {
        self.servers.get(server).is_some_and(|names| {
            names
                .iter()
                .any(|ignored| ignored.eq_ignore_ascii_case(name))
        })
    }

    /// Whether a chat message is hidden: talk or a whisper from someone ignored.
    pub fn hides(&self, server: &str, kind: &str, sender: &str) -> bool {
        matches!(kind, "TALK" | "WHISPER_FROM") && self.is_ignored(server, sender)
    }

    /// Whether a table is hidden because someone ignored hosts it.
    pub fn hides_table(&self, server: &str, controller: &str) -> bool {
        controller
            .split(", ")
            .next()
            .is_some_and(|host| self.is_ignored(server, host.trim()))
    }

    pub fn add(&mut self, server: &str, name: &str) -> String {
        let name = name.trim();
        if self.is_ignored(server, name) {
            return format!("{name} is already on your ignore list on {server}.");
        }
        let names = self.servers.entry(server.to_owned()).or_default();
        if names.len() >= MAX_IGNORED {
            return format!(
                "Your ignore list is full ({MAX_IGNORED} names); remove someone to add another."
            );
        }
        names.insert(name.to_owned());
        format!(
            "Added {name} to your ignore list on {server} ({} in all).",
            names.len()
        )
    }

    pub fn remove(&mut self, server: &str, name: &str) -> String {
        let name = name.trim();
        let removed = self.servers.get_mut(server).and_then(|names| {
            let found = names
                .iter()
                .find(|ignored| ignored.eq_ignore_ascii_case(name))
                .cloned()?;
            names.remove(&found).then_some(found)
        });
        let total = self.names(server).count();
        match removed {
            Some(found) => {
                format!("Removed {found} from your ignore list on {server} ({total} in all).")
            }
            None => format!("{name} isn't on your ignore list on {server} ({total} in all)."),
        }
    }

    /// Runs `/ignore` or `/unignore` (or with a backslash, as the stock client accepts) and
    /// returns the reply; none when the text isn't one of them.
    pub fn command(&mut self, server: &str, text: &str) -> Option<String> {
        let text = text.trim();
        let (command, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
        let name = rest.trim();
        match command.trim_start_matches(['/', '\\']) {
            _ if !command.starts_with(['/', '\\']) => None,
            "ignore" if name.is_empty() => {
                let names: Vec<&str> = self.names(server).map(String::as_str).collect();
                Some(if names.is_empty() {
                    format!(
                        "Your ignore list on {server} is empty. /ignore name adds someone, \
                         /unignore name removes them."
                    )
                } else {
                    format!(
                        "Your ignore list on {server} ({}): {}",
                        names.len(),
                        names.join(", ")
                    )
                })
            }
            "ignore" => Some(self.add(server, name)),
            "unignore" if name.is_empty() => {
                Some("Write /unignore and the name to remove.".to_owned())
            }
            "unignore" => Some(self.remove(server, name)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_keep_names_per_server_and_hide_talk() {
        let mut list = IgnoreList::default();
        assert_eq!(list.command("beta", "hello"), None);
        assert_eq!(list.command("beta", "/help"), None);
        assert!(list.command("beta", "/ignore").unwrap().contains("empty"));
        assert!(
            list.command("beta", "/ignore Troll")
                .unwrap()
                .starts_with("Added Troll")
        );
        assert!(
            list.command("beta", "\\ignore troll")
                .unwrap()
                .contains("already")
        );
        assert!(list.is_ignored("beta", "TROLL"));
        assert!(!list.is_ignored("other", "Troll"), "lists are per server");
        assert!(list.hides("beta", "TALK", "troll"));
        assert!(list.hides("beta", "WHISPER_FROM", "Troll"));
        assert!(
            !list.hides("beta", "STATUS", "Troll"),
            "server notices still show"
        );
        assert!(list.hides_table("beta", "Troll, Computer 1"));
        assert!(
            !list.hides_table("beta", "Friend, Troll"),
            "only the host counts"
        );
        assert!(
            list.command("beta", "/ignore")
                .unwrap()
                .ends_with(": Troll")
        );
        assert!(
            list.command("beta", "/unignore troll")
                .unwrap()
                .starts_with("Removed Troll")
        );
        assert!(
            list.command("beta", "/unignore troll")
                .unwrap()
                .contains("isn't")
        );
        let saved = serde_json::to_string(&list).unwrap();
        assert_eq!(serde_json::from_str::<IgnoreList>(&saved).unwrap(), list);
    }
}
