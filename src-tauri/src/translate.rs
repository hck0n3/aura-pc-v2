//! Lyrics translated into the language of the app, for songs whose source brings no translation.
//!
//! The same keyless chain as Aura on Android: Google first, then SimpMusic's community
//! translations, then Aura's own AI relay. Whatever answers has to line up with the lyric line by
//! line, or it is thrown away: a shifted translation is worse than none.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use serde_json::Value;
use tauri::State;

use crate::db::now_secs;
use crate::http;
use crate::request::ai;
use crate::state::AppState;

/// The whole chain, so the button never spins forever.
const BUDGET: Duration = Duration::from_secs(30);
/// One request. The endpoints answer in well under a second, so anything slower has stalled.
const REQUEST: Duration = Duration::from_secs(8);
/// The AI relay writes the lyric out word by word.
const AI_REQUEST: Duration = Duration::from_secs(25);
/// Characters per request, split on whole lines.
const BATCH_MAX_CHARS: usize = 4000;
/// Encoded text above this goes in the body: the GET answers 400 from about 16,500.
const GET_MAX_ENCODED: usize = 12_000;
/// More text than any lyric has: refuse rather than post a book.
const MAX_CHARS: usize = 40_000;

const GOOGLE_HOSTS: [&str; 3] = [
    "https://clients5.google.com",
    "https://translate.googleapis.com",
    "https://translate.google.com",
];
const GOOGLE_GTX: &str = "https://translate.googleapis.com/translate_a/single";
/// Google blocks per address without notice; a host that refused is asked once more like this.
const PLAIN_UA: &str = "Mozilla/5.0";
const SIMPMUSIC: &str = "https://api-lyrics.simpmusic.org/v1/translated";
const AURA_AI: &str = "https://round-math-d64e.toberto4000.workers.dev/ai";
const AURA_AI_MODEL: &str = "@cf/meta/llama-3.3-70b-instruct-fp8-fast";

/// `(code Google takes, the language in English)` for a UI locale. The region is dropped except
/// for Chinese, where it is the script.
fn target(locale: &str) -> Option<(String, &'static str)> {
    let base = locale.split(['_', '-']).next().unwrap_or_default().to_lowercase();
    let name = match base.as_str() {
        "ar" => "Arabic",
        "bg" => "Bulgarian",
        "cs" => "Czech",
        "de" => "German",
        "en" => "English",
        "es" => "Latin American Spanish",
        "et" => "Estonian",
        "fi" => "Finnish",
        "fil" => "Filipino",
        "fr" => "French",
        "he" => "Hebrew",
        "hr" => "Croatian",
        "hu" => "Hungarian",
        "id" => "Indonesian",
        "it" => "Italian",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ml" => "Malayalam",
        "pl" => "Polish",
        "pt" => "Portuguese",
        "ro" => "Romanian",
        "ru" => "Russian",
        "si" => "Sinhala",
        "sk" => "Slovak",
        "sq" => "Albanian",
        "sv" => "Swedish",
        "ta" => "Tamil",
        "th" => "Thai",
        "tr" => "Turkish",
        "uk" => "Ukrainian",
        "vi" => "Vietnamese",
        "zh" if locale.ends_with("Hant") => return Some(("zh-TW".into(), "Traditional Chinese")),
        "zh" => return Some(("zh-CN".into(), "Simplified Chinese")),
        _ => return None,
    };
    let code = if base == "fil" { "tl".to_owned() } else { base };
    Some((code, name))
}

/// Google names some languages by an older code, or adds the region.
fn same_language(detected: &str, code: &str) -> bool {
    let base = |s: &str| match s.split('-').next().unwrap_or_default().to_lowercase().as_str() {
        "iw" => "he".to_owned(),
        "fil" => "tl".to_owned(),
        other => other.to_owned(),
    };
    base(detected) == base(code)
}

/// An answer: one line per line asked, and the language Google heard, when it says.
#[derive(Debug, PartialEq)]
struct Answer {
    lines: Vec<String>,
    detected: Option<String>,
}

