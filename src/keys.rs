//! Keyboard commands during a game. Every command keeps the stock client's function key
//! (`GamePanel` and `PlayAreaPanel`), and the defaults add MTG Arena's keys beside them: Space
//! passes priority, Enter passes the turn but stops when an opponent acts, Shift+Enter passes
//! the turn whatever happens, Z undoes, and pressing and releasing Ctrl+Shift turns full
//! control on or off. Each one sends what the stock client sends, so servers see no difference.

use std::collections::BTreeMap;

use eframe::egui::{self, Key, Modifiers};
use serde::{Deserialize, Serialize};

/// What a key does in a game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Command {
    /// Answers the current request with its main choice: pass priority, OK or Yes (stock F2).
    Confirm,
    CancelSkip,
    NextTurn,
    EndStep,
    NextTurnSkipStack,
    NextMain,
    OwnTurn,
    StackResolved,
    BeforeOwnTurn,
    Undo,
    FullControl,
    /// Into the game chat's box, or out of it (stock F12, "Go in/out to chat").
    Chat,
}

impl Command {
    pub const ALL: [Self; 12] = [
        Self::Confirm,
        Self::CancelSkip,
        Self::NextTurn,
        Self::EndStep,
        Self::NextTurnSkipStack,
        Self::NextMain,
        Self::OwnTurn,
        Self::StackResolved,
        Self::BeforeOwnTurn,
        Self::Undo,
        Self::FullControl,
        Self::Chat,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Confirm => "Pass priority, or confirm the request",
            Self::CancelSkip => "Cancel auto-pass",
            Self::NextTurn => "Pass until the next turn, stopping when someone acts",
            Self::EndStep => "Pass until the next end step",
            Self::NextTurnSkipStack => "Pass until the next turn, whatever happens",
            Self::NextMain => "Pass until the next main phase",
            Self::OwnTurn => "Pass until your next turn",
            Self::StackResolved => "Pass until the stack resolves",
            Self::BeforeOwnTurn => "Pass until the end step before your turn",
            Self::Undo => "Undo",
            Self::FullControl => "Full control on or off",
            Self::Chat => "Go in or out of the chat",
        }
    }

    /// The stock client's key and MTG Arena's, for each command.
    fn defaults(self) -> Vec<Binding> {
        let plain = |key| Binding::key(key, Modifiers::NONE);
        match self {
            Self::Confirm => vec![plain(Key::F2), plain(Key::Space)],
            Self::CancelSkip => vec![plain(Key::F3)],
            Self::NextTurn => vec![plain(Key::F4), plain(Key::Enter)],
            Self::EndStep => vec![plain(Key::F5)],
            Self::NextTurnSkipStack => {
                vec![plain(Key::F6), Binding::key(Key::Enter, Modifiers::SHIFT)]
            }
            Self::NextMain => vec![plain(Key::F7)],
            Self::OwnTurn => vec![plain(Key::F9)],
            Self::StackResolved => vec![plain(Key::F10)],
            Self::BeforeOwnTurn => vec![plain(Key::F11)],
            Self::Undo => vec![plain(Key::Z)],
            Self::FullControl => vec![Binding::chord(Modifiers::COMMAND | Modifiers::SHIFT)],
            Self::Chat => vec![plain(Key::F12)],
        }
    }
}

/// A key with exact modifiers, or modifiers alone pressed and released together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// The key's name as egui spells it; none for a chord of modifiers.
    #[serde(default, with = "key_name")]
    pub key: Option<Key>,
    #[serde(default)]
    pub command: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
}

