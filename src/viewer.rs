use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use anyhow::{Context, Result, bail};
use eframe::egui::{self, Color32, RichText, TextureHandle, Vec2};
use image::RgbaImage;

use crate::card_images::CardImages;
use crate::card_search::{CardRow, CardSearch};
use crate::catalogue::{Face, KindFilter, PictureSource, Printing, SearchFilter, Store};
use crate::deck::Zone;
use crate::deck_editor::Editor;
use crate::lobby_ui::Lobby;
use crate::native_file;
use crate::picture_download::{self, Download, DownloadDialog};
use crate::preferences_ui::{Change, Current, PreferencesScreen};
use crate::sounds::{self, SoundSettings};
use crate::theme::{self, Appearance};

pub const USAGE: &str = "xmage-rust catalogue [--data-dir DIRECTORY] [--sync | --import FILE]";
pub const DESKTOP_USAGE: &str =
    "xmage-rust desktop [--data-dir DIRECTORY] [xmage://join/SERVER/TABLE]";
/// How long a screen takes to fade in when it changes.
const SCREEN_FADE_SECONDS: f64 = 0.22;
const DOWNLOAD_PICTURES: &str = "Download pictures…";

/// The jobs the catalogue runs in the background, by the label the header shows while one runs.
const COPYING_PICTURES: &str = "Copying pictures";
const COPYING_CATALOGUE: &str = "Copying the catalogue";
const REMOVING_PICTURES: &str = "Removing downloaded pictures";
const DOWNLOADING_CATALOGUE: &str = "Downloading catalogue";
const SAVING_IMAGE: &str = "Saving image";
const JOB_LABELS: [&str; 5] = [
    COPYING_PICTURES,
    COPYING_CATALOGUE,
    REMOVING_PICTURES,
    DOWNLOADING_CATALOGUE,
    SAVING_IMAGE,
];

/// What the header shows beside the catalogue button, room permitting there.
#[derive(Clone, Copy)]
enum HeaderExtra {
    Download,
    Job,
    Count,
}
/// The setting keys of where card pictures and the catalogue come from.
const PICTURE_SOURCE: &str = "picture-source";
const CATALOGUE_ADDRESS: &str = "catalogue-address";
/// The setting key of the language card pictures are shown in.
const PICTURE_LANGUAGE: &str = "picture-language";
/// The most megabytes downloaded pictures may take, 0 for no limit.
pub(crate) const PICTURE_CACHE_LIMIT: &str = "picture-cache-limit";

enum Launch {
    Viewer,
    Sync,
    Import(PathBuf),
}

pub fn command(mut arguments: impl Iterator<Item = String>, start_in_lobby: bool) -> Result<()> {
    let usage = if start_in_lobby { DESKTOP_USAGE } else { USAGE };
    let mut directory = None;
    let mut launch = None;
    let mut invite = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            link if start_in_lobby && invite.is_none() && link.starts_with("xmage://") => {
                invite = Some(
                    crate::invite::parse(link)
                        .with_context(|| format!("{link:?} is not an XMage invite link"))?,
                );
            }
            "--help" | "-h" => {
                println!("Usage: {usage}");
                return Ok(());
            }
            "--data-dir" if directory.is_none() => {
                directory = Some(PathBuf::from(
                    arguments.next().context("--data-dir needs a directory")?,
                ));
            }
            "--sync" if !start_in_lobby && launch.is_none() => launch = Some(Launch::Sync),
            "--import" if !start_in_lobby && launch.is_none() => {
                launch = Some(Launch::Import(PathBuf::from(
                    arguments.next().context("--import needs a file")?,
                )));
            }
            _ => bail!("unexpected or repeated argument {argument:?}\nUsage: {usage}"),
        }
    }
    // A client already running takes the invite; this one then has nothing to do.
    if invite.as_ref().is_some_and(crate::invite::hand_off) {
        return Ok(());
    }
    let launch = launch.unwrap_or(Launch::Viewer);
    // Where the files are: --data-dir keeps everything in one folder, as before; else the
    // pointer file says, and the window's first start asks.
    use crate::locations::{self, Found};
    let directory = match directory {
        Some(directory) => {
            // A portable layout given by its folder keeps its layout.
            let (home, catalogue) = locations::data_dir(&directory);
            locations::set_home(&home);
            catalogue
        }
        None => match locations::find()? {
            Found::Pointer { home, catalogue } => {
                locations::set_home(&home);
                catalogue
            }
            found if matches!(launch, Launch::Viewer) => {
                let (existing, missing) = match found {
                    Found::OneFolder(folder) => (Some(folder), None),
                    Found::Missing { catalogue, .. } => (None, Some(catalogue)),
                    _ => (None, None),
                };
                return run(Start::Setup(existing, missing), start_in_lobby, invite);
            }
            Found::Missing { catalogue, .. } => {
                bail!(
                    "the catalogue isn't in {} now; start the client to choose another place",
                    catalogue.display()
                )
            }
            Found::OneFolder(folder) => {
                locations::set_home(&folder);
                folder
            }
            // A terminal command before any first start makes the default layout.
            Found::Nothing => {
                let home = locations::program_folder()
                    .filter(|folder| locations::writable(folder))
                    .map_or_else(locations::user_folder, Ok)?;
                let chosen = crate::setup_ui::Chosen {
                    layout: locations::Layout::under(&home),
                    move_from: None,
                    adopt: false,
                };
                crate::setup_ui::apply(&chosen)?
            }
        },
    };
    let mut store = Store::open(&directory)?;
    let imported = match launch {
        Launch::Viewer => return run(Start::Ready(directory, store), start_in_lobby, invite),
        Launch::Sync => store.sync()?,
        Launch::Import(path) => store.import_file(&path)?,
    };
    println!("Imported {imported} printings into {}", directory.display());
    Ok(())
}

/// How the window starts: with the catalogue open, or with the first start's question.
enum Start {
    Ready(PathBuf, Store),
    /// The first start; an install from before is in this folder, or a pointer's catalogue
    /// is missing from this one.
    Setup(Option<PathBuf>, Option<PathBuf>),
}

/// The window: the first start's question until it is answered, then the client.
enum Shell {
    Setup {
        screen: Box<crate::setup_ui::SetupScreen>,
        start_in_lobby: bool,
        invite: Option<crate::invite::Invite>,
        /// The chosen folders while files move into them on a thread of their own.
        working: Option<Box<(crate::setup_ui::Chosen, Receiver<Result<PathBuf>>)>>,
    },
    Main(Box<Viewer>),
}

impl eframe::App for Shell {
    fn update(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        let Shell::Setup {
            screen,
            start_in_lobby,
            invite,
            working,
        } = self
        else {
            if let Shell::Main(viewer) = self {
                viewer.update(context, frame);
            }
            return;
        };
        if let Some(job) = working {
            let (_, receiver) = &**job;
            match receiver.try_recv() {
                Err(TryRecvError::Empty) => {
                    egui::CentralPanel::default().show(context, |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label("Moving your files…");
                            });
                        });
                    });
                    context.request_repaint_after(std::time::Duration::from_millis(200));
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    screen.error = Some("moving the files stopped early".into());
                    *working = None;
                }
                Ok(Err(error)) => {
                    screen.error = Some(format!("{error:#}"));
                    *working = None;
                }
                Ok(Ok(directory)) => {
                    let opened = Store::open(&directory).and_then(|store| {
                        let mut viewer = Viewer::new(directory, store, *start_in_lobby)?;
                        viewer.started(context, invite.take());
                        Ok(viewer)
                    });
                    match opened {
                        Ok(viewer) => *self = Shell::Main(Box::new(viewer)),
                        Err(error) => {
                            screen.error = Some(format!("{error:#}"));
                            *working = None;
                        }
                    }
                    return;
                }
            }
        }
        let chosen = screen.show(context);
        // The screen's folder pickers open from here, as the main screen's do.
        native_file::show(context, frame);
        if let Some(chosen) = chosen {
            let (sender, receiver) = mpsc::channel();
            let job = chosen.clone();
            let context = context.clone();
            let started = thread::Builder::new()
                .name("first-start".into())
                .spawn(move || {
                    let _ = sender.send(crate::setup_ui::apply(&job));
                    context.request_repaint();
                });
            match started {
                Ok(_) => *working = Some(Box::new((chosen, receiver))),
                Err(error) => screen.error = Some(error.to_string()),
            }
        }
    }
}

fn run(start: Start, start_in_lobby: bool, invite: Option<crate::invite::Invite>) -> Result<()> {
    // Linux: the icon and menu entry the desktop shows the window with (linux_desktop.rs).
    #[cfg(all(unix, not(target_os = "macos")))]
    std::thread::spawn(|| match crate::linux_desktop::integrate() {
        Ok(written) => {
            for path in written {
                eprintln!("Wrote {}", path.display());
            }
        }
        Err(error) => eprintln!("The icon and menu entry weren't written: {error:#}"),
    });
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("XMage Rust")
            .with_app_id("xmage-rust")
            .with_icon(theme::app_icon())
            .with_inner_size(theme::WindowSize::Standard.logical(1.0))
            .with_min_inner_size(theme::SCREEN_ROOM),
        ..Default::default()
    };
    let shell = match start {
        Start::Ready(directory, store) => {
            Shell::Main(Box::new(Viewer::new(directory, store, start_in_lobby)?))
        }
        Start::Setup(existing, missing) => Shell::Setup {
            screen: Box::new(crate::setup_ui::SetupScreen::new(existing, missing)),
            start_in_lobby,
            invite: None,
            working: None,
        },
    };
    let mut invite = invite;
    eframe::run_native(
        "XMage Rust",
        options,
        Box::new(move |creation| {
            let mut shell = shell;
            match &mut shell {
                Shell::Main(viewer) => viewer.started(&creation.egui_ctx, invite.take()),
                Shell::Setup {
                    invite: waiting, ..
                } => {
                    theme::apply(&creation.egui_ctx, &Appearance::default());
                    *waiting = invite.take();
                }
            }
            Ok(Box::new(shell))
        }),
    )
    .map_err(|error| anyhow::anyhow!("could not open the XMage window: {error}"))
}

