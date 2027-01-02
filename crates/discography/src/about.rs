//! Who the artist is, when YouTube Music doesn't say (`ArtistBioFallback`): Wikipedia in the app's
//! language, Apple Music's biography in it, English Wikipedia, Spotify's, and then Apple's in
//! whatever language it has. A page of Wikipedia is taken only when it is this artist's.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use innertube::ArtistPage;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

use crate::itunes::parse;
use crate::release::{rows, text};
use crate::titles::fold;
use crate::web::{Request, Web};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Wikipedia,
    Apple,
    Spotify,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bio {
    pub text: String,
    pub source: Source,
    /// The one it is written in, when the source says.
    pub language: Option<String>,
}

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).expect("a constant"));
    };
}

// All on `plain` text: lowercase, without accents.
re!(
    MUSIC,
    concat!(
        r"\b(?:singer|songwriter|band|musician|rapper|composer|duo|trio|dj|vocalist|guitarist|",
        r"pianist|orchestra|choir|music group|musical group|record producer|worship|gospel|",
        r"cantante|cantautor|cantautora|banda|grupo musical|agrupacion musical|musico|",
        r"musica cristiana|rapero|rapera|compositor|compositora|orquesta|coro|dueto|interprete|",
        r"alabanza|adoracion|cantor|cantora|grupo|chanteur|chanteuse|groupe|musicien|musicienne|",
        r"sanger|sangerin|musiker|cantautrice|musicista|gruppo)\b"
    )
);
re!(
    GENRE,
    concat!(
        r"\b(?:genero musical|genero de musica|music genre|genre of music|genre musical|",
        r"estilo musical|subgenero|musikgenre|genere musicale)\b"
    )
);
re!(
    REFERS_TO,
    r"\b(?:may|can|might) (?:also )?refer to\b|\bpuede(?:n)? (?:referirse|hacer referencia) a\b"
);
re!(DISAMBIGUATION, "desambiguacion|disambiguation");
re!(QUALIFIER, r"\s*\([^)]*\)\s*$");
re!(BRACKETS, r"[(\[][^)\]]*[)\]]");
re!(TAGS, r"<[^>]+>");
re!(BLANKS, r"[ \t\x{A0}]+");
re!(GAPS, r"\n{3,}");
re!(
    GROUP_INTRO,
    concat!(
        r"\b(?:es|era|fue|son|eran|is|was|are|were) (?:un|una|a|an) (?:[^\s.;]+ ){0,3}?",
        r"(?:grupo|banda|duo|dueto|trio|cuarteto|ministerio|coro|orquesta|colectivo|band|group|",
        r"quartet|ministry|choir|orchestra|collective|ensemble)\b"
    )
);

/// The phrase that gives a subject's other name, and up to three other names before the wanted one.
const ALIAS: &str = concat!(
    r"\b(?:known (?:professionally |mononymously |simply )?(?:as|by)",
    r"(?: (?:his|her|their) (?:stage |professional )?names?)?|",
    r"better known (?:as|by)(?: (?:his|her|their) (?:stage )?names?)?|stage names?|also called|",
    r"nicknamed|pseudonyms?|",
    r"(?:mas |mejor )?conocid[oa]s? (?:artisticamente |profesionalmente )?(?:como|por)",
    r"(?: (?:su|el) (?:nombre artistico|seudonimo|apodo))?|",
    r"nombre artistico(?: de)?|apodad[oa]|seudonimo(?: de)?)",
    r#"[\s:"'“”«»‘’*_]+"#,
    r#"(?:[^\s,.;:()]+(?: [^\s,.;:()]+){0,2}["'“”«»‘’*_]*"#,
    r#"(?:, and |, y |, | and | y | or | o )[\s"'“”«»‘’*_]*){0,3}"#,
);

const GROUP_NAMES: [&str; 13] = [
    "los",
    "las",
    "the",
    "band",
    "banda",
    "grupo",
    "ministerio",
    "coro",
    "worship",
    "church",
    "iglesia",
    "y",
    "and",
];

