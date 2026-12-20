//! The Preferences screen: how the client looks, how games play, which keys do what, and
//! sounds. A change applies at once and is saved on this device; game preferences also go to
//! the server you're signed in to, as the stock client's Preferences dialog sends them.
use std::path::PathBuf;

use eframe::egui::{self, Key, Modifiers, RichText};

use crate::catalogue::PictureSource;
use crate::game::GamePreferences;
use crate::game_ui::game_preferences_form;
use crate::keys::{Binding, Command, Keymap};
use crate::native_file::{self, Answer, Pending};
use crate::sounds::{self, SoundSettings};
use crate::theme::{self, Appearance, ThemeChoice};

/// What changed on the screen this frame.
pub enum Change {
    Appearance(Appearance),
    /// Resize the window to this size now and open at it from now on; sent on every click, so
    /// a window resized by hand can be put back.
    Window(crate::theme::WindowSize),
    Game(GamePreferences),
    Keymap(Keymap),
    Sounds(SoundSettings),
    DraftLog(bool),
    AutoSaves(crate::auto_saves::AutoSaves),
    AutoTap(bool),
    SmartStops(bool),
    TurnRecap(bool),
    AutoPassButtons(bool),
    /// The chat filter's level.
    Profanity(crate::profanity::Level),
    PictureSource(PictureSource),
    /// The language card pictures are shown in, by Scryfall's code.
    PictureLanguage(String),
    /// Where Refresh catalogue reads the catalogue from; empty for Scryfall.
    CatalogueAddress(String),
    /// The most megabytes downloaded pictures may take, 0 for no limit.
    PictureCacheLimit(u32),
    /// Remove every downloaded picture.
    ClearPictureCache,
    /// Keep the downloaded pictures in this folder from the next start.
    PictureFolder(PathBuf),
    /// Keep the catalogue in this folder from the next start.
    CatalogueFolder(PathBuf),
    /// Show pictures from a stock XMage client's picture folder (read only), or from none.
    StockPictures(Option<PathBuf>),
    /// Use this folder for decks, draft logs or replays as it is.
    FolderUse(crate::locations::Place, PathBuf),
    /// Move the files of decks, draft logs or replays into this folder and use it.
    FolderMove(crate::locations::Place, PathBuf),
    /// Show a folder in the system's file manager.
    OpenFolder(PathBuf),
    /// Set the system to open xmage: invite links with this client.
    RegisterInvites,
    /// Whether to ask GitHub for a newer version at start.
    UpdateCheck(bool),
    /// The client's notice shown here has had its time, or was closed.
    NoticeOver,
}

/// The settings as they are now.
pub struct Current<'a> {
    /// What the client's last change did, or why it couldn't.
    pub notice: Option<crate::notice::Shown<'a>>,
    pub appearance: Appearance,
    pub game: GamePreferences,
    pub keymap: &'a Keymap,
    pub sounds: &'a SoundSettings,
    pub draft_log: bool,
    pub auto_saves: crate::auto_saves::AutoSaves,
    pub auto_tap: bool,
    pub smart_stops: bool,
    pub turn_recap: bool,
    /// Whether the auto-passes show as buttons over the game's buttons, not in a menu.
    pub auto_pass_buttons: bool,
    pub profanity: crate::profanity::Level,
    pub picture_source: &'a PictureSource,
    pub picture_language: &'a str,
    pub catalogue_address: &'a str,
    /// The most megabytes downloaded pictures may take, 0 for no limit.
    pub picture_cache_limit: u32,
    /// Whether the client asks GitHub for a newer version at start.
    pub update_check: bool,
    /// How many bytes downloaded pictures take now, once measured.
    pub picture_cache_size: Option<u64>,
    /// Whether the downloaded pictures are being removed.
    pub clearing_pictures: bool,
    /// The folders as they are now, once measured.
    pub folders: Option<crate::folders_ui::FoldersNow>,
    /// Where draft logs go, when the data folder is known.
    pub draft_logs: Option<PathBuf>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    /// Who you are to the other players, how the client looks, invite links and updates.
    #[default]
    Main,
    /// How games show, your stops and game settings, and what is saved of them.
    Game,
    /// Every size: the interface's, the window's, and the stock client's size sliders, each
    /// area's own.
    Sizes,
    Keys,
    Sounds,
    /// Card pictures and the catalogue, and every folder.
    Folders,
}

/// Waiting for the key to bind to a command.
struct Capture {
    command: Command,
    /// The modifiers held so far, which become a chord if they're let go without a key.
    held: Modifiers,
}

#[derive(Default)]
pub struct PreferencesScreen {
    tab: Tab,
    capture: Option<Capture>,
    /// What a change made on this screen did, and whether it is an error.
    notice: crate::notice::Held<(String, bool)>,
    /// Which giving of the client's notice has ended here and is still to be reported over:
    /// a frame whose tab reports a change of its own reports it on the next one.
    client_notice_ended: Option<u64>,
    folder: Option<Pending>,
    folders: crate::folders_ui::FoldersState,
    /// The music folder being chosen.
    music_folder: Option<Pending>,
    /// The music folder's track count and when it was counted, so a big or slow folder isn't
    /// read on every frame.
    music_tracks: Option<(PathBuf, std::time::Instant, usize)>,
    /// Sizes being dragged: applied when the button is let go, since a text size applied
    /// mid-drag moves the slider under the pointer.
    dragged_sizes: Option<crate::sizes::Sizes>,
}

/// Interface sizes offered as steps, as percentages.
const SIZES: [u16; 9] = [70, 80, 90, 100, 110, 125, 150, 175, 200];