/// `translate_a/t`: `["a\nb"]`, `[["a\nb","en"]]`, or one slot per sentence it found.
fn parse_t(body: &str) -> Option<Answer> {
    let v: Value = serde_json::from_str(body).ok()?;
    let slots = v.as_array()?;
    let mut text = String::new();
    for slot in slots {
        match slot {
            Value::String(s) => text.push_str(s),
            Value::Array(pair) => text.push_str(pair.first()?.as_str()?),
            _ => return None,
        }
    }
    let detected = slots
        .first()
        .and_then(Value::as_array)
        .and_then(|pair| pair.get(1))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    split_answer(&text, detected)
}

/// `translate_a/single`: `[[["translated","original",…],…],null,"en",…]`.
fn parse_gtx(body: &str) -> Option<Answer> {
    let v: Value = serde_json::from_str(body).ok()?;
    let text: String =
        v.get(0)?.as_array()?.iter().filter_map(|seg| seg.get(0)?.as_str()).collect();
    let detected = v.get(2).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    split_answer(&text, detected)
}

fn split_answer(text: &str, detected: Option<String>) -> Option<Answer> {
    if text.trim().is_empty() {
        return None;
    }
    let lines = text.split('\n').map(|l| l.trim_end().to_owned()).collect();
    Some(Answer { lines, detected })
}

/// The AI's answer: a JSON array of strings, sometimes wrapped in a code fence or in prose.
fn parse_ai(content: &str) -> Option<Vec<String>> {
    let body = content.get(content.find('[')?..=content.rfind(']')?)?;
    let lines: Vec<String> = serde_json::from_str(body).ok()?;
    Some(lines.into_iter().map(|l| l.trim().to_owned()).collect())
}

/// SimpMusic's lyric, with the `[mm:ss.xx]` cues taken off.
fn parse_simpmusic(body: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(body).ok()?;
    let row = v.get("data")?.get(0)?;
    let lyric = ["translatedLyric", "lyrics"]
        .iter()
        .find_map(|k| row.get(k)?.as_str().filter(|s| !s.trim().is_empty()))?;
    Some(
        lyric
            .split('\n')
            .map(|l| {
                let l = l.trim();
                let cue = l.starts_with('[') && l.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
                match l.split_once(']') {
                    Some((_, rest)) if cue => rest.trim().to_owned(),
                    _ => l.to_owned(),
                }
            })
            .collect(),
    )
}

/// Whole lines, at most [`BATCH_MAX_CHARS`] a batch.
fn batches(lines: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut used = 0;
    for line in lines {
        let len = line.chars().count() + 1;
        match out.last_mut() {
            Some(batch) if used + len <= BATCH_MAX_CHARS => {
                batch.push('\n');
                batch.push_str(line);
                used += len;
            }
            _ => {
                out.push((*line).to_owned());
                used = len;
            }
        }
    }
    out
}

fn aligned(lines: &[String], expected: usize) -> bool {
    lines.len() == expected && lines.iter().any(|l| !l.trim().is_empty())
}

async fn text_of(req: reqwest::RequestBuilder) -> Option<String> {
    let res = req.timeout(REQUEST).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    // A block arrives as a web page, sometimes with a 200 on it.
    res.text().await.ok().filter(|b| !b.trim().is_empty() && !b.starts_with('<'))
}

async fn google_batch(batch: &str, tl: &str) -> Option<Answer> {
    let encoded: String = urlencoding::encode(batch).into_owned();
    let form = "application/x-www-form-urlencoded";
    for host in GOOGLE_HOSTS {
        for ua in [None, Some(PLAIN_UA)] {
            let url = format!("{host}/translate_a/t?client=dict-chrome-ex&sl=auto&tl={tl}");
            let mut req = if encoded.len() <= GET_MAX_ENCODED {
                http::client().get(format!("{url}&q={encoded}"))
            } else {
                http::client().post(url).header("Content-Type", form).body(format!("q={encoded}"))
            };
            if let Some(ua) = ua {
                req = req.header("User-Agent", ua);
            }
            if let Some(answer) = text_of(req).await.and_then(|b| parse_t(&b)) {
                return Some(answer);
            }
        }
    }
    let req = http::client()
        .post(format!("{GOOGLE_GTX}?client=gtx&sl=auto&dt=t&tl={tl}"))
        .header("User-Agent", PLAIN_UA)
        .header("Content-Type", form)
        .body(format!("q={encoded}"));
    text_of(req).await.and_then(|b| parse_gtx(&b))
}