mod key_name {
    use eframe::egui::Key;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(key: &Option<Key>, serializer: S) -> Result<S::Ok, S::Error> {
        match key {
            Some(key) => serializer.serialize_some(key.name()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Key>, D::Error> {
        Ok(Option::<String>::deserialize(deserializer)?.and_then(|name| Key::from_name(&name)))
    }
}

impl Binding {
    pub fn key(key: Key, modifiers: Modifiers) -> Self {
        Self {
            key: Some(key),
            command: modifiers.command,
            shift: modifiers.shift,
            alt: modifiers.alt,
        }
    }

    pub fn chord(modifiers: Modifiers) -> Self {
        Self {
            key: None,
            ..Self::key(Key::Space, modifiers)
        }
    }

    fn modifiers_match(self, modifiers: Modifiers) -> bool {
        modifiers.command == self.command
            && modifiers.shift == self.shift
            && modifiers.alt == self.alt
    }

    /// The binding as the menus show it, such as "Shift+Enter" or "Ctrl+Shift".
    pub fn text(self) -> String {
        let mut parts = Vec::new();
        if self.command {
            parts.push(if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Ctrl"
            });
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.alt {
            parts.push(if cfg!(target_os = "macos") {
                "Option"
            } else {
                "Alt"
            });
        }
        let key = self.key.map(Key::symbol_or_name);
        parts.extend(key);
        parts.join("+")
    }
}

/// Which keys run which commands. Commands missing from a saved map get their defaults back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keymap {
    pub bindings: BTreeMap<Command, Vec<Binding>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            bindings: Command::ALL
                .into_iter()
                .map(|command| (command, command.defaults()))
                .collect(),
        }
    }
}

impl Keymap {
    /// A command's keys. One missing from a saved map, as a command added since it was saved,
    /// gets its defaults back, but not a key the map gives another command, so a key you
    /// chose keeps doing what you chose.
    pub fn bindings(&self, command: Command) -> Vec<Binding> {
        if let Some(bindings) = self.bindings.get(&command) {
            return bindings.clone();
        }
        command
            .defaults()
            .into_iter()
            .filter(|default| {
                !self
                    .bindings
                    .iter()
                    .any(|(other, keys)| *other != command && keys.contains(default))
            })
            .collect()
    }

    /// The keys of a command for a menu, such as "F4 · Enter".
    pub fn hint(&self, command: Command) -> String {
        self.bindings(command)
            .into_iter()
            .map(Binding::text)
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// The command's last key, for a button: Space rather than F2 by default.
    pub fn last_hint(&self, command: Command) -> String {
        self.bindings(command)
            .last()
            .map(|binding| binding.text())
            .unwrap_or_default()
    }

    /// The command a key press this frame runs. A key needs its exact modifiers, so Enter and
    /// Shift+Enter are different commands; held keys don't repeat a command.
    pub fn pressed(&self, input: &egui::InputState) -> Option<Command> {
        input.events.iter().find_map(|event| match event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } => Command::ALL.into_iter().find(|command| {
                self.bindings(*command)
                    .iter()
                    .any(|binding| binding.key == Some(*key) && binding.modifiers_match(*modifiers))
            }),
            _ => None,
        })
    }

    /// The command whose modifier chord was just let go, if nothing else was pressed or clicked
    /// while it was held.
    pub fn chord_released(&self, chord: &mut Chord, input: &egui::InputState) -> Option<Command> {
        let modifiers = input.modifiers;
        let interrupted = input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::Key { pressed: true, .. }
                    | egui::Event::PointerButton { pressed: true, .. }
            )
        });
        let held = Command::ALL.into_iter().find(|command| {
            self.bindings(*command)
                .iter()
                .any(|binding| binding.key.is_none() && binding.modifiers_match(modifiers))
        });
        let previous = chord.held.take();
        if let Some(command) = held {
            chord.held = Some(command);
            chord.spoiled = (previous == Some(command) && chord.spoiled) || interrupted;
            return None;
        }
        let spoiled = std::mem::take(&mut chord.spoiled) || interrupted;
        // Letting go of one modifier first leaves a subset held, which counts as a release.
        previous.filter(|_| !spoiled)
    }
}