impl PreferencesScreen {
    pub fn show(&mut self, ui: &mut egui::Ui, current: Current<'_>) -> Option<Change> {
        ui.heading("Preferences");
        ui.label(
            RichText::new("Changes apply at once and are saved on this device.")
                .color(theme::palette().muted),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Main, "Main"),
                (Tab::Game, "Game"),
                (Tab::Sizes, "Sizes"),
                (Tab::Keys, "Keys"),
                (Tab::Sounds, "Sounds"),
                (Tab::Folders, "Cards and folders"),
            ] {
                if ui.selectable_label(self.tab == tab, label).clicked() {
                    self.tab = tab;
                    self.capture = None;
                    self.notice.clear();
                }
            }
        });
        ui.separator();
        // One notice strip for every tab: this screen's own notice, else the client's.
        let palette = theme::palette();
        let own = self.notice.shown(palette.danger, palette.warning);
        let showing_own = own.is_some();
        // The tab is drawn even on the frame a notice ends, so it never blinks out; the
        // client's notice is reported over after it, or on a later frame when the tab has a
        // change of its own to report, and isn't drawn again meanwhile. A notice the client
        // gives since is its own.
        let client = current.notice;
        let given = client.map(|shown| shown.given);
        if self.client_notice_ended.is_some() && self.client_notice_ended != given {
            self.client_notice_ended = None;
        }
        let client = client.filter(|_| self.client_notice_ended.is_none());
        if crate::notice::strip(ui, "preferences-notice", own.or(client)).over {
            if showing_own {
                self.notice.clear();
            } else {
                self.client_notice_ended = given;
            }
        }
        let change = match self.tab {
            // Who you are to the other players (XMage shows your flag beside your name and your
            // avatar on your game seat; they go to the server with your game settings), then how
            // the client looks.
            Tab::Main => {
                let mut game = current.game;
                flag_choice(ui, &mut game.flag);
                avatar_choice(ui, &mut game.avatar);
                ui.separator();
                let mut appearance = current.appearance;
                look(ui, &mut appearance);
                ui.separator();
                // Invite links open the client once the system knows it for xmage: links.
                let mut register = false;
                ui.horizontal(|ui| {
                    ui.label("Invite links");
                    register = ui
                        .add_enabled(
                            crate::invite::can_register(),
                            egui::Button::new("Open xmage: links with this client"),
                        )
                        .on_hover_text(
                            "A friend's invite link then opens this client, ready to join their \
                             table. Set for you only; choosing it again after moving the client \
                             points the links at its new place.",
                        )
                        .on_disabled_hover_text(
                            "macOS hands links to an app as a system event this client can't \
                             take yet; paste a link into Join from invite in the lobby instead.",
                        )
                        .clicked();
                });
                let mut update_check = current.update_check;
                ui.checkbox(&mut update_check, "Tell me when a new version is out")
                    .on_hover_text(
                        "At start, the client asks GitHub for the project's releases and links \
                         a newer one in the header. Nothing downloads by itself.",
                    );
                if register {
                    Some(Change::RegisterInvites)
                } else if update_check != current.update_check {
                    Some(Change::UpdateCheck(update_check))
                } else if appearance != current.appearance {
                    Some(Change::Appearance(appearance))
                } else {
                    (game != current.game).then_some(Change::Game(game))
                }
            }
            Tab::Game => {
                let mut game = current.game;
                let mut appearance = current.appearance;
                game_look(ui, &mut appearance);
                ui.separator();
                ui.label(
                    "Your stops and game settings, sent to the server as the stock client sends \
                     them. The turn line in a game changes the stops too.",
                );
                ui.add_space(4.0);
                game_preferences_form(ui, &mut game);
                ui.separator();
                ui.label(RichText::new("On this device").strong());
                let mut auto_tap = current.auto_tap;
                ui.checkbox(
                    &mut auto_tap,
                    "Tap my lands for a cost as soon as they can pay it, as MTG Arena does",
                )
                .on_hover_text(
                    "Lands that make one kind of mana pay without pressing Auto-pay. Hold Shift \
                     as you cast or activate something to choose its lands yourself. Leave it \
                     off to choose your lands, with Auto-pay or Space when you want them tapped \
                     for you.",
                );
                let mut smart_stops = current.smart_stops;
                ui.checkbox(
                    &mut smart_stops,
                    "Pass by myself at a stop where I can't play anything, as MTG Arena does",
                )
                .on_hover_text(
                    "When XMage offers nothing to play but tapping lands for mana, the stop \
                     passes by itself. Full control (Ctrl+Shift) and holding priority still \
                     stop everywhere.",
                );
                let mut turn_recap = current.turn_recap;
                ui.checkbox(
                    &mut turn_recap,
                    "Tell me what happened since my last turn when my turn starts",
                )
                .on_hover_text(
                    "A card at the top right of the table names what the other players played, \
                     attacked with and lost, and how life totals moved; what they played glows \
                     gold for a moment. Turn it off to keep the table clear.",
                );
                let mut draft_log = current.draft_log;
                ui.checkbox(
                    &mut draft_log,
                    "Save a log of every draft, as the stock client does",
                )
                .on_hover_text(
                    "MTGO-style .draft files listing each pack with your pick marked. Draft \
                     review sites read them, and Import reads one back as a deck.",
                );
                // Stock's three boxes for the files it saves by itself.
                let mut auto_saves = current.auto_saves;
                ui.checkbox(&mut auto_saves.game_logs, "Save game logs")
                    .on_hover_text(
                        "The logs of all your games will be saved to the logs folder if this \
                         option is switched on: each game's log as an HTML page when it ends.",
                    );
                ui.checkbox(
                    &mut auto_saves.limited_decks,
                    "Save limited decks on submit",
                )
                .on_hover_text(
                    "A .dck file for each limited tournament will be saved to the logs \
                         folder if this option is switched on.",
                );
                if let Some(folder) = &current.draft_logs {
                    ui.label(
                        RichText::new(format!("Saved in {}", folder.display()))
                            .small()
                            .color(theme::palette().muted),
                    );
                }
                // The stock chat filter, which the stock client sets only by a whisper.
                let mut profanity = current.profanity;
                ui.horizontal(|ui| {
                    ui.label("Chat filter");
                    crate::combo_box::ComboBox::from_id_salt("profanity-filter")
                        .selected_text(profanity.label())
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            for level in crate::profanity::Level::ALL {
                                ui.selectable_value(&mut profanity, level, level.label());
                            }
                        })
                        .response
                        .on_hover_text(
                            "The stock client's filter of other players' chat: marks lines with \
                             swearing, or hides them with a stricter list. Whispering yourself \
                             \"profanity 0\", \"profanity 1\" or \"profanity 2\" sets it too.",
                        );
                });
                if appearance != current.appearance {
                    Some(Change::Appearance(appearance))
                } else if auto_tap != current.auto_tap {
                    Some(Change::AutoTap(auto_tap))
                } else if smart_stops != current.smart_stops {
                    Some(Change::SmartStops(smart_stops))
                } else if turn_recap != current.turn_recap {
                    Some(Change::TurnRecap(turn_recap))
                } else if profanity != current.profanity {
                    Some(Change::Profanity(profanity))
                } else if draft_log != current.draft_log {
                    Some(Change::DraftLog(draft_log))
                } else if auto_saves != current.auto_saves {
                    Some(Change::AutoSaves(auto_saves))
                } else {
                    (game != current.game).then_some(Change::Game(game))
                }
            }
            Tab::Sizes => self.sizes(ui, current.appearance),
            Tab::Keys => self.keys(ui, current.keymap, current.auto_pass_buttons),
            Tab::Sounds => self.sounds(ui, current.sounds),
            Tab::Folders => {
                let changed = card_sources(
                    ui,
                    current.picture_source,
                    current.picture_language,
                    current.catalogue_address,
                )
                .or(picture_download(ui, current.appearance))
                .or(picture_cache(ui, &current));
                ui.separator();
                ui.label(RichText::new("Folders").strong());
                changed.or(crate::folders_ui::show(
                    ui,
                    &mut self.folders,
                    current.folders.as_ref(),
                ))
            }
        };
        if change.is_none() && self.client_notice_ended.take().is_some() {
            return Some(Change::NoticeOver);
        }
        change
    }

    /// The interface and window sizes, then the stock client's GUI size sliders, each apart
    /// from the interface size.
    fn sizes(&mut self, ui: &mut egui::Ui, current: Appearance) -> Option<Change> {
        use crate::sizes::{Area, RANGE};
        let mut appearance = current;
        if let Some(dragged) = self.dragged_sizes {
            appearance.sizes = dragged;
        }
        let window = whole_sizes(ui, &mut appearance);
        ui.separator();
        ui.label(
            "Each area's size apart from the interface size, which scales everything, as the stock \
         client's GUI size sliders. 100 % is the client's own size.",
        );
        ui.add_space(6.0);
        egui::Grid::new("sizes")
            .num_columns(2)
            .spacing([18.0, 10.0])
            .show(ui, |ui| {
                for area in Area::ALL {
                    ui.label(area.label()).on_hover_text(area.detail());
                    crate::stepper::slider(ui, appearance.sizes.slot_mut(area), RANGE, 5.0, " %")
                        .on_hover_text(area.detail());
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        if ui
            .add_enabled(
                appearance.sizes != crate::sizes::Sizes::default(),
                egui::Button::new("All to 100 %"),
            )
            .clicked()
        {
            appearance.sizes = crate::sizes::Sizes::default();
        }
        if let Some(window) = window {
            return Some(Change::Window(window));
        }
        if ui.input(|input| input.pointer.any_down()) {
            self.dragged_sizes = (appearance != current).then_some(appearance.sizes);
            return None;
        }
        self.dragged_sizes = None;
        (appearance != current).then_some(Change::Appearance(appearance))
    }

    fn keys(
        &mut self,
        ui: &mut egui::Ui,
        keymap: &Keymap,
        auto_pass_buttons: bool,
    ) -> Option<Change> {
        ui.label(
            "Keys for games. The defaults are the stock client's function keys and MTG Arena's \
             keys beside them. A key works while no text field or menu has the keyboard.",
        );
        ui.add_space(4.0);
        // The auto-passes in the game's Auto-pass menu, or each on a button of its own over the
        // game's buttons.
        let mut shown = auto_pass_buttons;
        ui.horizontal(|ui| {
            ui.label("Auto-pass choices");
            crate::combo_box::ComboBox::from_id_salt("auto-pass-shown")
                .selected_text(auto_pass_label(shown))
                .width(260.0)
                .show_ui(ui, |ui| {
                    for buttons in [false, true] {
                        ui.selectable_value(&mut shown, buttons, auto_pass_label(buttons));
                    }
                })
                .response
                .on_hover_text(
                    "Next turn, End step, Your next turn and the other auto-passes: in \
                     the Auto-pass menu at the top right of a game, or each on a button \
                     of its own over the game's buttons, one click away.",
                );
        });
        ui.add_space(4.0);
        let mut change = (shown != auto_pass_buttons).then_some(Change::AutoPassButtons(shown));
        if let Some(capture) = &mut self.capture {
            ui.colored_label(
                theme::palette().accent,
                format!(
                    "Press the key for “{}”. Modifiers alone, pressed and let go, make a chord. \
                     Escape cancels.",
                    capture.command.label()
                ),
            );
            if let Some(binding) = ui.input(|input| capture_key(capture, input)) {
                let command = capture.command;
                self.capture = None;
                if let Some(binding) = binding {
                    let (keymap, moved) = bind(keymap, command, binding);
                    self.notice.put(moved.map(|from| {
                        (
                            format!("{} no longer does “{}”.", binding.text(), from.label()),
                            false,
                        )
                    }));
                    change = Some(Change::Keymap(keymap));
                }
            }
        }
        egui::Grid::new("key-bindings")
            .striped(true)
            .num_columns(3)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                for command in Command::ALL {
                    ui.label(command.label());
                    ui.horizontal(|ui| {
                        for binding in keymap.bindings(command) {
                            let chip = ui
                                .add(egui::Button::new(RichText::new(binding.text()).monospace()))
                                .on_hover_text("Remove this key");
                            if chip.clicked() {
                                let mut keymap = keymap.clone();
                                keymap
                                    .bindings
                                    .insert(command, unbound(keymap.bindings(command), binding));
                                change = Some(Change::Keymap(keymap));
                            }
                        }
                    });
                    let capturing = self
                        .capture
                        .as_ref()
                        .is_some_and(|capture| capture.command == command);
                    if ui
                        .add_enabled(!capturing, egui::Button::new("Add a key"))
                        .clicked()
                    {
                        self.capture = Some(Capture {
                            command,
                            held: Modifiers::NONE,
                        });
                        self.notice.clear();
                    }
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        if ui.button("Restore the default keys").clicked() {
            self.capture = None;
            self.notice.clear();
            change = Some(Change::Keymap(Keymap::default()));
        }
        change
    }

    fn sounds(&mut self, ui: &mut egui::Ui, current: &SoundSettings) -> Option<Change> {
        let mut settings = current.clone();
        ui.label(
            "Sounds are off unless you turn them on. The client plays the stock XMage client's \
             own sounds, from the sounds folder of an XMage installation (mage-client/sounds), \
             for the same events.",
        );
        ui.add_space(4.0);
        ui.checkbox(&mut settings.enabled, "Play XMage's sounds");
        ui.horizontal(|ui| {
            ui.label("Sounds folder");
            let shown = settings.folder.as_ref().map_or_else(
                || "Not chosen".to_owned(),
                |folder| folder.display().to_string(),
            );
            ui.label(RichText::new(shown).monospace());
            if ui
                .add_enabled(self.folder.is_none(), egui::Button::new("Choose…"))
                .clicked()
            {
                self.folder = Some(native_file::folder(
                    ui.ctx(),
                    "Choose the sounds folder of an XMage installation",
                ));
            }
        });
        ui.add_enabled_ui(settings.enabled, |ui| {
            if settings.folder.is_some() && !settings.folder_ready() {
                ui.colored_label(
                    theme::palette().warning,
                    "That folder doesn't hold XMage's sounds, such as FeedbackNeeded.wav.",
                );
            }
            if !sounds::available() {
                ui.colored_label(
                    theme::palette().warning,
                    "No sound player was found. Install PipeWire (pw-play), PulseAudio (paplay) \
                     or ALSA (aplay).",
                );
            }
            ui.checkbox(
                &mut settings.game,
                "Game sounds: taps, spells, combat, your turn",
            );
            ui.checkbox(&mut settings.skip, "Auto-pass sounds");
            ui.checkbox(&mut settings.draft, "Draft sounds");
            ui.checkbox(
                &mut settings.other,
                "Lobby and tournament sounds: players joining and leaving, games starting",
            );
            if ui
                .add_enabled(settings.folder_ready(), egui::Button::new("Play a sound"))
                .clicked()
                && let Some(folder) = &settings.folder
                && !sounds::try_folder(folder)
            {
                self.notice
                    .set(("The sound couldn't be played.".into(), true));
            }
        });
        // Stock's Music box: on, and the folder to play from.
        ui.separator();
        ui.label(RichText::new("Music").strong());
        ui.checkbox(&mut settings.music, "Play music during match")
            .on_hover_text(
                "While a game is on screen, a random MP3 or WAV file from the folder plays, then \
                 another, until you leave the game, as in the stock client.",
            );
        ui.add_enabled_ui(settings.music, |ui| {
            let folder = settings.music_folder();
            ui.horizontal_wrapped(|ui| {
                ui.label("Playing from folder");
                let shown = folder.as_ref().map_or_else(
                    || "Not chosen".to_owned(),
                    |folder| folder.display().to_string(),
                );
                ui.label(RichText::new(shown).monospace());
                if ui
                    .add_enabled(self.music_folder.is_none(), egui::Button::new("Browse…"))
                    .clicked()
                {
                    self.music_folder = Some(native_file::folder(
                        ui.ctx(),
                        "Choose the folder to play music from",
                    ));
                }
                if settings.music_folder.is_some()
                    && ui
                        .button("Default")
                        .on_hover_text("The music folder in the client's data folder.")
                        .clicked()
                {
                    settings.music_folder = None;
                }
            });
            // Counted again every few seconds, for files added meanwhile.
            let count = match folder.as_deref() {
                None => 0,
                Some(folder) => match &self.music_tracks {
                    Some((counted, at, count))
                        if counted == folder
                            && at.elapsed() < std::time::Duration::from_secs(3) =>
                    {
                        *count
                    }
                    _ => {
                        let count = crate::music::tracks(folder).len();
                        self.music_tracks =
                            Some((folder.to_path_buf(), std::time::Instant::now(), count));
                        count
                    }
                },
            };
            let (text, colour) = match count {
                0 => (
                    "No MP3 or WAV files there.".to_owned(),
                    theme::palette().warning,
                ),
                1 => ("1 track.".to_owned(), theme::palette().muted),
                count => (format!("{count} tracks."), theme::palette().muted),
            };
            ui.label(RichText::new(text).small().color(colour));
        });
        if let Some(pending) = &self.music_folder {
            match pending.answer() {
                Answer::Waiting => {}
                Answer::Cancelled => self.music_folder = None,
                Answer::Chosen(folder) => {
                    self.music_folder = None;
                    settings.music_folder = Some(folder);
                    settings.music = true;
                }
            }
        }
        if let Some(pending) = &self.folder {
            match pending.answer() {
                Answer::Waiting => {}
                Answer::Cancelled => self.folder = None,
                Answer::Chosen(folder) => {
                    self.folder = None;
                    settings.folder = Some(sounds_folder(folder));
                    settings.enabled = true;
                }
            }
        }
        (settings != *current).then_some(Change::Sounds(settings))
    }
}

/// The folder chosen, or its `sounds` folder when an XMage installation's folder was chosen.
fn sounds_folder(folder: PathBuf) -> PathBuf {
    [
        folder.join("sounds"),
        folder.join("mage-client/sounds"),
        folder.join("xmage/mage-client/sounds"),
    ]
    .into_iter()
    .find(|candidate| candidate.join("FeedbackNeeded.wav").is_file())
    .unwrap_or(folder)
}

/// Where card pictures and the card catalogue come from, as the stock client's download
/// sources offer them, with an address of your own for either.
fn card_sources(
    ui: &mut egui::Ui,
    source: &PictureSource,
    language: &str,
    address: &str,
) -> Option<Change> {
    let mut change = None;
    ui.label(RichText::new("Card pictures and catalogue").strong());
    egui::Grid::new("card-sources")
        .num_columns(2)
        .spacing([18.0, 10.0])
        .show(ui, |ui| {
            ui.label("Pictures from");
            let mut chosen = source.clone();
            crate::combo_box::ComboBox::from_id_salt("picture-source")
                .selected_text(chosen.label())
                .width(330.0)
                .show_ui(ui, |ui| {
                    for option in [
                        PictureSource::ScryfallNormal,
                        PictureSource::ScryfallLarge,
                        PictureSource::ScryfallSmall,
                        PictureSource::Gatherer,
                        PictureSource::Custom(String::new()),
                    ] {
                        let selected =
                            std::mem::discriminant(&option) == std::mem::discriminant(&chosen);
                        if ui.selectable_label(selected, option.label()).clicked() && !selected {
                            chosen = option;
                        }
                    }
                });
            ui.end_row();
            if let PictureSource::Custom(pattern) = &mut chosen {
                ui.label("Picture address");
                ui.add(
                    crate::theme::singleline(ui, pattern)
                        .hint_text("https://example.com/{set}/{number}.jpg")
                        .desired_width(330.0)
                        .char_limit(512),
                )
                .on_hover_text(
                    "{set} is the set code, {number} the collector number, {name} the card's \
                     name and {id} Scryfall's ID of the printing.",
                );
                ui.end_row();
            }
            if &chosen != source {
                change = Some(Change::PictureSource(chosen));
            }
            // The stock "Preferred language" for card pictures.
            ui.label("Picture language");
            let mut picked = language.to_owned();
            crate::combo_box::ComboBox::from_id_salt("picture-language")
                .selected_text(crate::catalogue::language_name(&picked))
                .width(180.0)
                .show_ui(ui, |ui| {
                    for (code, name) in crate::catalogue::PICTURE_LANGUAGES {
                        ui.selectable_value(&mut picked, code.to_owned(), name);
                    }
                })
                .response
                .on_hover_text(
                    "Scryfall's pictures in this language where the card was printed in it, \
                     English where it wasn't. Tokens, Gatherer's and your own address's \
                     pictures stay English.",
                );
            ui.end_row();
            if picked != language {
                change = Some(Change::PictureLanguage(picked));
            }
            ui.label("Catalogue from");
            let mut typed = address.to_owned();
            ui.add(
                crate::theme::singleline(ui, &mut typed)
                    .hint_text("Scryfall (leave empty)")
                    .desired_width(330.0)
                    .char_limit(512),
            )
            .on_hover_text(
                "Empty, Refresh catalogue reads Scryfall's card list. Or give the address of a \
                 file of Scryfall card objects, one a line, plain or gzipped, as Scryfall's bulk \
                 files are.",
            );
            ui.end_row();
            if typed != address {
                change = Some(Change::CatalogueAddress(typed));
            }
        });
    ui.label(
        RichText::new(
            "Pictures are kept once downloaded, whatever their source; Download pictures… in the \
             card catalogue fetches a whole list of them ahead of time. XMage's Star Wars set and \
             Arena tutorial cards come from the stock client's GrabBag pictures.",
        )
        .color(theme::palette().muted),
    );
    change
}

/// The size limits offered for downloaded pictures, in megabytes; 0 is no limit.
const PICTURE_LIMITS: [u32; 7] = [0, 500, 1_000, 2_000, 5_000, 10_000, 20_000];

/// A size in bytes as people read it: "340 MB", "1.2 GB".
fn size_text(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1_000_000.0;
    if megabytes >= 1_000.0 {
        format!("{:.1} GB", megabytes / 1_000.0)
    } else {
        format!("{megabytes:.0} MB")
    }
}

/// How much disk downloaded pictures may take, how much they take, and a button to remove them.
/// Whether card pictures are downloaded as cards show, with the card settings.
fn picture_download(ui: &mut egui::Ui, current: Appearance) -> Option<Change> {
    let mut appearance = current;
    ui.checkbox(&mut appearance.download_pictures, "Download card pictures")
        .on_hover_text(
            "Pictures come from the source above as cards show, and are kept. Off, only \
             pictures already kept or saved by you show, and other cards keep their text tiles.",
        );
    ui.checkbox(
        &mut appearance.show_missing_pictures,
        "Say when a card's picture is missing",
    )
    .on_hover_text(
        "A card whose picture can't be had says so in its text, with its set and number, as \
         the stock client's \"Display image path for missing images\".",
    );
    (appearance != current).then_some(Change::Appearance(appearance))
}

fn picture_cache(ui: &mut egui::Ui, current: &Current<'_>) -> Option<Change> {
    let (limit, size, clearing) = (
        current.picture_cache_limit,
        current.picture_cache_size,
        current.clearing_pictures,
    );
    let mut change = None;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("Keep downloaded pictures up to");
        let label = |megabytes: u32| {
            if megabytes == 0 {
                "No limit".to_owned()
            } else {
                size_text(u64::from(megabytes) * 1_000_000)
            }
        };
        let mut chosen = limit;
        crate::combo_box::ComboBox::from_id_salt("picture-cache-limit")
            .selected_text(label(chosen))
            .show_ui(ui, |ui| {
                for option in PICTURE_LIMITS {
                    ui.selectable_value(&mut chosen, option, label(option));
                }
            })
            .response
            .on_hover_text(
                "Past the limit, the pictures shown longest ago are removed as new ones come, \
                 and downloaded again when they are needed. Pictures you saved by hand always \
                 stay. Keep no limit to hold a whole list from Download pictures….",
            );
        if chosen != limit {
            change = Some(Change::PictureCacheLimit(chosen));
        }
    });
    ui.horizontal(|ui| {
        let taken = size.map_or_else(|| "measuring…".to_owned(), size_text);
        ui.label(
            RichText::new(format!("Downloaded pictures take {taken}."))
                .color(theme::palette().muted),
        );
        if clearing {
            ui.spinner();
            ui.label("Removing…");
        } else if ui
            .add_enabled(
                size.is_some_and(|size| size > 0),
                egui::Button::new("Remove downloaded pictures"),
            )
            .on_hover_text(
                "Pictures you saved by hand stay; the rest download again as cards show.",
            )
            .clicked()
        {
            change = Some(Change::ClearPictureCache);
        }
    });
    change
}

/// How the client looks: theme, the table's felt and the animations, on Main.
fn look(ui: &mut egui::Ui, appearance: &mut Appearance) {
    egui::Grid::new("appearance")
        .num_columns(2)
        .spacing([18.0, 12.0])
        .show(ui, |ui| {
            ui.label("Theme");
            ui.horizontal(|ui| {
                for choice in ThemeChoice::ALL {
                    ui.radio_value(&mut appearance.theme, choice, choice.label());
                }
            });
            ui.end_row();

            ui.label("Table");
            ui.horizontal_wrapped(|ui| {
                for colour in theme::TableColour::ALL {
                    let (center, edge) = colour.felt();
                    let selected = appearance.table == colour;
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(58.0, 36.0), egui::Sense::click());
                    let painter = ui.painter();
                    painter.rect_filled(rect, 6.0_f32, edge);
                    painter.rect_filled(rect.shrink(6.0), 4.0_f32, center);
                    painter.rect_stroke(
                        rect,
                        6.0_f32,
                        egui::Stroke::new(
                            if selected { 2.5_f32 } else { 1.0 },
                            if selected {
                                theme::palette().accent
                            } else {
                                theme::palette().border
                            },
                        ),
                        egui::StrokeKind::Outside,
                    );
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(colour.label())
                        .clicked()
                    {
                        appearance.table = colour;
                    }
                }
            });
            ui.end_row();
            ui.label("Animations");
            // Each option explains itself: a tooltip on the row never showed, as the options
            // cover it.
            ui.horizontal_wrapped(|ui| {
                use crate::effects::Effects;
                for level in Effects::ALL {
                    let explanation = match level {
                        Effects::System => format!(
                            "Full, or Fades only while your system is set to reduce motion. \
                             Your system {} now.",
                            if Effects::System.resolved() == Effects::Full {
                                "doesn't ask for reduced motion"
                            } else {
                                "asks for reduced motion, so the table fades only"
                            }
                        ),
                        Effects::Full => "Cards glide, permanents flash as they land, numbers \
                                          float up, banners slide in."
                            .to_owned(),
                        Effects::FadesOnly => "Things fade in and out where they are; nothing \
                                               glides, turns, lifts or slides."
                            .to_owned(),
                        Effects::Off => "Every change shows at once, without effects.".to_owned(),
                    };
                    ui.selectable_value(&mut appearance.effects, level, level.label())
                        .on_hover_text(explanation);
                }
            });
            ui.end_row();

            ui.label("Animation speed");
            ui.add_enabled_ui(
                appearance.effects.resolved() != crate::effects::Effects::Off,
                |ui| {
                    crate::stepper::slider(ui, &mut appearance.effects_speed, 50..=150, 1.0, " %");
                },
            );
            ui.end_row();
        });
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "The game table keeps its dark felt in either theme, so cards and arrows read the \
             same.",
        )
        .color(theme::palette().muted),
    );
}

