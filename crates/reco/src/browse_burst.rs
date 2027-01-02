//! Tells browsing (skipping several songs in a few seconds) from disliking them. Port of
//! `reco/BrowseBurst.kt`.

use crate::song_chain::MIN_HEARD_MS;

const TRY_MS: i64 = 10_000;
const FROM_SKIP: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Normal,
    /// One more skip while browsing.
    BurstSkip,
    /// The song that ended the browsing.
    Stop,
}

impl Kind {
    pub fn weight(self) -> f64 {
        match self {
            Kind::Normal => 1.0,
            Kind::BurstSkip => 0.5,
            Kind::Stop => 2.0,
        }
    }

    /// How many times the counting memories learn from it.
    pub fn times(self, streak_before: u32) -> u32 {
        match self {
            Kind::Normal => 1,
            Kind::BurstSkip => u32::from(keeps_half(streak_before)),
            Kind::Stop => 2,
        }
    }
}

fn is_try(user_skip: bool, heard_ms: i64) -> bool {
    user_skip && (0..TRY_MS).contains(&heard_ms)
}

pub fn kind_of(streak_before: u32, user_skip: bool, natural: bool, heard_ms: i64) -> Kind {
    if is_try(user_skip, heard_ms) && streak_before + 1 >= FROM_SKIP {
        Kind::BurstSkip
    } else if (natural || heard_ms >= MIN_HEARD_MS) && streak_before >= FROM_SKIP {
        Kind::Stop
    } else {
        Kind::Normal
    }
}

pub fn keeps_half(streak_before: u32) -> bool {
    streak_before % 2 == 0
}

#[derive(Debug, Default)]
pub struct Tracker {
    streak: u32,
}

/// How a song ended.
#[derive(Debug, Clone, Copy)]
pub struct End {
    pub user_skip: bool,
    pub natural: bool,
    pub heard_ms: i64,
    /// The app moved on by itself (an error, a blocked song).
    pub neutral: bool,
}

impl Tracker {
    /// The kind of ending, and the streak it came after.
    pub fn on_ended(&mut self, end: End) -> (Kind, u32) {
        let before = self.streak;
        self.streak = if is_try(end.user_skip, end.heard_ms) {
            before + 1
        } else if end.neutral || (!end.natural && !end.user_skip) {
            if end.heard_ms >= MIN_HEARD_MS {
                0
            } else {
                before
            }
        } else {
            0
        };
        let kind = if end.neutral {
            Kind::Normal
        } else {
            kind_of(before, end.user_skip, end.natural, end.heard_ms)
        };
        (kind, before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_third_quick_skip_is_browsing_and_the_song_that_stays_counts_double() {
        let mut t = Tracker::default();
        let skip = End { user_skip: true, natural: false, heard_ms: 3_000, neutral: false };
        assert_eq!(t.on_ended(skip).0, Kind::Normal);
        assert_eq!(t.on_ended(skip).0, Kind::Normal);
        assert_eq!(t.on_ended(skip), (Kind::BurstSkip, 2));
        assert_eq!(
            t.on_ended(End { user_skip: false, natural: true, heard_ms: 200_000, neutral: false })
                .0,
            Kind::Stop
        );
        assert_eq!(t.on_ended(skip).0, Kind::Normal);
    }
}