/// The state of a modifier chord between frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct Chord {
    held: Option<Command>,
    spoiled: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    fn input(events: Vec<egui::Event>, modifiers: Modifiers) -> egui::InputState {
        let mut raw = egui::RawInput {
            events,
            modifiers,
            ..Default::default()
        };
        raw.modifiers = modifiers;
        egui::InputState::default().begin_pass(raw, false, 1.0, egui::InputOptions::default())
    }

    #[test]
    fn a_command_added_later_leaves_a_key_you_chose_alone() {
        let mut keymap = Keymap::default();
        keymap.bindings.remove(&Command::Chat);
        let f12 = Binding::key(Key::F12, Modifiers::NONE);
        assert_eq!(keymap.bindings(Command::Chat), vec![f12]);
        keymap
            .bindings
            .get_mut(&Command::EndStep)
            .unwrap()
            .push(f12);
        assert!(keymap.bindings(Command::Chat).is_empty());
        let pressed = keymap.pressed(&input(
            vec![key_event(Key::F12, Modifiers::NONE)],
            Modifiers::NONE,
        ));
        assert_eq!(pressed, Some(Command::EndStep));
    }

    #[test]
    fn keys_need_their_exact_modifiers() {
        let keymap = Keymap::default();
        let pressed =
            |key, modifiers| keymap.pressed(&input(vec![key_event(key, modifiers)], modifiers));
        assert_eq!(pressed(Key::F2, Modifiers::NONE), Some(Command::Confirm));
        assert_eq!(pressed(Key::Space, Modifiers::NONE), Some(Command::Confirm));
        assert_eq!(
            pressed(Key::Enter, Modifiers::NONE),
            Some(Command::NextTurn)
        );
        assert_eq!(
            pressed(Key::Enter, Modifiers::SHIFT),
            Some(Command::NextTurnSkipStack)
        );
        assert_eq!(
            pressed(Key::F6, Modifiers::NONE),
            Some(Command::NextTurnSkipStack)
        );
        assert_eq!(pressed(Key::Z, Modifiers::NONE), Some(Command::Undo));
        assert_eq!(
            pressed(Key::Z, Modifiers::COMMAND),
            None,
            "Ctrl+Z isn't bound"
        );
        assert_eq!(pressed(Key::Enter, Modifiers::ALT), None);
        assert_eq!(keymap.hint(Command::NextTurnSkipStack), "F6 · Shift+Enter");
    }

    #[test]
    fn a_chord_runs_when_released_untouched() {
        let keymap = Keymap::default();
        let mut chord = Chord::default();
        let both = Modifiers::COMMAND | Modifiers::SHIFT;
        let mut step =
            |events, modifiers| keymap.chord_released(&mut chord, &input(events, modifiers));
        assert_eq!(step(vec![], Modifiers::SHIFT), None);
        assert_eq!(step(vec![], both), None);
        assert_eq!(step(vec![], both), None);
        assert_eq!(step(vec![], Modifiers::SHIFT), Some(Command::FullControl));
        assert_eq!(step(vec![], Modifiers::NONE), None, "only once");
        // A key pressed while the chord is held spoils it.
        assert_eq!(step(vec![], both), None);
        assert_eq!(step(vec![key_event(Key::A, both)], both), None);
        assert_eq!(step(vec![], Modifiers::NONE), None);
    }

    #[test]
    fn saved_keymaps_keep_names_and_fill_in_new_commands() {
        let mut keymap = Keymap::default();
        keymap.bindings.insert(
            Command::Undo,
            vec![Binding::key(Key::U, Modifiers::COMMAND)],
        );
        keymap.bindings.remove(&Command::EndStep);
        let text = serde_json::to_string(&keymap).unwrap();
        assert!(text.contains("\"U\""), "{text}");
        let back: Keymap = serde_json::from_str(&text).unwrap();
        assert_eq!(
            back.bindings(Command::Undo),
            vec![Binding::key(Key::U, Modifiers::COMMAND)]
        );
        assert_eq!(back.bindings(Command::EndStep), Command::EndStep.defaults());
    }
}