struct Selected {
    printing: Printing,
    /// Every printing of the card, newest first, to choose one in the details.
    printings: Vec<Printing>,
    faces: Vec<Face>,
    face_index: usize,
    /// The picture saved by hand for the face shown, at its own size; drawn from a copy made
    /// for the pixels it covers (see [`art_preview`]).
    saved: Option<RgbaImage>,
    /// Counts the pictures saved, so a new one replaces the copy drawn from the old.
    saved_number: u64,
    /// Whether the face shown has a picture of its own, as the back of a two-faced card; the
    /// faces of a split or adventure card share the front's.
    face_picture: bool,
}

enum Completed {
    /// Printings imported, and the hosted picture index's size or why it couldn't be fetched.
    Synced(usize, std::result::Result<usize, String>),
    Saved {
        printing: String,
        face: usize,
        image: RgbaImage,
        /// The printing's set and collector number, whose copies are made again.
        set: String,
        number: String,
    },
    /// The bytes of downloaded pictures removed, and whether the file gave the space back.
    PicturesCleared(u64, bool),
    /// The pictures were copied to this file, kept there from the next start.
    PicturesMoved(PathBuf),
    /// The catalogue was copied to this file, used from the next start.
    CatalogueMoved(PathBuf),
}

struct Job {
    label: &'static str,
    receiver: Receiver<Result<Completed>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Lobby,
    Catalogue,
    Decks,
    Preferences,
}

struct Viewer {
    /// The size the window is to take: the one chosen in Preferences, at the start and when it
    /// is chosen. Taken on a frame whose zoom stays as it is ([`theme::resize_window`]).
    window_wanted: Option<theme::WindowSize>,
    directory: PathBuf,
    store: Store,
    images: CardImages,
    screen: Screen,
    deck_editor: Editor,
    lobby: Lobby,
    /// The window title last set: the stock title's client and server versions.
    title: String,
    count: usize,
    query: String,
    filter: SearchFilter,
    /// Whether the catalogue has the details the filters need, which a refresh stores.
    filters_ready: bool,
    /// The catalogue's sets, newest first, for the set filter.
    sets: Vec<(String, String)>,
    page: usize,
    has_next: bool,
    /// The search's page: one row per card, with the printing it shows.
    results: Vec<CardRow>,
    card_search: CardSearch,
    selected: Option<Selected>,
    image_url: String,
    /// The catalogue's notice: its words, their colour, and whether it stays until closed.
    notice: crate::notice::Held<(String, Color32, bool)>,
    job: Option<Job>,
    /// The page on screen and when it appeared, so a new page fades in.
    shown: Option<(Screen, bool, bool, bool)>,
    shown_at: f64,
    /// The app icon in the header, uploaded on the first frame.
    brand: Option<egui::TextureHandle>,
    appearance: Appearance,
    sounds: SoundSettings,
    preferences: PreferencesScreen,
    /// Whether the chosen card's details show, in a popup over the catalogue's pictures.
    details_open: bool,
    draft_log: bool,
    picture_source: PictureSource,
    /// Where Refresh catalogue reads the catalogue from; empty for Scryfall.
    catalogue_address: String,
    /// The language card pictures are shown in, by Scryfall's code.
    picture_language: String,
    /// The most megabytes downloaded pictures may take, 0 for no limit.
    picture_cache_limit: u32,
    /// Whether the window had the focus last frame.
    focused: bool,
    /// Invite links handed over by clients started after this one.
    invites: Option<Receiver<crate::invite::Invite>>,
    /// Whether to ask GitHub for a newer version at start.
    update_check: bool,
    /// The answer, while it is on its way.
    update_answer: Option<Receiver<Option<crate::update::Release>>>,
    /// A newer version, until dismissed.
    update: Option<crate::update::Release>,
    /// How many bytes downloaded pictures take, measured when Preferences shows and again
    /// after they change there.
    picture_cache_size: Option<u64>,
    /// Every folder as it is now, measured with the pictures' size.
    folders_now: Option<crate::folders_ui::FoldersNow>,
    /// The pictures' size and the folders being measured on a thread of their own: summing
    /// thousands of pictures in the catalogue took long enough to hold up Preferences as it
    /// opened (the owner, 2026-12-08: "often, not always, the client lags").
    measuring: Option<Receiver<Measured>>,
    /// Whether this visit to Preferences has its measures, so a failed one isn't tried again
    /// every frame.
    measured: bool,
    download_dialog: Option<DownloadDialog>,
    download: Option<Download>,
}

impl Viewer {
    /// What starts with the window: the theme, the invite listener, the system's motion
    /// setting, the update check and an invite the client was started with.
    fn started(&mut self, context: &egui::Context, invite: Option<crate::invite::Invite>) {
        theme::apply(context, &self.appearance);
        self.invites = crate::invite::listen(context.clone());
        // The system's motion setting, read once for Preferences whatever is chosen.
        crate::effects::follow_system();
        if self.update_check {
            let (sender, receiver) = mpsc::channel();
            let context = context.clone();
            // A failed check is only a check not made.
            let _ = thread::Builder::new()
                .name("update-check".into())
                .spawn(move || {
                    let _ = sender.send(crate::update::check().ok().flatten());
                    context.request_repaint();
                });
            self.update_answer = Some(receiver);
        }
        if let Some(invite) = invite {
            self.lobby.invite(invite);
        }
    }

    fn new(directory: PathBuf, store: Store, start_in_lobby: bool) -> Result<Self> {
        for place in crate::locations::Place::ALL {
            if let Ok(folder) = store.folder(place) {
                crate::locations::remember(place, &folder);
            }
        }
        // A stock picture folder not there now (a drive unplugged) is only not read this run.
        crate::stock_pictures::set_folder(
            store
                .setting::<String>(crate::stock_pictures::SETTING)
                .ok()
                .flatten()
                .filter(|folder| !folder.is_empty())
                .map(PathBuf::from),
        );
        let count = store.count()?;
        let mut card_search = CardSearch::default();
        let (results, has_next) = card_search.search(&store, "", &SearchFilter::default(), 0)?;
        let filters_ready = store.has_card_rules()?;
        let sets = store.sets_newest_first()?;
        let deck_editor = Editor::new(&store)?;
        let lobby = Lobby::new(&store)?;
        let appearance: Appearance = store
            .setting(theme::APPEARANCE_SETTING)?
            .unwrap_or_default();
        let sounds: SoundSettings = store.setting(sounds::SETTING)?.unwrap_or_default();
        let draft_log = store.setting(crate::draft_log::SETTING)?.unwrap_or(true);
        let picture_source: PictureSource = store.setting(PICTURE_SOURCE)?.unwrap_or_default();
        let catalogue_address: String = store.setting(CATALOGUE_ADDRESS)?.unwrap_or_default();
        let picture_language: String = store
            .setting(PICTURE_LANGUAGE)?
            .unwrap_or_else(|| "en".to_owned());
        let picture_cache_limit: u32 = store.setting(PICTURE_CACHE_LIMIT)?.unwrap_or(0);
        let update_check: bool = store.setting(crate::update::SETTING)?.unwrap_or(true);
        sounds::configure(&sounds);
        let screen = if start_in_lobby {
            Screen::Lobby
        } else if deck_editor.has_saved_deck() {
            Screen::Decks
        } else {
            Screen::Catalogue
        };
        Ok(Self {
            shown: None,
            shown_at: 0.0,
            brand: None,
            images: {
                let mut images = CardImages::new(directory.clone());
                images.set_download(appearance.download_pictures);
                images.show_missing = appearance.show_missing_pictures;
                images.set_source(picture_source.clone());
                images.set_language(&picture_language);
                images.set_cache_limit(u64::from(picture_cache_limit) * 1_000_000);
                images
            },
            directory,
            store,
            screen,
            deck_editor,
            lobby,
            title: String::new(),
            count,
            query: String::new(),
            filter: SearchFilter::default(),
            filters_ready,
            sets,
            page: 0,
            has_next,
            results,
            card_search,
            selected: None,
            image_url: String::new(),
            notice: Default::default(),
            job: None,
            appearance,
            sounds,
            preferences: PreferencesScreen::default(),
            details_open: false,
            draft_log,
            picture_source,
            catalogue_address,
            picture_language,
            picture_cache_limit,
            focused: true,
            folders_now: None,
            measuring: None,
            measured: false,
            invites: None,
            update_check,
            update_answer: None,
            update: None,
            picture_cache_size: None,
            download_dialog: None,
            download: None,
            // The window opens at the standard size; the size chosen in Preferences follows once
            // the screen is known, as Full HD and QHD are screen pixels and a size that fills the
            // screen maximizes the window.
            window_wanted: (appearance.window != theme::WindowSize::Standard)
                .then_some(appearance.window),
        })
    }