async fn google(lines: &[&str], tl: &str) -> Option<Answer> {
    let mut all = Vec::new();
    let mut detected = None;
    for batch in batches(lines) {
        let answer = google_batch(&batch, tl).await?;
        all.extend(answer.lines);
        detected = detected.or(answer.detected);
    }
    aligned(&all, lines.len()).then_some(Answer { lines: all, detected })
}

async fn simpmusic(video_id: &str, expected: usize, tl: &str) -> Option<Vec<String>> {
    // A local file's path, or anything else that is not a YouTube id, never leaves the machine.
    if !crate::sponsorblock::is_video_id(video_id) {
        return None;
    }
    let base = tl.split('-').next().unwrap_or(tl);
    let req =
        http::client().get(format!("{SIMPMUSIC}/{video_id}/{base}")).header("User-Agent", PLAIN_UA);
    let lines = parse_simpmusic(&text_of(req).await?)?;
    aligned(&lines, expected).then_some(lines)
}

async fn aura_ai(lines: &[&str], language: &str) -> Option<Vec<String>> {
    if ai::resting() {
        return None;
    }
    let n = lines.len();
    let system = format!(
        "You are a precise lyrics translation assistant. Your output must ALWAYS be a valid JSON \
         array of strings.\n\nCRITICAL RULES:\n1. Output ONLY a JSON array: [\"line1\", \"line2\", \
         \"line3\"]\n2. NO explanations, NO questions, NO additional text\n3. Each input line maps \
         to exactly one output line\n4. Preserve empty lines as empty strings \"\"\n5. Return \
         EXACTLY {n} items in the array\n6. If uncertain, provide best approximation but maintain \
         line count"
    );
    let user = format!(
        "Translate the following {n} lines to {language}.\n\nIMPORTANT:\n- Provide natural, \
         accurate translation\n- Maintain poetic flow and meaning\n- Keep punctuation appropriate \
         for target language\n- Preserve line-by-line structure exactly\n\nInput ({n} lines):\n{}\
         \n\nOutput MUST be a JSON array with EXACTLY {n} strings.",
        lines.join("\n")
    );
    let body = serde_json::json!({
        "model": AURA_AI_MODEL,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user },
        ],
        "temperature": 0.3,
        "max_tokens": n * 100,
    });
    let res = http::client()
        .post(AURA_AI)
        .timeout(AI_REQUEST)
        .header("Content-Type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        ai::note_failure(res.status());
        return None;
    }
    let v: Value = serde_json::from_str(&res.text().await.ok()?).ok()?;
    let out = parse_ai(v.pointer("/choices/0/message/content")?.as_str()?)?;
    aligned(&out, n).then_some(out)
}

/// The translation as shown under `original`: none when it says the same (a line already in the
/// language, "oh oh oh", a name), so nothing is repeated under itself.
fn visible(original: &str, translated: &str) -> Option<String> {
    let letters = |s: &str| -> String {
        s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    };
    let (a, b) = (letters(original), letters(translated));
    (!b.is_empty() && a != b).then(|| translated.trim().to_owned())
}

/// One slot per line of the lyric, `None` where there is nothing to show.
type Translation = Vec<Option<String>>;

fn cache_key(video_id: &str, code: &str, lines: &[String]) -> String {
    let mut h = DefaultHasher::new();
    lines.hash(&mut h);
    format!("{video_id}|{code}|{:016x}", h.finish())
}

