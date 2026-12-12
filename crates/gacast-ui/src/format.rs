//! Small text helpers for views. Numbers live here, not in view files.

use schnellui::localization::Locale;

const SECS_PER_MIN: u64 = 60;
const SECS_PER_HOUR: u64 = 3_600;
const SECS_PER_DAY: u64 = 86_400;
const MS_PER_SEC: u64 = 1_000;

/// The language's way to write times and dates. Both languages count 24 hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
    /// `2026-11-10 14:05`.
    Iso,
    /// `10.11.2026 14:05`.
    German,
}

impl DateStyle {
    /// The style of the language of `locale`: German for `de`, the ISO form for the rest.
    #[must_use]
    pub fn of(locale: &Locale) -> Self {
        if locale.language() == "de" {
            Self::German
        } else {
            Self::Iso
        }
    }
}

/// A number with one decimal in the language's style: `3.9`, or in German `3,9`. The style is
/// the one of the dates, since both follow the language.
pub fn one_decimal(value: f32, style: DateStyle) -> String {
    let text = format!("{value:.1}");
    match style {
        DateStyle::Iso => text,
        DateStyle::German => text.replace('.', ","),
    }
}

/// A number with the digits it needs, at most two decimals: `14`, `0.9`, `1.25`, or in German
/// `0,9`.
pub fn number(value: f32, style: DateStyle) -> String {
    let fixed = format!("{value:.2}");
    let text = fixed.trim_end_matches('0').trim_end_matches('.');
    let text = if text.is_empty() || text == "-" {
        "0"
    } else {
        text
    };
    match style {
        DateStyle::Iso => text.to_owned(),
        DateStyle::German => text.replace('.', ","),
    }
}

/// The place or length of an audio clip: `m:ss`, or `h:mm:ss` from an hour on.
#[must_use]
pub fn clip_time(ms: u64) -> String {
    let secs = ms / MS_PER_SEC;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// A whole count with its thousands grouped, as the language writes them: `31,902` in English,
/// `31.902` in German. Counts under 10,000 stay as they are in German, as German typesetting
/// does.
#[must_use]
pub fn count(value: u64, style: DateStyle) -> String {
    let digits = value.to_string();
    let (mark, from) = match style {
        DateStyle::Iso => (',', 1_000),
        DateStyle::German => ('.', 10_000),
    };
    if value < from {
        return digits;
    }
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(mark);
        }
        out.push(digit);
    }
    out
}

/// `HH:MM` for a Matrix timestamp in milliseconds. 24 hours in every language.
///
/// The helpers here count in UTC. To show another zone, the caller adds the zone's offset to
/// the timestamp first, as [`crate::Ui::clock`] does.
pub fn clock(timestamp_ms: u64) -> String {
    let secs = timestamp_ms / MS_PER_SEC % SECS_PER_DAY;
    format!(
        "{:02}:{:02}",
        secs / SECS_PER_HOUR,
        secs % SECS_PER_HOUR / SECS_PER_MIN
    )
}

/// The civil date (year, month, day) of a Matrix timestamp in milliseconds, in UTC.
fn civil(timestamp_ms: u64) -> (i64, i64, i64) {
    let days = (timestamp_ms / MS_PER_SEC / SECS_PER_DAY) as i64;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The date of a Matrix timestamp in UTC: `2026-11-10` or, in German, `10.11.2026`.
pub fn date(timestamp_ms: u64, style: DateStyle) -> String {
    let (year, month, day) = civil(timestamp_ms);
    match style {
        DateStyle::Iso => format!("{year:04}-{month:02}-{day:02}"),
        DateStyle::German => format!("{day:02}.{month:02}.{year:04}"),
    }
}

/// Year, month (1 to 12) and day of a Matrix timestamp in UTC.
#[must_use]
pub fn day_parts(timestamp_ms: u64) -> (i64, i64, i64) {
    civil(timestamp_ms)
}

/// The weekday of a Matrix timestamp in UTC: 0 is Monday, 6 is Sunday.
#[must_use]
pub fn weekday(timestamp_ms: u64) -> u64 {
    // 1970-01-01 was a Thursday.
    (timestamp_ms / MS_PER_SEC / SECS_PER_DAY + 3) % 7
}

/// How long ago a message came, as the room list tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recency {
    /// The same UTC day as now: the list shows the time.
    Today,
    /// One to six days before today: the list shows the weekday.
    ThisWeek,
    /// Older, or after today: the list shows the day and the month.
    Older,
}

