//! Snooze presets, in local time: later today, this evening, tomorrow morning, this weekend,
//! next week. Snoozes are local (pm-store `snoozes`), keyed by Message-ID so the vault can carry
//! them between Macs later.

use time::{Duration, OffsetDateTime, Time, UtcOffset, Weekday};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub label: &'static str,
    /// When, as the picker shows it ("Today 18:00", "Sat 09:00").
    pub when: String,
    /// Unix seconds.
    pub until: i64,
}

fn at(day: OffsetDateTime, h: u8) -> OffsetDateTime {
    day.replace_time(Time::from_hms(h, 0, 0).unwrap_or(Time::MIDNIGHT))
}

fn label(t: OffsetDateTime, now: OffsetDateTime) -> String {
    let d = if t.date() == now.date() {
        "Today".to_owned()
    } else if t.date() == now.date().next_day().unwrap_or(now.date()) {
        "Tomorrow".to_owned()
    } else {
        t.weekday().to_string()[..3].to_owned()
    };
    format!("{d} {:02}:{:02}", t.hour(), t.minute())
}

/// The presets for `now` (unix seconds) at `offset`. Ones in the past are left out.
pub fn presets(now: i64, offset: UtcOffset) -> Vec<Preset> {
    let Ok(n) = OffsetDateTime::from_unix_timestamp(now) else { return Vec::new() };
    let n = n.to_offset(offset);
    let mut out = Vec::new();
    let mut push = |label_text: &'static str, t: OffsetDateTime| {
        if t.unix_timestamp() > now + 60 && !out.iter().any(|p: &Preset| p.until == t.unix_timestamp()) {
            out.push(Preset { label: label_text, when: label(t, n), until: t.unix_timestamp() });
        }
    };
    // Later today: three hours on, rounded up to the hour, if that's still before 9 pm.
    let later = at(n, n.hour()) + Duration::hours(3) + if n.minute() > 0 { Duration::hours(1) } else { Duration::ZERO };
    if later.date() == n.date() && later.hour() < 21 {
        push("Later today", later);
    }
    push("This evening", at(n, 18));
    push("Tomorrow morning", at(n + Duration::days(1), 9));
    let days_to_sat = (Weekday::Saturday.number_days_from_monday() as i64 - n.weekday().number_days_from_monday() as i64).rem_euclid(7);
    if days_to_sat > 1 {
        push("This weekend", at(n + Duration::days(days_to_sat), 9));
    }
    let days_to_mon = (7 - n.weekday().number_days_from_monday() as i64).rem_euclid(7);
    push("Next week", at(n + Duration::days(if days_to_mon == 0 { 7 } else { days_to_mon }), 9));
    out
}

pub fn local_offset() -> UtcOffset {
    UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC)
}

/// "Snoozed until Tomorrow 09:00".
pub fn until_label(until: i64, now: i64, off: UtcOffset) -> String {
    let (Ok(t), Ok(n)) = (OffsetDateTime::from_unix_timestamp(until), OffsetDateTime::from_unix_timestamp(now)) else {
        return String::new();
    };
    label(t.to_offset(off), n.to_offset(off))
}