/// Translate a lyric into the app's language. An empty list means there is nothing to translate
/// (it is already in that language), which is an answer and not a failure.
#[tauri::command]
pub async fn translate_lyrics(
    state: State<'_, Arc<AppState>>,
    video_id: String,
    lines: Vec<String>,
    locale: String,
) -> Result<Translation, String> {
    let (code, language) = target(&locale).ok_or("no translation into this language")?;
    if lines.iter().map(|l| l.len()).sum::<usize>() > MAX_CHARS {
        return Err("lyrics too long to translate".into());
    }
    let spoken: Vec<(usize, &str)> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| (i, l.trim()))
        .filter(|(_, l)| !l.is_empty())
        .collect();
    if spoken.is_empty() || (code == "es" && looks_spanish(&lines)) {
        return Ok(Vec::new());
    }
    let key = cache_key(&video_id, &code, &lines);
    if let Some(cached) =
        state.db.get_translation(&key).and_then(|json| serde_json::from_str(&json).ok())
    {
        return Ok(cached);
    }

    let text: Vec<&str> = spoken.iter().map(|(_, l)| *l).collect();
    let answer = tokio::time::timeout(BUDGET, async {
        if let Some(answer) = google(&text, &code).await {
            return Some(answer);
        }
        if let Some(lines) = simpmusic(&video_id, text.len(), &code).await {
            return Some(Answer { lines, detected: None });
        }
        aura_ai(&text, language).await.map(|lines| Answer { lines, detected: None })
    })
    .await
    .ok()
    .flatten()
    .ok_or("translation unavailable")?;

    // Spanish has its own check above, which knows a song in two languages from one in Spanish.
    let already = code != "es" && answer.detected.is_some_and(|d| same_language(&d, &code));
    let mut out: Translation = Vec::new();
    if !already {
        out.resize(lines.len(), None);
        for ((i, original), translated) in spoken.iter().zip(&answer.lines) {
            out[*i] = visible(original, translated);
        }
        if out.iter().all(Option::is_none) {
            out.clear();
        }
    }
    if let Ok(json) = serde_json::to_string(&out) {
        state.db.put_translation(&key, &json, now_secs());
    }
    Ok(out)
}

// --- Is it already in Spanish? ----------------------------------------------------------------

const MIN_WORDS: usize = 8;

/// Whether a lyric is already in Spanish, so it is left alone without asking anyone. Its near
/// languages share many short words with it ("de", "que", "me", "no", "un"), so its Spanish words
/// also have to outnumber those of every other language here, and enough of them have to be its
/// own. Repeated lines and words (choruses, "na na na") count once.
fn looks_spanish(lines: &[String]) -> bool {
    let lines: Vec<String> =
        lines.iter().map(|l| l.trim().to_lowercase().replace('’', "'")).collect();
    if lines.iter().map(|l| words_in(l).count()).sum::<usize>() < MIN_WORDS {
        return false;
    }
    let letters = lines.iter().flat_map(|l| l.chars()).filter(|c| c.is_alphabetic());
    let (mut total, mut foreign) = (0, 0);
    for c in letters {
        total += 1;
        foreign += usize::from(c > '\u{024F}');
    }
    if foreign * 2 > total {
        return false;
    }
    let mut seen = HashSet::new();
    let mut words: Vec<&str> =
        lines.iter().filter(|l| seen.insert(l.as_str())).flat_map(|l| words_in(l)).collect();
    words.dedup();
    let n = words.len() as f64;
    let count = |set: &HashSet<&str>| words.iter().filter(|w| is_in(w, set)).count();
    let spanish = count(&SPANISH);
    if (spanish as f64) < n * 0.12 {
        return false;
    }
    let own = words.iter().filter(|w| is_in(w, &SPANISH) && !WEAK_SPANISH.contains(*w)).count();
    if (own as f64) < n * 0.05 {
        return false;
    }
    let rival = OTHERS.iter().map(count).max().unwrap_or(0);
    // A tie ("el", "la", "de", "en", "es", "un" are Catalan too) needs twice the words of its own.
    spanish > rival || (spanish == rival && own as f64 >= n * 0.10)
}

/// Letters, with apostrophes only inside a word.
fn words_in(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !c.is_alphabetic() && c != '\'')
        .map(|w| w.trim_matches('\''))
        .filter(|w| !w.is_empty())
}

/// The word itself, or what comes before its apostrophe ("l'amour" is "l").
fn is_in(word: &str, language: &HashSet<&str>) -> bool {
    language.contains(word) || word.split_once('\'').is_some_and(|(w, _)| language.contains(w))
}

