//! The same questions asked to Android's own Kotlin and to this crate. `parity.txt` holds what the Kotlin
//! answered (scripts/reco-parity/run.py makes it again).

use aura_reco::live_version::is_live;
use aura_reco::music_style::{self as style, GenreInfo};
use aura_reco::request::artist::{artist_matches, same_name};
use aura_reco::request::intent::{self, Era, Intent};
use aura_reco::request::live::{self, Pref};
use aura_reco::request::query::{self, Parsed};
use aura_reco::request::song::{Artist, Song};
use aura_reco::request::style_gate::{judge_with_fallback, Check, Knowledge};
use aura_reco::request::*;
use aura_reco::{artist_style_memory, genre_lane, no_repeat_key, style_continuity, title_language};
use std::collections::{BTreeMap, HashSet};

const YEAR: i32 = 2026;

fn opt<T: ToString>(x: Option<T>) -> String {
    x.map_or("~".into(), |x| x.to_string())
}

fn list<T: ToString>(x: impl IntoIterator<Item = T>) -> String {
    format!("[{}]", x.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join("|"))
}

fn sorted(x: impl IntoIterator<Item = String>) -> String {
    let mut all: Vec<String> = x.into_iter().collect();
    all.sort();
    list(all)
}

fn b(x: bool) -> &'static str {
    if x {
        "1"
    } else {
        "0"
    }
}

fn parsed(p: &Parsed) -> String {
    let Parsed { query, prefer_playlists, decade, language, trending } = p;
    let (d, l) = (opt(decade.as_deref()), opt(*language));
    format!("{query};{};{d};{l};{}", b(*prefer_playlists), b(*trending))
}

fn intent_text(i: &Intent) -> String {
    let era = i.era.map(|e| if e == Era::Old { "OLD" } else { "NEW" });
    [
        sorted(i.styles.iter().cloned()),
        sorted(i.excluded_styles.iter().cloned()),
        list(&i.excluded_terms),
        b(i.christian).into(),
        opt(i.language),
        opt(i.year),
        opt(era),
        b(i.best).into(),
        opt(i.count),
        opt(i.like_artist.as_deref()),
        i.clean_prompt.clone(),
        opt(i.era_range.as_ref().map(|r| format!("{}>{}", r.from, r.to))),
        b(i.secular).into(),
        b(i.faith_from_name).into(),
    ]
    .join(";")
}

