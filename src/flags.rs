//! The stock client's user flags (`CountryComboBox`): countries by ISO code, a few regions,
//! and identity flags. XMage sends each player's choice as `flagName`, and the stock client
//! shows its picture from `/flags/<code>.png`. This client shows the same pictures, copied from
//! the stock client (XMage, MIT licence) to `data/flags` and built in, with the full name on
//! hover; a code without a picture shows as text.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Every flag the stock client offers, as its name and code, in the stock order.
pub const FLAGS: [(&str, &str); 262] = [
    ("Afghanistan", "af"),
    ("Åland Islands", "ax"),
    ("Albania", "al"),
    ("Algeria", "dz"),
    ("American Samoa", "as"),
    ("Andorra", "ad"),
    ("Angola", "ao"),
    ("Anguilla", "ai"),
    ("Antarctica", "aq"),
    ("Antigua and Barbuda", "ag"),
    ("Argentina", "ar"),
    ("Armenia", "am"),
    ("Aruba", "aw"),
    ("Australia", "au"),
    ("Austria", "at"),
    ("Azerbaijan", "az"),
    ("Bahamas", "bs"),
    ("Bahrain", "bh"),
    ("Bangladesh", "bd"),
    ("Barbados", "bb"),
    ("Basque", "bq"),
    ("Belarus", "by"),
    ("Belgium", "be"),
    ("Belize", "bz"),
    ("Benin", "bj"),
    ("Bermuda", "bm"),
    ("Bhutan", "bt"),
    ("Bolivia, Plurinational State of", "bo"),
    ("Bosnia and Herzegovina", "ba"),
    ("Botswana", "bw"),
    ("Bouvet Island", "bv"),
    ("Brazil", "br"),
    ("British Indian Ocean Territory", "io"),
    ("Brunei Darussalam", "bn"),
    ("Bulgaria", "bg"),
    ("Burkina Faso", "bf"),
    ("Burundi", "bi"),
    ("Cabo Verde", "cv"),
    ("Cambodia", "kh"),
    ("Cameroon", "cm"),
    ("Canada", "ca"),
    ("Catalonia", "catalonia"),
    ("Cayman Islands", "ky"),
    ("Central African Republic", "cf"),
    ("Chad", "td"),
    ("Chile", "cl"),
    ("China", "cn"),
    ("Christmas Island", "cx"),
    ("Cocos (Keeling) Islands", "cc"),
    ("Colombia", "co"),
    ("Comoros", "km"),
    ("Congo", "cg"),
    ("Congo, the Democratic Republic of the", "cd"),
    ("Cook Islands", "ck"),
    ("Costa Rica", "cr"),
    ("Côte d'Ivoire", "ci"),
    ("Croatia", "hr"),
    ("Cuba", "cu"),
    ("Cyprus", "cy"),
    ("Czechia", "cz"),
    ("Denmark", "dk"),
    ("Djibouti", "dj"),
    ("Dominica", "dm"),
    ("Dominican Republic", "do"),
    ("Ecuador", "ec"),
    ("Egypt", "eg"),
    ("El Salvador", "sv"),
    ("England", "england"),
    ("Equatorial Guinea", "gq"),
    ("Eritrea", "er"),
    ("Estonia", "ee"),
    ("Ethiopia", "et"),
    ("European Union", "europeanunion"),
    ("Falkland Islands (Malvinas)", "fk"),
    ("Faroe Islands", "fo"),
    ("Fiji", "fj"),
    ("Finland", "fi"),
    ("France", "fr"),
    ("French Guiana", "gf"),
    ("French Polynesia", "pf"),
    ("French Southern Territories", "tf"),
    ("Gabon", "ga"),
    ("Gambia", "gm"),
    ("Georgia", "ge"),
    ("Germany", "de"),
    ("Ghana", "gh"),
    ("Gibraltar", "gi"),
    ("Greece", "gr"),
    ("Greenland", "gl"),
    ("Grenada", "gd"),
    ("Guadeloupe", "gp"),
    ("Guam", "gu"),
    ("Guatemala", "gt"),
    ("Guinea", "gn"),
    ("Guinea-Bissau", "gw"),
    ("Guyana", "gy"),
    ("Haiti", "ht"),
    ("Heard Island and McDonald Islands", "hm"),
    ("Holy See", "va"),
    ("Honduras", "hn"),
    ("Hong Kong", "hk"),
    ("Hungary", "hu"),
    ("Iceland", "is"),
    ("India", "in"),
    ("Indonesia", "id"),
    ("Iran, Islamic Republic of", "ir"),
    ("Iraq", "iq"),
    ("Ireland", "ie"),
    ("Israel", "il"),
    ("Italy", "it"),
    ("Jamaica", "jm"),
    ("Japan", "jp"),
    ("Jordan", "jo"),
    ("Kazakhstan", "kz"),
    ("Kenya", "ke"),
    ("Kiribati", "ki"),
    ("Korea, Democratic People's Republic of", "kp"),
    ("Korea, Republic of", "kr"),
    ("Kuwait", "kw"),
    ("Kyrgyzstan", "kg"),
    ("Lao People's Democratic Republic", "la"),
    ("Latvia", "lv"),
    ("Lebanon", "lb"),
    ("Lesotho", "ls"),
    ("Liberia", "lr"),
    ("Libya", "ly"),
    ("Liechtenstein", "li"),
    ("Lithuania", "lt"),
    ("Luxembourg", "lu"),
    ("Macao", "mo"),
    ("Macedonia, the former Yugoslav Republic of", "mk"),
    ("Madagascar", "mg"),
    ("Malawi", "mw"),
    ("Malaysia", "my"),
    ("Maldives", "mv"),
    ("Mali", "ml"),
    ("Malta", "mt"),
    ("Marshall Islands", "mh"),
    ("Martinique", "mq"),
    ("Mauritania", "mr"),
    ("Mauritius", "mu"),
    ("Mayotte", "yt"),
    ("Mexico", "mx"),
    ("Micronesia, Federated States of", "fm"),
    ("Moldova, Republic of", "md"),
    ("Monaco", "mc"),
    ("Mongolia", "mn"),
    ("Montenegro", "me"),
    ("Montserrat", "ms"),
    ("Morocco", "ma"),
    ("Mozambique", "mz"),
    ("Myanmar", "mm"),
    ("Namibia", "na"),
    ("Nauru", "nr"),
    ("Nepal", "np"),
    ("Netherlands", "nl"),
    ("New Caledonia", "nc"),
    ("New Zealand", "nz"),
    ("Nicaragua", "ni"),
    ("Niger", "ne"),
    ("Nigeria", "ng"),
    ("Niue", "nu"),
    ("Norfolk Island", "nf"),
    ("Northern Mariana Islands", "mp"),
    ("Norway", "no"),
    ("Oman", "om"),
    ("Pakistan", "pk"),
    ("Palau", "pw"),
    ("Palestine, State of", "ps"),
    ("Panama", "pa"),
    ("Papua New Guinea", "pg"),
    ("Paraguay", "py"),
    ("Peru", "pe"),
    ("Philippines", "ph"),
    ("Pitcairn", "pn"),
    ("Poland", "pl"),
    ("Portugal", "pt"),
    ("Puerto Rico", "pr"),
    ("Qatar", "qa"),
    ("Reunion", "re"),
    ("Romania", "ro"),
    ("Russian Federation", "ru"),
    ("Rwanda", "rw"),
    ("Saint Helena, Ascension and Tristan da Cunha", "sh"),
    ("Saint Kitts and Nevis", "kn"),
    ("Saint Lucia", "lc"),
    ("Saint Pierre and Miquelon", "pm"),
    ("Saint Vincent and the Grenadines", "vc"),
    ("Samoa", "ws"),
    ("San Marino", "sm"),
    ("Sao Tome and Principe", "st"),
    ("Saudi Arabia", "sa"),
    ("Scotland", "scotland"),
    ("Senegal", "sn"),
    ("Serbia", "rs"),
    ("Seychelles", "sc"),
    ("Sierra Leone", "sl"),
    ("Singapore", "sg"),
    ("Slovakia", "sk"),
    ("Slovenia", "si"),
    ("Solomon Islands", "sb"),
    ("Somalia", "so"),
    ("South Africa", "za"),
    ("South Georgia and the South Sandwich Islands", "gs"),
    ("Spain", "es"),
    ("Sri Lanka", "lk"),
    ("Sudan", "sd"),
    ("Suriname", "sr"),
    ("Svalbard and Jan Mayen", "sj"),
    ("Swaziland", "sz"),
    ("Sweden", "se"),
    ("Switzerland", "ch"),
    ("Syrian Arab Republic", "sy"),
    ("Taiwan", "tw"),
    ("Tajikistan", "tj"),
    ("Tanzania, United Republic of", "tz"),
    ("Thailand", "th"),
    ("Timor-Leste", "tl"),
    ("Togo", "tg"),
    ("Tokelau", "tk"),
    ("Tonga", "to"),
    ("Trinidad and Tobago", "tt"),
    ("Tunisia", "tn"),
    ("Turkey", "tr"),
    ("Turkmenistan", "tm"),
    ("Turks and Caicos Islands", "tc"),
    ("Tuvalu", "tv"),
    ("Uganda", "ug"),
    ("Ukraine", "ua"),
    ("United Arab Emirates", "ae"),
    ("United Kingdom of Great Britain and Northern Ireland", "gb"),
    ("United States Minor Outlying Islands", "um"),
    ("United States of America", "us"),
    ("Uruguay", "uy"),
    ("Uzbekistan", "uz"),
    ("Vanuatu", "vu"),
    ("Venezuela, Bolivarian Republic of", "ve"),
    ("Viet Nam", "vn"),
    ("Virgin Islands, British", "vg"),
    ("Virgin Islands, U.S.", "vi"),
    ("Wales", "wales"),
    ("Wallis and Futuna", "wf"),
    ("World", "world"),
    ("Western Sahara", "eh"),
    ("Yemen", "ye"),
    ("Zambia", "zm"),
    ("Zimbabwe", "zw"),
    ("Agender", "agender"),
    ("Aromantic", "aro"),
    ("Asexual", "asexual"),
    ("Bisexual", "bisexual"),
    ("Catgender", "catgender"),
    ("Demisexual", "demi"),
    ("Gay", "gay"),
    ("Genderfluid", "genderfluid"),
    ("Genderqueer", "genderqueer"),
    ("Intersex", "intersex"),
    ("Lesbian", "lesbian"),
    ("LGBT", "lgbt"),
    ("Nonbinary", "nb"),
    ("Pansexual", "pan"),
    ("Transgender", "trans"),
];