/// The interface and window sizes, on Sizes with each area's size: every size in one place
/// (the owner, 2026-12-12). Returns the window size chosen.
fn whole_sizes(ui: &mut egui::Ui, appearance: &mut Appearance) -> Option<crate::theme::WindowSize> {
    let mut window = None;
    egui::Grid::new("whole-sizes")
        .num_columns(2)
        .spacing([18.0, 12.0])
        .show(ui, |ui| {
            ui.label("Interface size");
            ui.vertical(|ui| {
                ui.horizontal_wrapped(|ui| {
                    for size in SIZES {
                        let scale = f32::from(size) / 100.0;
                        let selected = (appearance.scale - scale).abs() < 0.005;
                        if ui.selectable_label(selected, format!("{size} %")).clicked() {
                            appearance.scale = scale;
                        }
                    }
                });
                let shown = crate::theme::zoom(ui.ctx(), appearance, false);
                let wished = appearance
                    .scale
                    .clamp(*Appearance::SCALES.start(), *Appearance::SCALES.end())
                    * crate::theme::fit_factor(ui.ctx(), appearance);
                // A window too small for the size shows it only as large as leaves the screens
                // their least room.
                let mut fitted = if shown < wished - 0.005 {
                    format!(
                        ", shown at {:.0} %, the most this window has room for",
                        shown * 100.0
                    )
                } else if appearance.fit_window {
                    format!(", shown at {:.0} % with Fit to window", shown * 100.0)
                } else {
                    String::new()
                };
                // A game needs its room: in a window too small for it at this size, games
                // show smaller.
                let game = crate::theme::zoom(ui.ctx(), appearance, true);
                if game < shown - 0.005 {
                    fitted.push_str(&format!(
                        "; games at {:.0} %, as this window is too small for them at this size",
                        game * 100.0
                    ));
                }
                ui.label(
                    RichText::new(format!(
                        "Now {:.0} %{fitted}. Ctrl and + or − change it anywhere, and Ctrl and 0 \
                         returns to 100 % (Cmd on a Mac).",
                        appearance.scale * 100.0
                    ))
                    .small()
                    .color(theme::palette().muted),
                );
            });
            ui.end_row();

            ui.label("Window size");
            ui.vertical(|ui| {
                let (pixels_per_point, screen) = crate::theme::screen(ui.ctx());
                ui.horizontal_wrapped(|ui| {
                    for size in crate::theme::WindowSize::ALL {
                        let fits = size.fits(pixels_per_point, screen);
                        let response = ui
                            .add_enabled(
                                fits,
                                egui::Button::selectable(appearance.window == size, size.label()),
                            )
                            .on_hover_text(size.detail())
                            .on_disabled_hover_text(format!(
                                "{}: bigger than this screen",
                                size.detail()
                            ));
                        if response.clicked() {
                            window = Some(size);
                        }
                    }
                });
                ui.label(
                    RichText::new(
                        "Resizes the window now; it opens at this size from now on. A size as \
                         big as this screen fills it, maximized; a bigger one can't be chosen.",
                    )
                    .small()
                    .color(theme::palette().muted),
                );
            });
            ui.end_row();

            ui.label("Fit to window");
            ui.vertical(|ui| {
                ui.checkbox(
                    &mut appearance.fit_window,
                    "Lay the client out as in a Full HD window and scale it to this one",
                );
                ui.label(
                    RichText::new(
                        "A smaller window, down to the standard one (1120 × 760), then shows \
                         the same screen, smaller and still sharp, and a bigger one shows it \
                         larger; the interface size applies on top. A window smaller than the \
                         standard one rearranges its screens instead.",
                    )
                    .small()
                    .color(theme::palette().muted),
                );
            });
            ui.end_row();
        });
    window
}