/// Where `timestamp_ms` lies before `now_ms`, by UTC days.
#[must_use]
pub fn recency(timestamp_ms: u64, now_ms: u64) -> Recency {
    let day = |ms: u64| ms / MS_PER_SEC / SECS_PER_DAY;
    let (then, now) = (day(timestamp_ms), day(now_ms));
    if then == now {
        Recency::Today
    } else if then < now && now - then < 7 {
        Recency::ThisWeek
    } else {
        Recency::Older
    }
}

/// Whether two Matrix timestamps fall on the same UTC day.
#[must_use]
pub fn same_day(a_ms: u64, b_ms: u64) -> bool {
    civil(a_ms) == civil(b_ms)
}

/// The date and the time of a Matrix timestamp in UTC: `2026-11-10 14:05` or, in German,
/// `10.11.2026 14:05`.
pub fn date_time_in(timestamp_ms: u64, style: DateStyle) -> String {
    format!("{} {}", date(timestamp_ms, style), clock(timestamp_ms))
}

/// `YYYY-MM-DD HH:MM` in UTC: the English style.
pub fn date_time(timestamp_ms: u64) -> String {
    date_time_in(timestamp_ms, DateStyle::Iso)
}

/// A homeserver address without its scheme, userinfo, and trailing slash.
pub fn host(homeserver: &str) -> &str {
    let rest = if homeserver
        .as_bytes()
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"))
    {
        &homeserver[8..]
    } else if homeserver
        .as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
    {
        &homeserver[7..]
    } else {
        homeserver
    };
    let rest = rest.trim_end_matches('/');
    // Strip any `user:pass@` authority prefix in the host segment so `https://trusted@evil.org`
    // shows `evil.org` rather than spoofing `trusted`.
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if let Some(at) = rest[..authority_end].rfind('@') {
        &rest[at + 1..]
    } else {
        rest
    }
}

/// An unread count for a badge: empty for none, "99+" past the cap.
pub fn badge(count: u32) -> String {
    capped(count, 99)
}

/// Like [`badge`] with a cap of 9, for the narrow sidebar rail.
pub fn badge_narrow(count: u32) -> String {
    capped(count, 9)
}

fn capped(count: u32, cap: u32) -> String {
    match count {
        0 => String::new(),
        n if n > cap => format!("{cap}+"),
        n => n.to_string(),
    }
}

