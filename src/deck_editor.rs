use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use eframe::egui::{self, RichText};

use crate::catalogue::{DeckSummary, Face, Printing, Store};
use crate::deck::{Deck, Entry, Zone};

enum Switch {
    New,
    Open(String),
    Imported(Deck),
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileAction {
    Import,
    Export,
}

struct FileDialog {
    action: FileAction,
    path: String,
    replace: bool,
    error: Option<String>,
}

enum Dialog {
    File(FileDialog),
    Unsaved(Switch),
}

pub struct Editor {
    deck: Deck,
    revision: Option<i64>,
    saved_decks: Vec<DeckSummary>,
    missing_printings: HashSet<(String, String, String)>,
    copies: u16,
    dirty: bool,
    notice: Option<(String, bool)>,
    dialog: Option<Dialog>,
}

impl Editor {
    pub fn new(store: &Store) -> Result<Self> {
        let (deck, revision) = match store.active_deck()? {
            Some((deck, revision)) => (deck, Some(revision)),
            None => (new_deck(), None),
        };
        let missing_printings = missing_printings(store, &deck)?;
        Ok(Self {
            deck,
            revision,
            saved_decks: store.decks()?,
            missing_printings,
            copies: 1,
            dirty: false,
            notice: None,
            dialog: None,
        })
    }

    pub fn has_saved_deck(&self) -> bool {
        self.revision.is_some()
    }

    pub fn refresh_catalogue_matches(&mut self, store: &Store) -> Result<()> {
        self.missing_printings = missing_printings(store, &self.deck)?;
        Ok(())
    }

    fn save(&mut self, store: &Store) -> Result<()> {
        self.revision = Some(store.save_deck(&self.deck, self.revision)?);
        self.dirty = false;
        self.saved_decks = store.decks()?;
        self.notice = Some(("Deck saved locally.".into(), false));
        Ok(())
    }

    fn report(&mut self, error: anyhow::Error) {
        self.notice = Some((format!("{error:#}"), true));
    }

    fn switch(&mut self, action: Switch, store: &Store, context: &egui::Context) {
        if self.dirty {
            self.dialog = Some(Dialog::Unsaved(action));
        } else if let Err(error) = self.apply_switch(action, store, context) {
            self.report(error);
        }
    }

    fn apply_switch(
        &mut self,
        action: Switch,
        store: &Store,
        context: &egui::Context,
    ) -> Result<()> {
        let (deck, revision, dirty) = match action {
            Switch::New => (new_deck(), None, false),
            Switch::Open(id) => {
                let (deck, revision) = store.open_deck(&id)?;
                (deck, Some(revision), false)
            }
            Switch::Imported(deck) => (deck, None, true),
            Switch::Close => {
                self.dirty = false;
                context.send_viewport_cmd(egui::ViewportCommand::Close);
                return Ok(());
            }
        };
        let missing_printings = missing_printings(store, &deck)?;
        self.deck = deck;
        self.revision = revision;
        self.missing_printings = missing_printings;
        self.dirty = dirty;
        self.notice = None;
        Ok(())
    }

    pub fn intercept_close(&mut self, context: &egui::Context) -> bool {
        let intercepted = self.dirty && context.input(|input| input.viewport().close_requested());
        if intercepted {
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.dialog = Some(Dialog::Unsaved(Switch::Close));
        }
        intercepted
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        store: &Store,
        selection: Option<(&Printing, &[Face])>,
    ) {
        ui.label(RichText::new("Deck editor").size(26.0).strong());
        ui.add_space(8.0);
        self.toolbar(ui, store);
        if let Some((notice, error)) = &self.notice {
            let color = if *error {
                ui.visuals().error_fg_color
            } else {
                ui.visuals().selection.stroke.color
            };
            ui.label(RichText::new(notice).color(color));
        }
        ui.add_space(8.0);
        self.metadata(ui);
        ui.add_space(12.0);
        ui.separator();
        self.add_printing(ui, selection);
        ui.separator();
        ui.add_space(8.0);
        if ui.available_width() >= 590.0 {
            ui.columns(2, |columns| {
                self.section(&mut columns[0], Zone::Main);
                self.section(&mut columns[1], Zone::Sideboard);
            });
        } else {
            self.section(ui, Zone::Main);
            ui.add_space(10.0);
            self.section(ui, Zone::Sideboard);
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui, store: &Store) {
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("saved-decks")
                .selected_text("Saved decks")
                .show_ui(ui, |ui| {
                    if self.saved_decks.is_empty() {
                        ui.weak("No saved decks");
                    }
                    for saved in &self.saved_decks {
                        let selected = saved.id == self.deck.id;
                        let response = ui.selectable_label(selected, &saved.name);
                        if response.clicked() && (!selected || self.dirty) {
                            action = Some(Switch::Open(saved.id.clone()));
                        }
                    }
                });
            if ui.button("New deck").clicked() {
                action = Some(Switch::New);
            }
            if ui.button("Save deck").clicked()
                && let Err(error) = self.save(store)
            {
                self.report(error);
            }
            if ui.button("Import .dck").clicked() {
                self.file_dialog(FileAction::Import);
            }
            if ui.button("Export .dck").clicked() {
                self.file_dialog(FileAction::Export);
            }
            if self.dirty {
                ui.weak("Unsaved changes");
            }
        });
        if let Some(action) = action {
            self.switch(action, store, ui.ctx());
        }
    }

