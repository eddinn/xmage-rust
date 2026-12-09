//! The stock client's chat filter (`ChatPanelBasic.containsSwearing`), word for word: off by
//! default; at level 1 a line with a listed word shows small and marked, at level 2 it is
//! hidden behind "Profanity detected". Players' lines and whispers are checked, not the game
//! log, personal notices or status lines. The level is set on the Preferences screen, or, as in
//! the stock client, by whispering yourself "profanity 0", "profanity 1" or "profanity 2".
//!
//! Before matching, the stock filter folds a line: lower case, "ass" and "butt" spellings to
//! "axyx" and "buxyx", runs of one letter to one, @ to a, i and l to 1, e to 3, 0 to o, 5 and z
//! to s, and everything but letters, digits and _ dropped. Level 2 also matches words at the
//! line's start and end (`\W` in the strict list) and a few more words.
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};

use crate::wire::ChatEvent;

/// The stock `profanityPattern` alternatives, word for word.
const WORDS: &str = concat!(
    r"1ab1a|1d1ot|13p3r|13sb1ans|13sbo|13s13|13sb1an|13sbo|13sy|1nbr3d|1nc3st|1njun|1ub3|",
    r"\Wbj|\Wcum|\Wdum|\Wfag|\Wfap|\W[sf]uk|\Wj1s|\Wp3do|\Wp33|\Wpoo\W|\Wt1t|aho13|an1ngu|",
    r"ana1|anus|ar3o1a|ar3o13|ary1an|axyx|axyxhat|axyxho13|axyxmast3r|axyxmunch|axyxw1p3|",
    r"b1atch|b1gt1t|b1mbo|b1ow|b1tch|ba1s|bab3|bang|barf|bastard|bawdy|b3an3r|b3ard3dc1am|",
    r"b3ast1a1ty|b3atch|b3at3r|b3av3r|b3otch|b3yotch|bo1nk|bod1y|bon3d|bon3r|bon3|bob|",
    r"bot13|boty|bow31|br3ast|bug3r|bukak3|bung|busty|buxyx|c1t|caca|cahon3|cam31to3|",
    r"carp3tmunch3r|cawk|c3rv1x|ch1nc|ch1nk|chod3|co1ta1|cockb1ock|cockho1st3r|cocknock3r|",
    r"cocksmok3r|cocksuck3r|cock|condom|corksuck3r|crabs|cums1ut|cumshot|cumsta1n|cnt|",
    r"cun1ngus|cuntfac3|cunthunt3r|cunt|d1ck|d1k3|d1do|d1mw1t|d1ng13|d1psh1p|dago|dam1t|",
    r"damn1t|damn3d|damn|dawg13sty13|dog13sty13|dogysty13|dong|dop3y|douch3|drunk|dumb|",
    r"dumas|dum|dumbas|dumy|dyk3|3jacu1at3|3n1arg3m3nt|3r3ct1on|3r3ct|3rot1c|3xtacy|",
    r"3xtasy|f.ck|f1osy|f1st3d|f1st1ng|f1sty|fa1gt|fa1g|fack|fag1t|fag3d|fagot|fag|",
    r"[sf]cuk|f31at1o|f31at3|f31ch1ng|f31ch3r|f31ch|f31tch3r|f31tch|foad|fobar|fond13|",
    r"for3sk1n|fu.k|fudg3pack3r|[sf]uk|g1ans|g1go1o|ganja|ghay|gh3y|go1d3nshow3r|gonad|",
    r"gok|gr1ngo|h1t13r|handjob|hardon|hokah|hok3r|homo|honky|hor|hotch|hot3r|horny|",
    r"hump1ng|hump3d|hump|hym3n|j1sm|j1s3d|j1sm|j1s|jackas|jackho13|jackof|j3rk3d|j3rkof|",
    r"j3rk|junk13|junky|k1an|k1k3|k1nky|knob3nd|kyk3|mams|masa|mast3rba|masturba|max1|",
    r"m3ns3s|m3nstruat|m[sf]uck1ng|mofo|moron|moth3rf|mthrf|muf|n1ger|n1ga|n1mrod|n1ny|",
    r"n1p13|nak3d|napa1m|napy|nas1|n3gro|noky|nympho|op1at3|op1um|ora1y|ora1|org13s|organ|",
    r"orgasm|orgy|ovary|ovum|p1owb1t3r|p1mp|p1nko|p1s3d|p1sof|p1s|pak1|pant13|panty|",
    r"past13|pasty|p3ck3r|p3doph1|p3p3|p3n1a1|p3n13|p3n1s|p3n3trat1on|p3n3trat3|",
    r"p3rv3rs1on|p3yot3|pha1c|phuck|po1ack|po1ock|pontang|pop|pr1ck|pr1g|pron|pub1|pub3|",
    r"punkas|punky|pus1|pusy|puto|qu1cky|qu1ck13|qu1m|qu3af|qu3ro|qu3rs|qu3r|r1mjob|",
    r"r1tard|racy|rap1st|rap3d|rap3r|rap3|raunch|r31ch|r3cta1|r3ctum|r3ctus|r3tard|r3tar|",
    r"rtard|rumpram3r|rump|s1av3|s13as|s1ut|sack|sad1s|scag|sch1ong|sch1so|scr3w|scrog|",
    r"scrot|scrud|scum|s3aman|s3am3n|s3duc3|s3m3n|s3xua1|sh1t|skag|skank|sm3gma|smut|",
    r"sn1p3r|snatch|sodom|sp1ck|sp1c|sp1k|sp3rm|spunk|st3amy|stfu|ston3d|str1p|strok3|",
    r"stup1d|suck|sumofab1atch|t1nk13|t1t[sf]uck|tampon|tard|t3abag1ng|t3at|t3st1|t3st3|",
    r"t3urd|thrust|tramp|trans|trashy|twat|ug1y|unw3d|ur1n3a|ut3rus|vag1na|vu1gar|vu1va|",
    r"w1g3r|wang|wank3r|wank|w31n3r|w31rdo|w3dg13|w3n13|w3tback|w3w3|wh1t3y|wh1s|whor3",
);