/// Clears pixels outside the inscribed circle so a square avatar draws round.
/// Returns the input unchanged when its length does not match `width * height * 4`.
pub fn circle_mask(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = rgba.to_vec();
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return out;
    }
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let radius = cx.min(cy);
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let distance = (dx * dx + dy * dy).sqrt();
            // One pixel of edge falloff keeps the rim from stair-stepping.
            let cover = (radius - distance + 0.5).clamp(0.0, 1.0);
            let alpha = &mut out[(y * w + x) * 4 + 3];
            *alpha = (f32::from(*alpha) * cover).round() as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_times_read_as_minutes_and_seconds() {
        assert_eq!(clip_time(0), "0:00");
        assert_eq!(clip_time(65_400), "1:05");
        assert_eq!(clip_time(3_723_000), "1:02:03");
    }

    #[test]
    fn counts_group_thousands_the_language_way() {
        assert_eq!(count(999, DateStyle::Iso), "999");
        assert_eq!(count(31_902, DateStyle::Iso), "31,902");
        assert_eq!(count(1_234_567, DateStyle::Iso), "1,234,567");
        assert_eq!(count(4_218, DateStyle::German), "4218");
        assert_eq!(count(31_902, DateStyle::German), "31.902");
    }

    #[test]
    fn recency_goes_by_utc_days() {
        const DAY: u64 = 86_400_000;
        let now = 20_000 * DAY + 3_600_000;
        assert_eq!(recency(now - 1_000, now), Recency::Today);
        assert_eq!(recency(20_000 * DAY, now), Recency::Today);
        assert_eq!(recency(20_000 * DAY - 1, now), Recency::ThisWeek);
        assert_eq!(recency(now - 6 * DAY, now), Recency::ThisWeek);
        assert_eq!(recency(now - 7 * DAY, now), Recency::Older);
        assert_eq!(recency(now + DAY, now), Recency::Older);
    }

    #[test]
    fn clock_wraps_at_midnight() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(clock((13 * 3_600 + 5 * 60) * 1_000), "13:05");
        assert_eq!(clock(86_400_000 + 60_000), "00:01");
    }

    #[test]
    fn date_time_is_utc() {
        assert_eq!(date_time(0), "1970-01-01 00:00");
        assert_eq!(date_time(1_700_000_000_000), "2023-11-14 22:13");
        assert_eq!(date_time(951_782_400_000 + 60_000), "2000-02-29 00:01");
    }

    #[test]
    fn german_dates_are_day_first_with_dots() {
        let de = DateStyle::German;
        assert_eq!(date_time_in(0, de), "01.01.1970 00:00");
        assert_eq!(date_time_in(1_700_000_000_000, de), "14.11.2023 22:13");
        assert_eq!(
            date_time_in(951_782_400_000 + 60_000, de),
            "29.02.2000 00:01"
        );
        // 10 November 2026, 14:05 UTC.
        let ts = 1_794_319_500_000;
        assert_eq!(date(ts, de), "10.11.2026");
        assert_eq!(date_time_in(ts, de), "10.11.2026 14:05");
    }

    #[test]
    fn english_dates_keep_the_iso_form() {
        let ts = 1_794_319_500_000;
        assert_eq!(date(ts, DateStyle::Iso), "2026-11-10");
        assert_eq!(date_time_in(ts, DateStyle::Iso), "2026-11-10 14:05");
        assert_eq!(date_time(ts), "2026-11-10 14:05");
    }

    #[test]
    fn a_decimal_takes_the_comma_in_german() {
        assert_eq!(one_decimal(3.94, DateStyle::Iso), "3.9");
        assert_eq!(one_decimal(3.94, DateStyle::German), "3,9");
        assert_eq!(one_decimal(21.0, DateStyle::German), "21,0");
    }

    #[test]
    fn a_number_keeps_only_the_digits_it_needs() {
        assert_eq!(number(14.0, DateStyle::German), "14");
        assert_eq!(number(0.9, DateStyle::German), "0,9");
        assert_eq!(number(1.25, DateStyle::German), "1,25");
        assert_eq!(number(1.25, DateStyle::Iso), "1.25");
        assert_eq!(number(100.0, DateStyle::Iso), "100");
    }

    #[test]
    fn the_style_follows_the_language() {
        let de = Locale::parse("de-AT").unwrap();
        let en = Locale::parse("en-GB").unwrap();
        assert_eq!(DateStyle::of(&de), DateStyle::German);
        assert_eq!(DateStyle::of(&en), DateStyle::Iso);
    }

    #[test]
    fn the_clock_counts_24_hours_in_both_languages() {
        // 14:05 UTC reads 14:05, never 2:05 PM.
        assert_eq!(clock(14 * 3_600_000 + 5 * 60_000), "14:05");
        assert_eq!(clock(23 * 3_600_000 + 59 * 60_000), "23:59");
    }

    #[test]
    fn host_strips_scheme() {
        assert_eq!(host("https://matrix.example.org/"), "matrix.example.org");
        assert_eq!(host("HTTPS://matrix.example.org/"), "matrix.example.org");
        assert_eq!(host("https://trusted.org@evil.example/"), "evil.example");
        assert_eq!(
            host("http://user:pass@evil.example/path"),
            "evil.example/path"
        );
        assert_eq!(host("example.org"), "example.org");
    }

    #[test]
    fn badge_caps() {
        assert_eq!(badge(0), "");
        assert_eq!(badge(7), "7");
        assert_eq!(badge(250), "99+");
        assert_eq!(badge_narrow(12), "9+");
        assert_eq!(badge_narrow(9), "9");
    }

    #[test]
    fn mask_clears_corners_keeps_center() {
        let rgba = vec![255u8; 8 * 8 * 4];
        let out = circle_mask(&rgba, 8, 8);
        assert_eq!(out[3], 0);
        assert_eq!(out[(4 * 8 + 4) * 4 + 3], 255);
        assert_eq!(circle_mask(&[1, 2, 3], 8, 8), vec![1, 2, 3]);
    }
}
