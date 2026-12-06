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

#[cfg(test)]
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
}