    /// Applies and saves a change made on the Preferences screen.
    fn apply_preference(&mut self, context: &egui::Context, change: Change) {
        let saved = match change {
            Change::Appearance(appearance) => {
                self.appearance = appearance;
                theme::apply(context, &appearance);
                self.images.set_download(appearance.download_pictures);
                self.images.show_missing = appearance.show_missing_pictures;
                self.store
                    .save_setting(theme::APPEARANCE_SETTING, &appearance)
            }
            Change::Window(size) => {
                self.window_wanted = Some(size);
                self.appearance.window = size;
                self.store
                    .save_setting(theme::APPEARANCE_SETTING, &self.appearance)
            }
            Change::Game(preferences) => self.lobby.set_game_preferences(&self.store, preferences),
            Change::Keymap(keymap) => self.lobby.set_keymap(&self.store, keymap),
            Change::AutoTap(on) => self.lobby.set_auto_tap(&self.store, on),
            Change::SmartStops(on) => self.lobby.set_smart_stops(&self.store, on),
            Change::TurnRecap(on) => self.lobby.set_turn_recap(&self.store, on),
            Change::AutoPassButtons(on) => self.lobby.set_auto_pass_buttons(&self.store, on),
            Change::Profanity(level) => self.lobby.set_profanity(&self.store, level),
            Change::PictureSource(source) => {
                self.images.set_source(source.clone());
                self.images.retry_missing();
                self.picture_source = source;
                self.store
                    .save_setting(PICTURE_SOURCE, &self.picture_source)
            }
            Change::PictureLanguage(language) => {
                self.images.set_language(&language);
                self.picture_language = language;
                self.store
                    .save_setting(PICTURE_LANGUAGE, &self.picture_language)
            }
            Change::PictureCacheLimit(megabytes) => {
                self.picture_cache_limit = megabytes;
                self.images
                    .set_cache_limit(u64::from(megabytes) * 1_000_000);
                self.remeasure();
                self.store.save_setting(PICTURE_CACHE_LIMIT, &megabytes)
            }
            Change::PictureFolder(folder) => {
                if self.download.is_some() {
                    Err(anyhow::anyhow!(
                        "stop the picture download first; it writes to the pictures being copied"
                    ))
                } else if self.job.is_some() {
                    Err(anyhow::anyhow!(
                        "wait for the catalogue to finish what it is doing first"
                    ))
                } else {
                    self.start_job(context, COPYING_PICTURES, move |store| {
                        store.move_pictures(&folder).map(Completed::PicturesMoved)
                    })
                }
            }
            Change::CatalogueFolder(folder) => {
                if self.job.is_some() || self.download.is_some() {
                    Err(anyhow::anyhow!(
                        "wait for the catalogue and any picture download to finish first"
                    ))
                } else {
                    self.start_job(context, COPYING_CATALOGUE, move |store| {
                        store.move_catalogue(&folder).map(Completed::CatalogueMoved)
                    })
                }
            }
            Change::StockPictures(chosen) => self.use_stock_pictures(chosen),
            Change::FolderUse(place, folder) => std::fs::create_dir_all(&folder)
                .map_err(anyhow::Error::from)
                .and_then(|()| self.store.set_folder(place, &folder))
                .map(|()| self.folder_changed(place, &folder, "Now using")),
            Change::FolderMove(place, folder) => self
                .store
                .folder(place)
                .and_then(|old| crate::locations::move_contents(place, &old, &folder))
                .and_then(|()| self.store.set_folder(place, &folder))
                .map(|()| self.folder_changed(place, &folder, "Moved to")),
            Change::OpenFolder(folder) => crate::locations::open_folder(&folder),
            Change::ClearPictureCache => {
                if self.job.is_some() {
                    Err(anyhow::anyhow!(
                        "wait for the catalogue to finish what it is doing first"
                    ))
                } else {
                    self.start_job(context, REMOVING_PICTURES, |store| {
                        store
                            .clear_picture_cache()
                            .map(|(bytes, shrank)| Completed::PicturesCleared(bytes, shrank))
                    })
                }
            }
            Change::NoticeOver => {
                self.notice.clear();
                Ok(())
            }
            Change::UpdateCheck(on) => {
                self.update_check = on;
                if !on {
                    self.update = None;
                }
                self.store.save_setting(crate::update::SETTING, &on)
            }
            Change::RegisterInvites => crate::invite::register().map(|done| {
                self.notice.set((done, theme::palette().accent, false));
            }),
            Change::CatalogueAddress(address) => {
                self.catalogue_address = address;
                self.store
                    .save_setting(CATALOGUE_ADDRESS, &self.catalogue_address)
            }
            Change::DraftLog(on) => {
                self.draft_log = on;
                self.store.save_setting(crate::draft_log::SETTING, &on)
            }
            Change::Sounds(settings) => {
                sounds::configure(&settings);
                let saved = self.store.save_setting(sounds::SETTING, &settings);
                self.sounds = settings;
                saved
            }
        };
        if let Err(error) = saved {
            self.report(error);
        }
    }

    /// Measures the pictures and folders again, as Preferences next shows.
    fn remeasure(&mut self) {
        self.picture_cache_size = None;
        self.measuring = None;
        self.measured = false;
    }

    /// Takes the measures for Preferences once they are in, or starts them on a thread of
    /// their own with a connection of its own; never while a job has the catalogue.
    fn poll_measures(&mut self, context: &egui::Context) {
        if let Some(receiver) = &self.measuring {
            match receiver.try_recv() {
                Ok(measured) => {
                    self.picture_cache_size = measured.cache;
                    if measured.folders.is_some() {
                        self.folders_now = measured.folders;
                    }
                    self.measuring = None;
                    self.measured = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.measuring = None;
                    self.measured = true;
                }
            }
            return;
        }
        if self.measured || self.job.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let directory = self.directory.clone();
        let repaint = context.clone();
        let started = thread::Builder::new()
            .name("preferences-measures".into())
            .spawn(move || {
                let measured = match Store::open(&directory) {
                    Ok(store) => Measured {
                        cache: store.picture_cache_bytes().ok(),
                        folders: measure_folders(&store).ok(),
                    },
                    Err(_) => Measured {
                        cache: None,
                        folders: None,
                    },
                };
                let _ = sender.send(measured);
                repaint.request_repaint();
            });
        match started {
            Ok(_) => self.measuring = Some(receiver),
            Err(_) => self.measured = true,
        }
    }
    /// Reads pictures from a stock XMage client's picture folder from now on, or from none.
    fn use_stock_pictures(&mut self, chosen: Option<PathBuf>) -> Result<()> {
        let folder = match &chosen {
            Some(chosen) => Some(crate::stock_pictures::picture_folder_in(chosen).ok_or_else(
                || {
                    anyhow::anyhow!(
                        "{} has no stock XMage pictures: choose the stock client's \
                         mage-client/plugins/images folder, or the folder XMage is in",
                        chosen.display()
                    )
                },
            )?),
            None => None,
        };
        let kept = folder
            .as_ref()
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();
        self.store
            .save_setting(crate::stock_pictures::SETTING, &kept)?;
        crate::stock_pictures::set_folder(folder.clone());
        self.images.retry_missing();
        // Preferences measures its folders again.
        self.remeasure();
        self.notice.set((
            match &folder {
                Some(folder) => format!("Showing the stock pictures in {}.", folder.display()),
                None => "No longer reading the stock pictures.".to_owned(),
            },
            theme::palette().accent,
            false,
        ));
        Ok(())
    }

    /// After a folder changed: noted for the run, the lists that read it refreshed.
    fn folder_changed(
        &mut self,
        place: crate::locations::Place,
        folder: &std::path::Path,
        done: &str,
    ) {
        crate::locations::remember(place, folder);
        if place == crate::locations::Place::Decks
            && let Err(error) = self.deck_editor.reload_decks(&self.store)
        {
            self.report(error);
            return;
        }
        self.remeasure();
        self.notice.set((
            format!("{done} {}.", folder.display()),
            theme::palette().accent,
            false,
        ));
    }

    fn report(&mut self, error: anyhow::Error) {
        self.notice
            .set((format!("{error:#}"), theme::palette().danger, true));
    }