/// The stock `profanity2Pattern` alternatives, word for word.
const STRICT_WORDS: &str = concat!(
    r"1ab1a|1d1ot|13p3r|13sb1ans|13sbo|13s13|13sb1an|13sbo|13sy|1nbr3d|1nc3st|1njun|1ub3|",
    r"\Wbj|\Wcum|\Wdum|\Wfag|\Wfap|\W[sf]uk|\Wj1s|\Wp3do|\Wp3|\Wpo\W|\Wt1t|aho13|an1ngu|",
    r"ana1|anus|ar3o1a|ar3o13|ary1an|axyx|axyxhat|axyxho13|axyxmast3r|axyxmunch|axyxw1p3|",
    r"b1atch|b1gt1t|b1mbo|b1ow|b1tch|ba1s|bab3|bang|barf|bastard|bawdy|b3an3r|b3ard3dc1am|",
    r"b3ast1a1ty|b3atch|b3at3r|b3av3r|b3otch|b3yotch|bo1nk|bod1y|bon3d|bon3r|bon3|bob|",
    r"bot13|boty|bow31|br3ast|bug3r|bukak3|bung|busty|buxyx|c1t|caca|cahon3|cam31to3|",
    r"carp3tmunch3r|cawk|c3rv1x|ch1nc|ch1nk|chod3|co1ta1|cockb1ock|cockho1st3r|cocknock3r|",
    r"cocksmok3r|cocksuck3r|cock|condom|corksuck3r|crabs|cums1ut|cumshot|cumsta1n|cnt|",
    r"cun1ngus|cuntfac3|cunthunt3r|cunt|d1ck|d1k3|d1do|d1mw1t|d1ng13|d1psh1p|dago|dam1t|",
    r"damn1t|damn3d|damn|dawg13sty13|dog13sty13|dogysty13|dong|dop3y|douch3|drunk|dumb|",
    r"dum|dumas|dumbas|dumy|dyk3|3jacu1at3|3n1arg3m3nt|3r3ct1on|3r3ct|3rot1c|3xtacy|",
    r"3xtasy|f.ck|f1osy|f1st3d|f1st1ng|f1sty|fa1gt|fa1g|fack|fag1t|fag3d|fagot|fag|",
    r"[sf]cuk|f31at1o|f31at3|f31ch1ng|f31ch3r|f31ch|f31tch3r|f31tch|foad|fobar|fond13|",
    r"for3sk1n|fu.k|fudg3pack3r|[sf]uk|g1ans|g1go1o|ganja|ghay|gh3y|go1d3nshow3r|gonad|",
    r"gr1ngo|h1t13r|handjob|hardon|hokah|hok3r|homo|honky|hor|hotch|hot3r|horny|hump1ng|",
    r"hump3d|hump|hym3n|j1sm|j1s3d|j1sm|j1s|jackas|jackho13|jackof|j3rk3d|j3rkof|j3rk|",
    r"junk13|junky|k1an|k1k3|k1nky|knob3nd|kyk3|mams|masa|mast3rba|masturba|max1|m3ns3s|",
    r"m3nstruat|m[sf]uck1ng|mofo|moron|moth3rf|mthrf|muf|n1ga|n1ger|n1mrod|n1ny|n1p13|",
    r"nak3d|napa1m|napy|nas1|n3gro|noky|nympho|op1at3|op1um|ora1y|ora1|org13s|organ|",
    r"orgasm|orgy|ovary|ovum|p1owb1t3r|p1mp|p1nko|p1s3d|p1sof|p1s|pak1|pant13|panty|",
    r"past13|pasty|p3ck3r|p3doph1|p3p3|p3n1a1|p3n13|p3n1s|p3n3trat1on|p3n3trat3|",
    r"p3rv3rs1on|p3yot3|pha1c|phuck|po1ack|po1ock|pontang|pop|porno|porn|pr1ck|pr1g|pron|",
    r"pub1|pub3|punkas|punky|pus1|pusy|puto|qu1cky|qu1ck13|qu1m|qu3af|qu3ro|qu3rs|qu3r|",
    r"r1mjob|r1tard|racy|rap1st|rap3d|rap3r|rap3|raunch|r31ch|r3cta1|r3ctum|r3ctus|r3tard|",
    r"r3tar|rtard|rumpram3r|rump|s1av3|s13as|s1ut|sack|sad1s|scag|sch1ong|sch1so|scr3w|",
    r"scrog|scrot|scrud|scum|s3aman|s3am3n|s3duc3|s3m3n|s3xua1|sh1t|skag|skank|sm3gma|",
    r"smut|sn1p3r|snatch|sodom|sp1ck|sp1c|sp1k|sp3rm|spunk|st3amy|stfu|ston3d|str1p|",
    r"strok3|stup1d|suck|sumofab1atch|t1nk13|t1t[sf]uck|tampon|tard|t3abag1ng|t3at|t3st1|",
    r"t3st3|t3urd|thrust|tramp|trans|trashy|twat|ug1y|unw3d|ur1n3a|ut3rus|vag1na|vu1gar|",
    r"vu1va|w1g3r|wang|wank3r|wank|w31n3r|w31rdo|w3dg13|w3n13|w3tback|w3w3|wh1t3y|wh1s|",
    r"whor3",
);
/// How strict the filter is, as the stock levels 0, 1 and 2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Level {
    #[default]
    Off,
    /// Lines with a listed word show small, marked "Profanity detected".
    Mark,
    /// Lines with a listed word, or one of the strict list's, are hidden.
    Hide,
}