/// Titles so many songs share that naming one tells nobody apart.
const GENERIC: [&str; 73] = [
    "live",
    "en vivo",
    "ao vivo",
    "intro",
    "outro",
    "interlude",
    "interludio",
    "remix",
    "remixes",
    "acoustic",
    "acustico",
    "deluxe",
    "deluxe edition",
    "instrumental",
    "version",
    "radio edit",
    "remastered",
    "medley",
    "demo",
    "reprise",
    "bonus track",
    "single",
    "greatest hits",
    "grandes exitos",
    "exitos",
    "hits",
    "the best",
    "lo mejor",
    "amor",
    "love",
    "jesus",
    "jesucristo",
    "cristo",
    "christ",
    "dios",
    "god",
    "senor",
    "lord",
    "gloria",
    "glory",
    "aleluya",
    "hallelujah",
    "hosanna",
    "santo",
    "holy",
    "gracia",
    "grace",
    "gracias",
    "worship",
    "adoracion",
    "alabanza",
    "praise",
    "faith",
    "esperanza",
    "hope",
    "vida",
    "life",
    "libre",
    "free",
    "emmanuel",
    "yahweh",
    "espiritu santo",
    "holy spirit",
    "navidad",
    "christmas",
    "padre",
    "father",
    "rey de reyes",
    "king of kings",
    "mi vida",
    "my life",
    "te amo",
    "i love you",
];

fn plain(s: &str) -> String {
    s.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)).collect()
}

/// `text` has `word` as whole words.
fn names(text: &str, word: &str) -> bool {
    !word.is_empty()
        && text.match_indices(word).any(|(at, w)| {
            let edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
            edge(text[..at].chars().next_back()) && edge(text[at + w.len()..].chars().next())
        })
}

fn is_readable(bio: &str, artist: &str) -> bool {
    bio.chars().any(char::is_alphabetic) && fold(bio) != fold(artist)
}

/// "es-419" and "es" are one language.
pub fn same_language(a: &str, b: &str) -> bool {
    base(a) == base(b)
}

fn base(tag: &str) -> String {
    let tag = tag.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    let ok = (2..=3).contains(&tag.len()) && tag.bytes().all(|b| b.is_ascii_lowercase());
    if ok {
        tag
    } else {
        "en".to_owned()
    }
}

/// What the page names besides the artist: its songs, its records and who is credited on them. A
/// page of Wikipedia under a title that isn't just the artist's name has to name some of it.
fn evidence(page: &ArtistPage) -> Vec<String> {
    let own = plain(page.name.as_deref().unwrap_or_default().trim());
    let songs = page.top_songs.iter().flat_map(|s| {
        std::iter::once(s.title.as_str()).chain(s.artist_runs.iter().map(|r| r.text.as_str()))
    });
    let cards = page.sections.iter().flat_map(|s| &s.items);
    let cards = cards.filter(|i| matches!(i.kind, "album" | "song")).flat_map(|i| {
        std::iter::once(i.title.as_str()).chain(i.artist_runs.iter().map(|r| r.text.as_str()))
    });
    let mut seen = HashSet::new();
    songs
        .chain(cards)
        .map(|t| plain(&BRACKETS.replace_all(t, " ")))
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| t.chars().count() >= 4 && *t != own && !GENERIC.contains(&t.as_str()))
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

/// Two of the names and titles, or one distinctive enough alone.
fn corroborates(text: &str, evidence: &[String]) -> bool {
    let text = plain(text);
    let named: Vec<&String> = evidence.iter().filter(|e| names(&text, e)).collect();
    let distinctive = |e: &String| {
        e.split(' ').count() >= 2 && e.chars().filter(|c| c.is_alphabetic()).count() >= 8
    };
    named.len() >= 2 || named.into_iter().any(distinctive)
}

// --- Wikipedia -----------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Article {
    disambiguation: bool,
    title: String,
    description: String,
    extract: String,
    /// Its Wikidata item: the same for one artist in every edition.
    item: Option<String>,
}

