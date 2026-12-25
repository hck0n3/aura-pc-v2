//! Asks the smart queue the questions of `scripts/reco-parity/Engine.kt` and compares with what
//! Android's own code answered. Numbers may differ in the sixth decimal.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use aura_reco::affinity_engine::{build_profile, Followed, Inputs};
use aura_reco::artist_faith::{self, Evidence};
use aura_reco::artist_spacing;
use aura_reco::artist_taste_edits::{self, Edits};
use aura_reco::beats;
use aura_reco::browse_burst::{self, Kind};
use aura_reco::context_lane::{self as lane, Candidate, Lane, LangEvidence};
use aura_reco::context_pattern;
use aura_reco::context_profile;
use aura_reco::day_mix;
use aura_reco::discovery_plan;
use aura_reco::dislikes::Disliked;
use aura_reco::exact_style::Facts;
use aura_reco::hour_taste;
use aura_reco::music_style::{self, Styles};
use aura_reco::queue_model::{Features, Model, SIZE};
use aura_reco::quick_skip_log;
use aura_reco::route_taste::{self, Bias, Route};
use aura_reco::search_memory;
use aura_reco::seasonal_shelf;
use aura_reco::seed_artist_first;
use aura_reco::seed_song_faith::{Album, Chosen, Known, SeedSongFaith};
use aura_reco::session_moment::{self, Lead, Moment, Pace};
use aura_reco::session_style::{self, Play as Heard, Queued};
use aura_reco::soft_like_log;
use aura_reco::song_chain;
use aura_reco::song_map;
use aura_reco::style_continuity::{self, Override, Steer, Target, Verdict};
use aura_reco::suggestion_fit::{self, Profile};
use aura_reco::tail_rerank::{self, Slot};
use aura_reco::time_capsule;
use aura_reco::types::{Artist, Clock, Play, Prefs, Song};

const NOW: i64 = 1_790_000_000_000;

/// One question's arguments, read in order.
struct Args<'a>(RefCell<std::vec::IntoIter<&'a str>>);

impl<'a> Args<'a> {
    fn text(&self) -> &'a str {
        self.0.borrow_mut().next().expect("an argument")
    }
    fn maybe(&self) -> Option<String> {
        some(self.text())
    }
    fn yes(&self) -> bool {
        self.text() == "1"
    }
    fn num<T: std::str::FromStr>(&self) -> T {
        num(self.text())
    }
    fn list(&self) -> Vec<&'a str> {
        let t = self.text();
        if t.is_empty() {
            Vec::new()
        } else {
            t.split('|').collect()
        }
    }
    fn strings<C: FromIterator<String>>(&self) -> C {
        self.list().into_iter().map(String::from).collect()
    }
    fn maybes(&self) -> Vec<Option<String>> {
        self.list().into_iter().map(some).collect()
    }
    fn nums<T: std::str::FromStr>(&self) -> Vec<T> {
        self.list().into_iter().map(num).collect()
    }
    fn flags(&self) -> Vec<bool> {
        self.list().into_iter().map(|f| f == "1").collect()
    }
    fn rows(&self) -> Vec<Vec<&'a str>> {
        self.list().into_iter().map(|r| r.split(',').collect()).collect()
    }
    fn pairs(&self) -> HashMap<String, String> {
        self.rows().into_iter().map(|r| (r[0].into(), r[1].into())).collect()
    }
}