    /// The catalogue's notice for a notice strip. A failure, whole or in part, stays until it
    /// is closed, as does one that asks for a restart; the rest goes by itself.
    fn notice_shown(
        notice: &crate::notice::Held<(String, Color32, bool)>,
    ) -> Option<crate::notice::Shown<'_>> {
        notice.get().map(|(text, colour, stays)| {
            crate::notice::Shown::new(text, *colour, *stays).given(notice.given())
        })
    }

    fn refresh_search(&mut self) -> Result<()> {
        (self.results, self.has_next) =
            self.card_search
                .search(&self.store, &self.query, &self.filter, self.page)?;
        // The card stays chosen while it is in the results, whichever printing shows.
        if self.selected.as_ref().is_some_and(|card| {
            !self.results.iter().any(|row| {
                row.printing.name == card.printing.name && row.printing.token == card.printing.token
            })
        }) {
            self.selected = None;
            self.image_url.clear();
            self.details_open = false;
        }
        Ok(())
    }

    fn select(&mut self, printing: Printing) -> Result<()> {
        if self
            .selected
            .as_ref()
            .is_some_and(|card| card.printing.id == printing.id)
        {
            return Ok(());
        }
        let faces = self.store.faces(&printing.id)?;
        let image = self.store.image(&printing.id, 0);
        // Another printing of the same card keeps the list; a new card reads its own.
        let printings = match self.selected.take() {
            Some(card)
                if card.printing.name == printing.name && card.printing.token == printing.token =>
            {
                card.printings
            }
            _ => self.store.printings_named(&printing.name, printing.token)?,
        };
        self.selected = Some(Selected {
            printing,
            printings,
            faces,
            face_index: 0,
            saved: None,
            saved_number: 0,
            face_picture: false,
        });
        self.notice.clear();
        self.image_url.clear();
        if let Some(image) = image? {
            self.set_saved(image);
        }
        Ok(())
    }

    fn show_face(&mut self, face: usize) -> Result<()> {
        let Some(card) = self.selected.as_mut() else {
            return Ok(());
        };
        card.face_index = face;
        card.face_picture = face > 0 && self.store.has_face_picture(&card.printing.id, face)?;
        card.saved = None;
        self.image_url.clear();
        self.notice.clear();
        if let Some(image) = self.store.image(&card.printing.id, face)? {
            self.set_saved(image);
        }
        Ok(())
    }

    fn set_saved(&mut self, image: RgbaImage) {
        if let Some(card) = self.selected.as_mut() {
            card.saved = Some(image);
            card.saved_number += 1;
        }
    }

    fn start_job(
        &mut self,
        context: &egui::Context,
        label: &'static str,
        work: impl FnOnce(Store) -> Result<Completed> + Send + 'static,
    ) -> Result<()> {
        let (sender, receiver) = mpsc::channel();
        let context = context.clone();
        let directory = self.directory.clone();
        thread::Builder::new()
            .name("catalogue-worker".into())
            .spawn(move || {
                let result = Store::open(&directory).and_then(work);
                let _ = sender.send(result);
                context.request_repaint();
            })?;
        self.notice.clear();
        self.job = Some(Job { label, receiver });
        Ok(())
    }

    /// Shows the download dialog, starts or stops a download, and reports one that finished.
    fn poll_download(&mut self, context: &egui::Context) {
        if let Some(mut dialog) = self.download_dialog.take() {
            match picture_download::show(context, &mut dialog, &self.store, self.download.as_ref())
            {
                picture_download::Outcome::Open => self.download_dialog = Some(dialog),
                picture_download::Outcome::Close => {}
                picture_download::Outcome::Stop => {
                    if let Some(download) = &self.download {
                        download.stop();
                    }
                    self.download_dialog = Some(dialog);
                }
                picture_download::Outcome::Start {
                    list,
                    source,
                    language,
                    redownload,
                } => {
                    match Download::start(
                        self.directory.clone(),
                        list,
                        source,
                        language,
                        redownload,
                        context,
                    ) {
                        Ok(download) => self.download = Some(download),
                        Err(error) => self.report(error),
                    }
                    self.download_dialog = Some(dialog);
                }
            }
        }
        if self.download.as_ref().is_some_and(Download::finished) {
            let Some(download) = self.download.take() else {
                return;
            };
            let done = download
                .progress
                .done
                .load(std::sync::atomic::Ordering::Relaxed);
            let failed = download
                .progress
                .failed
                .load(std::sync::atomic::Ordering::Relaxed);
            let error = download
                .progress
                .error
                .lock()
                .ok()
                .and_then(|slot| slot.clone());
            self.images.retry_missing();
            let ended = if download.stopped() {
                "Stopped: downloaded"
            } else {
                "Downloaded"
            };
            let any_failed = failed > 0;
            let (done, failed) = (
                picture_download::grouped(done),
                picture_download::grouped(failed),
            );
            let (summary, colour) = match error {
                Some(error) => (
                    format!("Downloading pictures failed: {error}"),
                    theme::palette().danger,
                ),
                None if any_failed => (
                    format!("{ended} {done} pictures; {failed} could not be downloaded."),
                    theme::palette().warning,
                ),
                None => (format!("{ended} {done} pictures."), theme::palette().accent),
            };
            if let Some(dialog) = &mut self.download_dialog {
                dialog.finished(summary.clone());
            }
            self.notice
                .set((summary, colour, colour != theme::palette().accent));
        }
    }

    fn poll_job(&mut self) -> Result<()> {
        let Some(job) = &self.job else { return Ok(()) };
        let result = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("the catalogue operation ended early"))
            }
        };
        self.job = None;
        match result? {
            Completed::Synced(imported, hosted) => {
                self.card_search.reset();
                self.images.icons.retry_missing();
                self.count = self.store.count()?;
                self.filters_ready = self.store.has_card_rules()?;
                self.sets = self.store.sets_newest_first()?;
                self.page = 0;
                self.refresh_search()?;
                self.deck_editor.refresh_catalogue_matches(&self.store)?;
                self.images.retry_missing();
                self.notice.set(match hosted {
                    Ok(pictures) => (
                        format!(
                            "Imported {imported} printings, and the picture index of \
                             {pictures} XMage cards and tokens from mtg.eddinn.net."
                        ),
                        theme::palette().accent,
                        false,
                    ),
                    Err(error) => (
                        format!(
                            "Imported {imported} printings. The picture index from \
                             mtg.eddinn.net couldn't be fetched: {error}"
                        ),
                        theme::palette().warning,
                        true,
                    ),
                });
            }
            Completed::Saved {
                printing,
                face,
                image,
                set,
                number,
            } => {
                // Cards already showing the printing show the saved picture too.
                self.images.forget(&set, &number);
                if self
                    .selected
                    .as_ref()
                    .is_some_and(|card| card.printing.id == printing && card.face_index == face)
                {
                    self.set_saved(image);
                    self.image_url.clear();
                }
                self.notice.set((
                    "Image saved on this device.".into(),
                    theme::palette().accent,
                    false,
                ));
            }
            Completed::CatalogueMoved(file) => {
                self.remeasure();
                self.notice.set((
                    format!(
                        "Catalogue copied to {}. Restart the client to use it there; the copy \
                         in use now is removed then.",
                        file.display()
                    ),
                    theme::palette().accent,
                    true,
                ));
            }
            Completed::PicturesMoved(file) => {
                self.remeasure();
                self.notice.set((
                    format!(
                        "Pictures copied to {}. Restart the client to use them there; the copy \
                         in use now is removed then.",
                        file.display()
                    ),
                    theme::palette().accent,
                    true,
                ));
            }
            Completed::PicturesCleared(bytes, shrank) => {
                self.remeasure();
                let megabytes = bytes as f64 / 1_000_000.0;
                self.notice.set(if shrank {
                    (
                        format!("Removed {megabytes:.0} MB of downloaded pictures."),
                        theme::palette().accent,
                        false,
                    )
                } else {
                    (
                        format!(
                            "Removed {megabytes:.0} MB of downloaded pictures. The file couldn't \
                             give the space back now (another program had it open); new \
                             pictures reuse it."
                        ),
                        theme::palette().warning,
                        true,
                    )
                });
            }
        }
        Ok(())
    }

    fn header(&mut self, context: &egui::Context) {
        // Whether `text` as a button, with `padding` more, fits the room left in the row.
        // Whether the widest of an extra's texts fits in what is left of the row.
        let header_fits = |ui: &egui::Ui, texts: &[(String, f32)]| {
            texts.iter().all(|(text, padding)| {
                let width = ui
                    .painter()
                    .layout_no_wrap(
                        text.clone(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        Color32::WHITE,
                    )
                    .size()
                    .x;
                width + padding <= ui.available_width()
            })
        };
        egui::TopBottomPanel::top("catalogue-toolbar")
            .frame(
                egui::Frame::new()
                    .fill(theme::palette().surface)
                    .stroke(egui::Stroke::new(1.0_f32, theme::palette().border))
                    .inner_margin(egui::Margin::symmetric(20, 10)),
            )
            .show(context, |ui| {
                // What the row beside the tabs has no room for, shown in a row of its own.
                let mut left_out = Vec::new();
                ui.horizontal(|ui| {
                    // The app icon as the brand mark.
                    let mark = self
                        .brand
                        .get_or_insert_with(|| theme::brand_mark(context))
                        .id();
                    ui.add(egui::Image::new((mark, egui::vec2(28.0, 28.0))));
                    ui.label(
                        RichText::new("XMage Rust")
                            .strong()
                            .size(16.0)
                            .color(theme::palette().text),
                    );
                    ui.add_space(28.0);
                    // Roomier tabs: a wide gap between them (frameless buttons have no
                    // padding of their own, so the underline runs under the word).
                    ui.spacing_mut().item_spacing.x = 26.0;
                    let lobby = if self.lobby.in_game() {
                        "Match"
                    } else if self.lobby.in_tournament() {
                        "Tournament"
                    } else {
                        "Lobby"
                    };
                    // Tabs share an underline that slides to the open one.
                    let mut open = None;
                    for (screen, label) in [
                        (Screen::Lobby, lobby),
                        (Screen::Catalogue, "Card catalogue"),
                        (Screen::Decks, "Decks"),
                        (Screen::Preferences, "Preferences"),
                    ] {
                        let selected = self.screen == screen;
                        let tab = ui.add(
                            egui::Button::new(RichText::new(label).color(if selected {
                                theme::palette().text
                            } else {
                                theme::palette().muted
                            }))
                            .frame(false),
                        );
                        if tab.clicked() {
                            // Preferences shows the notices of its own changes (Folders), not
                            // an older one from the catalogue.
                            if screen == Screen::Preferences && !selected {
                                self.notice.clear();
                            }
                            self.screen = screen;
                        }
                        if selected {
                            open = Some(tab.rect);
                        }
                    }
                    if let Some(tab) = open {
                        let id = egui::Id::new("navigation-underline");
                        let x = ui
                            .ctx()
                            .animate_value_with_time(id.with("x"), tab.left(), 0.22);
                        let width =
                            ui.ctx()
                                .animate_value_with_time(id.with("width"), tab.width(), 0.22);
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(x, tab.bottom() + 3.0),
                                egui::vec2(width.max(0.0), 2.5),
                            ),
                            2.0_f32,
                            theme::palette().accent,
                        );
                    }
                    if let Some(release) = &self.update {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.hyperlink_to(
                            RichText::new(format!("Version {} is out", release.version))
                                .color(theme::palette().accent),
                            &release.page,
                        )
                        .on_hover_text("Opens its page on GitHub, with the downloads.");
                        if ui
                            .small_button("×")
                            .on_hover_text("Hide until the next start")
                            .clicked()
                        {
                            self.update = None;
                        }
                    }
                    if self.screen == Screen::Lobby {
                        return;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // The buttons keep their usual padding, with room between them.
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let button = if self.count == 0 {
                            "Download catalogue"
                        } else {
                            "Refresh catalogue"
                        };
                        if ui
                            .add_enabled(self.job.is_none(), egui::Button::new(button))
                            .on_hover_text(if self.catalogue_address.trim().is_empty() {
                                "Download card and token data from Scryfall, and the picture \
                                 index from mtg.eddinn.net"
                            } else {
                                "Download card and token data from the address set in \
                                 Preferences, and the picture index from mtg.eddinn.net"
                            })
                            .clicked()
                        {
                            let address = self.catalogue_address.clone();
                            if let Err(error) =
                                self.start_job(context, DOWNLOADING_CATALOGUE, move |mut store| {
                                    let imported = store.sync_from(&address)?;
                                    // Set symbols are a nicety: a refresh stands without them.
                                    let _ = store.sync_set_icons();
                                    let hosted = store
                                        .sync_hosted_pictures()
                                        .map_err(|error| format!("{error:#}"));
                                    Ok(Completed::Synced(imported, hosted))
                                })
                            {
                                self.report(error);
                            }
                        }
                        // Laid out from the right edge: what doesn't fit beside the tabs goes
                        // to a row below rather than over them, and what follows it too, so
                        // the order holds.
                        for extra in self.header_extras() {
                            let texts = self.header_extra_texts(extra);
                            if left_out.is_empty() && header_fits(ui, &texts) {
                                self.header_extra(ui, extra);
                            } else {
                                left_out.push(extra);
                            }
                        }
                    });
                });
                if !left_out.is_empty() {
                    ui.add_space(4.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for extra in left_out {
                            self.header_extra(ui, extra);
                        }
                    });
                }
            });
    }

    /// Beside the catalogue button, right to left: Download pictures…, then the job under way
    /// or the count of printings.
    fn header_extras(&self) -> Vec<HeaderExtra> {
        let mut extras = vec![HeaderExtra::Download];
        if self.job.is_some() {
            extras.push(HeaderExtra::Job);
        } else if self.count > 0 {
            extras.push(HeaderExtra::Count);
        }
        extras
    }

    /// The texts an extra may show, each with the room it takes besides the text; it goes to
    /// the row below unless the widest fits. A job and the count of printings take turns in one
    /// place, so both are measured there: a job starting or ending doesn't move the screen.
    fn header_extra_texts(&self, extra: HeaderExtra) -> Vec<(String, f32)> {
        match extra {
            HeaderExtra::Download => vec![(DOWNLOAD_PICTURES.to_owned(), 32.0)],
            HeaderExtra::Job | HeaderExtra::Count => {
                let mut texts: Vec<(String, f32)> = JOB_LABELS
                    .iter()
                    .map(|label| ((*label).to_owned(), 44.0))
                    .collect();
                if self.count > 0 {
                    texts.push((
                        format!("{} local printings", picture_download::grouped(self.count)),
                        16.0,
                    ));
                }
                texts
            }
        }
    }

    fn header_extra(&mut self, ui: &mut egui::Ui, extra: HeaderExtra) {
        match extra {
            HeaderExtra::Download => {
                if ui
                    .add_enabled(self.count > 0, egui::Button::new(DOWNLOAD_PICTURES))
                    .on_hover_text(if self.download.is_some() {
                        "Shows the download under way."
                    } else {
                        "Download the pictures of a list of cards ahead of time: your decks, a \
                         format, a set, tokens or every card."
                    })
                    .clicked()
                {
                    self.download_dialog = Some(DownloadDialog::new(
                        self.picture_source.clone(),
                        &self.picture_language,
                    ));
                }
            }
            HeaderExtra::Job => {
                if let Some(job) = &self.job {
                    ui.label(RichText::new(job.label).color(theme::palette().muted));
                    ui.spinner();
                }
            }
            HeaderExtra::Count => {
                let text = format!("{} local printings", picture_download::grouped(self.count));
                ui.label(RichText::new(text).color(theme::palette().muted));
            }
        }
    }

    /// A picture download's progress along the bottom of the window, with Stop, while its
    /// window is closed; a click on the progress opens the window again. Left out during a
    /// game, where the table needs the room.
    /// A line along the bottom of the window, away from games: the client's version and where
    /// to report a bug or an idea, its GitHub page.
    fn footer(&self, context: &egui::Context) {
        if self.screen == Screen::Lobby && self.lobby.in_game() {
            return;
        }
        egui::TopBottomPanel::bottom("footer")
            .frame(
                egui::Frame::new()
                    .fill(theme::palette().background)
                    .inner_margin(egui::Margin::symmetric(22, 6)),
            )
            .show_separator_line(false)
            .show(context, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(
                        RichText::new(concat!(
                        "XMage Rust ",
                        env!("CARGO_PKG_VERSION"),
                        " is free and open source. Report a bug, suggest an idea or follow along \
                         on GitHub:"
                    ))
                        .small()
                        .weak(),
                    );
                    ui.hyperlink_to(
                        RichText::new("github.com/eddinn/xmage-rust").small(),
                        "https://github.com/eddinn/xmage-rust",
                    );
                });
            });
    }

    fn download_bar(&mut self, context: &egui::Context) {
        let in_game = self.screen == Screen::Lobby && self.lobby.in_game();
        let Some(download) = &self.download else {
            return;
        };
        if self.download_dialog.is_some() || in_game {
            return;
        }
        let total = download
            .progress
            .total
            .load(std::sync::atomic::Ordering::Relaxed);
        let handled = download
            .progress
            .done
            .load(std::sync::atomic::Ordering::Relaxed)
            + download
                .progress
                .failed
                .load(std::sync::atomic::Ordering::Relaxed);
        let mut open = false;
        egui::TopBottomPanel::bottom("download-progress")
            .frame(
                egui::Frame::new()
                    .fill(theme::palette().surface)
                    .stroke(egui::Stroke::new(1.0_f32, theme::palette().border))
                    .inner_margin(egui::Margin::symmetric(20, 6)),
            )
            .show(context, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("Stop")
                        .on_hover_text("Stop downloading pictures.")
                        .clicked()
                    {
                        download.stop();
                    }
                    open = ui
                        .link(RichText::new(download.status()).color(theme::palette().muted))
                        .on_hover_text("Open the download's window.")
                        .clicked();
                    if total > 0 {
                        ui.add(
                            egui::ProgressBar::new(handled as f32 / total as f32)
                                .desired_height(6.0)
                                .fill(theme::palette().accent),
                        );
                    }
                });
            });
        if open {
            self.download_dialog = Some(DownloadDialog::new(
                self.picture_source.clone(),
                &self.picture_language,
            ));
        }
    }

    fn catalogue_panel(&mut self, context: &egui::Context) {
        egui::SidePanel::left("catalogue-results")
            .default_width(333.0)
            .width_range(270.0..=450.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::palette().surface)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(context, |ui| {
                ui.label(RichText::new("Search catalogue").strong());
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text("Name, set, collector number, or type")
                        .char_limit(256)
                        .desired_width(f32::INFINITY),
                );
                let previous_filter = self.filter.clone();
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.filter.kind, KindFilter::All, "All");
                    ui.selectable_value(&mut self.filter.kind, KindFilter::Cards, "Cards");
                    ui.selectable_value(&mut self.filter.kind, KindFilter::Tokens, "Tokens");
                });
                search_filters(
                    ui,
                    &mut self.filter,
                    self.filters_ready,
                    &self.sets,
                    (&mut self.images.icons, &self.store),
                );
                if search.changed() || self.filter != previous_filter {
                    self.page = 0;
                    if let Err(error) = self.refresh_search() {
                        self.report(error);
                    }
                }
                ui.add_space(7.0);
                if self.results.is_empty() {
                    let text = if self.count == 0 {
                        "Your local catalogue is empty."
                    } else {
                        "No matching printings."
                    };
                    ui.label(RichText::new(text).color(theme::palette().muted));
                    return;
                }
                if self.page > 0 || self.has_next {
                    ui.horizontal(|ui| {
                        let previous = ui
                            .add_enabled(self.page > 0, egui::Button::new("Previous"))
                            .clicked();
                        ui.label(
                            RichText::new(format!("Page {}", self.page + 1))
                                .color(theme::palette().muted),
                        );
                        let next = ui
                            .add_enabled(self.has_next, egui::Button::new("Next"))
                            .clicked();
                        if previous || next {
                            self.page = if previous {
                                self.page - 1
                            } else {
                                self.page + 1
                            };
                            if let Err(error) = self.refresh_search() {
                                self.report(error);
                            }
                        }
                    });
                    ui.add_space(5.0);
                }
                ui.separator();
                let mut selection = None;
                let mut quick_add = None;
                let decks = self.screen == Screen::Decks;
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(("printings", &self.query, self.page, &self.filter))
                    .show(ui, |ui| {
                        for result in &self.results {
                            let printing = &result.printing;
                            let selected = self.selected.as_ref().is_some_and(|card| {
                                card.printing.name == printing.name
                                    && card.printing.token == printing.token
                            });
                            let kind = if printing.token { " · Token" } else { "" };
                            let others = match result.printings {
                                0 | 1 => String::new(),
                                count => format!(" · {count} printings"),
                            };
                            let row = format!(
                                "{}\n{} · #{}{kind}{others}",
                                printing.name,
                                printing.set_code.to_uppercase(),
                                printing.number
                            );
                            // The set's symbol at the row's right, coloured by rarity, in a
                            // place of its own: a long name wraps before it rather than
                            // running under it in a narrow sidebar.
                            let symbol = ui.id().with(("set-symbol", &printing.id));
                            let shown = result_row(ui, selected, row, symbol);
                            if let Some(icon) = shown.rect(symbol) {
                                self.images.icons.paint(
                                    ui,
                                    icon,
                                    &self.store,
                                    &printing.set_code,
                                    Some(&printing.number),
                                );
                            }
                            let response = shown.response;
                            // Pointing at a row shows the card, picture and text, as the deck
                            // editor's rows do.
                            let response = response.on_hover_ui(|ui| {
                                crate::deck_editor::printing_preview(
                                    ui,
                                    printing,
                                    &self.store,
                                    &mut self.images,
                                );
                            });
                            // In the deck editor, a double-click adds a copy as a click does in
                            // MTG Arena's collection, and a right-click offers either section.
                            if decks && !printing.token {
                                // A printing dragged onto the deck adds a copy, as in MTG Arena
                                // and the stock editor.
                                let response = response.interact(egui::Sense::drag());
                                response.dnd_set_drag_payload(printing.clone());
                                if response.double_clicked() {
                                    quick_add = Some((printing.clone(), Zone::Main));
                                }
                                response.context_menu(|ui| {
                                    for (label, zone) in [
                                        ("Add a copy to the main deck", Zone::Main),
                                        ("Add a copy to the sideboard", Zone::Sideboard),
                                    ] {
                                        if ui.button(label).clicked() {
                                            quick_add = Some((printing.clone(), zone));
                                            ui.close();
                                        }
                                    }
                                });
                            }
                            if response.clicked() {
                                selection = Some(printing.clone());
                            }
                        }
                    });
                if let Some(printing) = selection {
                    match self.select(printing) {
                        // In the catalogue a card opens its details; in the deck editor it is
                        // the card the editor adds.
                        Ok(()) => self.details_open = !decks,
                        Err(error) => self.report(error),
                    }
                }
                // The dragged printing follows the pointer.
                if decks
                    && let Some(printing) = egui::DragAndDrop::payload::<Printing>(context)
                    && let Some(pointer) = context.pointer_latest_pos()
                {
                    egui::Area::new(egui::Id::new("dragged-printing"))
                        .order(egui::Order::Tooltip)
                        .fixed_pos(pointer + Vec2::new(14.0, 14.0))
                        .interactable(false)
                        .show(context, |ui| {
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(120.0, 120.0 * crate::board::CARD_ASPECT),
                                egui::Sense::hover(),
                            );
                            crate::board::printing_picture(
                                ui,
                                rect,
                                &printing.name,
                                (&printing.set_code, &printing.number, false),
                                &mut self.images,
                            );
                        });
                }
                if let Some((printing, zone)) = quick_add {
                    let added = self.select(printing).and_then(|()| {
                        let card = self
                            .selected
                            .as_ref()
                            .expect("the printing was just selected");
                        self.deck_editor.add_copy(&card.printing, &card.faces, zone)
                    });
                    if let Err(error) = added {
                        self.report(error);
                    }
                }
            });
    }

    /// The current page of results as card pictures; a click opens a printing's details.
    fn picture_grid(&mut self, ui: &mut egui::Ui) {
        const WIDTH: f32 = 150.0;
        let mut chosen = None;
        let count = self.results.len();
        theme::tile_grid(
            ui,
            WIDTH,
            10.0,
            theme::LEAST_ACROSS,
            count,
            |ui, index, width| {
                let size = Vec2::new(width, width * crate::board::CARD_ASPECT);
                let printing = &self.results[index].printing;
                let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
                crate::board::printing_picture(
                    ui,
                    rect,
                    &printing.name,
                    (&printing.set_code, &printing.number, printing.token),
                    &mut self.images,
                );
                let selected = self.selected.as_ref().is_some_and(|card| {
                    card.printing.name == printing.name && card.printing.token == printing.token
                });
                if selected || response.hovered() {
                    ui.painter().rect_stroke(
                        rect,
                        rect.width() * 0.05,
                        egui::Stroke::new(
                            if selected { 3.0_f32 } else { 1.5_f32 },
                            theme::palette().accent,
                        ),
                        // Inside the picture, where no scrolling edge cuts it off.
                        egui::StrokeKind::Inside,
                    );
                }
                let clicked = response.clicked();
                response.on_hover_ui(|ui| {
                    crate::deck_editor::printing_preview(
                        ui,
                        printing,
                        &self.store,
                        &mut self.images,
                    );
                });
                if clicked {
                    chosen = Some(printing.clone());
                }
            },
        );
        if let Some(printing) = chosen {
            match self.select(printing) {
                Ok(()) => self.details_open = true,
                Err(error) => self.report(error),
            }
        }
    }

    /// The catalogue's page of results as pictures, as MTG Arena's collection and the stock
    /// set viewer show them; a card's details open over it in a popup.
    fn card_panel(&mut self, ui: &mut egui::Ui) {
        if crate::notice::strip(ui, "viewer-notice", Self::notice_shown(&self.notice)).over {
            self.notice.clear();
        }
        if !self.results.is_empty() {
            self.picture_grid(ui);
            return;
        }
        ui.heading("Card catalogue");
        ui.label(
            RichText::new(if self.count > 0 {
                "No printings match the search and filters."
            } else {
                "Download the catalogue to start browsing cards and tokens."
            })
            .color(theme::palette().muted),
        );
    }

    /// The chosen card's details as a popup over the catalogue, closed with its X or Escape.
    fn show_card_details(&mut self, context: &egui::Context) {
        if self.screen != Screen::Catalogue {
            self.details_open = false;
        }
        if !self.details_open || self.selected.is_none() {
            return;
        }
        let height = (context.content_rect().height() - 140.0).max(240.0);
        // Never wider than the window, as at a large interface size on a small screen; the
        // picture and text inside follow the width.
        let width = details_width(context.content_rect().width());
        let name = self
            .selected
            .as_ref()
            .map_or_else(String::new, |card| card.faces[card.face_index].name.clone());
        let shown = theme::modal(context, egui::Id::new("card-details"), |ui| {
            ui.set_width(width);
            // Above the scroll area, so the area's bar starts below the X (Codex, 2026-12-07:
            // a click on the bar's top end closed the details).
            theme::dialog_heading(ui, RichText::new(name).size(26.0).strong());
            crate::theme::dialog_scroll_area(ui, "card-details")
                .max_height(height)
                // A long card fills the height before it scrolls.
                .min_scrolled_height(height)
                .show(ui, |ui| self.card_details(context, ui));
        });
        if shown.should_close() {
            self.details_open = false;
        }
    }

    /// The chosen printing's details below its name: its set, its other printings and faces, its
    /// picture and text, and a link to save a picture of it from.
    fn card_details(&mut self, context: &egui::Context, ui: &mut egui::Ui) {
        let Some(card) = &self.selected else {
            return;
        };
        let face = &card.faces[card.face_index];
        ui.horizontal(|ui| {
            self.images.icons.show(
                ui,
                &self.store,
                &card.printing.set_code,
                Some(&card.printing.number),
                18.0,
            );
            ui.label(
                RichText::new(format!(
                    "{} · {} #{}{}",
                    card.printing.set_name,
                    card.printing.set_code.to_uppercase(),
                    card.printing.number,
                    if card.printing.token { " · Token" } else { "" },
                ))
                .color(theme::palette().muted),
            );
        });
        // Every printing of the card, as one row stands for them all in the results.
        let mut chosen_printing = None;
        if card.printings.len() > 1 {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} printings", card.printings.len()))
                        .color(theme::palette().muted),
                );
                egui::ComboBox::from_id_salt("card-printing")
                    .selected_text(format!(
                        "{} ({}) #{}",
                        card.printing.set_name,
                        card.printing.set_code.to_uppercase(),
                        card.printing.number
                    ))
                    .width(320.0)
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        for printing in &card.printings {
                            let label = format!(
                                "{} ({}) #{}",
                                printing.set_name,
                                printing.set_code.to_uppercase(),
                                printing.number
                            );
                            if ui
                                .selectable_label(printing.id == card.printing.id, label)
                                .clicked()
                            {
                                chosen_printing = Some(printing.clone());
                            }
                        }
                    });
            });
        }
        let mut new_face = card.face_index;
        if card.faces.len() > 1 {
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                for (index, face) in card.faces.iter().enumerate() {
                    ui.selectable_value(&mut new_face, index, &face.name);
                }
            });
        }
        ui.add_space(14.0);
        let image_width = (ui.available_width() * 0.44).clamp(170.0, 275.0);
        ui.horizontal_top(|ui| {
            art_preview(ui, card, image_width, &mut self.images);
            ui.add_space(12.0);
            ui.vertical(|ui| {
                if !face.type_line.is_empty() {
                    ui.label(RichText::new(&face.type_line).strong());
                }
                // Costs and rules show their mana and tap symbols drawn, as in a game.
                if !face.mana_cost.is_empty() {
                    crate::mana::label(ui, &face.mana_cost, |text| RichText::new(text));
                }
                if !face.rules.is_empty() {
                    ui.add_space(8.0);
                    crate::mana::label(ui, &face.rules, |text| RichText::new(text));
                }
                if !face.stats.is_empty() {
                    ui.add_space(8.0);
                    ui.label(RichText::new(&face.stats).strong());
                }
            });
        });
        ui.add_space(13.0);
        ui.separator();
        ui.add_space(7.0);
        ui.label(RichText::new("Image download link").strong());
        let mut save = false;
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            ui.horizontal(|ui| {
                let address = ui.add(
                    egui::TextEdit::singleline(&mut self.image_url)
                        .hint_text("Paste a direct image URL")
                        .char_limit(4096)
                        .desired_width((ui.available_width() - 112.0).max(100.0)),
                );
                let submit = ui.add_enabled(
                    !self.image_url.trim().is_empty(),
                    egui::Button::new("Save image"),
                );
                let enter =
                    address.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                save = submit.clicked() || (enter && submit.enabled());
            });
        });

        if let Some(printing) = chosen_printing {
            if let Err(error) = self.select(printing) {
                self.report(error);
            }
        } else if new_face != card.face_index {
            if let Err(error) = self.show_face(new_face) {
                self.report(error);
            }
        } else if save {
            let printing = card.printing.id.clone();
            let (set, number) = (card.printing.set_code.clone(), card.printing.number.clone());
            let face = card.face_index;
            let url = self.image_url.clone();
            if let Err(error) = self.start_job(context, SAVING_IMAGE, move |store| {
                let image = store.save_image(&printing, face, &url)?;
                Ok(Completed::Saved {
                    printing,
                    face,
                    image,
                    set,
                    number,
                })
            }) {
                self.report(error);
            }
        }
    }
}

