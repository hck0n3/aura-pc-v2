//! An hour of songs in one video is no song: it cannot be skipped through, and what is said of its
//! title is not true of what plays. A request only gets one when it asks for that.

use crate::text::{has_any, padded};

const LONGEST_SONG_SECS: i64 = 20 * 60;

const LONG: &[&str] = &[
    "hora",
    "horas",
    "hour",
    "hours",
    "mix",
    "mixes",
    "megamix",
    "minimix",
    "mixtape",
    "mezcla",
    "mezclas",
    "enganchado",
    "enganchados",
    "set",
    "sets",
    "sesion",
    "sesiones",
    "session",
    "sessions",
    "concierto",
    "conciertos",
    "concert",
    "concerts",
    "completo",
    "completos",
    "full",
    "dormir",
    "sleep",
    "lluvia",
    "rain",
    "ruido blanco",
    "white noise",
    "sinfonia",
    "sinfonias",
    "symphony",
    "symphonies",
    "opera",
    "operas",
];

pub fn wants_long(prompt: &str) -> bool {
    has_any(&padded(prompt), LONG)
}

pub fn is_compilation(secs: i64) -> bool {
    secs > LONGEST_SONG_SECS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_of_music_have_to_be_asked_for() {
        assert!(!wants_long("alabanza para empezar el día"));
        assert!(!wants_long("rock mixteco"));
        assert!(wants_long("Mix de cumbia"));
        assert!(wants_long("2 horas de salsa"));
        assert!(wants_long("Sinfonías de Beethoven"));
        assert!(is_compilation(3_600) && !is_compilation(14 * 60) && !is_compilation(0));
    }
}