fn some(t: &str) -> Option<String> {
    (t != "~").then(|| t.to_owned())
}
fn num<T: std::str::FromStr>(t: &str) -> T {
    t.parse().unwrap_or_else(|_| panic!("a number: {t}"))
}
fn said(t: &str) -> Option<bool> {
    (t != "~").then(|| t == "1")
}
fn flag(b: bool) -> String {
    (if b { "1" } else { "0" }).into()
}
fn opt<T: ToString>(x: Option<T>) -> String {
    x.map_or("~".into(), |x| x.to_string())
}
fn opt_flag(x: Option<bool>) -> String {
    x.map_or("~".into(), flag)
}
fn join<T: ToString>(x: impl IntoIterator<Item = T>) -> String {
    x.into_iter().map(|x| x.to_string()).collect::<Vec<_>>().join("|")
}
fn sorted<T: Ord + ToString>(x: impl IntoIterator<Item = T>) -> String {
    let mut all: Vec<T> = x.into_iter().collect();
    all.sort();
    join(all)
}
fn pace(t: &str) -> Option<Pace> {
    match t {
        "FAST" => Some(Pace::Fast),
        "CALM" => Some(Pace::Calm),
        _ => None,
    }
}
fn maybe_num(t: &str) -> Option<f64> {
    some(t).map(|t| num(&t))
}
fn moment(m: Moment) -> &'static str {
    match m {
        Moment::Exercise => "EXERCISE",
        Moment::Party => "PARTY",
        Moment::Focus => "FOCUS",
        Moment::Relax => "RELAX",
    }
}
fn evidence(r: &[&str]) -> Evidence {
    Evidence {
        itunes_albums: said(r[0]),
        itunes_artist: said(r[1]),
        study: said(r[2]),
        music_brainz: said(r[3]),
        user: said(r[4]),
    }
}
fn heard(a: &Args) -> Vec<Heard> {
    let play = |r: Vec<&str>| Heard {
        id: r[0].into(),
        artist_key: some(r[1]),
        style: some(r[2]),
        family: some(r[3]),
        kept: r[4] == "1",
        chosen: r[5] == "1",
    };
    a.rows().into_iter().map(play).collect()
}
fn by(name: &str) -> Vec<Artist> {
    vec![Artist { id: None, name: name.into() }]
}

fn lanes(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "tier" => {
            let l = Lane {
                language: a.maybe(),
                mixed: a.yes(),
                christian: a.yes(),
                families: a.strings(),
                styles_known: a.yes(),
                family_from_seed: a.yes(),
            };
            let verdict = match a.text() {
                "MATCH" => Verdict::Match,
                "OFF" => Verdict::Off,
                _ => Verdict::Unknown,
            };
            let c = Candidate {
                verdict,
                language: LangEvidence { code: a.maybe(), strong: a.yes() },
                family: a.maybe(),
                christian: a.yes(),
                generic_unknown: a.yes(),
                language_only: a.yes(),
            };
            opt(lane::tier(&l, &c))
        }
        "context_language" => {
            let row = |r: Vec<&str>| LangEvidence { code: some(r[0]), strong: r[1] == "1" };
            let heard: Vec<_> = a.rows().into_iter().map(row).collect();
            let l = lane::context_language(&heard, a.num());
            format!("{},{},{}", opt(l.code), flag(l.mixed), flag(l.weak))
        }
        "few_known" => sorted(lane::few_known_styles(&a.maybes())),
        "family_hint" => sorted(lane::family_hint(&a.strings(), &a.maybes())),
        "circle_families" => {
            let row = |r: Vec<&str>| (vec![r[0].to_owned()], some(r[1]));
            let songs: Vec<_> = a.rows().into_iter().map(row).collect();
            sorted(lane::circle_families(&songs, &a.strings(), 8, 3, 0.6))
        }
        "cap_unproven" => {
            let tiers = tiers(a);
            join(lane::cap_unproven((0..tiers.len()).collect(), |i| tiers[*i], a.num()))
        }
        "choose" => join(lane::choose(&tiers(a), &a.flags(), a.num())),
        "weakest" => sorted(lane::weakest_to_drop(&a.nums::<u8>(), &a.flags(), a.num(), a.num())),
        "keep_style" => {
            let (tiers, start) = (tiers(a), a.flags());
            let (spare, hold) = (a.nums::<usize>(), a.yes());
            let from_start = |i: &usize| start.get(*i).copied().unwrap_or(i % 2 == 0);
            let tier = |i: &usize| tiers.get(*i).copied().flatten();
            join(lane::keep_style((0..tiers.len()).collect(), tier, from_start, &spare, hold))
        }
        _ => return None,
    })
}

fn tiers(a: &Args) -> Vec<Option<u8>> {
    a.list().into_iter().map(|t| (t != "~").then(|| num(t))).collect()
}
fn shares(a: &Args) -> HashMap<String, f64> {
    a.rows().into_iter().map(|r| (r[0].into(), num(r[1]))).collect()
}