fn set(list: &'static str) -> HashSet<&'static str> {
    list.split_whitespace().collect()
}

static SPANISH: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    set("a o pa to na el la los las de del al que qué y en un una unos es son por para con no se su \
         sus como cómo más pero me ya si sí porque cuando todo toda esta está este esto hay fue ser \
         estar tiene tengo soy eres estoy estás amor vida corazón siempre nunca solo sólo aquí hoy \
         noche día quiero quieres te mi tu tú yo ella nosotros lo le nos muy sin ti mí conmigo \
         contigo voy vas va bien donde nada")
});

/// Also heard in Polish, Croatian, Swahili or romanized Japanese, so they prove nothing.
static WEAK_SPANISH: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    set("a o e pa to na no se su me ya si sí te mi tu tú yo lo le ti mí un es en de la al")
});

static OTHERS: LazyLock<[HashSet<&str>; 7]> = LazyLock::new(|| {
    [
        // Portuguese
        set("o a os as de do da dos das no na em um uma que e é são por para pra com não se seu sua \
             como mais mas me já porque quando tudo toda todo esta está este isso tem tenho sou \
             estou amor vida coração sempre nunca só aqui hoje noite dia quero te meu minha eu ela \
             você nós lhe ao muito sem ti mim comigo contigo vou vai bem onde nada foi ser"),
        // Galician
        set("o a os as de do da dos das no na en un unha que e é son por para con non se seu súa \
             como máis mais pero me xa porque cando todo toda esta está este isto ten teño estou \
             amor vida corazón sempre nunca só aquí hoxe noite día quero te meu miña eu ela ti nós \
             lle ao moi sen min comigo contigo vou vai ben onde nada foi ser"),
        // Italian
        set("il lo la i gli le di del della che e è in un una uno sono per con non si suo sua come \
             più ma mi già se perché quando tutto tutta questa questo ha ho sei amore vita cuore \
             sempre mai solo qui oggi notte giorno voglio ti mio mia tu io lei noi al alla nel ci \
             molto senza te me vai va bene dove niente era da c'è"),
        // French
        set("le la les l de du des que qui et est en un une on sont par pour avec ne pas n se son \
             sa ses comme plus mais me si parce quand tout toute cette ce il elle a ai j'ai suis es \
             amour vie coeur cœur toujours jamais seul ici nuit jour veux te mon ma tu je nous au \
             aux dans très sans toi moi va bien où rien c'est y j d c s qu"),
        // Catalan
        set("el la els les l de del al dels que què i en un una és són per amb no es se seu seva \
             com més però em ja si perquè quan tot tota aquesta aquest això hi ha sóc soc estic \
             amor vida cor sempre mai només aquí avui nit dia vull et meu meva tu jo ella nosaltres \
             ho li ens molt sense mi vaig va bé on res d s n m t"),
        // English
        set("the a an of to and in is are for with not no on at it i you he she we they my your me \
             so but if when all this that was be have i'm it's don't love life heart always never \
             only here night day want do what just know can will up like got there from out"),
        // Romanian
        set("și în de la pe cu nu un o este e sunt că să mai dar mă te se ce când tot inima \
             dragoste viața noapte eu tu el ea noi al a ai am din pentru care"),
    ]
});

#[cfg(test)]
mod tests {
    use super::*;

