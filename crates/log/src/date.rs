use std::time::{SystemTime, UNIX_EPOCH};

/// Now, as [`date_time`].
pub fn now() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    date_time(now.unwrap_or_default().as_secs())
}

/// `2026-12-15 09:30:00`, from the seconds since 1970 (UTC).
pub fn date_time(secs: u64) -> String {
    let (days, time) = (secs / 86400, secs % 86400);
    // Years from March, so that the leap day is the last one; eras of 400.
    let z = days + 719_468;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = z / 146_097 * 400 + year_of_era + u64::from(month <= 2);
    let (h, min, s) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year}-{month:02}-{day:02} {h:02}:{min:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(date_time(0), "1970-01-01 00:00:00");
        assert_eq!(date_time(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(date_time(1_735_689_599), "2024-12-31 23:59:59");
        assert_eq!(date_time(1_735_689_600), "2025-01-01 00:00:00");
    }
}