/// One row of the catalogue's results: the name over the set, number and printings, and at
/// its right a place of `symbol`'s own for the set's symbol, which the text never runs under.
pub(crate) fn result_row(
    ui: &mut egui::Ui,
    selected: bool,
    text: String,
    symbol: egui::Id,
) -> egui::AtomLayoutResponse {
    egui::Button::selectable(
        selected,
        (
            text,
            egui::Atom::grow(),
            egui::Atom::custom(symbol, Vec2::splat(18.0)),
        ),
    )
    .wrap()
    .min_size(Vec2::new(ui.available_width(), 43.0))
    .atom_ui(ui)
}

/// The card details popup's width for a window `window` points wide: 760, or less where the
/// window is narrower, leaving room for the popup's frame and a margin beside it.
fn details_width(window: f32) -> f32 {
    (window - 64.0).clamp(320.0, 760.0)
}

/// The printing's picture: one you saved, otherwise Scryfall's from the image cache.
fn art_preview(ui: &mut egui::Ui, card: &Selected, width: f32, images: &mut CardImages) {
    let area = Vec2::new(width, width * 1.4);
    ui.allocate_ui_with_layout(area, egui::Layout::top_down(egui::Align::Center), |ui| {
        // A token's picture too, as its tile in the grid shows it.
        if let Some(saved) = card.saved.as_ref() {
            let size = Vec2::new(width, width * crate::board::CARD_ASPECT);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let texture = saved_copy(ui.ctx(), card, saved, rect.width());
            crate::board::paint_picture(ui.painter(), rect, &texture);
            ui.label(
                RichText::new("Saved locally")
                    .small()
                    .color(theme::palette().muted),
            );
        } else {
            let size = Vec2::new(width, width * crate::board::CARD_ASPECT);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            // The face's own picture is found by its name.
            let name = match card.faces.get(card.face_index) {
                Some(face) if card.face_picture => &face.name,
                _ => &card.printing.name,
            };
            crate::board::printing_picture(
                ui,
                rect,
                name,
                (
                    &card.printing.set_code,
                    &card.printing.number,
                    card.printing.token,
                ),
                images,
            );
        }
    });
}

