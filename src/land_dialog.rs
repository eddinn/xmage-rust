//! The stock Add Land dialog (`AddLandDialog`), for the free deck editor and the limited one:
//! counts of each basic, the deck size Suggest lands fills to, the set the lands come from
//! (or `<Random lands>`), and Only full art lands. Each copy is a random printing of that basic
//! from the set, as stock mixes a set's arts.
use crate::theme::ShowScroll;
use anyhow::{Result, ensure};
use eframe::egui::{self, RichText};

use crate::catalogue::{Face, Printing, Store};
use crate::deck::{Deck, Zone};
use crate::deck_generator::Random;
use crate::lands;
use crate::mana;

/// A land to add: its printing and faces.
pub type Land = (Printing, Vec<Face>);

/// What the set box shows for lands from any set, as stock's.
pub const RANDOM_LANDS: &str = "<Random lands>";

pub struct LandDialog {
    pub counts: [u32; 5],
    pub deck_size: u32,
    /// The sets with basics, newest first, as (code, name).
    sets: Vec<(String, String)>,
    /// The set chosen, or none for `<Random lands>`.
    set: Option<String>,
    search: String,
    full_art: bool,
    /// Free building, where a set of only snow-covered basics gives those, as stock's.
    free: bool,
}

/// What the dialog's buttons asked for this frame.
pub enum Asked {
    Nothing,
    Suggest,
    Add,
    Close,
}

impl LandDialog {
    /// The dialog for a deck: XMage's sets with basics (in limited building, those without
    /// snow basics), and the set the deck's own basics or cards come from, else the newest.
    pub fn new(store: &Store, deck: &Deck, free: bool, deck_size: u32) -> Result<Self> {
        let xmage: std::collections::HashSet<String> = crate::catalogue::xmage_sets()
            .iter()
            .map(|set| set.code.to_ascii_uppercase())
            .collect();
        let sets: Vec<(String, String)> = store
            .basic_land_sets(free)?
            .into_iter()
            .filter(|(code, _, _)| xmage.is_empty() || xmage.contains(code))
            .map(|(code, name, _)| (code, name))
            .collect();
        ensure!(
            !sets.is_empty(),
            "the card catalogue has no basic lands; download it first"
        );
        let listed = |code: &str| {
            sets.iter()
                .any(|(set, _)| set.eq_ignore_ascii_case(code))
                .then(|| code.to_ascii_uppercase())
        };
        let entries = || {
            [Zone::Main, Zone::Sideboard]
                .into_iter()
                .flat_map(|zone| deck.section(zone).entries.iter())
        };
        // The basics the deck has, then the sets of its cards, as stock looks at the deck's
        // sets in limited building; else the newest set.
        let set = entries()
            .filter(|entry| lands::BASICS.contains(&entry.name.as_str()))
            .find_map(|entry| listed(&entry.set_code))
            .or_else(|| entries().find_map(|entry| listed(&entry.set_code)))
            .or_else(|| sets.first().map(|(code, _)| code.clone()));
        Ok(Self {
            counts: [0; 5],
            deck_size,
            sets,
            set,
            search: String::new(),
            full_art: false,
            free,
        })
    }