/// Parses a natural-language snooze time such as `"in 3h"`, `"in 45m"`, `"in 2d"`, `"mon 9am"`,
/// `"tomorrow 8am"`, `"18:00"`, `"6pm"`, `"later today"`, `"next week"`, or `"2026-12-12 09:00"`.
/// Returns `(formatted_when, unix_secs)` when valid and in the future.
pub fn parse_natural(input: &str, now: i64, off: UtcOffset) -> Option<(String, i64)> {
    let raw = input.trim().to_ascii_lowercase();
    if raw.is_empty() {
        return None;
    }
    let n = OffsetDateTime::from_unix_timestamp(now).ok()?.to_offset(off);

    // Preset phrases.
    for p in presets(now, off) {
        if p.label.to_ascii_lowercase().starts_with(&raw) && raw.len() >= 3 {
            return Some((p.when, p.until));
        }
    }

    // Relative: "in 3h", "in 30m", "in 2d", "in 1w" (or bare "3h", "30m").
    let rel = raw.strip_prefix("in ").unwrap_or(&raw).trim();
    if let Some(target) = parse_relative(rel, n) {
        let ts = target.unix_timestamp();
        if ts > now + 30 {
            return Some((label(target, n), ts));
        }
    }

    // Bare time today or tomorrow if already past: "6pm", "18:00", "9:30am".
    if let Some((h, m)) = parse_clock(&raw) {
        let mut t = n.replace_time(Time::from_hms(h, m, 0).ok()?);
        if t.unix_timestamp() <= now + 30 {
            t += Duration::days(1);
        }
        return Some((label(t, n), t.unix_timestamp()));
    }

    // "<day> [time]": "tomorrow 9am", "mon 9am", "sat 10:30", "fri 2pm".
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if let Some(&first) = parts.first() {
        let clock = parts.get(1).and_then(|s| parse_clock(s)).unwrap_or((9, 0));
        let target_date = if first == "today" {
            Some(n.date())
        } else if first == "tomorrow" || first == "tmrw" || first == "tom" {
            n.date().next_day()
        } else {
            parse_weekday(first).map(|wd| {
                let diff = (wd.number_days_from_monday() as i64 - n.weekday().number_days_from_monday() as i64).rem_euclid(7);
                let add = if diff == 0 { 7 } else { diff };
                (n + Duration::days(add)).date()
            })
        };
        if let Some(d) = target_date {
            let t = n.replace_date(d).replace_time(Time::from_hms(clock.0, clock.1, 0).ok()?);
            if t.unix_timestamp() > now + 30 {
                return Some((label(t, n), t.unix_timestamp()));
            }
        }
    }

    // ISO date + optional time: "2026-12-12" or "2026-12-12 09:00".
    if let Some(&first) = parts.first() {
        let dp: Vec<&str> = first.split('-').collect();
        if dp.len() == 3
            && let (Ok(y), Ok(mo), Ok(d)) = (dp[0].parse::<i32>(), dp[1].parse::<u8>(), dp[2].parse::<u8>())
            && let Ok(month) = time::Month::try_from(mo)
            && let Ok(date) = time::Date::from_calendar_date(y, month, d)
        {
            let clock = parts.get(1).and_then(|s| parse_clock(s)).unwrap_or((9, 0));
            let t = n.replace_date(date).replace_time(Time::from_hms(clock.0, clock.1, 0).ok()?);
            if t.unix_timestamp() > now + 30 {
                return Some((label(t, n), t.unix_timestamp()));
            }
        }
    }
    None
}

fn parse_relative(rel: &str, n: OffsetDateTime) -> Option<OffsetDateTime> {
    let (num_str, unit) = if let Some(s) = rel.strip_suffix("hours").or_else(|| rel.strip_suffix("hour")).or_else(|| rel.strip_suffix('h'))
    {
        (s.trim(), 'h')
    } else if let Some(s) = rel
        .strip_suffix("mins")
        .or_else(|| rel.strip_suffix("min"))
        .or_else(|| rel.strip_suffix("minutes"))
        .or_else(|| rel.strip_suffix('m'))
    {
        (s.trim(), 'm')
    } else if let Some(s) = rel.strip_suffix("days").or_else(|| rel.strip_suffix("day")).or_else(|| rel.strip_suffix('d')) {
        (s.trim(), 'd')
    } else {
        let s = rel.strip_suffix("weeks").or_else(|| rel.strip_suffix("week")).or_else(|| rel.strip_suffix('w'))?;
        (s.trim(), 'w')
    };
    let val: i64 = num_str.parse().ok()?;
    if val <= 0 || val > 365 {
        return None;
    }
    Some(match unit {
        'm' => n + Duration::minutes(val),
        'h' => n + Duration::hours(val),
        'd' => n + Duration::days(val),
        'w' => n + Duration::weeks(val),
        _ => return None,
    })
}

