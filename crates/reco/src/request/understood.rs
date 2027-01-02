//! What a request was understood to mean, said back under the result.

use serde::Serialize;

use super::intent::{Era, Intent};
use super::live::Pref;
use crate::music_style;
use crate::text::fold;

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Understood {
    pub styles: Vec<String>,
    pub excluded: Vec<String>,
    pub live: Option<Pref>,
    pub christian: bool,
    pub secular: bool,
    pub language: Option<String>,
    pub years: Option<(i32, i32)>,
    pub era: Option<Era>,
    pub best: bool,
    pub count: Option<usize>,
    pub like_artist: Option<String>,
}

impl Understood {
    /// `None` when the request says nothing beyond its own words. `prompt` as it was typed; `count`
    /// is how many songs it will really give.
    pub fn of(
        intent: &Intent,
        live: Option<Pref>,
        prompt: &str,
        count: Option<usize>,
    ) -> Option<Self> {
        let names = |styles: &crate::music_style::Styles| {
            styles.iter().map(|s| music_style::display_name(s)).collect::<Vec<_>>()
        };
        let terms = intent.excluded_terms.iter().map(|t| as_written(t, prompt));
        let years = intent.era_range.map(|r| (r.from, r.to)).or(intent.year.map(|y| (y, y)));
        let out = Self {
            styles: names(&intent.styles),
            excluded: names(&intent.excluded_styles).into_iter().chain(terms).collect(),
            live,
            christian: intent.christian,
            secular: intent.secular,
            language: intent.language.map(String::from),
            years,
            era: intent.era,
            best: intent.best,
            count,
            like_artist: intent.like_artist.clone(),
        };
        (out != Self::default()).then_some(out)
    }
}

/// A folded term with the capitals and accents the user gave it.
fn as_written(folded: &str, prompt: &str) -> String {
    let words: Vec<&str> = prompt.split_whitespace().collect();
    let n = folded.split(' ').count();
    let found = words.windows(n).map(|w| w.join(" ")).find(|w| fold(w) == folded);
    match found {
        Some(text) => text.trim_matches([',', '.', ';']).to_string(),
        None => folded.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::intent;

    #[test]
    fn says_back_what_was_asked() {
        let prompt = "rock en español de los 80 sin Maná";
        let u = Understood::of(&intent::parse(prompt, 2026), None, prompt, None).unwrap();
        assert_eq!(u.styles, ["Rock"]);
        assert_eq!(u.language.as_deref(), Some("es"));
        assert_eq!(u.years, Some((1980, 1989)));
        assert_eq!(u.excluded, ["Maná"]);
        assert_eq!(Understood::of(&intent::parse("queen", 2026), None, "queen", None), None);
    }
}