/// The flag that stands for no country, the stock default.
pub const WORLD: &str = "world";

/// A flag chosen from [`FLAGS`], kept as its code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Flag(&'static str);

impl Default for Flag {
    fn default() -> Self {
        Self(WORLD)
    }
}

impl Flag {
    /// The flag with this code, as XMage sends it with or without ".png".
    pub fn from_code(code: &str) -> Option<Self> {
        let code = code.trim().trim_end_matches(".png");
        FLAGS
            .iter()
            .find(|(_, known)| known.eq_ignore_ascii_case(code))
            .map(|(_, known)| Self(known))
    }

    pub fn code(self) -> &'static str {
        self.0
    }

    pub fn name(self) -> &'static str {
        FLAGS
            .iter()
            .find(|(_, code)| *code == self.0)
            .map_or("World", |(name, _)| name)
    }
}

impl Serialize for Flag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Ok(Self::from_code(&code).unwrap_or_default())
    }
}

/// What a player's flag shows: the two-letter code in capitals, or the name of a region or
/// identity flag, and the full name; nothing for the world flag or an unknown code.
pub fn badge(code: &str) -> Option<(String, &'static str)> {
    let flag = Flag::from_code(code)?;
    if flag.code() == WORLD {
        return None;
    }
    let label = if flag.code().len() == 2 {
        flag.code().to_ascii_uppercase()
    } else {
        flag.name().to_owned()
    };
    Some((label, flag.name()))
}