fn patterns(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "pattern_shares" => {
            let shares = context_pattern::pattern_shares(&shares(a));
            join(shares.into_iter().map(|(s, n)| format!("{s},{n}")))
        }
        "seed_lanes" => join(context_pattern::seed_lanes(&shares(a), a.num())),
        "pattern" => {
            let (shares, songs) = (shares(a), a.rows());
            join(context_pattern::arrange(
                (0..songs.len()).collect(),
                &shares,
                |i| some(songs[*i][0]),
                |i| songs[*i][1] == "1",
                |i| some(songs[*i][2]),
            ))
        }
        "inherited" => {
            let seeds = a.maybes();
            let lanes =
                context_pattern::inherited_lanes(&seeds, &[a.strings(), a.strings(), a.strings()]);
            sorted(lanes.into_iter().map(|(k, v)| format!("{k},{v}")))
        }
        "study_artists" => join(context_pattern::study_artists(&a.strings::<Vec<_>>(), a.num())),
        "space" => {
            let singers = a.maybes();
            let lead: Vec<String> = a.strings();
            join(artist_spacing::space(
                (0..singers.len()).collect(),
                |i| singers[*i].clone(),
                &lead,
            ))
        }
        "cap_artist" => {
            let singers = a.maybes();
            let all = (0..singers.len()).collect();
            join(artist_spacing::cap_per_artist(all, |i: &usize| singers[*i].clone(), &a.strings()))
        }
        "profile" => {
            let genres = a.pairs();
            let song = |r: Vec<&str>| Song {
                title: r[0].into(),
                artists: r[1..].iter().flat_map(|n| by(n)).collect(),
                ..Song::default()
            };
            let pool: Vec<Song> = a.rows().into_iter().map(song).collect();
            let (artists, genre) = (a.strings::<Vec<_>>(), a.maybe());
            let Some(p) = context_profile::build(&pool, &genres) else { return Some("~".into()) };
            let mut out = vec![
                flag(p.active()),
                p.known_artists.to_string(),
                flag(p.spanish),
                p.coverage.to_string(),
                context_profile::steer_term(&p, &artists, genre.as_deref()).to_string(),
            ];
            for (g, share) in p.genre_share.iter().collect::<BTreeMap<_, _>>() {
                out.extend([g.to_string(), share.to_string()]);
            }
            out.push(sorted(p.artist_set.iter().cloned()));
            // The artists are joined on their own; an empty set adds nothing.
            out.retain(|x| !x.is_empty());
            join(out)
        }
        _ => return None,
    })
}

fn faith(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "faith_vote" => {
            let e = evidence(&a.rows()[0]);
            let genre = a.maybe();
            join([
                opt_flag(e.vote()),
                flag(e.only_hints()),
                flag(e.strong_conflict()),
                flag(e.search_vouch_revoked(genre.as_deref())),
                opt_flag(artist_faith::from_genre(genre.as_deref())),
            ])
        }
        "faith_circle" => {
            let circle: Vec<Evidence> = a.rows().iter().map(|r| evidence(r)).collect();
            opt_flag(artist_faith::of_circle(&circle))
        }
        "seed_song_faith" => {
            let votes: Vec<_> = a.list().into_iter().map(said).collect();
            let known = Known {
                corrected: votes[0],
                queue: votes[1],
                voted: votes[2],
                hint_only: a.yes(),
                secular_past: a.yes(),
            };
            let (title, album) = (a.text(), a.maybe());
            let row = |r: Vec<&str>| Album {
                title: r[0].into(),
                genre: some(r[1]),
                released: some(r[2]),
            };
            let albums: Vec<Album> = a.rows().into_iter().map(row).collect();
            let f = SeedSongFaith::new(&Chosen { title, album: album.as_deref() }, &known, &albums);
            let (title, album) = (a.text(), a.maybe());
            let guests: Vec<_> = a.list().into_iter().map(said).collect();
            let fits = f.fits(title, album.as_deref(), &guests);
            format!("{},{}", opt_flag(f.queue_christian), flag(fits))
        }
        _ => return None,
    })
}

