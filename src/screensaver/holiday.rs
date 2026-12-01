use super::sprite::{self, Rows};
use jiff::ToSpan;
use jiff::civil::Date;

#[derive(Clone, Copy, PartialEq)]
pub enum Holiday {
    Christmas,
    Halloween,
    Easter,
    NewYear,
}

impl Holiday {
    pub fn to_hat(self) -> Rows {
        match self {
            Holiday::Christmas => &sprite::SANTA_HAT,
            Holiday::Halloween => &sprite::WITCH_HAT,
            Holiday::Easter => &sprite::BUNNY_EARS,
            Holiday::NewYear => &sprite::PARTY_HAT,
        }
    }

    pub fn to_mini_hat(self) -> Rows {
        match self {
            Holiday::Christmas => &sprite::MINI_SANTA_HAT,
            Holiday::Halloween => &sprite::MINI_WITCH_HAT,
            Holiday::Easter => &sprite::MINI_BUNNY_EARS,
            Holiday::NewYear => &sprite::MINI_PARTY_HAT,
        }
    }

    pub fn to_ground(self) -> Rows {
        match self {
            Holiday::Halloween => &sprite::PUMPKIN,
            Holiday::Easter => &sprite::EGGS,
            Holiday::Christmas | Holiday::NewYear => &[],
        }
    }
}

pub fn get_today() -> Option<Holiday> {
    get_holiday(jiff::ZonedDateTime::now().date())
}

pub fn get_holiday(day: Date) -> Option<Holiday> {
    match (day.month(), day.day()) {
        (12, 1..=26) => Some(Holiday::Christmas),
        (10, 24..=31) => Some(Holiday::Halloween),
        (12, 31) | (1, 1..=2) => Some(Holiday::NewYear),
        _ => get_easter(day.year())
            .filter(|sunday| (sunday.saturating_sub(6.days())..=*sunday).contains(&day))
            .map(|_| Holiday::Easter),
    }
}

fn get_easter(year: i16) -> Option<Date> {
    let y = i32::from(year);
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    Date::new(year, i8::try_from(month).ok()?, i8::try_from(day).ok()?).ok()
}
