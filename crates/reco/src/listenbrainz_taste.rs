//! The artists someone plays and loves on ListenBrainz as a small weight for each, which the taste
//! engine adds to what it learned here. Port of `reco/ListenBrainzTaste.kt`.

use std::collections::HashMap;

use serde_json::Value;

/// For the most played artist; the others get their share of it.
const ARTIST_SEED: f64 = 0.5;
/// For each loved recording of an artist.
const LOVED_SEED: f64 = 0.4;

fn name(v: Option<&Value>) -> Option<String> {
    v?.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// `GET /1/stats/user/{user}/artists`.
pub fn top_artists(body: &Value) -> Vec<(String, i64)> {
    let artists = body.pointer("/payload/artists").and_then(Value::as_array);
    let one = |a: &Value| Some((name(a.get("artist_name"))?, a.get("listen_count")?.as_i64()?));
    artists.into_iter().flatten().filter_map(one).collect()
}

/// `GET /1/feedback/user/{user}/get-feedback?score=1&metadata=true`: an artist for each recording.
pub fn loved_artists(body: &Value) -> Vec<String> {
    let feedback = body.get("feedback").and_then(Value::as_array);
    let loved = |f: &&Value| f.get("score").and_then(Value::as_i64) == Some(1);
    let artist = |f: &Value| name(f.pointer("/track_metadata/artist_name"));
    feedback.into_iter().flatten().filter(loved).filter_map(artist).collect()
}

/// By the artist's name in lower case.
pub fn weights(top: &[(String, i64)], loved: &[String]) -> HashMap<String, f64> {
    let mut weights = HashMap::new();
    let most = top.iter().map(|(_, n)| *n).max().filter(|n| *n > 0).unwrap_or(1);
    let played = top.iter().filter(|(_, n)| *n > 0);
    let played = played.map(|(name, n)| (name, ARTIST_SEED * (*n as f64 / most as f64)));
    for (name, weight) in played.chain(loved.iter().map(|name| (name, LOVED_SEED))) {
        let key = name.trim().to_lowercase();
        if !key.is_empty() {
            *weights.entry(key).or_insert(0.0) += weight;
        }
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_played_most_and_loved_weighs_most() {
        let top = top_artists(&json!({ "payload": { "artists": [
            { "artist_name": " Queen ", "listen_count": 200 },
            { "artist_name": "Adele", "listen_count": 50 },
            { "artist_name": "", "listen_count": 9 },
            { "artist_name": "No count" },
        ] } }));
        assert_eq!(top, [("Queen".to_owned(), 200), ("Adele".to_owned(), 50)]);
        let loved = loved_artists(&json!({ "feedback": [
            { "score": 1, "track_metadata": { "artist_name": "ADELE" } },
            { "score": 1, "track_metadata": { "artist_name": "Adele" } },
            { "score": -1, "track_metadata": { "artist_name": "Hated" } },
            { "score": 1 },
        ] }));
        let weights = weights(&top, &loved);
        assert_eq!(weights["queen"], 0.5);
        assert!((weights["adele"] - (0.125 + 0.8)).abs() < 1e-9 && weights.len() == 2);
    }

    #[test]
    fn an_answer_of_another_shape_says_nothing() {
        assert!(top_artists(&json!([])).is_empty() && loved_artists(&json!(null)).is_empty());
        assert!(weights(&[], &[]).is_empty());
    }
}