impl Level {
    pub const ALL: [Self; 3] = [Self::Off, Self::Mark, Self::Hide];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Mark => "Mark lines with swearing",
            Self::Hide => "Hide lines with swearing (stricter)",
        }
    }

    fn number(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Mark => 1,
            Self::Hide => 2,
        }
    }

    fn from_number(number: u8) -> Self {
        match number {
            1 => Self::Mark,
            2 => Self::Hide,
            _ => Self::Off,
        }
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(0);

/// Sets the filter for every chat.
pub fn configure(level: Level) {
    LEVEL.store(level.number(), Ordering::Relaxed);
}

pub fn level() -> Level {
    Level::from_number(LEVEL.load(Ordering::Relaxed))
}

/// The level a whisper to yourself asks for, as the stock client reads "profanity 0", "1" or
/// "2" at its start.
pub fn command(message: &str) -> Option<Level> {
    let message = message.trim_start().to_lowercase();
    ["profanity 0", "profanity 1", "profanity 2"]
        .iter()
        .position(|command| message.starts_with(command))
        .map(|number| Level::from_number(number as u8))
}

/// How a chat line shows under the filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Plain,
    Marked,
    Hidden,
}

/// How the line shows at the filter's level now.
pub fn screen(entry: &ChatEvent) -> Shown {
    screen_at(entry, level())
}

