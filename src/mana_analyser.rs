//! The stock deck grid's Mana Analyser (`DragCardGrid.analyseDeck`): the mana symbols in the
//! cards' costs, the basic land types they name, the mana they make, and the symbols at each
//! mana value, counted over every copy as stock counts them.

use std::collections::BTreeMap;

use eframe::egui::{self, Color32, Pos2, RichText, Stroke, vec2};

use crate::card_sort::SortFacts;

/// The colours in stock's order: white, blue, black, red, green, then colourless.
pub const COLOURS: [char; 6] = ['W', 'U', 'B', 'R', 'G', 'C'];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Analysis {
    /// "Casting Costs found": coloured symbols and colourless or generic mana, by `COLOURS`.
    pub pips: [u32; 6],
    /// "Basic Land types found": Plains, Island, Swamp, Mountain, Forest, Wastes.
    pub land_types: [u32; 6],
    /// "Mana sources found": the mana the cards' rules add, by `COLOURS`.
    pub sources: [u32; 6],
    /// "Mana distribution": symbols by mana value and colour.
    pub at_value: BTreeMap<u32, [u32; 6]>,
}

/// Counts a copy of each card, as stock walks every card in the grid.
pub fn analyse<'a>(cards: impl IntoIterator<Item = &'a SortFacts>) -> Analysis {
    let mut analysis = Analysis::default();
    for card in cards {
        // Basic land types: in the type line, and each rules line that names one.
        let type_line = card.type_line.to_lowercase();
        for (slot, word) in ["plains", "island", "swamp", "mountain", "forest"]
            .iter()
            .enumerate()
        {
            if type_line.contains(word) {
                analysis.land_types[slot] += 1;
            }
            for line in &card.rules {
                if line.to_lowercase().contains(word) {
                    analysis.land_types[slot] += 1;
                }
            }
        }
        if type_line.contains("wastes") {
            analysis.land_types[5] += 1;
        }
        for line in &card.rules {
            if line.to_lowercase().contains("wastes") {
                analysis.land_types[5] += 1;
            }
        }
        if card.name == "Wastes" {
            analysis.land_types[5] += 1;
        }
        // The cost's symbols: a hybrid counts both colours, {2/W} counts W, and generic mana
        // counts as colourless; Phyrexian symbols aren't counted, as in stock.
        let value = card.mana_value;
        for symbol in cost_symbols(&card.mana_cost) {
            let (slot, amount) = match symbol.as_str() {
                digits if digits.chars().all(|c| c.is_ascii_digit()) => {
                    (5, digits.parse::<u32>().unwrap_or(0))
                }
                one => match COLOURS.iter().position(|c| one == c.to_string()) {
                    Some(slot) => (slot, 1),
                    None => continue,
                },
            };
            analysis.pips[slot] += amount;
            analysis.at_value.entry(value).or_default()[slot] += amount;
        }
        // Mana sources: every symbol after the last "Add" of a rules line.
        for line in &card.rules {
            for symbol in added_mana(line) {
                if let Some(slot) = COLOURS.iter().position(|c| *c == symbol) {
                    analysis.sources[slot] += 1;
                }
            }
        }
    }
    analysis
}

/// The symbols of a cost as stock's analyser reads them: hybrids split, `{2/W}` as `W`.
fn cost_symbols(cost: &str) -> Vec<String> {
    let mut symbols = Vec::new();
    let mut rest = cost;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}').map(|close| open + close) else {
            break;
        };
        let inner = &rest[open + 1..close];
        rest = &rest[close + 1..];
        let parts: Vec<&str> = inner.split('/').collect();
        let colour = |part: &str| part.len() == 1 && "WUBRG".contains(part);
        match parts.as_slice() {
            [one] => symbols.push((*one).to_owned()),
            [first, second] if colour(first) && colour(second) => {
                symbols.push((*first).to_owned());
                symbols.push((*second).to_owned());
            }
            ["2", second] => symbols.push((*second).to_owned()),
            _ => {}
        }
    }
    symbols
}

