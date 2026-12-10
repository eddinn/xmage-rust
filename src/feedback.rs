//! The stock client's feedback form: an idea, a category, a description and an email, sent
//! to the server's operators (`serverAddFeedbackMessage`). Only while connected, as stock.
use eframe::egui::{self, RichText};

/// What is sent: the server's `title`, `type`, `message` and `email`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feedback {
    pub title: String,
    pub kind: String,
    pub message: String,
    pub email: String,
}

/// Stock's categories, as the form lists them and as each is sent.
pub const CATEGORIES: [(&str, &str); 5] = [
    ("", ""),
    ("Bug or \"something doesn't work\"", "bug"),
    ("Feature or \"I need that function\"", "feature"),
    ("Thank you or \"Devs, you are so cool!\"", "thank"),
    ("Question or \"I'm so curious about\"", "question"),
];

const IDEA_LIMIT: usize = 100;
const MESSAGE_LIMIT: usize = 300;
const EMAIL_LIMIT: usize = 100;

/// The form as filled in so far.
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub idea: String,
    pub category: usize,
    pub message: String,
    pub email: String,
    /// What stopped the last Send, in stock's words.
    pub warning: Option<String>,
    /// Sent, waiting for the server.
    pub sending: bool,
}

/// What the player did with the form this frame.
pub enum Outcome {
    Send(Feedback),
    Cancel,
}

impl Form {
    /// The feedback to send, or stock's warning for what is missing or too long. Stock sends
    /// a description over 300 characters after its warning; here it waits to be shortened.
    pub fn checked(&self) -> Result<Feedback, &'static str> {
        let idea = self.idea.trim();
        if idea.is_empty() {
            return Err("\"Enter your idea\" is a mandatory field");
        }
        if idea.chars().count() > IDEA_LIMIT {
            return Err("\"Enter your idea\" value is too long (100 characters max)");
        }
        let message = self.message.trim();
        if message.is_empty() {
            return Err("\"Describe your idea\" is a mandatory field.");
        }
        if message.chars().count() > MESSAGE_LIMIT {
            return Err("\"Describe your idea\" value is too long (300 characters max)");
        }
        Ok(Feedback {
            title: idea.to_owned(),
            kind: CATEGORIES
                .get(self.category)
                .map_or("", |(_, kind)| kind)
                .to_owned(),
            message: message.to_owned(),
            // Stock cuts a long address to its first 100 characters.
            email: self.email.trim().chars().take(EMAIL_LIMIT).collect(),
        })
    }

    /// The form, as stock's "I suggest you..." window.
    pub fn show(&mut self, context: &egui::Context) -> Option<Outcome> {
        let mut outcome = None;
        let response = crate::theme::modal(context, egui::Id::new("feedback-form"), |ui| {
            crate::theme::dialog_heading(ui, "Feedback");
            ui.label(
                RichText::new("I suggest you...")
                    .strong()
                    .size(16.0)
                    .color(egui::Color32::from_rgb(255, 153, 51)),
            );
            ui.add_space(4.0);
            egui::Grid::new("feedback-fields")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Enter your idea*");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.idea)
                            .char_limit(IDEA_LIMIT)
                            .desired_width(360.0),
                    );
                    ui.end_row();
                    ui.label("Category");
                    ui.horizontal(|ui| {
                        crate::combo_box::ComboBox::from_id_salt("feedback-category")
                            .selected_text(CATEGORIES[self.category.min(4)].0)
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                for (index, (label, _)) in CATEGORIES.iter().enumerate() {
                                    let label = if label.is_empty() { " " } else { label };
                                    ui.selectable_value(&mut self.category, index, label);
                                }
                            });
                        ui.weak("(optional)");
                    });
                    ui.end_row();
                    ui.label("Describe your idea*");
                    ui.add(
                        egui::TextEdit::multiline(&mut self.message)
                            .hint_text("(300 characters max)")
                            .desired_rows(5)
                            .desired_width(360.0),
                    );
                    ui.end_row();
                    ui.label("Your email:");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.email)
                                .char_limit(EMAIL_LIMIT)
                                .desired_width(280.0),
                        );
                        ui.weak("(optional)");
                    });
                    ui.end_row();
                });
            let left = MESSAGE_LIMIT as i64 - self.message.trim().chars().count() as i64;
            ui.label(
                RichText::new(format!(
                    "{left} {} left in the description",
                    crate::theme::noun(u64::from(left == 1), "character", "characters")
                ))
                .small()
                .color(if left < 0 {
                    crate::theme::palette().danger
                } else {
                    crate::theme::palette().muted
                }),
            );
            if let Some(warning) = &self.warning {
                ui.colored_label(crate::theme::palette().warning, warning);
            }
            ui.horizontal(|ui| {
                let send = ui
                    .add_enabled(!self.sending, egui::Button::new("Send"))
                    .clicked();
                if self.sending {
                    ui.spinner();
                }
                if send {
                    match self.checked() {
                        Ok(feedback) => {
                            self.warning = None;
                            outcome = Some(Outcome::Send(feedback));
                        }
                        Err(warning) => self.warning = Some(warning.to_owned()),
                    }
                }
                if ui.button("Cancel").clicked() {
                    outcome = Some(Outcome::Cancel);
                }
            });
        });
        if response.should_close() && outcome.is_none() {
            outcome = Some(Outcome::Cancel);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_form_checks_and_sends_as_stocks() {
        let mut form = Form::default();
        assert_eq!(
            form.checked(),
            Err("\"Enter your idea\" is a mandatory field")
        );
        form.idea = "  More decks  ".into();
        assert_eq!(
            form.checked(),
            Err("\"Describe your idea\" is a mandatory field.")
        );
        form.message = "x".repeat(301);
        assert_eq!(
            form.checked(),
            Err("\"Describe your idea\" value is too long (300 characters max)")
        );
        form.message = "Please".into();
        form.category = 2;
        form.email = "a".repeat(120);
        let sent = form.checked().unwrap();
        assert_eq!(sent.title, "More decks");
        assert_eq!(sent.kind, "feature");
        assert_eq!(sent.email.len(), 100);
        form.category = 0;
        assert_eq!(form.checked().unwrap().kind, "");
    }
}