    /// The dialog for this frame; `main` is how many cards the main deck has.
    pub fn show(&mut self, context: &egui::Context, id: &str, main: u64) -> Asked {
        let enter = crate::theme::enter_is_default(context);
        let modal = crate::theme::modal(context, egui::Id::new(id), |ui| {
            ui.set_width(crate::theme::dialog_width(ui, 420.0));
            crate::theme::dialog_heading(ui, "Add basic lands");
            ui.weak(format!(
                "The main deck has {}.",
                crate::theme::counted(main, "card", "cards")
            ));
            ui.add_space(6.0);
            let mut asked = Asked::Nothing;
            ui.horizontal(|ui| {
                ui.label("Deck size");
                crate::stepper::number(ui, &mut self.deck_size, 1..=250, |value| value);
                if ui
                    .button("Suggest lands")
                    .on_hover_text(
                        "Basic lands to fill the deck to this size, split by the coloured mana \
                         symbols of your spells, less what your other lands make.",
                    )
                    .clicked()
                {
                    asked = Asked::Suggest;
                }
            });
            ui.add_space(4.0);
            egui::Grid::new(("land-counts", id))
                .min_col_width(110.0)
                .show(ui, |ui| {
                    for (index, name) in lands::BASICS.iter().enumerate() {
                        mana::label(
                            ui,
                            &format!("{{{}}} {name}", lands::COLOURS[index]),
                            |text| RichText::new(text),
                        );
                        crate::stepper::number(ui, &mut self.counts[index], 0..=99, |value| value);
                        ui.end_row();
                    }
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("From set");
                let selected = match &self.set {
                    None => RANDOM_LANDS.to_owned(),
                    Some(code) => self
                        .sets
                        .iter()
                        .find(|(set, _)| set == code)
                        .map_or_else(String::new, |(code, name)| format!("{name} ({code})")),
                };
                crate::combo_box::ComboBox::from_id_salt(("land-set", id))
                    .selected_text(selected)
                    .width(260.0)
                    // Room for the field and the whole list under it, so only the list scrolls.
                    .height(320.0)
                    .show_ui(ui, |ui| {
                        let field = ui.add(
                            crate::theme::singleline(ui, &mut self.search).hint_text("Find a set"),
                        );
                        field.request_focus();
                        let query = self.search.to_lowercase();
                        crate::theme::dialog_scroll_area(ui, "lands-sets")
                            .max_height(260.0)
                            .show_scroll(ui, |ui| {
                                // Stock offers lands from any set when there is more than one.
                                if self.sets.len() > 1
                                    && (query.is_empty()
                                        || RANDOM_LANDS.to_lowercase().contains(&query))
                                    && ui
                                        .selectable_label(self.set.is_none(), RANDOM_LANDS)
                                        .clicked()
                                {
                                    self.set = None;
                                }
                                for (code, name) in &self.sets {
                                    let label = format!("{name} ({code})");
                                    if !query.is_empty() && !label.to_lowercase().contains(&query) {
                                        continue;
                                    }
                                    if ui
                                        .selectable_label(self.set.as_ref() == Some(code), label)
                                        .clicked()
                                    {
                                        self.set = Some(code.clone());
                                    }
                                }
                            });
                    });
            });
            ui.checkbox(&mut self.full_art, "Only full art lands")
                .on_hover_text("For example, lands from ZEN/UST/HOU");
            ui.add_space(8.0);
            let total: u32 = self.counts.iter().sum();
            ui.horizontal(|ui| {
                // Add lands is the default button, as stock's: Enter presses it.
                if ui
                    .add_enabled(
                        total > 0,
                        crate::theme::primary(&format!(
                            "Add {}",
                            crate::theme::counted(total.into(), "land", "lands")
                        )),
                    )
                    .on_hover_text("Add the selected number of basic lands to the deck.")
                    .clicked()
                    || (enter && total > 0)
                {
                    asked = Asked::Add;
                }
                if ui.button("Cancel").clicked() {
                    asked = Asked::Close;
                }
            });
            asked
        });
        if modal.should_close() {
            return Asked::Close;
        }
        modal.inner
    }

    /// The lands to add: for each basic, its count of random printings from the chosen set
    /// (or any set without snow basics), full art only when asked; and stock's message for
    /// each basic the set has too few full-art printings of.
    pub fn pick(&self, store: &Store, random: &mut Random) -> Result<(Vec<Land>, Vec<String>)> {
        let xmage: std::collections::HashSet<String> = crate::catalogue::xmage_sets()
            .iter()
            .map(|set| set.code.to_ascii_lowercase())
            .collect();
        // Without any marks, stock's "Unable to find enough full art lands" would blame the set.
        ensure!(
            !self.full_art || store.has_full_art_marks()?,
            "The card catalogue has no full-art marks yet; they come with its next refresh. \
             Press Refresh catalogue, then add the lands again."
        );
        let mut chosen = Vec::new();
        let mut messages = Vec::new();
        let set_name = self.set.as_deref().unwrap_or(RANDOM_LANDS);
        for (index, count) in self.counts.iter().enumerate() {
            if *count == 0 {
                continue;
            }
            let name = lands::BASICS[index];
            let in_set = |set: Option<&str>| -> Result<Vec<(Printing, bool)>> {
                Ok(store
                    .basic_printings(name, set, self.free)?
                    .into_iter()
                    .filter(|(printing, _)| xmage.is_empty() || xmage.contains(&printing.set_code))
                    .collect())
            };
            let mut printings = in_set(self.set.as_deref())?;
            if printings.is_empty() {
                // As stock, a set without the land gives Magic 2015's.
                printings = in_set(Some("m15"))?;
            }
            ensure!(!printings.is_empty(), "{set_name} has no {name}");
            if self.full_art {
                printings.retain(|(_, full_art)| *full_art);
                if printings.is_empty() {
                    messages.push(format!(
                        "Unable to add enough {name}s.  You encountered an error in adding \
                         chosen lands.  Unable to find enough full art lands in the set \
                         {set_name}."
                    ));
                    continue;
                }
            }
            for _ in 0..*count {
                let (printing, _) = &printings[random.below(printings.len())];
                chosen.push((printing.clone(), store.faces(&printing.id)?));
            }
        }
        Ok((chosen, messages))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_art_lands_wait_for_the_catalogues_marks() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        for (number, name) in lands::BASICS.iter().enumerate() {
            let face = Face {
                name: (*name).into(),
                ..Face::default()
            };
            store.insert_test_printing(name, name, "M10", &(230 + number).to_string(), &[face])?;
            store.set_test_details(name, &format!("Basic Land — {name}"), false)?;
        }
        let mut dialog = LandDialog::new(&store, &Deck::new("Test".into()), true, 40)?;
        assert_eq!(dialog.set.as_deref(), Some("M10"));
        dialog.counts[3] = 2;
        dialog.full_art = true;
        let mut random = Random::seeded(7);
        // A catalogue from before the marks: a refresh, not the set, is the answer.
        let Err(error) = dialog.pick(&store, &mut random) else {
            panic!("full-art lands picked without any marks");
        };
        let error = error.to_string();
        assert!(error.contains("Refresh catalogue"), "{error}");
        // With marks, but none for this set's Mountain: stock's message, and no lands.
        store.set_test_details("Plains", "Basic Land — Plains", true)?;
        let (chosen, messages) = dialog.pick(&store, &mut random)?;
        assert!(chosen.is_empty());
        assert!(messages[0].contains("Unable to find enough full art lands in the set M10"));
        store.set_test_details("Mountain", "Basic Land — Mountain", true)?;
        let (chosen, messages) = dialog.pick(&store, &mut random)?;
        assert_eq!((chosen.len(), messages.len()), (2, 0));
        Ok(())
    }