/// A copy of a picture saved by hand made for the `width` points it is drawn at, as the image
/// cache makes one for every card: the whole picture scaled by the graphics card into a
/// differently shaped box showed it softened and stretched. One copy is kept, made again when
/// the size, the face or the picture changes.
fn saved_copy(
    context: &egui::Context,
    card: &Selected,
    saved: &RgbaImage,
    width: f32,
) -> TextureHandle {
    type Copy = (String, usize, u64, u32, TextureHandle);
    let pixels = (width * context.pixels_per_point()).round().max(1.0) as u32;
    let id = egui::Id::new("saved-artwork-copy");
    let wanted = |(printing, face, number, width, _): &Copy| {
        *printing == card.printing.id
            && *face == card.face_index
            && *number == card.saved_number
            && *width == pixels
    };
    if let Some(copy) = context.data(|data| data.get_temp::<Copy>(id))
        && wanted(&copy)
    {
        return copy.4;
    }
    let height = ((pixels as f32 * crate::board::CARD_ASPECT).round() as u32).max(1);
    let image =
        image::imageops::resize(saved, pixels, height, image::imageops::FilterType::Lanczos3);
    let size = [image.width() as usize, image.height() as usize];
    let texture = context.load_texture(
        "card artwork",
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    );
    context.data_mut(|data| {
        data.insert_temp(
            id,
            (
                card.printing.id.clone(),
                card.face_index,
                card.saved_number,
                pixels,
                texture.clone(),
            ),
        );
    });
    texture
}