fn session(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "joined" => sorted(session_style::joined(&heard(a), &a.strings())),
        "kept_seeds" => {
            join(session_style::kept_seeds(&heard(a), &a.strings(), &a.strings(), &a.strings()))
        }
        "drift_seed" => {
            let (kept, used): (Vec<_>, Vec<_>) = (a.strings(), a.strings());
            opt(session_style::drift_proof_seed(Some("now"), &kept, &used))
        }
        "off_style" => {
            let row = |r: Vec<&str>| Queued {
                id: r[0].into(),
                style: some(r[1]),
                own_artist: r[2] == "1",
            };
            let queued: Vec<Queued> = a.rows().into_iter().map(row).collect();
            sorted(session_style::off_style_queued(&queued, &a.strings()))
        }
        "skipped_style" => opt(session_style::skipped_style(&a.maybes(), &a.strings())),
        "hour_bucket" => hour_taste::bucket_of(a.num()).to_string(),
        "artist_first" => {
            let songs = a.rows();
            let styles: Vec<_> = songs.iter().map(|r| known_style(r[0])).collect();
            join(seed_artist_first::pick(
                (0..songs.len()).collect(),
                &a.strings(),
                |i| styles[*i],
                |i| songs[*i][1] == "1",
                |i| songs[*i][2] == "1",
            ))
        }
        "backing" => flag(seed_artist_first::is_backing_track(a.text(), a.maybe().as_deref())),
        "style_named" => {
            let (title, album) = (a.text(), a.maybe());
            let styles: Styles = a.strings();
            opt(seed_artist_first::style_named(title, album.as_deref(), &styles))
        }
        _ => return None,
    })
}

fn known_style(t: &str) -> Option<&'static str> {
    ["salsa", "bachata", "cumbia"].into_iter().find(|s| *s == t)
}

fn moments(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "moment" => {
            let mut tracker = session_moment::Tracker::default();
            join(a.rows().into_iter().map(|r| {
                tracker.on_song(pace(r[0]), r[1] == "1", num(r[2]), r[3] == "1", num(r[4]));
                opt(tracker.moment().map(moment))
            }))
        }
        "burst" => {
            let mut tracker = browse_burst::Tracker::default();
            join(a.rows().into_iter().map(|r| {
                let (kind, before) = tracker.on_ended(browse_burst::End {
                    user_skip: r[0] == "1",
                    natural: r[1] == "1",
                    heard_ms: num(r[2]),
                    neutral: r[3] == "1",
                });
                let kind = match kind {
                    Kind::Normal => "NORMAL",
                    Kind::BurstSkip => "BURST_SKIP",
                    Kind::Stop => "STOP",
                };
                format!("{kind},{before}")
            }))
        }
        "energy" => {
            let songs = a.rows();
            let (lead, night): (Vec<String>, _) = (a.strings(), a.yes());
            join(session_moment::arrange(
                (0..songs.len()).collect(),
                |i| session_moment::pace_step(pace(songs[*i][0])),
                |i| some(songs[*i][1]),
                |_| false,
                Lead { artists: &lead, tempo: None, night },
            ))
        }
        "tail" => {
            let size = a.num();
            let row = |r: Vec<&str>| Slot {
                index: num(r[0]),
                smart: r[1] == "1",
                fixed: r[2] == "1",
                drop: r[3] == "1",
                shift: num(r[4]),
            };
            let slots: Vec<Slot> = a.rows().into_iter().map(row).collect();
            match tail_rerank::plan(size, &slots, a.yes()) {
                Some(p) => join([p.reordered, p.dropped].into_iter().chain(p.target)),
                None => "~".into(),
            }
        }
        "pull_delta" => {
            let taste: Vec<Option<f64>> =
                a.list().into_iter().map(|t| some(t).map(|t| num(&t))).collect();
            let co = a.nums();
            tail_rerank::pull_delta(taste[0], taste[1], co[0], co[1]).to_string()
        }
        _ => return None,
    })
}