/// How a game shows its cards and players, on Game.
fn game_look(ui: &mut egui::Ui, appearance: &mut Appearance) {
    egui::Grid::new("game-look")
        .num_columns(2)
        .spacing([18.0, 12.0])
        .show(ui, |ui| {
            ui.label("Card pop-up after");
            ui.vertical(|ui| {
                // In milliseconds, as stock's slider; 0 turns card pop-ups off.
                let mut millis = (appearance.tooltip_delay * 1000.0).round() as u32;
                let longest = (theme::LONGEST_CARD_DELAY * 1000.0) as u32;
                crate::stepper::slider(ui, &mut millis, 0..=longest, 100.0, " ms");
                appearance.tooltip_delay = millis as f32 / 1000.0;
                ui.label(
                    RichText::new(if millis == 0 {
                        "0 turns card pop-ups off, as in the stock client; Alt+E still shows the \
                         card under the pointer, and a card named in chat opens on a click."
                    } else {
                        "How long the pointer rests on a card before its picture and text show; \
                         0 turns card pop-ups off."
                    })
                    .small()
                    .color(theme::palette().muted),
                );
            });
            ui.end_row();

            ui.label("Permanents");
            ui.checkbox(
                &mut appearance.nonland_same_row,
                "Put non-land permanents in the same row as creatures",
            )
            .on_hover_text(
                "As the stock client's box: on, artifacts, enchantments, planeswalkers and battles \
                 follow the creatures in their row; off, they take a row of their own, beside \
                 the lands.",
            );
            ui.end_row();

            ui.label("Players");
            ui.vertical(|ui| {
                ui.checkbox(
                    &mut appearance.player_names_always,
                    "Show player names on the avatar permanently",
                )
                .on_hover_text(
                    "Off, a player's name shows only while the pointer is on their avatar, as \
                     in the stock client.",
                );
                ui.checkbox(&mut appearance.life_on_avatar, "Display life on the avatar")
                    .on_hover_text(
                        "The player's life over their avatar, as the stock client draws it; the \
                         life total beside it stays.",
                    );
            });
            ui.end_row();

            ui.label("Battlefield cards");
            ui.checkbox(
                &mut appearance.compact_cards,
                "Show only their art and name, for crowded boards",
            )
            .on_hover_text(
                "As XMage Nexus offers: each permanent shows its art with its name across the \
                 top, and its power and toughness, counters and keywords as usual. Point at a \
                 card for the whole picture and text.",
            );
            ui.end_row();
        });
}