    fn metadata(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Deck name");
            let name = ui.add(
                egui::TextEdit::singleline(&mut self.deck.name)
                    .desired_width(215.0)
                    .char_limit(256),
            );
            ui.label("Author");
            let author = ui.add(
                egui::TextEdit::singleline(&mut self.deck.author)
                    .hint_text("Optional")
                    .desired_width(130.0)
                    .char_limit(256),
            );
            if name.changed() || author.changed() {
                self.dirty = true;
                self.notice = None;
            }
        });
    }

    fn add_printing(&mut self, ui: &mut egui::Ui, selection: Option<(&Printing, &[Face])>) {
        let Some((printing, faces)) = selection.filter(|(printing, _)| !printing.token) else {
            ui.weak("Select a card printing in the catalogue to add it to this deck.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&printing.name).strong());
            ui.weak(format!(
                "{} #{}",
                printing.set_code.to_ascii_uppercase(),
                printing.number
            ));
            ui.label("Copies");
            ui.add(egui::DragValue::new(&mut self.copies).range(1..=u16::MAX));
            for (label, zone) in [
                ("Add to main", Zone::Main),
                ("Add to sideboard", Zone::Sideboard),
            ] {
                if ui.button(label).clicked() {
                    match self.deck.add(zone, printing, faces, self.copies) {
                        Ok(()) => {
                            self.dirty = true;
                            self.notice = None;
                        }
                        Err(error) => self.report(error),
                    }
                }
            }
        });
    }

    fn section(&mut self, ui: &mut egui::Ui, zone: Zone) {
        ui.push_id(zone, |ui| {
            let section = self.deck.section(zone);
            let title = match zone {
                Zone::Main => "Main deck",
                Zone::Sideboard => "Sideboard",
            };
            ui.horizontal(|ui| {
                ui.heading(title);
                ui.weak(format!("{} cards", section.total()));
            });
            if section.entries.is_empty() {
                ui.weak("Empty");
                return;
            }
            let mut edit = None;
            for (index, entry) in section.entries.iter().enumerate() {
                ui.push_id(index, |ui| {
                    ui.add_space(5.0);
                    ui.label(RichText::new(&entry.name).strong());
                    ui.horizontal(|ui| {
                        ui.weak(format!("{} #{}", entry.set_code, entry.number));
                        let mut quantity = entry.quantity;
                        if ui
                            .add(egui::DragValue::new(&mut quantity).range(1..=u16::MAX))
                            .changed()
                        {
                            edit = Some((index, quantity));
                        }
                        if ui.small_button("Remove").clicked() {
                            edit = Some((index, 0));
                        }
                    });
                    if self.missing_printings.contains(&printing_key(entry)) {
                        ui.weak("Printing unavailable in catalogue");
                    }
                    ui.add_space(4.0);
                    ui.separator();
                });
            }
            if let Some((index, quantity)) = edit {
                self.deck.section_mut(zone).set_quantity(index, quantity);
                self.dirty = true;
                self.notice = None;
            }
        });
    }

    fn file_dialog(&mut self, action: FileAction) {
        self.dialog = Some(Dialog::File(FileDialog {
            action,
            path: String::new(),
            replace: false,
            error: None,
        }));
    }

    pub fn show_dialog(&mut self, context: &egui::Context, store: &Store) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        match dialog {
            Dialog::File(file) => self.show_file_dialog(context, store, file),
            Dialog::Unsaved(action) => self.confirm_switch(context, store, action),
        }
    }

    fn show_file_dialog(&mut self, context: &egui::Context, store: &Store, mut file: FileDialog) {
        let label = match file.action {
            FileAction::Import => "Import .dck",
            FileAction::Export => "Export .dck",
        };
        let modal = egui::Modal::new(egui::Id::new("deck-file-dialog")).show(context, |ui| {
            ui.set_width(495.0);
            ui.heading(label);
            ui.label("File path");
            let field = ui.add(
                egui::TextEdit::singleline(&mut file.path)
                    .hint_text("/path/to/deck.dck")
                    .desired_width(480.0),
            );
            if file.action == FileAction::Export {
                ui.checkbox(&mut file.replace, "Replace existing file");
            }
            if let Some(error) = &file.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            ui.add_space(7.0);
            ui.horizontal(|ui| {
                let ready = !file.path.trim().is_empty();
                let submit = ui.add_enabled(ready, egui::Button::new(label)).clicked()
                    || (ready
                        && field.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)));
                (submit, ui.button("Cancel").clicked())
            })
            .inner
        });
        let (submit, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if submit {
            match self.finish_file_dialog(&file, context, store) {
                Ok(()) => return,
                Err(error) => file.error = Some(format!("{error:#}")),
            }
        }
        self.dialog = Some(Dialog::File(file));
    }

    fn finish_file_dialog(
        &mut self,
        file: &FileDialog,
        context: &egui::Context,
        store: &Store,
    ) -> Result<()> {
        let mut path = local_path(&file.path)?;
        if file.action == FileAction::Export && path.extension().is_none() {
            path.set_extension("dck");
        }
        ensure!(
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dck")),
            "choose an XMage .dck file"
        );
        match file.action {
            FileAction::Import => {
                self.switch(Switch::Imported(Deck::read_dck(&path)?), store, context)
            }
            FileAction::Export => {
                self.deck.export_dck(&path, file.replace)?;
                self.notice = Some((format!("Exported {}.", path.display()), false));
            }
        }
        Ok(())
    }

    fn confirm_switch(&mut self, context: &egui::Context, store: &Store, action: Switch) {
        let modal = egui::Modal::new(egui::Id::new("unsaved-deck-dialog")).show(context, |ui| {
            ui.heading("Save changes to this deck?");
            if let Some((message, true)) = &self.notice {
                ui.colored_label(ui.visuals().error_fg_color, message);
            }
            ui.horizontal(|ui| {
                (
                    ui.button("Save and continue").clicked(),
                    ui.button("Discard changes").clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        let (save, discard, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if save && let Err(error) = self.save(store) {
            self.report(error);
            self.dialog = Some(Dialog::Unsaved(action));
            return;
        }
        if save || discard {
            if let Err(error) = self.apply_switch(action, store, context) {
                self.report(error);
            }
        } else {
            self.dialog = Some(Dialog::Unsaved(action));
        }
    }
}

fn new_deck() -> Deck {
    Deck::new("Untitled deck".into())
}

fn printing_key(entry: &Entry) -> (String, String, String) {
    (
        entry.set_code.to_ascii_uppercase(),
        entry.number.clone(),
        entry.name.to_lowercase(),
    )
}

fn missing_printings(store: &Store, deck: &Deck) -> Result<HashSet<(String, String, String)>> {
    let mut missing = HashSet::new();
    for entry in deck
        .section(Zone::Main)
        .entries
        .iter()
        .chain(&deck.section(Zone::Sideboard).entries)
    {
        if !store.has_printing(entry)? {
            missing.insert(printing_key(entry));
        }
    }
    Ok(missing)
}

fn local_path(input: &str) -> Result<PathBuf> {
    let path = input.trim().trim_matches('"');
    ensure!(!path.is_empty(), "enter a file path");
    let bytes = path.as_bytes();
    if cfg!(target_os = "linux")
        && std::env::var_os("WSL_DISTRO_NAME").is_some()
        && bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
    {
        let converted = std::process::Command::new("wslpath")
            .args(["-u", path])
            .output()
            .context("converting the Windows path")?;
        ensure!(
            converted.status.success(),
            "cannot find that Windows path from WSL"
        );
        return Ok(PathBuf::from(String::from_utf8(converted.stdout)?.trim()));
    }
    Ok(PathBuf::from(path))
}