fn steering(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "picker" => {
            let learned: Vec<String> = a.strings();
            join(music_style::picker_order(learned.iter().map(String::as_str)))
        }
        "chosen_moment" => {
            let mut tracker = session_moment::Tracker::default();
            join(a.rows().into_iter().map(|r| {
                let (style, tempo, at) = (pace(r[0]), maybe_num(r[1]), num(r[5]));
                if r[6] == "~" {
                    let pace = session_moment::voted_pace(style, tempo);
                    tracker.on_song(pace, r[2] == "1", num(r[3]), r[4] == "1", at);
                } else {
                    let all = [Moment::Exercise, Moment::Party, Moment::Focus, Moment::Relax];
                    tracker.choose(all.into_iter().find(|m| moment(*m) == r[6]), at);
                }
                let now = tracker.moment();
                format!("{},{}", opt(now.map(moment)), opt(now.map(|m| m.fit(style, tempo))))
            }))
        }
        "tempo_of" => opt(session_moment::tempo_of(a.num(), a.num())),
        "artist_tempos" => {
            let rows: Vec<_> = a.rows().iter().map(|r| (some(r[0]), num(r[1]))).collect();
            let usual = session_moment::artist_tempos(rows.iter().map(|(n, t)| (n.as_deref(), *t)));
            sorted(usual.into_iter().map(|(n, t)| format!("{n},{t:?}")))
        }
        "tempos" => {
            let songs = a.rows();
            let lead: Vec<String> = a.strings();
            let (tempo, night) = (maybe_num(a.text()), a.yes());
            join(session_moment::arrange(
                (0..songs.len()).collect(),
                |i| maybe_num(songs[*i][0]),
                |i| some(songs[*i][1]),
                |i| songs[*i][2] == "1",
                Lead { artists: &lead, tempo, night },
            ))
        }
        "override" => {
            let target = Target { styles: a.strings(), ..Target::default() };
            let said = a.maybe().map(|s| match s.as_str() {
                "SIMILAR" => Override::Similar,
                "ANY" => Override::AnyStyle,
                _ => Override::Exact(s),
            });
            sorted(style_continuity::apply_override(target, said.as_ref()).styles)
        }
        "fence" => {
            let f = a.flags();
            format!("{:?}", style_continuity::fence_of(f[0], f[1], f[2], f[3])).to_uppercase()
        }
        "steer" => {
            let (kind, title, language) = (a.text(), a.text().to_owned(), a.maybe());
            let steer = match kind {
                "MOOD" => Steer::Mood(title),
                "ARTIST" => Steer::Artist(title),
                _ => Steer::Mix(title),
            };
            let search = style_continuity::steer_search(&steer, language.as_deref());
            format!("{},{}", opt(search.words), flag(search.proves_faith))
        }
        "beats" => {
            let (hops, period, noise): (i64, i64, i64) = (a.num(), a.num(), a.num());
            let mut x: i64 = a.num();
            let bass: Vec<f32> = (0..hops)
                .map(|i| {
                    x = (x * 1_103_515_245 + 12_345) & 0x7fff_ffff;
                    let since = i * 10 % period;
                    let pulse = (200 - since).max(0) as f64 / 4.0;
                    (-70.0 + pulse + ((x >> 16) % (noise + 1)) as f64) as f32
                })
                .collect();
            opt(beats::tempo(&bass, 10.0))
        }
        _ => return None,
    })
}