fn screen_at(entry: &ChatEvent, level: Level) -> Shown {
    if matches!(entry.kind.as_str(), "USER_INFO" | "GAME" | "STATUS")
        || !contains_swearing(&without_card_names(&entry.message), level)
    {
        return Shown::Plain;
    }
    match level {
        Level::Off => Shown::Plain,
        Level::Mark => Shown::Marked,
        Level::Hide => Shown::Hidden,
    }
}

/// What the marks tell on hover.
const HELP: &str = "The chat filter is on. Preferences → Game → Chat filter turns it off, or \
                    whisper yourself \"profanity 0\", as in the stock client.";

/// Draws a player's chat line under the filter, after its `lead` (time and speaker): the
/// message as `plain` draws it when it passes, small and marked "Profanity detected." at level
/// 1, or only "Profanity detected." at level 2, as the stock chat shows them.
pub fn show_line(
    ui: &mut eframe::egui::Ui,
    entry: &ChatEvent,
    lead: &[(String, eframe::egui::Color32)],
    plain: impl FnOnce(&mut eframe::egui::Ui, &str),
) {
    use eframe::egui::RichText;
    let muted = ui.visuals().weak_text_color();
    let warning = ui.visuals().warn_fg_color;
    let lead_labels = |ui: &mut eframe::egui::Ui| {
        for (words, colour) in lead {
            ui.label(RichText::new(words).small().color(*colour));
        }
    };
    match screen(entry) {
        Shown::Plain => plain(ui, &entry.message),
        Shown::Marked => {
            ui.horizontal_wrapped(|ui| {
                lead_labels(ui);
                ui.label(RichText::new(&entry.message).small().color(muted));
                ui.label(RichText::new("Profanity detected.").small().color(warning))
                    .on_hover_text(HELP);
            });
        }
        Shown::Hidden => {
            ui.horizontal_wrapped(|ui| {
                lead_labels(ui);
                ui.label(RichText::new("Profanity detected.").small().color(muted))
                    .on_hover_text(HELP);
            });
        }
    }
}

/// The line without the card names the server marks in orange, as the stock filter tests it.
fn without_card_names(message: &str) -> String {
    let mut text = message.to_owned();
    while let Some(start) = text.find("<font bgcolor=orange") {
        let Some(end) = text[start..].find("</font>") else {
            break;
        };
        text.replace_range(start..start + end + "</font>".len(), "");
    }
    text
}

/// Whether the line holds a word of the stock lists at this level.
pub fn contains_swearing(message: &str, level: Level) -> bool {
    if level == Level::Off {
        return false;
    }
    let folded = fold(message);
    if matches_any(WORDS, &folded) {
        return true;
    }
    level == Level::Hide && matches_any(STRICT_WORDS, &format!(".{folded}."))
}

/// The stock filter's folding of a line before it matches.
fn fold(message: &str) -> String {
    let text: Vec<char> = format!(".{message}.").to_lowercase().chars().collect();
    let text = replace_runs(
        &text,
        |c| matches!(c, 'a' | '@'),
        1,
        "axyx",
        |c| matches!(c, 's' | '5'),
    );
    let text = replace_runs(&text, |c| c == 'b', 2, "buxyx", |c| matches!(c, 't' | '+'));
    let text = collapse(&text);
    let text: Vec<char> = text
        .into_iter()
        .map(|c| match c {
            '@' => 'a',
            'i' | 'l' => '1',
            'e' => '3',
            '0' => 'o',
            '5' | 'z' => 's',
            c if c.is_ascii_alphanumeric() || c == '_' => c,
            _ => '.',
        })
        .collect();
    collapse(&text).into_iter().filter(|c| *c != '.').collect()
}

/// Replaces, left to right, a character that `starts`, the next `skip - 1` characters of any
/// kind, and a run of two or more `run` characters after them, with `by`: the stock
/// `[a@]([s5][s5]+)` (skip 1) and `b.([t+][t+]+)` (skip 2).
fn replace_runs(
    text: &[char],
    starts: impl Fn(char) -> bool,
    skip: usize,
    by: &str,
    run: impl Fn(char) -> bool,
) -> Vec<char> {
    let mut out = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let from = index + skip;
        if starts(text[index]) && from < text.len() && !text[index + 1..from].contains(&'\n') {
            let length = text[from..].iter().take_while(|c| run(**c)).count();
            if length >= 2 {
                out.extend(by.chars());
                index = from + length;
                continue;
            }
        }
        out.push(text[index]);
        index += 1;
    }
    out
}

