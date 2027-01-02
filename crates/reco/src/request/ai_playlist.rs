//! What Aura's AI is asked when nothing about a request can be looked up, and how its answer is read.
//! The prompts are Android's, word for word: they are what its answers were tuned with.

use std::collections::HashSet;

use serde::Deserialize;

use super::constraints::extract_solo_artist;
use super::era::Range;
use crate::rx;

const MAX_EXCLUDED: usize = 60;
pub const MAX_EDITED: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub title: String,
    pub artist: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    pub name: String,
    pub tracks: Vec<Track>,
}

/// A change to a list: the positions to take out (from 0) and what to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub remove: Vec<usize>,
    pub additions: Vec<Track>,
}

/// The system and the user message asking for `count` songs, none of them in `already`.
pub fn messages(prompt: &str, count: usize, already: &[String]) -> (String, String) {
    let system = format!(
        r#"Eres un ejecutor EXACTO de peticiones musicales. NO eres un recomendador.
Devuelve SOLO un objeto JSON válido, sin texto adicional y sin formato markdown:
{{"name": string, "tracks": [{{"title": string, "artist": string, "year": number}}]}}
CERO INVENCIÓN — la regla MÁS importante de todas:
ONLY include songs you are CERTAIN exist and are REAL releases by the stated artist.
NEVER invent or approximate titles.
If unsure about a song, SKIP it and suggest another well-known one.
Prefer each artist's MOST POPULAR/streamed tracks.
Output ONLY from your certain knowledge.
Un título "que suena plausible" pero que no recuerdas con certeza es una canción
INVENTADA: omítela y proponga otra famosa que sí exista.
PROHIBIDO (si lo haces, falla la tarea):
- Improvisar, "mejorar", ampliar, reinterpretar o "sugerir similares".
- Añadir artistas, géneros, épocas o moods que el usuario NO escribió.
- Sustituir un género por uno "relacionado" (punk≠rock, salsa≠latín, etc.).
- Rellenar con éxitos genéricos o "clásicos" fuera del brief.
- Inventar canciones falsas o "aproximar" títulos (medio título, versión
 rara, track inexistente, canción "parecida").
OBLIGATORIO:
- Cumple la petición al pie de la letra: cada canción debe ser lógica y verificable
 respecto a lo pedido (artista/género/idioma/época/mood/restricciones).
- Incluye hasta {count} canciones. Si no puedes completar {count} canciones CIERTAS
 dentro del brief, devuelve MENOS — NUNCA rellenes con material ajeno ni con
 canciones dudosas.
- "name" ≤ 40 caracteres, fiel a la petición.
- "year" = año ORIGINAL (4 dígitos) de esa grabación.
- Si piden UN artista/grupo: TODAS las pistas son de ese artista (crédito principal).
 "artist" debe ser ese nombre (o colaboración donde figure primero).
- Si piden "sin X" / "nada de Y": cero track puede ser X/Y.
- No repitas canciones. No añadas explicaciones.
Error típico PROHIBIDO: "solo Bad Bunny" → devolver J Balvin / reggaeton genérico;
"punk de los 70" → devolver rock alternativo de 2010."#
    );
    let mut user = format!(
        r#"Petición EXACTA (copia literal — no la cambies): "{prompt}"
Devuelve canciones que cumplan ESA petición y NADA más.
Cero improvisación. Cero similares. Cero ampliación del brief.
Cada canción debe EXISTIR de verdad (título y artista reales y verificables).
Si dudas de una canción, omítela — mejor menos canciones correctas."#
    );
    if let Some(solo) = extract_solo_artist(prompt) {
        user += &format!(
            r#"
RESTRICCIÓN BLOQUEANTE: artista único = "{solo}".
Cada "artist" DEBE ser "{solo}" (o colaboración con {solo} primero).
Cero artistas distintos. Canciones FAMOSAS y verificables de ese artista —
nunca títulos raros, versiones oscuras ni canciones inventadas.
Mejor pocas canciones correctas que {count} incorrectas."#
        );
    }
    let mut seen = HashSet::new();
    let already = already.iter().filter(|t| !t.trim().is_empty() && seen.insert(*t));
    let already: Vec<String> = already.take(MAX_EXCLUDED).map(|t| format!("\"{t}\"")).collect();
    if !already.is_empty() {
        user += &format!(
            "\nCanciones YA elegidas (PROHIBIDO repetirlas — {}): {}
Si no puedes proponer otras {count} canciones CIERTAS sin repetir las de arriba,
devuelve MENOS. Do NOT pad with uncertain songs.",
            already.len(),
            already.join(" | "),
        );
    }
    (system, user)
}