fn parse_clock(s: &str) -> Option<(u8, u8)> {
    let (s, pm, am) = if let Some(r) = s.strip_suffix("pm") {
        (r, true, false)
    } else if let Some(r) = s.strip_suffix("am") {
        (r, false, true)
    } else {
        (s, false, false)
    };
    let (mut h, m): (u8, u8) = if let Some((hs, ms)) = s.split_once(':') {
        (hs.parse().ok()?, ms.parse().ok()?)
    } else if pm || am {
        (s.parse().ok()?, 0)
    } else {
        return None;
    };
    if m > 59 {
        return None;
    }
    if pm {
        if !(1..=12).contains(&h) {
            return None;
        }
        if h < 12 {
            h += 12;
        }
    } else if am {
        if !(1..=12).contains(&h) {
            return None;
        }
        if h == 12 {
            h = 0;
        }
    } else if h > 23 {
        return None;
    }
    Some((h, m))
}

fn parse_weekday(s: &str) -> Option<Weekday> {
    match s {
        "mon" | "monday" => Some(Weekday::Monday),
        "tue" | "tues" | "tuesday" => Some(Weekday::Tuesday),
        "wed" | "wednesday" => Some(Weekday::Wednesday),
        "thu" | "thur" | "thurs" | "thursday" => Some(Weekday::Thursday),
        "fri" | "friday" => Some(Weekday::Friday),
        "sat" | "saturday" => Some(Weekday::Saturday),
        "sun" | "sunday" => Some(Weekday::Sunday),
        _ => None,
    }
}

/// Formats a timezone label for the Snooze submenu footer (e.g. `"UTC"` or `"UTC-5"`).
pub fn tz_label(off: UtcOffset) -> String {
    let secs = off.whole_seconds();
    if secs == 0 {
        return "UTC".into();
    }
    let sign = if secs >= 0 { '+' } else { '-' };
    let abs = secs.abs();
    let h = abs / 3600;
    let m = (abs % 3600) / 60;
    if m == 0 { format!("UTC{sign}{h}") } else { format!("UTC{sign}{h}:{m:02}") }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn presets_on_a_friday_morning() {
        // Fri 4 Dec 2026 09:41 UTC.
        let now = 1_796_377_260;
        let p = presets(now, UtcOffset::UTC);
        let labels: Vec<_> = p.iter().map(|p| (p.label, p.when.as_str())).collect();
        assert_eq!(
            labels,
            [
                ("Later today", "Today 13:00"),
                ("This evening", "Today 18:00"),
                ("Tomorrow morning", "Tomorrow 09:00"),
                ("Next week", "Mon 09:00"),
            ],
            "no 'This weekend' on a Friday: tomorrow is Saturday"
        );
        assert!(p.windows(2).all(|w| w[0].until < w[1].until));
    }

    #[test]
    fn presets_on_a_tuesday_night() {
        // Tue 1 Dec 2026 22:30 UTC: nothing more today.
        let now = 1_796_164_200;
        let p = presets(now, UtcOffset::UTC);
        let labels: Vec<_> = p.iter().map(|p| p.label).collect();
        assert_eq!(labels, ["Tomorrow morning", "This weekend", "Next week"]);
        assert_eq!(p[1].when, "Sat 09:00");
    }

    #[test]
    fn offsets_apply() {
        let now = 1_796_377_260; // 09:41 UTC = 04:41 at -05:00
        let p = presets(now, UtcOffset::from_hms(-5, 0, 0).unwrap_or(UtcOffset::UTC));
        assert_eq!(p[0].when, "Today 08:00");
    }

    #[test]
    fn natural_language_snooze_times_parse() {
        let now = 1_796_377_260; // Fri 4 Dec 2026 09:41 UTC
        let (lbl, ts) = parse_natural("in 3h", now, UtcOffset::UTC).unwrap();
        assert_eq!(lbl, "Today 12:41");
        assert_eq!(ts, now + 3 * 3600);
        let (lbl, _) = parse_natural("Mon 9am", now, UtcOffset::UTC).unwrap();
        assert_eq!(lbl, "Mon 09:00");
        let (lbl, _) = parse_natural("6pm", now, UtcOffset::UTC).unwrap();
        assert_eq!(lbl, "Today 18:00");
        let (lbl, _) = parse_natural("tomorrow 8:30am", now, UtcOffset::UTC).unwrap();
        assert_eq!(lbl, "Tomorrow 08:30");
        assert!(parse_natural("not a time", now, UtcOffset::UTC).is_none());
    }
}