    #[test]
    fn enter_adds_lands_but_not_from_another_button() -> Result<()> {
        use egui::Key;
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        for (number, name) in lands::BASICS.iter().enumerate() {
            let face = Face {
                name: (*name).into(),
                ..Face::default()
            };
            store.insert_test_printing(name, name, "M10", &(230 + number).to_string(), &[face])?;
            store.set_test_details(name, &format!("Basic Land — {name}"), false)?;
        }
        // Tab this many times, then Enter: a button Tab reached is the one pressed.
        let mut answers = Vec::new();
        for tabs in 0..20 {
            let mut dialog = LandDialog::new(&store, &Deck::new("Test".into()), true, 40)?;
            dialog.counts[3] = 2;
            let context = egui::Context::default();
            let mut frame = |key: Option<Key>| {
                let events = key.into_iter().flat_map(|key| {
                    [true, false].map(|pressed| egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    })
                });
                let input = egui::RawInput {
                    events: events.collect(),
                    ..Default::default()
                };
                let mut asked = Asked::Nothing;
                let _ = context.run(input, |context| {
                    let answer = dialog.show(context, "lands", 0);
                    if !matches!(answer, Asked::Nothing) {
                        asked = answer;
                    }
                });
                asked
            };
            frame(None);
            frame(None);
            for _ in 0..tabs {
                frame(Some(Key::Tab));
                frame(None);
            }
            answers.push(match frame(Some(Key::Enter)) {
                Asked::Add => "add",
                Asked::Suggest => "suggest",
                Asked::Close => "close",
                Asked::Nothing => "nothing",
            });
        }
        assert_eq!(answers[0], "add");
        assert!(answers.contains(&"suggest"), "{answers:?}");
        // The set's list and the full art box take their own Enter.
        assert!(answers.contains(&"nothing"), "{answers:?}");
        assert!(answers.contains(&"close"), "{answers:?}");
        Ok(())
    }

    #[test]
    fn only_printings_xmage_has_are_added() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let mut store = Store::open(directory.path())?;
        for (id, number) in [("forest", "328"), ("forest-star", "328★")] {
            let face = Face {
                name: "Forest".into(),
                ..Face::default()
            };
            store.insert_test_printing(id, "Forest", "7ED", number, &[face])?;
            store.set_test_details(id, "Basic Land — Forest", false)?;
        }
        // Before XMage's card list is fetched, the plain-numbered printings of XMage's sets.
        let plain = store.basic_printings("Forest", Some("7ED"), false)?;
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].0.number, "328");
        store.insert_test_printing("giant", "Bonecrusher Giant // Stomp", "ELD", "115", &[])?;
        // XMage has Seventh Edition's Forest 328, not Scryfall's 328★.
        let index = "card\t7ED\t328\tForest\thttps://cards.scryfall.io/f.jpg\tforest\t0\n\
                     card\tELD\t115\tBonecrusher Giant\thttps://cards.scryfall.io/g.jpg\tgiant\t0\n";
        store.import_hosted_pictures(std::io::Cursor::new(index))?;
        let kept = store.basic_printings("Forest", Some("7ED"), false)?;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0.number, "328");
        let oldest = store.printings_oldest_first("Forest")?;
        assert_eq!(oldest.len(), 1, "Bling and Old versions take XMage's only");
        // The local format checks find a two-faced card's sets by the name decks give it.
        let giant = store.printings_oldest_first("Bonecrusher Giant")?;
        assert_eq!(giant[0].set_code, "eld");
        // Browsing the set lists every printing in it, in collector-number order.
        let mut search = crate::card_search::CardSearch::default();
        let filter = crate::catalogue::SearchFilter {
            sets: vec!["7ed".into()],
            ..Default::default()
        };
        let found = search.search(&store, "", &filter, 0, Default::default(), None, None)?;
        let numbers: Vec<&str> = found
            .rows
            .iter()
            .map(|row| row.printing.number.as_str())
            .collect();
        assert_eq!(numbers, ["328", "328★"]);
        Ok(())
    }
}
