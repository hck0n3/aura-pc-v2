//! Days since the epoch to calendar dates and back, in the Gregorian calendar.

/// `(year, month, day)` of a day since the epoch.
pub fn civil(day: i64) -> (i64, i64, i64) {
    // Years counted from March, so the leap day is the last of its year.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1)
}

/// The day since the epoch of a date.
pub fn day_of(year: i64, month: i64, day: i64) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The same date a year before; 29 February becomes the 28th.
pub fn year_before(day: i64) -> i64 {
    let (y, m, d) = civil(day);
    let leap = civil(day_of(y - 1, 3, 1) - 1).2 == 29;
    day_of(y - 1, m, if (m, d) == (2, 29) && !leap { 28 } else { d })
}

/// 0 is Monday.
pub fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_and_come_back() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(day_of(2000, 2, 29), 11_016);
        for day in (-800_000..800_000).step_by(97) {
            let (y, m, d) = civil(day);
            assert_eq!(day_of(y, m, d), day);
        }
        assert_eq!(civil(year_before(day_of(2028, 2, 29))), (2027, 2, 28));
        assert_eq!(civil(year_before(day_of(2026, 12, 24))), (2025, 12, 24));
        assert_eq!(weekday(day_of(2026, 12, 24)), 3);
    }
}