/// The search filters, as MTG Arena's colour symbols and advanced filters and the stock card
/// selector's toggles offer them: colours (and colourless), mana values, card types, rarities
/// and a format, and one set to browse as the stock card viewer and MTG Arena's set filter do.
/// All but the set need the details a catalogue refresh stores.
fn search_filters(
    ui: &mut egui::Ui,
    filter: &mut SearchFilter,
    ready: bool,
    sets: &[(String, String)],
    (icons, store): (&mut crate::set_icons::SetIcons, &Store),
) {
    let title = if filter.narrows() {
        "Filters · on"
    } else {
        "Filters"
    };
    egui::CollapsingHeader::new(title)
        .id_salt("catalogue-filters")
        .show(ui, |ui| {
            let chosen = filter.set.as_ref().map_or_else(
                || "Any set".to_owned(),
                |code| {
                    sets.iter()
                        .find(|(set, _)| set.eq_ignore_ascii_case(code))
                        .map_or_else(
                            || code.to_uppercase(),
                            |(set, name)| format!("{name} ({set})"),
                        )
                },
            );
            egui::ComboBox::from_id_salt("catalogue-set")
                .selected_text(chosen)
                .width(ui.available_width() - 8.0)
                .height(360.0)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    // A field to find a set by name or code among the catalogue's thousand.
                    let id = ui.make_persistent_id("catalogue-set-find");
                    let mut find: String =
                        ui.data_mut(|data| data.get_temp(id).unwrap_or_default());
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut find)
                            .hint_text("Find a set")
                            .desired_width(f32::INFINITY),
                    );
                    if !field.has_focus() && find.is_empty() {
                        field.request_focus();
                    }
                    let needle = find.trim().to_lowercase();
                    let before = filter.set.clone();
                    if needle.is_empty() {
                        ui.selectable_value(&mut filter.set, None, "Any set");
                    }
                    for (code, name) in sets.iter().filter(|(code, name)| {
                        needle.is_empty()
                            || code.to_lowercase().contains(&needle)
                            || name.to_lowercase().contains(&needle)
                    }) {
                        let value = Some(code.to_lowercase());
                        ui.horizontal(|ui| {
                            icons.show(ui, store, code, None, 16.0);
                            ui.selectable_value(&mut filter.set, value, format!("{name} ({code})"));
                        });
                    }
                    if filter.set != before {
                        find.clear();
                        ui.close();
                    }
                    ui.data_mut(|data| data.insert_temp(id, find));
                });
            if !ready {
                ui.label(
                    RichText::new(
                        "Choose Refresh catalogue once to filter by colour, mana value, type, \
                         rarity and format.",
                    )
                    .color(theme::palette().muted),
                );
                return;
            }
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            // Colour symbols, lit when on.
            ui.horizontal(|ui| {
                for letter in ['W', 'U', 'B', 'R', 'G', 'C'] {
                    let on = filter.colours.contains(letter);
                    let (rect, response) =
                        ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
                    crate::mana::paint(ui.painter(), rect.center(), 20.0, &letter.to_string());
                    if !on {
                        ui.painter().circle_filled(
                            rect.center(),
                            10.5,
                            Color32::from_black_alpha(150),
                        );
                    }
                    let name = match letter {
                        'W' => "white",
                        'U' => "blue",
                        'B' => "black",
                        'R' => "red",
                        'G' => "green",
                        _ => "colourless",
                    };
                    if response
                        .on_hover_text(format!("Show {name} cards"))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        if on {
                            filter.colours.retain(|c| c != letter);
                        } else {
                            filter.colours.push(letter);
                        }
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Mana value")
                        .small()
                        .color(theme::palette().muted),
                );
                for value in 0..=7u8 {
                    let on = filter.mana_values.contains(&value);
                    let label = if value == 7 {
                        "7+".to_owned()
                    } else {
                        value.to_string()
                    };
                    if ui.selectable_label(on, label).clicked() {
                        toggle(&mut filter.mana_values, value);
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                for kind in [
                    "Creature",
                    "Instant",
                    "Sorcery",
                    "Artifact",
                    "Enchantment",
                    "Planeswalker",
                    "Land",
                    "Battle",
                ] {
                    if ui
                        .selectable_label(filter.types.contains(&kind), kind)
                        .clicked()
                    {
                        toggle(&mut filter.types, kind);
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                for (rarity, label) in [
                    ("common", "Common"),
                    ("uncommon", "Uncommon"),
                    ("rare", "Rare"),
                    ("mythic", "Mythic"),
                ] {
                    if ui
                        .selectable_label(filter.rarities.contains(&rarity), label)
                        .clicked()
                    {
                        toggle(&mut filter.rarities, rarity);
                    }
                }
            });
            ui.horizontal(|ui| {
                let selected = crate::legality::FORMATS
                    .iter()
                    .find(|format| Some(format.legality) == filter.format)
                    .map_or("Any format", |format| format.name);
                egui::ComboBox::from_id_salt("catalogue-format")
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut filter.format, None, "Any format");
                        for format in crate::legality::FORMATS {
                            ui.selectable_value(
                                &mut filter.format,
                                Some(format.legality),
                                format.name,
                            );
                        }
                    });
                if filter.narrows() && ui.button("Reset").clicked() {
                    *filter = SearchFilter {
                        kind: filter.kind,
                        ..SearchFilter::default()
                    };
                }
            });
        });
}

fn toggle<T: PartialEq>(values: &mut Vec<T>, value: T) {
    match values.iter().position(|existing| *existing == value) {
        Some(index) => {
            values.remove(index);
        }
        None => values.push(value),
    }
}