/// The key pressed for a capture: `Some(Some(binding))` for a key or chord, `Some(None)` when
/// cancelled, and `None` while still waiting.
fn capture_key(capture: &mut Capture, input: &egui::InputState) -> Option<Option<Binding>> {
    for event in &input.events {
        if let egui::Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } = event
        {
            if *key == Key::Escape && !modifiers.any() {
                return Some(None);
            }
            return Some(Some(Binding::key(*key, *modifiers)));
        }
    }
    let modifiers = input.modifiers;
    if modifiers.command || modifiers.shift || modifiers.alt {
        capture.held |= modifiers;
        return None;
    }
    let held = capture.held;
    // Two modifiers or more make a chord; one alone would fire whenever it's used for clicks.
    let count = [held.command, held.shift, held.alt]
        .into_iter()
        .filter(|on| *on)
        .count();
    (count >= 2).then(|| Some(Binding::chord(held)))
}

/// Binds a key to a command, taking it from another command that had it.
fn bind(keymap: &Keymap, command: Command, binding: Binding) -> (Keymap, Option<Command>) {
    let mut keymap = keymap.clone();
    let mut moved = None;
    for other in Command::ALL {
        let bindings = keymap.bindings(other);
        if other != command && bindings.contains(&binding) {
            moved = Some(other);
            keymap.bindings.insert(other, unbound(bindings, binding));
        }
    }
    let mut bindings = keymap.bindings(command);
    if !bindings.contains(&binding) {
        bindings.push(binding);
    }
    keymap.bindings.insert(command, bindings);
    (keymap, moved)
}