/// The stock flag pictures by code, built in from `data/flags` (see `build.rs`).
const PICTURES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/flag_pngs.rs"));

/// The stock picture of a flag, a 16 × 11 PNG.
pub fn picture(code: &str) -> Option<&'static [u8]> {
    let code = code.trim().trim_end_matches(".png");
    PICTURES
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(code))
        .map(|(_, bytes)| *bytes)
}

/// The flag's picture as a texture, decoded once and kept for the session.
fn texture(context: &eframe::egui::Context, code: &str) -> Option<eframe::egui::TextureHandle> {
    use eframe::egui;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    type Textures = Arc<Mutex<HashMap<String, Option<egui::TextureHandle>>>>;
    let code = code.trim().trim_end_matches(".png").to_ascii_lowercase();
    let textures: Textures = context.data_mut(|data| {
        data.get_temp_mut_or_default::<Textures>(egui::Id::new("flag-pictures"))
            .clone()
    });
    let mut textures = textures.lock().ok()?;
    textures
        .entry(code.clone())
        .or_insert_with(|| {
            let image =
                image::load_from_memory_with_format(picture(&code)?, image::ImageFormat::Png)
                    .ok()?
                    .to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            Some(context.load_texture(
                format!("flag {code}"),
                egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                egui::TextureOptions::LINEAR,
            ))
        })
        .clone()
}