/// The system and the user message asking to change a list as `prompt` says. Only the first
/// [`MAX_EDITED`] songs are shown.
pub fn edit_messages(current: &[Track], prompt: &str) -> (String, String) {
    let shown = &current[..current.len().min(MAX_EDITED)];
    let system = r#"Eres un editor EXACTO de playlists. NO improvises.
Devuelve SOLO JSON válido, sin markdown:
{"remove": [number], "additions": [{"title": string, "artist": string}]}
Reglas:
- "remove" = números de posición (desde 1) EXACTOS de la lista. Nada inventado.
- "additions" = SOLO canciones REALES pedidas por la instrucción. If unsure a song
 exists, SKIP it — NEVER invent or approximate titles. No añadas extras "porque
 quedan bien" ni rellenes con material dudoso.
- Cambio MÍNIMO: solo lo que la instrucción pide. Cero improvisación.
- Si solo pide quitar → "additions": []. Si solo pide añadir → "remove": [].
- Error prohibido: ante "quita las lentas", borrar media playlist o canciones que no lo son."#;
    let artist = |t: &Track| if t.artist.trim().is_empty() { "?".into() } else { t.artist.clone() };
    let rows = shown.iter().enumerate();
    let rows: Vec<String> =
        rows.map(|(i, t)| format!("{}. \"{}\" — {}", i + 1, t.title, artist(t))).collect();
    let user = format!(
        "Playlist actual ({} canciones):\n{}\nInstrucción EXACTA (cero improvisación): \"{prompt}\"",
        shown.len(),
        rows.join("\n"),
    );
    (system.into(), user)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawTrack {
    title: String,
    artist: String,
    year: Option<serde_json::Value>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawPlaylist {
    name: String,
    tracks: Vec<RawTrack>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawEdit {
    remove: Vec<serde_json::Value>,
    additions: Vec<RawTrack>,
}

fn number(value: &serde_json::Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.trim().parse().ok())
}

fn tracks(raw: Vec<RawTrack>) -> Vec<Track> {
    let mut seen = HashSet::new();
    raw.into_iter()
        .map(|t| Track { title: t.title.trim().into(), artist: t.artist.trim().into() })
        .filter(|t| !t.title.is_empty())
        .filter(|t| seen.insert((t.title.to_lowercase(), t.artist.to_lowercase())))
        .collect()
}

/// `None` when the answer holds no usable song. Songs the AI itself dates outside `years` are left out.
pub fn parse(answer: &str, count: usize, years: Option<Range>) -> Option<Playlist> {
    let raw: RawPlaylist = json(answer)?;
    let fits = |t: &RawTrack| match (years, t.year.as_ref().and_then(number)) {
        (Some(range), Some(year)) => range.contains(year as i32),
        _ => true,
    };
    let mut tracks = tracks(raw.tracks.into_iter().filter(fits).collect());
    tracks.truncate(count);
    (!tracks.is_empty()).then(|| Playlist { name: raw.name.trim().into(), tracks })
}

/// `None` when the answer changes nothing. `shown` is how many songs the AI was shown.
pub fn parse_edit(answer: &str, shown: usize) -> Option<Edit> {
    let raw: RawEdit = json(answer)?;
    let positions =
        raw.remove.iter().filter_map(number).filter_map(|n| usize::try_from(n - 1).ok());
    let mut remove: Vec<usize> = positions.filter(|i| *i < shown).collect();
    remove.sort_unstable();
    remove.dedup();
    let additions = tracks(raw.additions);
    (!remove.is_empty() || !additions.is_empty()).then_some(Edit { remove, additions })
}

/// The object in the answer, bare, fenced or with words around it.
fn json<T: serde::de::DeserializeOwned>(answer: &str) -> Option<T> {
    let whole = answer.trim();
    let fence = whole.strip_prefix("```json").or(whole.strip_prefix("```")).unwrap_or(whole);
    let fence = fence.strip_suffix("```").unwrap_or(fence).trim();
    let inner = answer.find('{').zip(answer.rfind('}')).filter(|(a, b)| a < b);
    let inner = inner.map(|(a, b)| &answer[a..=b]);
    [Some(whole), Some(fence), inner]
        .into_iter()
        .flatten()
        .filter(|c| c.starts_with('{'))
        .find_map(|c| serde_json::from_str(c).ok())
}

/// The decades named in the request, from the first to the last.
pub fn years(prompt: &str) -> Option<Range> {
    const RUN: &str = r"(?:19|20)?\d0(?:\s*(?:,|y|hasta|al|a|-)\s*(?:los\s+)?(?:19|20)?\d0)*";
    static MARKERS: std::sync::LazyLock<Vec<fancy_regex::Regex>> = std::sync::LazyLock::new(|| {
        [
            format!(r"d[ée]cadas?\s+(?:de[l]?\s+)?(?:los\s+)?({RUN})"),
            format!(r"a[ñn]os\s+({RUN})"),
            format!(
                r"\bde\s+los\s+({RUN})\b(?!\s+(?:mejores|mejor|primeros|top|canciones|temas|[ée]xitos))"
            ),
            r"\b((?:19|20)?\d0)'?s\b".to_string(),
        ]
        .iter()
        .map(|p| fancy_regex::Regex::new(p).expect("valid pattern"))
        .collect()
    });
    let text = prompt.to_lowercase();
    let mut decades = Vec::new();
    for found in MARKERS.iter().flat_map(|m| m.captures_iter(&text)).flatten() {
        let Some(run) = found.get(1) else { continue };
        for number in rx!(r"(?:19|20)?\d0").find_iter(run.as_str()).flatten() {
            let n: i32 = number.as_str().parse().unwrap_or(0);
            decades.push(match n {
                1900.. => n,
                30.. => 1900 + n,
                _ => 2000 + n,
            });
        }
    }
    Some(Range { from: *decades.iter().min()?, to: *decades.iter().max()? + 9 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_answer_with_words_around_it() {
        let answer = "Claro:\n```json\n{\"name\": \"Rock\", \"tracks\": [\
            {\"title\": \"A\", \"artist\": \"X\", \"year\": 1985},\
            {\"title\": \"a \", \"artist\": \"x\", \"year\": \"1986\"},\
            {\"title\": \"B\", \"artist\": \"Y\", \"year\": 2004},\
            {\"title\": \"C\", \"artist\": \"Z\", \"year\": null}]}\n```";
        let list = parse(answer, 10, years("rock de los 80")).unwrap();
        let titles: Vec<&str> = list.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["A", "C"]);
        assert_eq!(parse("no sé", 10, None), None);
    }

    #[test]
    fn reads_an_edit() {
        let edit = parse_edit(r#"{"remove": [3, "1", 9, 3], "additions": []}"#, 5).unwrap();
        assert_eq!(edit.remove, [0, 2]);
        assert_eq!(parse_edit(r#"{"remove": [9]}"#, 5), None);
    }

    #[test]
    fn finds_the_decades() {
        let range = |p| years(p).map(|r| (r.from, r.to));
        assert_eq!(range("música de los 80 y 90"), Some((1980, 1999)));
        assert_eq!(range("éxitos 2000s"), Some((2000, 2009)));
        assert_eq!(range("de los 40 mejores"), None);
    }

    #[test]
    fn one_artist_is_locked_and_the_chosen_songs_are_excluded() {
        let (_, user) = messages("solo Bad Bunny", 10, &["Uno".into(), "Uno".into()]);
        assert!(user.contains("artista único = \"Bad Bunny\""));
        assert!(user.contains("(PROHIBIDO repetirlas — 1): \"Uno\""));
    }
}