    fn owned(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| (*l).to_owned()).collect()
    }

    #[test]
    fn reads_every_shape_google_answers_with() {
        let both = owned(&["hola", "mundo"]);
        assert_eq!(parse_t(r#"["hola\nmundo"]"#).unwrap().lines, both);
        let auto = parse_t(r#"[["hola\nmundo","en"]]"#).unwrap();
        assert_eq!((auto.lines, auto.detected.as_deref()), (both.clone(), Some("en")));
        assert_eq!(parse_t(r#"["hola\n","mundo"]"#).unwrap().lines, both);
        assert_eq!(parse_t("[]"), None);
        assert_eq!(parse_t("[1]"), None);
        assert_eq!(parse_t("nope"), None);

        let gtx = parse_gtx(r#"[[["hola\n","hello\n"],["mundo","world"]],null,"en"]"#).unwrap();
        assert_eq!((gtx.lines, gtx.detected.as_deref()), (both, Some("en")));
        assert_eq!(parse_gtx("[null]"), None);
    }

    #[test]
    fn reads_the_ai_answer_through_its_wrapping() {
        let want = Some(owned(&["uno", "dos"]));
        assert_eq!(parse_ai(r#"["uno", "dos"]"#), want);
        assert_eq!(parse_ai("```json\n[\"uno\",\"dos\"]\n```"), want);
        assert_eq!(parse_ai("] sorry ["), None);
        assert_eq!(parse_ai("I can't"), None);
    }

    #[test]
    fn simpmusic_cues_come_off() {
        let body = r#"{"data":[{"translatedLyric":"[00:12.34] uno\n[Coro]\ndos"}]}"#;
        assert_eq!(parse_simpmusic(body), Some(owned(&["uno", "[Coro]", "dos"])));
        assert_eq!(parse_simpmusic(r#"{"data":[]}"#), None);
    }

    #[test]
    fn batches_keep_lines_whole() {
        let long = "x".repeat(2500);
        let lines = [long.as_str(), long.as_str(), "end"];
        let out = batches(&lines);
        assert_eq!(out.len(), 2);
        assert_eq!(out.join("\n"), lines.join("\n"));
        assert_eq!(batches(&["a", "b"]), ["a\nb"]);
    }

    #[test]
    fn a_shifted_answer_is_refused() {
        assert!(aligned(&owned(&["a", ""]), 2));
        assert!(!aligned(&owned(&["a"]), 2));
        assert!(!aligned(&owned(&["", " "]), 2));
    }

    #[test]
    fn a_line_is_not_repeated_under_itself() {
        assert_eq!(visible("Oh, oh, oh", "oh oh oh"), None);
        assert_eq!(visible("Hello", " Hola "), Some("Hola".into()));
        assert_eq!(visible("Hello", "…"), None);
    }

    #[test]
    fn every_app_language_has_a_target() {
        for file in std::fs::read_dir("../ui/src/lib/locales").unwrap().flatten() {
            let name = file.file_name().into_string().unwrap();
            if let Some(id) = name.strip_suffix(".json") {
                assert!(target(id).is_some(), "{id}");
            }
        }
        assert_eq!(target("zh_Hant").unwrap().0, "zh-TW");
        assert_eq!(target("pt_BR").unwrap().0, "pt");
        assert!(same_language("zh-CN", "zh-TW") && same_language("iw", "he"));
        assert!(!same_language("en", "es"));
    }

    #[test]
    fn spanish_is_told_from_its_neighbours() {
        let yes = |l: &[&str]| assert!(looks_spanish(&owned(l)), "{l:?}");
        let no = |l: &[&str]| assert!(!looks_spanish(&owned(l)), "{l:?}");
        yes(&["Quiero estar contigo esta noche", "porque tú eres mi vida", "y no hay nada más"]);
        no(&["Eu quero estar com você", "porque você é a minha vida", "e não tem mais nada"]);
        no(&["Je veux être avec toi ce soir", "parce que tu es ma vie", "et il n'y a rien"]);
        no(&["I want to be with you tonight", "because you are my life", "and there is no more"]);
        no(&["Voglio stare con te stanotte", "perché tu sei la mia vita", "e non c'è niente"]);
        no(&["君と一緒にいたい", "no te", "あなたは私の人生", "夜 空 星 月 花 風 雨 雪"]);
        no(&["la la la"]);
    }

    /// Asks the real services: `cargo test -p aura-app --lib translate::tests::live -- --ignored`.
    #[tokio::test]
    #[ignore = "network"]
    async fn live() {
        let lines = ["Hello, how are you?", "The night is young", "I will wait for you"];
        let g = google(&lines, "es").await;
        println!("google: {g:?}");
        let ai = aura_ai(&lines, "Latin American Spanish").await;
        println!("ai: {ai:?}");
        assert!(g.is_some() || ai.is_some());
    }
}