/// Stock's `.*Add(.*)(\{[WUBRGXC]\})` taken again and again: the symbols after the last "Add"
/// that has any.
fn added_mana(line: &str) -> Vec<char> {
    let symbol_at = |text: &str| -> Vec<char> {
        let bytes = text.as_bytes();
        (0..bytes.len().saturating_sub(2))
            .filter(|at| {
                bytes[*at] == b'{' && bytes[*at + 2] == b'}' && b"WUBRGXC".contains(&bytes[*at + 1])
            })
            .map(|at| char::from(bytes[at + 1]))
            .collect()
    };
    let mut search = line;
    while let Some(at) = search.rfind("Add") {
        let after = &line[at + 3..];
        let found = symbol_at(after);
        if !found.is_empty() {
            return found;
        }
        search = &line[..at];
    }
    Vec::new()
}

/// Swing's panel grey, behind stock's charts.
const CHART_BACKGROUND: Color32 = Color32::from_rgb(238, 238, 238);

fn colour_of(slot: usize, pie: bool) -> Color32 {
    match slot {
        0 => Color32::WHITE,
        1 => Color32::from_rgb(0, 0, 255),
        2 => Color32::BLACK,
        3 => Color32::from_rgb(255, 0, 0),
        4 => Color32::from_rgb(0, 255, 0),
        _ if pie => Color32::LIGHT_GRAY,
        _ => Color32::DARK_GRAY,
    }
}

/// The four charts side by side, each with its counts.
pub fn show(ui: &mut egui::Ui, analysis: &Analysis) {
    ui.label("This is the distribution of colors found");
    ui.horizontal_wrapped(|ui| {
        pie(
            ui,
            "Casting Costs found:",
            &analysis.pips,
            &["{W}", "{U}", "{B}", "{R}", "{G}", "{C}"],
        );
        pie(
            ui,
            "Basic Land types found:",
            &analysis.land_types,
            &["Plains", "Island", "Swamp", "Mountain", "Forest", "Wastes"],
        );
        pie(
            ui,
            "Mana sources found:",
            &analysis.sources,
            &["{W}", "{U}", "{B}", "{R}", "{G}", "{C}"],
        );
        bars(ui, &analysis.at_value);
    });
}

fn pie(ui: &mut egui::Ui, title: &str, values: &[u32; 6], names: &[&str; 6]) {
    ui.vertical(|ui| {
        ui.set_width(200.0);
        ui.label(RichText::new(title).strong());
        let (outer, _) = ui.allocate_exact_size(vec2(180.0, 180.0), egui::Sense::hover());
        // Stock's charts sit on a light panel: black and white slices show on any theme.
        ui.painter().rect_filled(outer, 4.0, CHART_BACKGROUND);
        let rect = outer.shrink(6.0);
        let total: u32 = values.iter().sum();
        let painter = ui.painter();
        let center = rect.center();
        let radius = rect.width() / 2.0;
        let mut angle = 0.0_f32;
        for (slot, value) in values.iter().enumerate() {
            if *value == 0 || total == 0 {
                continue;
            }
            let sweep = *value as f32 / total as f32 * std::f32::consts::TAU;
            let steps = ((sweep / 0.05).ceil() as usize).max(2);
            let mut points = vec![center];
            for step in 0..=steps {
                let at = angle + sweep * step as f32 / steps as f32;
                points.push(center + vec2(at.cos(), -at.sin()) * radius);
            }
            painter.add(egui::Shape::convex_polygon(
                points,
                colour_of(slot, true),
                Stroke::new(1.0_f32, Color32::from_gray(90)),
            ));
            angle += sweep;
        }
        if total == 0 {
            painter.circle_stroke(center, radius, Stroke::new(1.0_f32, Color32::from_gray(90)));
        }
        for (name, value) in names.iter().zip(values) {
            if *value > 0 {
                ui.horizontal(|ui| {
                    crate::mana::inline(ui, name, &|text| RichText::new(text).small());
                    ui.label(RichText::new(value.to_string()).small());
                });
            }
        }
    });
}