fn unbound(bindings: Vec<Binding>, binding: Binding) -> Vec<Binding> {
    bindings
        .into_iter()
        .filter(|kept| *kept != binding)
        .collect()
}

/// Your avatar, chosen from the stock client's 23 as on its Avatars tab; XMage shows it to the
/// other players on your game seat.
fn avatar_choice(ui: &mut egui::Ui, avatar: &mut u16) {
    ui.horizontal(|ui| {
        ui.label("Your avatar");
        let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 40.0), egui::Sense::click());
        crate::avatars::paint(ui, rect, i32::from(*avatar), 6.0);
        let stroke = if response.hovered() {
            theme::palette().accent
        } else {
            theme::palette().border
        };
        ui.painter().rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.5_f32, stroke),
            egui::StrokeKind::Outside,
        );
        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Choose another");
        egui::Popup::menu(&response).show(|ui| {
            theme::menu_rows(ui, |ui| {
                ui.label(RichText::new("Choose your avatar").strong());
                egui::Grid::new("avatar-grid")
                    .spacing([6.0, 6.0])
                    .show(ui, |ui| {
                        for (index, id) in crate::avatars::CHOICES.enumerate() {
                            let (tile, pick) = ui
                                .allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::click());
                            crate::avatars::paint(ui, tile, i32::from(id), 6.0);
                            // The chosen one ringed, as the stock tab's green border marks it.
                            let ring = if id == *avatar {
                                Some(theme::palette().accent)
                            } else if pick.hovered() {
                                Some(theme::palette().border)
                            } else {
                                None
                            };
                            if let Some(ring) = ring {
                                ui.painter().rect_stroke(
                                    tile,
                                    6.0,
                                    egui::Stroke::new(2.0_f32, ring),
                                    egui::StrokeKind::Outside,
                                );
                            }
                            if pick
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                *avatar = id;
                                ui.close();
                            }
                            if index % 6 == 5 {
                                ui.end_row();
                            }
                        }
                    });
            });
        });
        ui.label(
            RichText::new("Shown to the other players on your game seat.")
                .small()
                .color(theme::palette().muted),
        );
    });
}

