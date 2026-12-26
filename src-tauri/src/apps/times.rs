//! Turns the times and days that apps show, like "Yesterday" and "9:05 pm", into real ones.
use chrono::{Datelike, Days, Local, NaiveDate, NaiveTime, TimeZone};

/// "9:05 pm", "21:05" or "09.05". Nothing else may stand next to it.
pub fn clock(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_lowercase().replace(['\u{202f}', '\u{a0}'], " ");
    let digits = text.trim_end_matches(|c: char| !c.is_ascii_digit());
    let half = text[digits.len()..].replace(['.', ' '], "");
    let (hour, minute) = digits.split_once([':', '.'])?;
    let minute = minute.split(':').next()?;
    if hour.is_empty() || hour.len() > 2 || minute.len() != 2 {
        return None;
    }
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    let hour = match half.as_str() {
        "" => hour,
        "am" => hour % 12,
        "pm" => hour % 12 + 12,
        _ => return None,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

/// "Today", "Monday", "12/06/2026", "12 June" or "June 12, 2026".
pub fn day(text: &str, today: NaiveDate, day_first: bool) -> Option<NaiveDate> {
    const TODAY: &[&str] = &["today", "hoy", "hoje", "heute", "aujourd'hui", "aujourd\u{2019}hui", "oggi", "आज"];
    const YESTERDAY: &[&str] = &["yesterday", "ayer", "ontem", "gestern", "hier", "ieri", "कल", "बीता कल"];
    const DAYS: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let text = text.trim().to_lowercase();
    if text.is_empty() || text.chars().count() > 40 {
        return None;
    }
    if TODAY.contains(&text.as_str()) {
        return Some(today);
    }
    if YESTERDAY.contains(&text.as_str()) {
        return today.checked_sub_days(Days::new(1));
    }
    let short = |word: &str, long: &str| word.len() >= 3 && long.starts_with(word);
    if let Some(place) = DAYS.iter().position(|d| short(text.as_str(), d)) {
        let back = (today.weekday().num_days_from_monday() as u64 + 7 - place as u64) % 7;
        return today.checked_sub_days(Days::new(if back == 0 { 7 } else { back }));
    }
    let parts: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).collect();
    // The name of the day says nothing more
    let parts: Vec<&str> = parts.into_iter().filter(|p| !DAYS.iter().any(|d| short(p, d))).collect();
    let month = parts.iter().position(|p| p.is_ascii() && p.get(..3).is_some_and(|m| MONTHS.contains(&m)));
    let numbers: Vec<i32> =
        parts.iter().filter_map(|p| p.trim_end_matches(|c: char| c.is_alphabetic()).parse().ok()).collect();
    let past = |year: Option<i32>, month: u32, day: u32| {
        let date = NaiveDate::from_ymd_opt(year.unwrap_or(today.year()), month, day)?;
        // Without a year it is the last one that fits
        if year.is_none() && date > today { date.with_year(today.year() - 1) } else { Some(date) }
    };
    if let Some(at) = month {
        let month = MONTHS.iter().position(|m| parts[at].starts_with(m))? as u32 + 1;
        return match numbers[..] {
            [day] if parts.len() == 2 => past(None, month, day as u32),
            [day, year] if year > 1900 && parts.len() == 3 => past(Some(year), month, day as u32),
            _ => None,
        };
    }
    if parts.len() != 3 || numbers.len() != 3 {
        return None;
    }
    let full = |year: i32| if year < 100 { year + 2000 } else { year };
    match numbers[..] {
        [year, month, day] if year > 1900 => NaiveDate::from_ymd_opt(year, month as u32, day as u32),
        [a, b, year] => {
            let (day, month) = if a > 12 || b <= 12 && day_first { (a, b) } else { (b, a) };
            NaiveDate::from_ymd_opt(full(year), month as u32, day as u32)
        }
        _ => None,
    }
}

/// If "03/04/2026" is the third of April. Apps never say, but their days only go forward and never past today.
pub fn is_day_first(days: &[&str], today: NaiveDate) -> bool {
    let wrong = |day_first: bool| {
        let mut before = NaiveDate::MIN;
        let mut wrong = 0;
        for date in days.iter().filter_map(|d| day(d, today, day_first)) {
            wrong += usize::from(date > today) + usize::from(date < before);
            before = date;
        }
        wrong
    };
    match wrong(true).cmp(&wrong(false)) {
        std::cmp::Ordering::Less => true,
        std::cmp::Ordering::Greater => false,
        std::cmp::Ordering::Equal => !system_is_month_first(),
    }
}

fn system_is_month_first() -> bool {
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWN.get_or_init(|| super::system::region().is_some_and(|region| region.eq_ignore_ascii_case("US")))
}

/// In milliseconds since 1970, like everywhere in the app.
pub fn moment(date: NaiveDate, time: NaiveTime) -> i64 {
    Local.from_local_datetime(&date.and_time(time)).earliest().map_or(0, |t| t.timestamp_millis())
}

pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// People write their names and messages in all kinds of letters, and each one is tried as a day.
    #[test]
    fn fancy_letters_are_no_day() {
        for text in ["𝐑𝐚𝐣 𝐊", "𝐆𝐮𝐲𝐬, WHAT", "👍🏅", "ñandú 3", "дек 12", "12 𝐉𝐚𝐧", "é", "日曜日"] {
            assert_eq!(day(text, today(), true), None, "{text}");
            assert_eq!(clock(text), None, "{text}");
        }
    }

    #[test]
    fn times_are_understood() {
        let time = |h, m| NaiveTime::from_hms_opt(h, m, 0);
        for (text, h, m) in [
            ("9:05 pm", 21, 5),
            ("12:10 am", 0, 10),
            ("12:10 PM", 12, 10),
            ("21:05", 21, 5),
            ("9:05\u{202f}p.m.", 21, 5),
        ] {
            assert_eq!(clock(text), time(h, m), "{text}");
        }
        for text in ["", "9:5", "at 9:05", "9:05 bus", "25:10", "12:30-13:00", "3.5", "10:20 x"] {
            assert_eq!(clock(text), None, "{text}");
        }
    }

    #[test]
    fn days_are_understood() {
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d);
        // A Saturday
        let today = date(2026, 12, 26).unwrap();
        for (text, expected) in [
            ("Today", date(2026, 12, 26)),
            ("YESTERDAY", date(2026, 12, 25)),
            ("Monday", date(2026, 12, 21)),
            ("Saturday", date(2026, 12, 19)),
            ("12/06/2026", date(2026, 6, 12)),
            ("12/25/2026", date(2026, 12, 25)),
            ("2026-12-24", date(2026, 12, 24)),
            ("24 December 2026", date(2026, 12, 24)),
            ("Thursday, December 24th", date(2026, 12, 24)),
            ("28 Dec", date(2025, 12, 28)),
            ("Thu, Dec 24", date(2026, 12, 24)),
            ("5 new messages", None),
            ("may I come in", None),
            ("mon ami est la", None),
            ("Unread messages", None),
        ] {
            assert_eq!(day(text, today, true), expected, "{text}");
        }
        assert!(!is_day_first(&["12/01/2026", "12/02/2026", "12/05/2026"], today));
        assert!(is_day_first(&["01/11/2026", "15/11/2026", "02/12/2026"], today));
    }
}