fn memories(name: &str, a: &Args) -> Option<String> {
    Some(match name {
        "model" => {
            let features = |r: &[&str]| -> Features {
                let mut x = [0.0; SIZE];
                assert_eq!(r.len(), SIZE);
                x.iter_mut().zip(r).for_each(|(x, t)| *x = num(t));
                x
            };
            let mut m = Model::default();
            for r in a.rows() {
                let x = features(&r[3..]);
                let judged = (r[2] == "1").then(|| m.prediction(&x));
                m.learn(&x, r[0] == "1", num(r[1]), judged);
            }
            let x = features(&a.rows()[0]);
            join([flag(m.trusted()), m.predict(&x).to_string(), m.ranks(&x).to_string()])
        }
        "memories" => {
            let (mut chain, mut route) = (Prefs::new(), Prefs::new());
            for r in a.rows() {
                let (next_id, at) = (format!("UC{}", r[3].trim().to_lowercase()), num(r[5]));
                song_chain::record(
                    &mut chain,
                    &song_chain::Heard { id: r[0], artist: Some(r[1]), artist_id: None },
                    &song_chain::Heard { id: r[2], artist: Some(r[3]), artist_id: Some(&next_id) },
                    at,
                );
                route_taste::record(&mut route, Route::Speaker, Some(r[3]), r[4] == "1", at);
            }
            let genres = a.pairs();
            let bias = Bias::now(&route, Route::Speaker, &genres);
            let learned = song_chain::learned_after(&chain, Some("s1"), Some("Ana"), NOW);
            let names = |x: &HashSet<String>| sorted(x.iter().cloned()).replace('|', ";");
            let mut out = vec![names(&learned.songs), names(&learned.artists)];
            out.extend(a.rows().into_iter().map(|r| {
                let lean = bias.as_ref().map_or(0.0, |b| b.lean(Some(r[1]), Some(r[2]), None));
                format!("{},{lean}", learned.ranks(r[0], &[r[1].to_owned()]))
            }));
            join(out)
        }
        "song_map" => {
            let row = |r: Vec<&str>| song_map::Play {
                song_id: r[0].into(),
                end_ms: num(r[1]),
                play_ms: num(r[2]),
            };
            let plays: Vec<_> = a.rows().into_iter().map(row).collect();
            let skip = |r: Vec<&str>| song_map::Skip { song_id: r[0].into(), at_ms: num(r[1]) };
            let skips: Vec<_> = a.rows().into_iter().map(skip).collect();
            let singers = (0..80).map(|i| (format!("s{i}"), format!("singer {}", i % 9))).collect();
            let map = song_map::train(&plays, &skips, &singers).unwrap_or_default();
            let last: Vec<_> =
                a.rows().into_iter().map(|r| (r[0].to_owned(), some(r[1]))).collect();
            let here = map.here(&last);
            join(
                a.rows().into_iter().map(|r| {
                    here.as_ref().map_or(0.0, |h| h.home_lift(r[0], some(r[1]).as_deref()))
                }),
            )
        }
        "taste" => taste(a),
        _ => return None,
    })
}

fn taste(a: &Args) -> String {
    let at = |t: &str| some(t).map(|t| num::<i64>(&t));
    let song = |r: Vec<&str>| Song {
        id: r[0].into(),
        title: r[1].into(),
        duration_secs: num(r[2]),
        liked: r[3] == "1",
        album_id: some(r[4]),
        saved_at_ms: at(r[5]),
        artists: r[6]
            .split(';')
            .filter_map(|x| x.split_once(':'))
            .map(|(id, name)| Artist { id: Some(id.into()), name: name.into() })
            .collect(),
        ..Song::default()
    };
    let songs: Vec<Song> = a.rows().into_iter().map(song).collect();
    let play = |r: Vec<&str>| Play {
        song: songs.iter().find(|s| s.id == r[0]).expect("a song").clone(),
        at_ms: num(r[1]),
        play_ms: num(r[2]),
    };
    let events: Vec<Play> = a.rows().into_iter().map(play).collect();
    let disliked = Disliked {
        songs: a.strings(),
        artists: a.strings(),
        albums: a.strings(),
        soft_songs: a.strings(),
        soft_artists: a.strings(),
        ..Disliked::default()
    };
    let quick = |r: Vec<&str>| quick_skip_log::Entry {
        song_id: r[0].into(),
        artist_id: some(r[1]),
        artist_name: some(r[2]),
        at_ms: num(r[3]),
        listened_ms: num(r[4]),
        duration_ms: num(r[5]),
    };
    let quick_skips = a.rows().into_iter().map(quick).collect();
    let soft = |r: Vec<&str>| soft_like_log::Entry {
        song_id: r[0].into(),
        artist_id: some(r[1]),
        artist_name: some(r[2]),
        at_ms: num(r[3]),
        source: soft_like_log::Source::Share,
    };
    let soft_likes = a.rows().into_iter().map(soft).collect();
    let follow = |r: Vec<&str>| Followed {
        artist: Artist { id: some(r[0]), name: r[1].into() },
        at_ms: at(r[2]),
    };
    let followed = a.rows().into_iter().map(follow).collect();
    let entry = |r: Vec<&str>| artist_taste_edits::Entry {
        id: some(r[0]),
        name: r[1].into(),
        at_ms: num(r[2]),
    };
    let edits = Edits {
        pins: a.rows().into_iter().map(entry).collect(),
        forgotten: a.rows().into_iter().map(entry).collect(),
    };
    let inputs = Inputs {
        events: &events,
        disliked_songs: songs.iter().filter(|s| disliked.songs.contains(&s.id)).cloned().collect(),
        disliked,
        artist_genres: a.pairs(),
        library: &songs[..8],
        followed,
        quick_skips,
        soft_likes,
        edits,
        ..Inputs::default()
    };
    let p = build_profile(inputs, Clock { now_ms: NOW, offset_ms: 0 });
    let names = [
        "Ana",
        "Beto",
        "Caro",
        "Dani",
        "Eva",
        "Fito",
        "Gala",
        "Hugo",
        " ANA ",
        "Marcos Witt",
        "Lilly Goodman",
    ];
    let scores = songs.iter().map(|s| p.score(s));
    let by_name = songs.iter().map(|s| p.score_names(&s.artist_names(), Some(&s.title)));
    let weights = names.iter().map(|n| p.artist_weight(n));
    let soft = songs.iter().map(|s| p.soft_penalty(Some(&s.id), &s.artists));
    join(scores.chain(by_name).chain(weights).chain(soft))
}