/// Your flag, chosen from the stock client's list with a field to find one; XMage shows it to
/// other players beside your name.
fn flag_choice(ui: &mut egui::Ui, flag: &mut crate::flags::Flag) {
    ui.horizontal(|ui| {
        ui.label("Your flag");
        let _ = crate::flags::picture_ui(ui, flag.code());
        crate::combo_box::ComboBox::from_id_salt("preferences-flag")
            .selected_text(flag.name())
            .height(320.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                let id = ui.make_persistent_id("preferences-flag-find");
                let mut find: String = ui.data_mut(|data| data.get_temp(id).unwrap_or_default());
                let field = ui.add(
                    crate::theme::singleline(ui, &mut find)
                        .hint_text("Find a country")
                        .desired_width(f32::INFINITY),
                );
                if !field.has_focus() && find.is_empty() {
                    field.request_focus();
                }
                let needle = find.trim().to_lowercase();
                let before = *flag;
                for (name, code) in crate::flags::FLAGS {
                    if !needle.is_empty()
                        && !name.to_lowercase().contains(&needle)
                        && code != needle
                    {
                        continue;
                    }
                    if let Some(choice) = crate::flags::Flag::from_code(code) {
                        ui.horizontal(|ui| {
                            let _ = crate::flags::picture_ui(ui, code);
                            ui.selectable_value(flag, choice, name);
                        });
                    }
                }
                if *flag != before {
                    find.clear();
                    ui.close();
                }
                ui.data_mut(|data| data.insert_temp(id, find));
            });
        ui.label(
            RichText::new("Shown to other players beside your name.")
                .small()
                .color(theme::palette().muted),
        );
    });
}