impl eframe::App for Viewer {
    fn update(&mut self, context: &egui::Context, frame: &mut eframe::Frame) {
        crate::frame_probe::start();
        theme::follow(context);
        theme::note_pass(context);
        // The stock title: the client's version and the server's, or that none is connected.
        let title = format!(
            "XMage Rust  Client: {}  Server: {}",
            env!("CARGO_PKG_VERSION"),
            if self.lobby.is_connected() {
                crate::client::VERSION
            } else {
                "<not connected>"
            }
        );
        if title != self.title {
            context.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        // Play vs computer plays the deck open in Decks, while it is saved.
        self.lobby.set_open_deck(self.deck_editor.saved_deck_id());
        // Ctrl and + or − change the size anywhere; the new size is kept for next time.
        if let Some(scale) = theme::keyboard_scale(context, &self.appearance)
            && scale != self.appearance.scale
        {
            self.appearance.scale = scale;
            if let Err(error) = self
                .store
                .save_setting(theme::APPEARANCE_SETTING, &self.appearance)
            {
                self.report(error);
            }
        }
        // Fit to window follows the window as it is resized, and a game keeps its room.
        theme::set_zoom(
            context,
            &self.appearance,
            self.screen == Screen::Lobby && self.lobby.in_game(),
        );
        // egui sizes the window in the points of the zoom it has when it does so, after this
        // frame: on a frame that changes the zoom, as Fit to window does on the first ones, the
        // window came out a seventh of its size.
        if let Some(size) = self.window_wanted
            && theme::settled(context)
            && !theme::zoom_changing(context)
        {
            self.window_wanted = None;
            theme::resize_window(context, size);
        }
        if let Err(error) = self.poll_job() {
            self.report(error);
        }
        if let Some(answer) = &self.update_answer {
            match answer.try_recv() {
                Ok(release) => {
                    self.update = release;
                    self.update_answer = None;
                }
                Err(TryRecvError::Disconnected) => self.update_answer = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        // An invite opened from another program goes to the lobby, and the window comes
        // forward.
        if let Some(invite) = self
            .invites
            .as_ref()
            .and_then(|invites| invites.try_recv().ok())
        {
            self.lobby.invite(invite);
            self.screen = Screen::Lobby;
            context.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.poll_download(context);
        crate::frame_probe::mark("jobs");
        self.images.poll(context);
        crate::frame_probe::mark("images");
        let active = self.lobby.in_game() || self.lobby.in_tournament();
        self.lobby.poll(context, &self.store);
        crate::frame_probe::mark("events");
        let focused = context.input(|input| input.focused);
        // Coming back to the window may follow a change made in the system's settings.
        if focused && !self.focused {
            crate::effects::follow_system();
        }
        self.focused = focused;
        self.lobby
            .sound_attention(context, focused && self.screen == Screen::Lobby, focused);
        if !active && (self.lobby.in_game() || self.lobby.in_tournament()) {
            self.screen = Screen::Lobby;
        }
        if !self.deck_editor.intercept_close(context) {
            self.lobby.intercept_close(context);
        }
        let now = context.input(|input| input.time);
        let page = Some((
            self.screen,
            self.lobby.in_game(),
            self.lobby.waiting(),
            self.lobby.in_tournament(),
        ));
        if page != self.shown {
            self.shown = page;
            self.shown_at = now;
        }
        let fade = theme::ease_in(now - self.shown_at, SCREEN_FADE_SECONDS);
        if fade < 1.0 {
            context.request_repaint();
        }
        self.header(context);
        self.footer(context);
        self.download_bar(context);
        self.lobby.show_server_message(context);
        if matches!(self.screen, Screen::Catalogue | Screen::Decks) {
            self.catalogue_panel(context);
        }
        // Downloaded pictures are measured as Preferences shows, so the size is fresh each time.
        if self.screen != Screen::Preferences {
            self.remeasure();
        } else {
            self.poll_measures(context);
        }
        crate::frame_probe::mark("panels");
        // A game keeps the dark table and its controls in either theme.
        let game = self.screen == Screen::Lobby && self.lobby.in_game();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(if game {
                        theme::DARK.background
                    } else {
                        theme::palette().background
                    })
                    .inner_margin(egui::Margin::same(22)),
            )
            .show(context, |ui| {
                ui.multiply_opacity(fade);
                if game {
                    theme::use_dark(ui);
                    self.lobby.show(ui, &self.store, &mut self.images);
                    return;
                }
                if self.screen == Screen::Preferences {
                    let change = egui::ScrollArea::vertical()
                        .scroll_source(crate::theme::SCROLL)
                        .id_salt("preferences")
                        .show(ui, |ui| {
                            self.preferences.show(
                                ui,
                                Current {
                                    appearance: self.appearance,
                                    game: self.lobby.game_preferences(),
                                    keymap: self.lobby.keymap(),
                                    sounds: &self.sounds,
                                    draft_log: self.draft_log,
                                    auto_tap: self.lobby.auto_tap(),
                                    smart_stops: self.lobby.smart_stops(),
                                    turn_recap: self.lobby.turn_recap(),
                                    auto_pass_buttons: self.lobby.auto_pass_buttons(),
                                    profanity: self.lobby.profanity(),
                                    picture_source: &self.picture_source,
                                    catalogue_address: &self.catalogue_address,
                                    picture_language: &self.picture_language,
                                    picture_cache_limit: self.picture_cache_limit,
                                    update_check: self.update_check,
                                    picture_cache_size: self.picture_cache_size,
                                    notice: Self::notice_shown(&self.notice),
                                    folders: self.folders_now.clone().map(|mut now| {
                                        now.busy = self.job.as_ref().is_some_and(|job| {
                                            [COPYING_PICTURES, COPYING_CATALOGUE]
                                                .contains(&job.label)
                                        });
                                        now
                                    }),
                                    clearing_pictures: self
                                        .job
                                        .as_ref()
                                        .is_some_and(|job| job.label == REMOVING_PICTURES),
                                    // Noted for the run from the start, so the row is
                                    // there before Preferences has measured its folders.
                                    draft_logs: crate::locations::remembered(
                                        crate::locations::Place::Logs,
                                    ),
                                },
                            )
                        })
                        .inner;
                    if let Some(change) = change {
                        self.apply_preference(ui.ctx(), change);
                    }
                    return;
                }
                egui::ScrollArea::vertical()
                    .scroll_source(crate::theme::SCROLL)
                    .id_salt(match self.screen {
                        Screen::Lobby if self.lobby.waiting() => "waiting-room",
                        Screen::Lobby if self.lobby.in_tournament() => "tournament-screen",
                        Screen::Lobby => "desktop-lobby",
                        Screen::Catalogue => "card-preview",
                        Screen::Decks => "deck-editor",
                        Screen::Preferences => "preferences",
                    })
                    .show(ui, |ui| match self.screen {
                        Screen::Lobby => self.lobby.show(ui, &self.store, &mut self.images),
                        Screen::Catalogue => self.card_panel(ui),
                        Screen::Preferences => {}
                        Screen::Decks => {
                            let selection = self
                                .selected
                                .as_ref()
                                .map(|card| (&card.printing, card.faces.as_slice()));
                            self.deck_editor
                                .show(ui, &self.store, selection, &mut self.images);
                        }
                    });
            });
        crate::frame_probe::mark("screen");
        self.show_card_details(context);
        self.deck_editor
            .show_dialog(context, &self.store, &mut self.images);
        if let Some((id, name)) = self.deck_editor.take_deleted() {
            self.lobby.forget_deck(&self.store, &id, &name);
        }
        self.lobby.show_dialog(context, &self.store);
        self.lobby.show_leaving(context);
        // A card clicked in a chat, over whatever screen shows.
        crate::chat_text::show_pinned(context, &self.store, &mut self.images);
        native_file::show(context, frame);
        crate::frame_probe::end(context.has_requested_repaint(), frame.info().cpu_usage);
    }
}

/// What Preferences shows of the pictures and folders, measured away from the screen.
struct Measured {
    cache: Option<u64>,
    folders: Option<crate::folders_ui::FoldersNow>,
}

/// Every folder as it is now, for Preferences → Cards and folders.
fn measure_folders(store: &Store) -> Result<crate::folders_ui::FoldersNow> {
    use crate::locations::Place;
    let catalogue = store.catalogue_file()?;
    let catalogue_folder = catalogue
        .parent()
        .map_or(catalogue.clone(), std::path::Path::to_path_buf);
    let next_catalogue = crate::locations::home()
        .and_then(crate::locations::pointer_in)
        .filter(|pointed| pointed != &catalogue_folder);
    Ok(crate::folders_ui::FoldersNow {
        catalogue: catalogue_folder,
        places: Place::ALL
            .into_iter()
            .filter_map(|place| Some((place, store.folder(place).ok()?)))
            .collect(),
        next_pictures: store.next_picture_folder().ok().flatten(),
        next_catalogue,
        busy: false,
        stock: store
            .setting::<String>(crate::stock_pictures::SETTING)?
            .filter(|folder| !folder.is_empty())
            .map(PathBuf::from),
    })
}

#[cfg(test)]
#[path = "layout_sweep.rs"]
mod layout_sweep;

#[cfg(test)]
mod tests {
    use super::details_width;
    use eframe::egui;

    #[test]
    fn a_long_name_in_the_results_stays_clear_of_the_set_symbol() {
        // Seen on 2026-12-07 with the sidebar narrowed: "1997 World Championships Ad" ran under
        // its set's symbol.
        let context = egui::Context::default();
        for width in [180.0, 240.0, 320.0] {
            let mut found = None;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 200.0),
                    )),
                    ..Default::default()
                };
                let output = context.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let symbol = egui::Id::new("symbol");
                        let text = "1997 World Championships Ad\nWC97 · #0 · Token".to_owned();
                        let shown = super::result_row(ui, false, text, symbol);
                        found = shown.rect(symbol).map(|icon| (icon, shown.response.rect));
                    });
                });
                let (icon, row) = found.expect("a place for the symbol");
                assert!(row.contains_rect(icon), "{width}: {icon:?} in {row:?}");
                assert!(
                    row.right() <= width + 0.5,
                    "{width}: the row runs to {row:?}"
                );
                for clipped in &output.shapes {
                    if let egui::Shape::Text(text) = &clipped.shape {
                        let right = text.pos.x + text.galley.rect.right();
                        assert!(
                            right <= icon.left(),
                            "{width}: text to {right}, symbol at {icon:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_card_details_fit_a_narrow_window() {
        // A full-size window keeps the full popup.
        assert_eq!(details_width(1280.0), 760.0);
        // 150 % on a 1280 × 800 screen leaves about 707 points: the popup fits inside.
        let width = details_width(707.0);
        assert!(width + 64.0 <= 707.0 + 0.01, "{width}");
        // Never narrower than its contents can use.
        assert_eq!(details_width(200.0), 320.0);
    }
}