impl Article {
    /// The answer of the REST summary.
    fn summary(body: &str) -> Option<Self> {
        let v = parse(body)?;
        Some(Self {
            disambiguation: text(&v, "/type").as_deref() == Some("disambiguation"),
            title: text(&v, "/title").unwrap_or_default(),
            description: text(&v, "/description").unwrap_or_default(),
            extract: text(&v, "/extract").unwrap_or_default(),
            item: text(&v, "/wikibase_item"),
        })
    }

    /// The pages of a `query` answer for `titles`, in that order.
    fn query(body: &str, titles: &[String]) -> Vec<Self> {
        let Some(v) = parse(body) else { return Vec::new() };
        let moves = |key: &str| -> HashMap<String, String> {
            rows(&v, &format!("/query/{key}"))
                .iter()
                .filter_map(|m| Some((text(m, "/from")?, text(m, "/to")?)))
                .collect()
        };
        let (normalized, redirects) = (moves("normalized"), moves("redirects"));
        let pages: HashMap<String, Self> = rows(&v, "/query/pages")
            .iter()
            .filter(|p| p.get("missing").is_none() && p.get("invalid").is_none())
            .filter_map(|p| {
                let title = text(p, "/title")?;
                let page = Self {
                    disambiguation: p.pointer("/pageprops/disambiguation").is_some(),
                    title: title.clone(),
                    description: text(p, "/description").unwrap_or_default(),
                    extract: text(p, "/extract").unwrap_or_default(),
                    item: text(p, "/pageprops/wikibase_item"),
                };
                Some((title, page))
            })
            .collect();
        titles
            .iter()
            .filter_map(|t| {
                let t = normalized.get(t).unwrap_or(t);
                pages.get(redirects.get(t).unwrap_or(t)).cloned()
            })
            .collect()
    }

    /// Its text when it is about a musician or a group, whoever they are.
    fn of_a_musician(&self, artist: &str) -> Option<&str> {
        let (extract, description) = (plain(&self.extract), plain(&self.description));
        let lists = self.disambiguation
            || REFERS_TO.is_match(&extract)
            || DISAMBIGUATION.is_match(&description);
        (!lists
            && is_readable(&self.extract, artist)
            && !GENRE.is_match(&description)
            && (MUSIC.is_match(&description) || MUSIC.is_match(&extract)))
        .then_some(self.extract.as_str())
    }

    /// Titled with the artist's name, or giving it as its subject's other one: "2Pac" redirects to
    /// "Tupac Shakur". "Josh Morales" redirects to his band, whose page isn't his.
    fn is_about(&self, artist: &str) -> bool {
        let title = self.title.replace('_', " ");
        let title = QUALIFIER.replace(&title, "");
        if title.trim().is_empty() || fold(&title) == fold(artist) {
            return true;
        }
        let extract = plain(&self.extract);
        let alias = format!(r"{ALIAS}{}(?:[^\p{{L}}\p{{N}}]|$)", regex::escape(&plain(artist)));
        Regex::new(&alias).is_ok_and(|r| r.is_match(&extract))
            && !(looks_like_a_person(artist) && GROUP_INTRO.is_match(&extract))
    }
}

/// Two or three capitalised words, none of a group's.
fn looks_like_a_person(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    (2..=3).contains(&words.len())
        && words.iter().all(|w| {
            w.chars().next().is_some_and(char::is_uppercase)
                && w.chars().all(|c| c.is_alphabetic() || matches!(c, '.' | '\'' | '-'))
                && !GROUP_NAMES.contains(&plain(w).as_str())
        })
}

/// The titles an edition gives a musician whose plain name is taken.
fn qualified(artist: &str, edition: &str) -> Vec<String> {
    let kinds: &[&str] = match edition {
        _ if artist.contains('(') => &[],
        "en" => &["singer", "rapper", "musician", "band", "group"],
        "es" => &["cantante", "rapero", "músico", "banda", "grupo", "grupo musical"],
        _ => &[],
    };
    kinds.iter().map(|k| format!("{artist} ({k})")).collect()
}

/// Wikipedia did not answer; its other pages aren't asked for either.
struct Silent;