/// How the auto-passes show in a game, as the Auto-pass choices setting names it.
fn auto_pass_label(buttons: bool) -> &'static str {
    if buttons {
        "As buttons over the game's buttons"
    } else {
        "In the Auto-pass menu"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_moves_from_the_command_that_had_it() {
        let space = Binding::key(Key::Space, Modifiers::NONE);
        let (keymap, moved) = bind(&Keymap::default(), Command::Undo, space);
        assert_eq!(moved, Some(Command::Confirm));
        assert!(keymap.bindings(Command::Undo).contains(&space));
        assert!(!keymap.bindings(Command::Confirm).contains(&space));
        assert!(
            keymap
                .bindings(Command::Confirm)
                .contains(&Binding::key(Key::F2, Modifiers::NONE)),
            "F2 stays"
        );
        let (again, moved) = bind(&keymap, Command::Undo, space);
        assert_eq!(moved, None);
        assert_eq!(
            again.bindings(Command::Undo),
            keymap.bindings(Command::Undo)
        );
    }

    #[test]
    fn a_chosen_installation_finds_its_sounds_folder() {
        let root = tempfile::tempdir().unwrap();
        let sounds = root.path().join("xmage/mage-client/sounds");
        std::fs::create_dir_all(&sounds).unwrap();
        std::fs::write(sounds.join("FeedbackNeeded.wav"), b"RIFF").unwrap();
        assert_eq!(sounds_folder(root.path().to_path_buf()), sounds);
        assert_eq!(sounds_folder(sounds.clone()), sounds);
    }
}