/// `title, artists, album`.
fn entries(a: &Args) -> Vec<Song> {
    let entry = |r: Vec<&str>| Song {
        title: r[0].into(),
        artists: r[1].split(';').flat_map(by).collect(),
        album_title: some(r[2]),
        ..Song::default()
    };
    a.rows().into_iter().map(entry).collect()
}

fn fit(a: &Args) -> String {
    let counted = |m: HashMap<String, String>| -> HashMap<_, _> {
        m.into_iter().map(|(k, v)| (k, [(v, 3)].into_iter().collect())).collect()
    };
    let flags = |m: HashMap<String, String>| -> HashMap<String, bool> {
        m.into_iter().map(|(k, v)| (k, v == "1")).collect()
    };
    let genres = a.pairs();
    let facts = Facts {
        styles: counted(a.pairs()),
        languages: counted(a.pairs()),
        tagged: a.pairs(),
        faith: artist_faith::Sources {
            itunes_albums: genres.clone(),
            study: flags(a.pairs()),
            music_brainz: flags(a.pairs()),
            ..Default::default()
        },
        genres,
        ..Facts::default()
    };
    let list = entries(a);
    let (kind, name, seed): (u8, _, _) = (a.num(), a.maybe(), entries(a));
    let taste = suggestion_fit::of_taste(&facts, &list);
    let p = match kind {
        0 => taste,
        1 => suggestion_fit::of_list(&facts, &list, name.as_deref()),
        _ => suggestion_fit::of_seed(&facts, &seed[0]).or_taste(&taste),
    };
    let p: Profile = match a.num::<u8>() {
        1 => p.without_language(),
        2 => p.faith_only(),
        _ => p,
    };
    let list = |x: Vec<String>| sorted(x).replace('|', ";");
    let mut out = vec![
        list(p.target.styles.iter().cloned().collect()),
        opt(p.target.language.clone()),
        flag(p.target.christian),
        flag(p.secular),
        list(p.languages.iter().flatten().cloned().collect()),
    ];
    out.extend(entries(a).iter().map(|s| {
        let verdict = match suggestion_fit::verdict(&p, &facts, s) {
            Verdict::Match => "MATCH",
            Verdict::Off => "OFF",
            Verdict::Unknown => "UNKNOWN",
        };
        format!("{verdict},{}", flag(suggestion_fit::surely_fits(&p, &facts, s)))
    }));
    join(out)
}

/// `id, title, artist`.
fn listed(a: &Args) -> Vec<Song> {
    let song = |r: Vec<&str>| Song {
        id: r[0].into(),
        title: r[1].into(),
        artists: by(r[2]),
        ..Song::default()
    };
    a.rows().into_iter().map(song).collect()
}