struct Wikipedia<'a, W> {
    web: &'a W,
    artist: &'a str,
    evidence: Vec<String>,
    /// Texts of the artist by name alone, by Wikidata item: shown when another edition's page of the
    /// same item turns out to name what the artist's page does.
    held: HashMap<String, (String, String)>,
}

impl<W: Web> Wikipedia<'_, W> {
    async fn get(&self, url: String) -> Result<Option<String>, Silent> {
        // Wikipedia asks its readers to say what they are, and turns away what poses as a browser.
        let headers = vec![("User-Agent", "DesktopMusicPlayer/1.0".to_owned())];
        match self.web.send(Request { headers, ..Request::get(url) }).await {
            Some(a) if a.status != 429 && a.status < 500 => Ok(a.ok()),
            _ => Err(Silent),
        }
    }

    async fn article(&self, base: &str, title: &str) -> Result<Option<Article>, Silent> {
        let title = title.replace(' ', "_");
        let url = format!("{base}/api/rest_v1/page/summary/{}", urlencoding::encode(&title));
        Ok(self.get(url).await?.as_deref().and_then(Article::summary))
    }

    /// `page` when what it names proves it is this artist's.
    fn proven(&mut self, page: &Article, edition: &str) -> Option<Bio> {
        let text = page.of_a_musician(self.artist).filter(|_| page.is_about(self.artist))?;
        if corroborates(&format!("{} {text}", page.description), &self.evidence) {
            let held = page.item.as_ref().and_then(|i| self.held.get(i)).cloned();
            let (text, edition) = held.unwrap_or_else(|| (text.to_owned(), edition.to_owned()));
            return Some(Bio { text, source: Source::Wikipedia, language: Some(edition) });
        }
        if let Some(item) = &page.item {
            let mine = || (text.to_owned(), edition.to_owned());
            self.held.entry(item.clone()).or_insert_with(mine);
        }
        None
    }

    /// The plain title, then the ones the edition gives musicians, then its search.
    async fn look(&mut self, edition: &str) -> Result<Option<Bio>, Silent> {
        let base = format!("https://{edition}.wikipedia.org");
        if let Some(page) = self.article(&base, self.artist).await? {
            if let Some(text) =
                page.of_a_musician(self.artist).filter(|_| page.is_about(self.artist))
            {
                let language = Some(edition.to_owned());
                return Ok(Some(Bio {
                    text: text.to_owned(),
                    source: Source::Wikipedia,
                    language,
                }));
            }
        }
        if self.evidence.is_empty() {
            return Ok(None);
        }
        let titles = qualified(self.artist, edition);
        if !titles.is_empty() {
            let url = format!(
                "{base}/w/api.php?action=query&format=json&formatversion=2&redirects=1\
                 &prop=extracts%7Cdescription%7Cpageprops\
                 &ppprop=disambiguation%7Cwikibase_item&exintro=1&explaintext=1&exlimit=max&titles={}",
                urlencoding::encode(&titles.join("|"))
            );
            let body = self.get(url).await?.unwrap_or_default();
            for page in Article::query(&body, &titles) {
                if let Some(bio) = self.proven(&page, edition) {
                    return Ok(Some(bio));
                }
            }
        }
        let query = urlencoding::encode(self.artist);
        let url = format!("{base}/w/rest.php/v1/search/page?q={query}&limit=5");
        let found = self.get(url).await?.as_deref().and_then(parse).unwrap_or(Value::Null);
        let hit = rows(&found, "/pages").iter().find_map(|p| {
            let title = text(p, "/title")?;
            let about = text(p, "/description").or_else(|| text(p, "/excerpt"))?;
            let his = fold(&QUALIFIER.replace(&title, "")) == fold(self.artist);
            (his && MUSIC.is_match(&plain(&without_html(&about))))
                .then(|| text(p, "/key"))
                .flatten()
        });
        match hit.filter(|key| *key != self.artist.replace(' ', "_")) {
            Some(key) => {
                let page = self.article(&base, &key).await?;
                Ok(page.and_then(|p| self.proven(&p, edition)))
            }
            None => Ok(None),
        }
    }
}