fn one(name: &str, t: &str) -> String {
    match name {
        "from_text" => opt(style::from_text(t)),
        "styles_in" => list(style::styles_in(t)),
        "phrases_in" => list(style::phrases_in(t).into_iter().map(|(a, b)| format!("{a}>{b}"))),
        "without_styles" => style::without_styles(t),
        "umbrella" => list(style::umbrella_styles_in(t)),
        "from_genre" => {
            let GenreInfo { style, family } = style::from_genre(Some(t));
            format!("{};{}", opt(style), opt(family))
        }
        "learned_genre" => opt(style::learned_from_genre(Some(t))),
        "kids" => b(style::is_kids_content(t)).into(),
        "artist_name_style" => opt(style::from_artist_name(Some(t))),
        "sub_style_word" => b(style::is_sub_style_word(t)).into(),
        "christian" => b(genre_lane::says_christian(&[Some(t)])).into(),
        "faith_artist" => opt(genre_lane::faith_artist_text(Some(t))),
        "keyword_christian" => b(genre_lane::is_keyword_christian(Some(t), Some(t), None)).into(),
        "style_family" => opt(genre_lane::style_family(t)),
        "christian_genre" => b(genre_lane::is_christian_genre(t)).into(),
        "language" => opt(title_language::detect(t)),
        "live" => b(is_live(t, None)).into(),
        "key" => [
            no_repeat_key::of(t, Some("Juan Luis Guerra 4.40")),
            no_repeat_key::queue_of(t, Some(t)),
            no_repeat_key::version_of(t, Some("X")),
        ]
        .join("/"),
        "lead_in" => query::without_lead_in(t),
        "build" => parsed(&query::build(t)),
        "residual" => query::residual_beyond_category(t),
        "theme_only" => b(query::is_theme_only(t)).into(),
        "residual_words" => list(query::residual_words(t)),
        "name_residual" => query::name_residual(t),
        "solo" => opt(constraints::extract_solo_artist(t)),
        "intent" => intent_text(&intent::parse(t, YEAR)),
        "live_pref" => {
            let pref =
                live::preference(t).map(|p| if p == Pref::Live { "LIVE" } else { "NO_LIVE" });
            format!("{};{};{}", opt(pref), live::search_prompt(t), live::without_live_words(t))
        }
        "karaoke" => karaoke::parse(t, YEAR).map_or("~".into(), |a| {
            let words = list(&a.words);
            format!("{};{words};{};{}", a.subject, b(a.instrumental), b(a.style_only))
        }),
        "personal" => opt(personal::parse(t, YEAR).map(|k| match k {
            personal::Kind::MostPlayed => "MOST_PLAYED",
            personal::Kind::Discover => "DISCOVER",
        })),
        "spelling" => spelling::correct(t),
        "words" => words::normalize(t, YEAR),
        "era" => era::normalize(t),
        "moment" => format!("{}{}", b(moods::has_moment(t)), list(moods::moment_words(t))),
        "faith" => [
            moods::requires_christian_content(t),
            moods::looks_christian(t),
            moods::looks_christian_artist(t),
        ]
        .map(b)
        .concat(),
        "groups" => {
            let place = ["mexicana".to_string()];
            list(moods::concept_groups_for(t, &query::build(t), &place).into_iter().map(list))
        }
        "wants_instrumental" => [
            instrumental::wants_instrumental(t),
            instrumental::is_instrumental(t, None, &[t]),
            instrumental::is_instrumental(t, None, &[]),
        ]
        .map(b)
        .concat(),
        "titles" => {
            let version = b(titles::is_version_title(t));
            format!("{};{};{version}", titles::dedup_key(t, Some("Ab ")), titles::base_title_key(t))
        }
        "type_ahead" => list(type_ahead::candidates(t, 0).into_iter().map(|f| f.text)),
        "variants" => list(focus::artist_variants(t)),
        "evidence" => {
            let said = style::from_text(t);
            opt(said.and_then(|s| artist_style_memory::evidence_of(Some(t), None, s)))
        }
        "region" => format!("{}{}", list(region::group(t)), region::search_word(t)),
        other => panic!("unknown question {other}"),
    }
}

fn two(name: &str, x: &str, y: &str) -> String {
    match name {
        "refine" => {
            let first = refine::combine(Some(x), y, Some("Karol G"), false, YEAR);
            format!("{};{}", opt(first), opt(refine::combine(Some(x), y, None, true, YEAR)))
        }
        "list_answers" => {
            [false, true].map(|w| b(style_continuity::list_answers(x, y, w))).concat()
        }
        "playlist_matches" => {
            let i = intent::parse(y, YEAR);
            list(i.styles.iter().map(|s| b(intent::playlist_matches(x, s, i.christian, &[]))))
        }
        "score" => {
            let p = query::build(y);
            let score = matching::score(x, &p, &moods::concept_groups_for(y, &p, &[]));
            score.unwrap_or(-1).to_string()
        }
        "same_artist" => [same_name(x, y), artist_matches(x, y)].map(b).concat(),
        "style_query" => {
            let i = intent::parse(x, YEAR);
            let place = [y.to_string()];
            list(i.styles.iter().map(|s| opt(intent::style_query(&i, s, &place))))
        }
        "excluded" => b(intent::mentions_excluded(&intent::parse(x, YEAR), y)).into(),
        "names_only" => b(style::names_only(x, &style::styles_in(y))).into(),
        other => panic!("unknown question {other}"),
    }
}