fn home(name: &str, a: &Args) -> Option<String> {
    let noon = |day: i64| Clock { now_ms: day * 86_400_000 + 43_200_000, offset_ms: 0 };
    Some(match name {
        "season" => {
            let season = seasonal_shelf::season_of(a.num(), a.yes());
            let taste = seasonal_shelf::share(a.num(), a.num());
            let searches = seasonal_shelf::queries(season, taste, a.yes());
            join(std::iter::once(season.key()).chain(searches))
        }
        "capsule" => {
            let clock = noon(a.num());
            let (then, last) =
                (time_capsule::one_year_ago(clock), time_capsule::last_year(clock).1);
            join([then.start, then.end, last.start, last.end])
        }
        "fit" => fit(a),
        "day_mix" => {
            let play = |r: Vec<&str>| Play {
                song: Song { id: r[0].into(), ..Song::default() },
                at_ms: num(r[1]),
                play_ms: 1,
            };
            let plays: Vec<Play> = a.rows().into_iter().map(play).collect();
            let clock = Clock { now_ms: NOW, offset_ms: 0 };
            let (day, hour) =
                (day_mix::of_this_day(&plays, clock), day_mix::of_this_hour(&plays, clock));
            format!("{},{}", day.join(";"), hour.join(";"))
        }
        "slow" => flag(day_mix::is_slow(Some(a.num()), Some(a.num()))),
        "weekly" => {
            let songs = listed(a);
            let keys = songs.iter().take(3).map(discovery_plan::song_key).collect();
            let (ids, artists): (HashSet<String>, HashSet<String>) = (a.strings(), a.strings());
            let kept = discovery_plan::weekly(&songs, &ids, &keys, |n| artists.contains(n));
            join(kept.into_iter().map(|i| &songs[i].id))
        }
        "fill" => {
            let songs = listed(a);
            let chosen = songs[..a.num()].to_vec();
            let filled = discovery_plan::fill(chosen, &songs, a.num(), Song::clone);
            join(filled.into_iter().map(|s| s.id))
        }
        "search" => {
            let mut prefs = Prefs::new();
            for r in a.rows() {
                let at = num(r[3]);
                if r[0] == "1" {
                    search_memory::opened(&mut prefs, r[1], some(r[2]).as_deref(), None, at);
                } else {
                    search_memory::searched(&mut prefs, r[1], at);
                }
            }
            let nobody = HashSet::new();
            let learned = search_memory::Learned::read(&prefs, &Disliked::default(), &nobody, NOW);
            let query = a.text();
            let suggested = learned.suggestions(query, a.strings());
            join(std::iter::once(search_memory::key(query)).chain(suggested))
        }
        _ => return None,
    })
}

/// Same words, and numbers within a millionth.
fn same(android: &str, here: &str) -> bool {
    let split = |t: &str| t.split(['|', ',']).map(String::from).collect::<Vec<_>>();
    let (x, y) = (split(android), split(here));
    x.len() == y.len()
        && x.iter().zip(&y).all(|(x, y)| {
            x == y
                || matches!((x.parse::<f64>(), y.parse::<f64>()), (Ok(x), Ok(y)) if (x - y).abs() < 1e-6)
        })
}

#[test]
fn the_smart_queue_answers_what_android_answers() {
    // AURA_ENGINE_PARITY: a larger file made for one run.
    let path = std::env::var("AURA_ENGINE_PARITY")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/tests/engine_parity.txt").into());
    let text = std::fs::read_to_string(path).expect("the answers of Android");
    let mut wrong: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('\u{1f}').collect();
        let [name, input, expected] = parts[..] else { panic!("a whole line: {line}") };
        let args = || Args(RefCell::new(input.split('\u{1e}').collect::<Vec<_>>().into_iter()));
        let got = [lanes, patterns, faith, session, moments, steering, memories, home]
            .iter()
            .find_map(|ask| ask(name, &args()))
            .unwrap_or_else(|| panic!("unknown question {name}"));
        if !same(expected, &got) {
            let input = input.replace('\u{1e}', " / ");
            wrong.entry(name).or_default().push(format!(
                "{}\n    android {expected}\n    here    {got}",
                input.chars().take(1200).collect::<String>()
            ));
        }
    }
    let report: String = wrong
        .iter()
        .map(|(n, all)| {
            format!("{n}: {} differ\n  {}\n", all.len(), all[..all.len().min(3)].join("\n  "))
        })
        .collect();
    assert!(wrong.is_empty(), "\n{report}");
}