pub(crate) fn without_html(s: &str) -> String {
    TAGS.replace_all(s, "")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// A store's biography as text: links keep their words, paragraphs stay.
fn paragraphs(html: &str) -> String {
    let text = without_html(
        &html
            .replace('\r', "")
            .replace('\u{2028}', "\n")
            .replace("<br>", "\n")
            .replace("<br/>", "\n"),
    );
    let lines: Vec<String> =
        text.lines().map(|l| BLANKS.replace_all(l, " ").trim().to_owned()).collect();
    GAPS.replace_all(&lines.join("\n"), "\n\n").trim().to_owned()
}

/// What Apple Music's page of the artist said.
#[derive(Clone, Debug, Default)]
pub struct AppleBio {
    /// The text and the language of the page.
    pub bio: Option<(String, String)>,
    /// Where it is, `None` when Apple has no page of theirs.
    pub url: Option<String>,
}

/// The biography of the artist of `page`, and whether everyone asked did answer. Nobody is asked
/// when YouTube Music has one of its own.
pub async fn find(
    web: &impl Web,
    page: &ArtistPage,
    language: &str,
    apple: &AppleBio,
    spotify: Option<&str>,
) -> (Option<Bio>, bool) {
    let artist = page.name.as_deref().unwrap_or_default().trim();
    let has_own = page.description.as_deref().is_some_and(|d| !d.trim().is_empty());
    if artist.is_empty() || has_own {
        return (None, true);
    }
    let language = base(language);
    let apples = apple.bio.as_ref().and_then(|(html, language)| {
        let text = paragraphs(html);
        is_readable(&text, artist).then(|| Bio {
            text,
            source: Source::Apple,
            language: Some(language.clone()),
        })
    });
    let mut wikipedia = Wikipedia { web, artist, evidence: evidence(page), held: HashMap::new() };
    let mut answered = true;
    match wikipedia.look(&language).await {
        Ok(None) => {}
        Ok(bio) => return (bio, true),
        Err(Silent) => answered = false,
    }
    let in_it = |b: &Bio| b.language.as_deref().is_some_and(|l| same_language(l, &language));
    if let Some(bio) = apples.clone().filter(in_it) {
        return (Some(bio), answered);
    }
    if answered && language != "en" {
        match wikipedia.look("en").await {
            Ok(None) => {}
            Ok(bio) => return (bio, true),
            Err(Silent) => answered = false,
        }
    }
    let spotifys = spotify.map(paragraphs).filter(|t| is_readable(t, artist));
    if let Some(text) = spotifys {
        return (Some(Bio { text, source: Source::Spotify, language: None }), answered);
    }
    if apples.is_some() || language == "en" {
        return (apples, answered);
    }
    // Some biographies are only on the English page.
    let Some(url) = &apple.url else { return (None, answered) };
    let Some(found) = crate::apple::bio_in(web, url, "en").await else { return (None, false) };
    let (html, language) = found.unwrap_or_default();
    let text = paragraphs(&html);
    let bio = is_readable(&text, artist).then_some(Bio {
        text,
        source: Source::Apple,
        language: Some(language),
    });
    (bio, answered)
}

// --- translating it --------------------------------------------------------------------------------

/// A text in the user's language, and the one it was in.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Translation {
    pub text: String,
    pub from: String,
}

const BATCH: usize = 4_000;

/// `text` in `language` by Google's translator. The outer `None`: it did not answer. The inner one:
/// the text already is in it.
pub async fn translate(
    web: &impl Web,
    text: &str,
    language: &str,
    from: Option<&str>,
) -> Option<Option<Translation>> {
    let to = base(language);
    if text.trim().is_empty() || from.is_some_and(|f| same_language(f, &to)) {
        return Some(None);
    }
    let mut detected = None;
    let mut out: Vec<String> = Vec::new();
    for batch in batches(text) {
        let (lines, language) = google(web, &batch, &to).await?;
        // Never a paragraph under another one's place.
        if lines.len() != batch.split('\n').count() {
            return None;
        }
        out.extend(lines);
        detected = detected.or(language);
    }
    let from = from.map(str::to_owned).or(detected).unwrap_or_default();
    let translated = out.join("\n");
    let bare = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
    let same = same_language(&from, &to) && !from.is_empty() || bare(&translated) == bare(text);
    Some(
        (!same && !translated.trim().is_empty())
            .then(|| Translation { text: translated, from: base(&from) }),
    )
}