fn many(name: &str, input: &[&str]) -> String {
    let (q, t, a) = (input[0], &input[1..9], &input[9..]);
    let song = |(i, (t, a)): (usize, (&&str, &&str))| Song {
        id: format!("s{i}"),
        title: t.to_string(),
        artists: vec![Artist { name: a.to_string(), id: None }],
        ..Song::default()
    };
    let songs: Vec<Song> = t.iter().zip(a).enumerate().map(song).collect();
    let id = |i: Option<usize>| opt(i.map(|i| songs[i].id.clone()));
    match name {
        "best_match" => id(titles::best_specific_match(q, &songs)),
        "exact_title" => id(titles::exact_title_match(q, &songs)),
        "dominant" => opt(titles::dominant_artist(&songs)),
        "hit" => ["", a[0]].map(|by| opt(titles::pick_search_hit(&songs, q, by))).concat(),
        "spaced" => {
            let by = |s: &Song| s.primary().map(String::from);
            list(ranking::spaced_by_artist(songs.clone(), by).into_iter().map(|s| s.id))
        }
        "karaoke_select" => {
            let ask = karaoke::parse(&format!("karaoke de {q}"), YEAR).expect("a karaoke");
            match karaoke::select(&ask, &songs, 10) {
                None => format!("~[]{}", karaoke::label(&ask, karaoke::Kind::Style, None, 40)),
                Some((kind, order)) => {
                    let best = &songs[order[0]].title;
                    let kind_name = format!("{kind:?}").to_uppercase();
                    let ids = list(order.iter().map(|i| &songs[*i].id));
                    format!("{kind_name}{ids}{}", karaoke::label(&ask, kind, Some(best), 40))
                }
            }
        }
        "category" => opt(moods::pick_category(t, q, &query::build(q), &[])),
        "ranked" => {
            let p = query::build(q);
            list(matching::ranked_indices(t, &p, &moods::concept_groups_for(q, &p, &[])))
        }
        "gate" | "gate_listed" => {
            let i = intent::parse(q, YEAR);
            let key = |n: usize| a[n].trim().to_lowercase();
            let mut k = Knowledge::default();
            for (n, text) in t.iter().enumerate().take(a.len()) {
                k.listeners.insert(key(n), n as i64 * 40);
                if n % 3 == 0 {
                    k.genres.insert(key(n), text.to_string());
                }
                if let Some(s) = style::from_text(text).filter(|_| n % 4 == 1) {
                    k.tags.insert(key(n), s.to_string());
                }
            }
            let credits: Vec<_> = songs
                .iter()
                .map(|s| (Some(s.title.clone()), vec![s.primary().map(String::from)]))
                .collect();
            let ids =
                |list: &[&str]| -> HashSet<String> { list.iter().map(|s| s.to_string()).collect() };
            let listed = ids(if name == "gate" { &[] } else { &["s2", "s3", "s4"] });
            let check = Check {
                intent: &i,
                verified: &listed,
                protected: &ids(&["s5"]),
                knowledge: &k,
                said: &style_continuity::said_styles(&credits, &i.styles),
            };
            let o = judge_with_fallback(&check, &songs, 6);
            let counts = [o.matched, o.unknown, o.off, o.unpopular, o.excluded, o.relaxed];
            let counts = counts.map(|n| n.to_string()).join(";");
            format!("{};{counts};{}", list(&o.kept), sorted(o.confirmed))
        }
        other => panic!("unknown question {other}"),
    }
}

#[test]
fn answers_what_android_answers() {
    // AURA_PARITY: a larger file made for one run.
    let path = std::env::var("AURA_PARITY")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/tests/parity.txt").into());
    let text = std::fs::read_to_string(path).expect("the answers of Android");
    let mut wrong: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let lines: Vec<&str> = text.lines().collect();
    let size = lines.len().div_ceil(std::thread::available_parallelism().map_or(1, usize::from));
    let bad: Vec<(&str, String)> = std::thread::scope(|scope| {
        let check = |line: &&'_ str| -> Option<(String, String)> {
            let mut parts = line.split('\u{1f}');
            let (name, input, expected) = (parts.next()?, parts.next()?, parts.next()?);
            let input: Vec<&str> = input.split('\u{1e}').collect();
            let got = match input[..] {
                [t] => one(name, t),
                [x, y] => two(name, x, y),
                _ => many(name, &input),
            };
            (got != expected).then(|| {
                (name.to_string(), format!("{input:?}\n    android {expected}\n    here    {got}"))
            })
        };
        let work: Vec<_> = lines
            .chunks(size.max(1))
            .map(|part| scope.spawn(move || part.iter().filter_map(check).collect::<Vec<_>>()))
            .collect();
        work.into_iter()
            .flat_map(|w| w.join().expect("no panic"))
            .map(|(n, t)| (&*n.leak(), t))
            .collect()
    });
    for (name, what) in bad {
        wrong.entry(name).or_default().push(what);
    }
    let report: String = wrong
        .iter()
        .map(|(name, all)| {
            format!("{name}: {} differ\n  {}\n", all.len(), all[..all.len().min(4)].join("\n  "))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{report}");
}