fn bars(ui: &mut egui::Ui, at_value: &BTreeMap<u32, [u32; 6]>) {
    ui.vertical(|ui| {
        ui.set_width(220.0);
        ui.label(RichText::new("Mana distribution:").strong());
        let (outer, _) = ui.allocate_exact_size(vec2(210.0, 200.0), egui::Sense::hover());
        ui.painter().rect_filled(outer, 4.0, CHART_BACKGROUND);
        let rect = outer.shrink(4.0);
        let painter = ui.painter();
        let most = at_value
            .values()
            .map(|counts| counts.iter().sum::<u32>())
            .max()
            .unwrap_or(0)
            .max(1);
        let top_value = at_value.keys().max().copied().unwrap_or(0);
        let step = (rect.width() / (top_value + 2) as f32).clamp(11.0, 20.0);
        let unit = (rect.height() - 4.0) / most as f32;
        let grid = Color32::from_gray(130);
        // Stock's lines: past ten symbols, solid every ten and dashed at the fives between;
        // up to ten, solid at even counts and dashed at odd ones.
        for line in 0..most {
            let y = rect.bottom() - 1.0 - line as f32 * unit;
            let ends = [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)];
            let stroke = Stroke::new(1.0_f32, grid);
            let (solid, dashed) = if most > 10 {
                (line % 10 == 0, line % 10 == 5)
            } else {
                (line % 2 == 0, line % 2 == 1)
            };
            if solid {
                painter.line_segment(ends, stroke);
            } else if dashed {
                painter.extend(egui::Shape::dashed_line(&ends, stroke, 5.0, 5.0));
            }
        }
        // And its seventeen ticks along the bottom, longer every fifth.
        for tick in 0..17 {
            let x = rect.left() + tick as f32 * step;
            if x > rect.right() {
                break;
            }
            let length = if tick % 5 == 0 { 10.0 } else { 5.0 };
            painter.line_segment(
                [
                    Pos2::new(x, rect.bottom()),
                    Pos2::new(x, rect.bottom() - length),
                ],
                Stroke::new(1.0_f32, grid),
            );
        }
        for (value, counts) in at_value {
            let x = rect.left() + *value as f32 * step;
            let mut bottom = rect.bottom() - 1.0;
            for (slot, count) in counts.iter().enumerate() {
                if *count == 0 {
                    continue;
                }
                let height = *count as f32 * unit;
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        Pos2::new(x, bottom - height),
                        Pos2::new(x + 10.0, bottom),
                    ),
                    0.0,
                    colour_of(slot, false),
                );
                bottom -= height;
            }
            painter.text(
                Pos2::new(x + 5.0, rect.bottom() + 8.0),
                egui::Align2::CENTER_CENTER,
                value.to_string(),
                egui::FontId::proportional(10.0),
                ui.visuals().text_color(),
            );
        }
        ui.add_space(12.0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, type_line: &str, cost: &str, rules: &[&str]) -> SortFacts {
        SortFacts {
            name: name.into(),
            type_line: type_line.into(),
            mana_cost: cost.into(),
            mana_value: crate::deck_stats::mana_value(cost),
            rules: rules.iter().map(|line| (*line).to_owned()).collect(),
            ..SortFacts::default()
        }
    }

    #[test]
    fn the_analyser_counts_as_stock_counts() {
        let cards = [
            card("Forest", "Basic Land — Forest", "", &["({T}: Add {G}.)"]),
            card("Wastes", "Basic Land", "", &["({T}: Add {C}.)"]),
            card("Kitchen Finks", "Creature — Ouphe", "{1}{G/W}{G/W}", &[]),
            card(
                "Birds of Paradise",
                "Creature — Bird",
                "{G}",
                &["{T}: Add one mana of any color."],
            ),
            card(
                "Sylvan Caryatid",
                "Creature — Plant",
                "{1}{G}",
                &["{T}: Add {W}, {U}, {B}, {R}, or {G}."],
            ),
            card("Dismember", "Instant", "{1}{B/P}{B/P}", &[]),
            card("Spectral Procession", "Sorcery", "{2/W}{2/W}{2/W}", &[]),
            card(
                "Cultivate",
                "Sorcery",
                "{2}{G}",
                &[
                    "Search your library for up to two basic land cards, put one onto the battlefield tapped and the other into your hand. Forest Island",
                ],
            ),
        ];
        let analysis = analyse(cards.iter());
        // W: finks 2, procession 3; G: finks 2, birds, caryatid, cultivate; C: 1+1+1+2.
        assert_eq!(analysis.pips, [5, 0, 0, 0, 5, 5]);
        // Forest: the Forest and Cultivate's text; Island: Cultivate; Wastes: name only.
        assert_eq!(analysis.land_types, [0, 1, 0, 0, 2, 1]);
        // The Forest's {G}, the Wastes' {C}, every colour of the Caryatid; "any color" none.
        assert_eq!(analysis.sources, [1, 1, 1, 1, 2, 1]);
        // At mana value 3: Kitchen Finks, Dismember (its generic only) and Cultivate.
        assert_eq!(analysis.at_value[&3], [2, 0, 0, 0, 3, 4]);
    }
}