/// A flag's picture at the stock size, 16 × 11, with the full name on hover; none when there
/// is no picture.
pub fn picture_ui(ui: &mut eframe::egui::Ui, code: &str) -> Option<eframe::egui::Response> {
    use eframe::egui;
    let flag = Flag::from_code(code)?;
    let texture = texture(ui.ctx(), flag.code())?;
    Some(
        ui.add(egui::Image::new((texture.id(), egui::vec2(16.0, 11.0))))
            .on_hover_text(flag.name()),
    )
}

/// A player's flag beside their name: its stock picture with the full name on hover, or, for a
/// code without one, a small pill with the code.
pub fn show(ui: &mut eframe::egui::Ui, code: &str) {
    use eframe::egui;
    if picture_ui(ui, code).is_some() {
        return;
    }
    let Some((label, name)) = badge(code) else {
        return;
    };
    let palette = crate::theme::palette();
    egui::Frame::new()
        .fill(palette.raised)
        .stroke(egui::Stroke::new(1.0_f32, palette.border))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(label).small().color(palette.muted));
        })
        .response
        .on_hover_text(name);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_read_stock_codes_and_save_as_codes() {
        assert_eq!(Flag::from_code("se.png").map(Flag::code), Some("se"));
        assert_eq!(Flag::from_code("SE").map(Flag::name), Some("Sweden"));
        assert_eq!(Flag::from_code("atlantis"), None);
        assert_eq!(badge("se"), Some(("SE".to_owned(), "Sweden")));
        assert_eq!(badge("england"), Some(("England".to_owned(), "England")));
        assert_eq!(badge("world.png"), None, "no badge without a country");
        for (name, code) in FLAGS {
            assert!(
                picture(code).is_some(),
                "{name} ({code}) has its stock picture"
            );
        }
        assert!(picture("SE.png").is_some_and(|bytes| bytes.starts_with(b"\x89PNG")));
        let saved = serde_json::to_string(&Flag::from_code("de").unwrap()).unwrap();
        assert_eq!(saved, "\"de\"");
        assert_eq!(
            serde_json::from_str::<Flag>("\"nowhere\"").unwrap(),
            Flag::default()
        );
    }
}