/// The lines of `text` in requests of a size Google takes.
fn batches(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        match out.last_mut() {
            Some(last) if last.len() + line.len() < BATCH => {
                last.push('\n');
                last.push_str(line);
            }
            _ => out.push(line.to_owned()),
        }
    }
    out
}

/// Google's two keyless doors, one after the other.
async fn google(web: &impl Web, text: &str, to: &str) -> Option<(Vec<String>, Option<String>)> {
    let q = urlencoding::encode(text);
    let lines = |s: String| s.split('\n').map(|l| l.trim_end().to_owned()).collect();
    let url = format!(
        "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={to}&q={q}"
    );
    let answer = web.send(Request::get(url)).await.and_then(|a| a.ok());
    if let Some(v) = answer.as_deref().and_then(parse) {
        let whole = v.pointer("/0/0").or_else(|| v.pointer("/0")).and_then(Value::as_str);
        if let Some(whole) = whole {
            return Some((lines(whole.to_owned()), self::text(&v, "/0/1")));
        }
    }
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={to}&dt=t&q={q}"
    );
    let v = parse(&web.send(Request::get(url)).await?.ok()?)?;
    let whole: String =
        rows(&v, "/0").iter().filter_map(|s| s.pointer("/0").and_then(Value::as_str)).collect();
    (!whole.is_empty()).then(|| (lines(whole), self::text(&v, "/2")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::Answer;
    use innertube::models::metadata::ArtistRun;
    use innertube::SongItem;
    use std::sync::Mutex;

    /// Answers a request whose address has the first text with the second; 404 otherwise.
    struct Fake(Vec<(&'static str, String)>, Mutex<Vec<String>>);

    impl Fake {
        fn new(answers: Vec<(&'static str, Value)>) -> Self {
            Self(answers.into_iter().map(|(u, v)| (u, v.to_string())).collect(), Mutex::default())
        }
    }

    impl Web for Fake {
        async fn send(&self, r: Request) -> Option<Answer> {
            self.1.lock().unwrap().push(r.url.clone());
            let hit = self.0.iter().find(|(u, _)| r.url.contains(u));
            if hit.is_some_and(|(_, body)| body == "null") {
                return Some(Answer { status: 429, body: String::new() });
            }
            Some(hit.map_or(Answer { status: 404, body: String::new() }, |(_, body)| Answer {
                status: 200,
                body: body.clone(),
            }))
        }
    }

    fn page(name: &str, songs: &[&str], with: &str) -> ArtistPage {
        let song = |t: &&str| SongItem {
            title: (*t).to_owned(),
            artist_runs: vec![ArtistRun { text: with.to_owned(), id: None }],
            ..SongItem::default()
        };
        ArtistPage {
            name: Some(name.to_owned()),
            top_songs: songs.iter().map(song).collect(),
            ..ArtistPage::default()
        }
    }

    fn article(title: &str, description: &str, extract: &str, item: &str) -> Value {
        serde_json::json!({ "type": "standard", "title": title, "description": description,
            "extract": extract, "wikibase_item": item })
    }

    #[tokio::test]
    async fn the_page_in_the_apps_language_goes_first() {
        let web = Fake::new(vec![(
            "es.wikipedia.org/api/rest_v1/page/summary/Alex_Campos",
            article("Alex Campos", "cantautor colombiano", "Alex Campos es un cantautor.", "Q1"),
        )]);
        let apple = AppleBio { bio: Some(("Otra.".into(), "es-MX".into())), url: None };
        let (bio, answered) =
            find(&web, &page("Alex Campos", &[], ""), "es", &apple, Some("Another.")).await;
        let bio = bio.unwrap();
        assert!(answered);
        assert_eq!((bio.source, bio.language.as_deref()), (Source::Wikipedia, Some("es")));
    }

    #[tokio::test]
    async fn a_namesake_needs_the_pages_evidence() {
        let query = |title: &str, extract: &str| {
            serde_json::json!({ "query": { "pages": [{ "title": title, "extract": extract,
                "description": "rapero", "pageprops": { "wikibase_item": "Q2" } }] } })
        };
        let web = Fake::new(vec![
            ("es.wikipedia.org/w/api.php", query("Funky (rapero)", "Funky es un rapero.")),
            ("en.wikipedia.org/w/api.php", query("Funky (rapper)", "Funky sang Bye Bye Sorrow.")),
        ]);
        let none = AppleBio::default();
        let artist = page("Funky", &["Bye Bye Sorrow (Live)"], "Funky");
        // The English page names a song of theirs, which proves the Spanish one of the same person.
        let (bio, _) = find(&web, &artist, "es", &none, None).await;
        let bio = bio.unwrap();
        assert_eq!(
            (bio.text.as_str(), bio.language.as_deref()),
            ("Funky es un rapero.", Some("es"))
        );
        let stranger = page("Funky", &["Something Else"], "Funky");
        assert_eq!(find(&web, &stranger, "es", &none, None).await, (None, true));
    }

    #[tokio::test]
    async fn without_wikipedia_the_stores_are_read_and_it_is_asked_again() {
        let web = Fake::new(vec![("wikipedia.org", Value::Null)]);
        let artist = page("X Y", &["A Song"], "");
        let links = "By <a href=\"x\">X&amp;Y</a>.\n\n\n\nEnd";
        let (bio, answered) = find(&web, &artist, "es", &AppleBio::default(), Some(links)).await;
        assert!(!answered);
        assert_eq!(bio.unwrap().text, "By X&Y.\n\nEnd");
        assert_eq!(web.1.lock().unwrap().len(), 1, "silent once, not asked for another page");
    }

    #[test]
    fn a_page_under_another_title_is_the_artists_only_by_another_name() {
        let of = |title: &str, extract: &str| Article {
            title: title.into(),
            extract: extract.into(),
            ..Article::default()
        };
        let tupac =
            of("Tupac Shakur", "Tupac, also known by his stage names 2Pac and Makaveli, was");
        assert!(tupac.is_about("2Pac"));
        assert!(tupac.is_about("Makaveli"));
        let band = of("Miel San Marcos", "también conocido como MSM, es un grupo de Josh Morales");
        assert!(!band.is_about("Josh Morales"));
        assert!(of("Lead (banda)", "").is_about("Lead"));
        assert!(!of("Funk", "Funk is a music genre").is_about("Funky"));
    }

    #[test]
    fn a_genre_or_a_list_of_pages_is_no_biography() {
        let of = |description: &str, extract: &str| Article {
            description: description.into(),
            extract: extract.into(),
            ..Article::default()
        };
        assert!(of("music genre", "Funk is played by a band").of_a_musician("F").is_none());
        assert!(of("", "Funky puede referirse a: un cantante").of_a_musician("F").is_none());
        assert!(of("politician", "He was a mayor").of_a_musician("F").is_none());
        assert!(of("", "Es una cantante hondureña").of_a_musician("F").is_some());
    }

    #[tokio::test]
    async fn a_text_is_translated_line_by_line_or_not_at_all() {
        let web = Fake::new(vec![("translate_a/t", serde_json::json!([["Uno\n\nDos", "en"]]))]);
        let done = translate(&web, "One\n\nTwo", "es-419", None).await.unwrap().unwrap();
        assert_eq!((done.text.as_str(), done.from.as_str()), ("Uno\n\nDos", "en"));
        assert_eq!(translate(&web, "Uno", "es", Some("es-MX")).await, Some(None));
        assert_eq!(translate(&web, "One\nTwo", "es", None).await, None);
    }
}