/// Runs of one character to one, as the stock `(.)(\1{1,})` to `$1`.
fn collapse(text: &[char]) -> Vec<char> {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    for c in text {
        if out.last() != Some(c) || *c == '\n' {
            out.push(*c);
        }
    }
    out
}

/// One element of a word in the lists: a letter, `.` for any, `[sf]` for either, or `\W` for
/// anything but a letter, digit or _.
enum Token {
    Char(char),
    Any,
    Either(Vec<char>),
    NotWord,
}

fn tokens(word: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        tokens.push(match c {
            '.' => Token::Any,
            '\\' => {
                chars.next();
                Token::NotWord
            }
            '[' => Token::Either(chars.by_ref().take_while(|c| *c != ']').collect()),
            c => Token::Char(c),
        });
    }
    tokens
}

fn matches_at(tokens: &[Token], text: &[char]) -> bool {
    tokens.len() <= text.len()
        && tokens.iter().zip(text).all(|(token, c)| match token {
            Token::Char(wanted) => c == wanted,
            Token::Any => *c != '\n',
            Token::Either(set) => set.contains(c),
            Token::NotWord => !(c.is_ascii_alphanumeric() || *c == '_'),
        })
}

/// Whether any of the list's words is somewhere in the folded text.
fn matches_any(list: &str, text: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    list.split('|').any(|word| {
        let tokens = tokens(word);
        (0..text.len()).any(|start| matches_at(&tokens, &text[start..]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: &str, message: &str) -> ChatEvent {
        ChatEvent {
            room: uuid::Uuid::nil(),
            message_id: 1,
            kind: kind.to_owned(),
            sender: "bob".to_owned(),
            message: message.to_owned(),
            time: None,
            turn: None,
            colour: None,
            sound: None,
        }
    }

    #[test]
    fn the_stock_filter_folds_and_matches() {
        assert_eq!(fold("Hello!"), "h31o");
        assert_eq!(fold("What the f*ck"), "whatth3fck");
        assert_eq!(fold("a55"), "axyx");
        assert_eq!(fold("butt"), "buxyx");
        assert!(contains_swearing("what the fuck", Level::Mark));
        assert!(
            contains_swearing("SH1TTTT", Level::Mark),
            "case, digits and repeats"
        );
        assert!(!contains_swearing("what the fuck", Level::Off));
        assert!(!contains_swearing("Good luck, have fun!", Level::Hide));
        assert!(!contains_swearing("Nice play, well done", Level::Hide));
        // The strict list's words at the line's ends: "po" alone, not inside a word.
        assert!(!contains_swearing("po", Level::Mark));
        assert!(contains_swearing("po", Level::Hide));
        assert!(!contains_swearing("Hello!", Level::Hide));
    }

    #[test]
    fn lines_show_by_level_and_kind() {
        let swearing = line("TALK", "shit happens");
        assert_eq!(screen_at(&swearing, Level::Off), Shown::Plain);
        assert_eq!(screen_at(&swearing, Level::Mark), Shown::Marked);
        assert_eq!(screen_at(&swearing, Level::Hide), Shown::Hidden);
        assert_eq!(
            screen_at(&line("WHISPER_FROM", "shit"), Level::Mark),
            Shown::Marked,
            "whispers too"
        );
        for kind in ["GAME", "USER_INFO", "STATUS"] {
            assert_eq!(
                screen_at(&line(kind, "shit"), Level::Hide),
                Shown::Plain,
                "{kind}"
            );
        }
        assert_eq!(
            screen_at(
                &line("TALK", "casts <font bgcolor=orange>Shitty Card</font> now"),
                Level::Mark
            ),
            Shown::Plain,
            "card names aren't tested"
        );
        assert_eq!(command("profanity 2"), Some(Level::Hide));
        assert_eq!(command("Profanity 0 please"), Some(Level::Off));
        assert_eq!(command("profanity"), None);
    }
}
