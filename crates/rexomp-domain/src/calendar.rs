//! UTC civil time from Unix milliseconds, for file names and the weekly done log (§6.1).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Utc {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
}

impl Utc {
    pub fn from_millis(ms: u64) -> Utc {
        let days = (ms / 86_400_000) as i64;
        let in_day = ms % 86_400_000;
        let (year, month, day) = Self::civil(days);
        Utc {
            year,
            month,
            day,
            hour: (in_day / 3_600_000) as u32,
            minute: (in_day / 60_000 % 60) as u32,
            second: (in_day / 1000 % 60) as u32,
            millis: (in_day % 1000) as u32,
        }
    }

    /// `20261130T225051123Z`: sorts like time, safe in file names.
    pub fn stamp(self) -> String {
        format!(
            "{:04}{:02}{:02}T{:02}{:02}{:02}{:03}Z",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millis
        )
    }

    /// Inverse of [`Self::stamp`].
    pub fn parse_stamp(stamp: &str) -> Option<u64> {
        let digits = stamp.strip_suffix('Z').filter(|digits| digits.is_ascii())?;
        let (date, time) = digits.split_once('T')?;
        if date.len() != 8 || time.len() != 9 {
            return None;
        }
        let number = |text: &str| text.parse::<u64>().ok();
        let year = i64::try_from(number(&date[..4])?).ok()?;
        let month = u32::try_from(number(&date[4..6])?).ok()?;
        let day = u32::try_from(number(&date[6..])?).ok()?;
        let days = u64::try_from(Self::days_from_civil(year, month, day)).ok()?;
        let (hour, minute) = (number(&time[..2])?, number(&time[2..4])?);
        let (second, millis) = (number(&time[4..6])?, number(&time[6..])?);
        Some(days * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1000 + millis)
    }

    /// Unix milliseconds of an RFC 3339 time, with any fraction and offset.
    pub fn parse_rfc3339(text: &str) -> Option<u64> {
        let text = Some(text).filter(|text| text.is_ascii())?;
        let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
        let part = |from: usize| u32::try_from(number(from, from + 2)?).ok();
        let days = Self::days_from_civil(number(0, 4)?, part(5)?, part(8)?);
        let seconds = i64::from(part(11)? * 3600 + part(14)? * 60 + part(17)?);
        let rest = text.get(19..)?;
        let zone = rest.find(['Z', 'z', '+', '-'])?;
        let digits = rest[..zone].trim_start_matches('.');
        let millis: i64 = format!("{digits:0<3}").get(..3)?.parse().ok()?;
        let offset = match rest.as_bytes()[zone] {
            b'Z' | b'z' => 0,
            sign => {
                let (hours, minutes) = rest[zone + 1..].split_once(':')?;
                let offset = hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60;
                if sign == b'-' { -offset } else { offset }
            }
        };
        u64::try_from((days * 86_400 + seconds - offset) * 1000 + millis).ok()
    }

    /// ISO 8601 week, `2026-W49`: weeks start on Monday and belong to the year of their Thursday.
    pub fn iso_week(ms: u64) -> String {
        let days = (ms / 86_400_000) as i64;
        // 1970-01-01 was a Thursday; Monday = 0.
        let weekday = (days + 3).rem_euclid(7);
        let thursday = days - weekday + 3;
        let (year, _, _) = Self::civil(thursday);
        let jan1 = Self::days_from_civil(year, 1, 1);
        let week = (thursday - jan1) / 7 + 1;
        format!("{year:04}-W{week:02}")
    }

    /// Howard Hinnant's days-to-civil algorithm.
    fn civil(days: i64) -> (i64, u32, u32) {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = yoe + era * 400 + i64::from(month <= 2);
        (year, month, day)
    }

    fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let yoe = year.rem_euclid(400);
        let month = i64::from(month);
        let mp = if month > 2 { month - 3 } else { month + 9 };
        let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }
}

#[cfg(test)]
mod tests {
    use super::Utc;

    const DAY: u64 = 86_400_000;

    fn at(year: i64, month: u32, day: u32) -> u64 {
        Utc::days_from_civil(year, month, day) as u64 * DAY
    }

    #[test]
    fn civil_time_and_stamp() {
        let utc = Utc::from_millis(at(2026, 11, 30) + 22 * 3_600_000 + 50 * 60_000 + 51_123);
        assert_eq!(utc.stamp(), "20261130T225051123Z");
        assert_eq!(Utc::from_millis(0).stamp(), "19700101T000000000Z");
        let ms = at(2026, 11, 30) + 81_051_123;
        assert_eq!(Utc::parse_stamp(&Utc::from_millis(ms).stamp()), Some(ms));
        assert_eq!(Utc::parse_stamp("2026113OT000000000Z"), None);
        assert_eq!(Utc::from_millis(at(2024, 2, 29)).day, 29);
    }

    #[test]
    fn rfc3339_times_keep_their_offset_and_milliseconds() {
        let nine = at(2026, 12, 29) + 9 * 3_600_000 + 53 * 60_000 + 19_000;
        for (text, millis) in [
            ("2026-12-29T09:53:19Z", 0),
            ("2026-12-29T10:53:19.7538+01:00", 753),
            ("2026-12-29T04:23:19.7-05:30", 700),
            ("2026-12-29T09:53:19.123456789Z", 123),
        ] {
            assert_eq!(Utc::parse_rfc3339(text), Some(nine + millis), "{text}");
        }
        for text in [
            "",
            "yesterday",
            "2026-12-29T09:53:19",
            "2026-12-29 at nine o'clock Z",
        ] {
            assert_eq!(Utc::parse_rfc3339(text), None, "{text}");
        }
    }

    #[test]
    fn iso_weeks_follow_their_thursday() {
        assert_eq!(Utc::iso_week(at(2026, 11, 30)), "2026-W49");
        assert_eq!(Utc::iso_week(at(2027, 1, 1)), "2026-W53");
        assert_eq!(Utc::iso_week(at(2024, 12, 30)), "2025-W01");
        assert_eq!(Utc::iso_week(at(2021, 1, 3)), "2020-W53");
        assert_eq!(Utc::iso_week(at(2021, 1, 4)), "2021-W01");
    }
}
