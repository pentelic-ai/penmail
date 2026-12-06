//! RFC 5545 iCalendar (`.ics`) invite parsing and RSVP reply generation.

use serde::{Deserialize, Serialize};

use crate::Address;

/// Attendee response status (`PARTSTAT`) on a calendar invite.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RsvpStatus {
    #[default]
    NeedsAction,
    Accepted,
    Tentative,
    Declined,
}

impl RsvpStatus {
    pub const fn partstat(self) -> &'static str {
        match self {
            Self::NeedsAction => "NEEDS-ACTION",
            Self::Accepted => "ACCEPTED",
            Self::Tentative => "TENTATIVE",
            Self::Declined => "DECLINED",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::NeedsAction => "Needs RSVP",
            Self::Accepted => "Accepted",
            Self::Tentative => "Tentative",
            Self::Declined => "Declined",
        }
    }

    pub const fn verb(self) -> &'static str {
        match self {
            Self::NeedsAction => "Pending",
            Self::Accepted => "Accepted",
            Self::Tentative => "Tentative",
            Self::Declined => "Declined",
        }
    }

    pub fn parse_partstat(s: &str) -> Self {
        match s.trim().to_ascii_uppercase().as_str() {
            "ACCEPTED" => Self::Accepted,
            "TENTATIVE" => Self::Tentative,
            "DECLINED" => Self::Declined,
            _ => Self::NeedsAction,
        }
    }
}

/// A parsed `VEVENT` from an incoming `text/calendar` part or `.ics` attachment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarInvite {
    pub uid: String,
    pub summary: String,
    /// Event start in Unix seconds (local or UTC as encoded in the ICS).
    pub dtstart: Option<i64>,
    /// Event end in Unix seconds.
    pub dtend: Option<i64>,
    pub all_day: bool,
    /// Display timezone label (e.g. `"EST"`, `"UTC"`).
    pub tz_label: Option<String>,
    pub location: Option<String>,
    pub organizer: Option<Address>,
    pub attendees: Vec<Address>,
    /// iTIP method (`REQUEST`, `CANCEL`, `REPLY`, ...).
    pub method: Option<String>,
    pub status: RsvpStatus,
    /// Raw `.ics` source for saving or opening in macOS Calendar.
    pub raw_ics: String,
}

impl CalendarInvite {
    /// Parses the first `VEVENT` in an RFC 5545 `VCALENDAR` payload.
    pub fn parse_ics(ics: &str) -> Option<Self> {
        let unfolded = unfold_lines(ics);
        let mut method: Option<String> = None;
        let mut in_event = false;
        let mut found_event = false;
        let mut uid = String::new();
        let mut summary = String::new();
        let mut dtstart = None;
        let mut dtend = None;
        let mut all_day = false;
        let mut tz_label: Option<String> = None;
        let mut location = None;
        let mut organizer = None;
        let mut attendees = Vec::new();
        let mut status = RsvpStatus::NeedsAction;
        let mut any_needs_action = false;

        for line in unfolded {
            let trimmed = line.trim();
            if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
                in_event = true;
                found_event = true;
                continue;
            }
            if trimmed.eq_ignore_ascii_case("END:VEVENT") {
                break;
            }
            let Some((left, value)) = split_prop(trimmed) else { continue };
            let (name, params) = split_params(left);
            if !in_event {
                if name.eq_ignore_ascii_case("METHOD") {
                    method = Some(value.trim().to_ascii_uppercase());
                }
                continue;
            }
            match name.to_ascii_uppercase().as_str() {
                "UID" => uid = unescape_ics(value),
                "SUMMARY" => summary = unescape_ics(value),
                "LOCATION" => {
                    let loc = unescape_ics(value);
                    if !loc.is_empty() {
                        location = Some(loc);
                    }
                }
                "DTSTART" => {
                    let (ts, is_all_day, tz) = parse_ics_datetime(value, &params);
                    dtstart = ts;
                    all_day = is_all_day;
                    if tz.is_some() {
                        tz_label = tz;
                    }
                }
                "DTEND" => {
                    let (ts, _, tz) = parse_ics_datetime(value, &params);
                    dtend = ts;
                    if tz_label.is_none() {
                        tz_label = tz;
                    }
                }
                "ORGANIZER" => {
                    organizer = parse_cal_address(value, &params);
                }
                "ATTENDEE" => {
                    if let Some(addr) = parse_cal_address(value, &params) {
                        attendees.push(addr);
                    }
                    if let Some(ps) = find_param(&params, "PARTSTAT") {
                        let parsed = RsvpStatus::parse_partstat(ps);
                        if parsed == RsvpStatus::NeedsAction {
                            any_needs_action = true;
                            status = RsvpStatus::NeedsAction;
                        } else if !any_needs_action && status == RsvpStatus::NeedsAction {
                            status = parsed;
                        }
                    }
                }
                _ => {}
            }
        }

        if !found_event {
            return None;
        }
        if summary.is_empty() {
            summary = "Calendar invitation".into();
        }
        Some(Self {
            uid,
            summary,
            dtstart,
            dtend,
            all_day,
            tz_label,
            location,
            organizer,
            attendees,
            method,
            status,
            raw_ics: ics.to_owned(),
        })
    }

    /// Returns `(weekday_short, day_two_digits)`, e.g. `("Mon", "07")`.
    pub fn day_badge(&self) -> (String, String) {
        let Some(ts) = self.dtstart else {
            return ("EVT".into(), "--".into());
        };
        let dt = CivilDateTime::from_unix(ts);
        (dt.weekday_short().to_owned(), format!("{:02}", dt.day))
    }

    /// Formats the compact single-line calendar metadata shown under the title, e.g.
    /// `"Mon, Dec 7 · 10:00 - 10:30 AM EST · Google Meet · 4 guests"`.
    pub fn summary_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(start) = self.dtstart {
            let s = CivilDateTime::from_unix(start);
            parts.push(format!("{}, {} {}", s.weekday_short(), s.month_short(), s.day));
            if self.all_day {
                parts.push("All day".into());
            } else {
                let end_dt = self.dtend.map(CivilDateTime::from_unix);
                let tz = self.tz_label.as_deref().unwrap_or("UTC");
                let time_str = match end_dt {
                    Some(e) => {
                        let show_start_mer = (e.hour >= 12) != (s.hour >= 12);
                        format!("{} - {} {tz}", fmt_12h(s, show_start_mer), fmt_12h(e, true))
                    }
                    None => format!("{} {tz}", fmt_12h(s, true)),
                };
                parts.push(time_str);
            }
        }
        if let Some(loc) = &self.location
            && !loc.is_empty()
        {
            parts.push(loc.clone());
        }
        if !self.attendees.is_empty() {
            let n = self.attendees.len();
            parts.push(format!("{n} guest{}", if n == 1 { "" } else { "s" }));
        }
        parts.join(" · ")
    }

    /// Subject line for an RSVP reply message.
    pub fn reply_subject(&self, status: RsvpStatus) -> String {
        format!("{}: {}", status.verb(), self.summary)
    }

    /// Plain-text body for an RSVP reply message.
    pub fn reply_body(&self, status: RsvpStatus) -> String {
        let mut out = format!("{} invitation: {}\n", status.verb(), self.summary);
        let line = self.summary_line();
        if !line.is_empty() {
            out.push_str(&line);
            out.push('\n');
        }
        out
    }

    /// Generates an RFC 5545 `METHOD:REPLY` iCalendar payload for the RSVP response.
    pub fn reply_ics(&self, attendee_email: &str, attendee_name: Option<&str>, status: RsvpStatus, now_ts: i64) -> String {
        let dtstamp = fmt_ics_utc(now_ts);
        let mut lines = vec![
            "BEGIN:VCALENDAR".to_owned(),
            "VERSION:2.0".to_owned(),
            "PRODID:-//Pentelic//Penmail//EN".to_owned(),
            "METHOD:REPLY".to_owned(),
            "BEGIN:VEVENT".to_owned(),
            format!("UID:{}", self.uid),
            format!("DTSTAMP:{dtstamp}"),
            format!("SUMMARY:{}", escape_ics(&self.summary)),
        ];
        if let Some(s) = self.dtstart {
            lines.push(format!("DTSTART:{}", fmt_ics_utc(s)));
        }
        if let Some(e) = self.dtend {
            lines.push(format!("DTEND:{}", fmt_ics_utc(e)));
        }
        if let Some(org) = &self.organizer {
            lines.push(format!("ORGANIZER:mailto:{}", org.email));
        }
        let cn = attendee_name.filter(|n| !n.trim().is_empty()).map(|n| format!(";CN={n}")).unwrap_or_default();
        lines.push(format!("ATTENDEE;PARTSTAT={}{cn}:mailto:{attendee_email}", status.partstat()));
        lines.push("END:VEVENT".to_owned());
        lines.push("END:VCALENDAR".to_owned());
        lines.join("\r\n") + "\r\n"
    }
}

#[derive(Clone, Copy)]
struct CivilDateTime {
    year: i64,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
    second: u8,
    /// 0 = Thu (1970-01-01), converted to 0 = Sun..6 = Sat.
    weekday: u8,
}

impl CivilDateTime {
    fn from_unix(ts: i64) -> Self {
        let days = ts.div_euclid(86_400);
        let secs = ts.rem_euclid(86_400);
        // Howard Hinnant's civil_from_days.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = y + i64::from(m <= 2);
        let weekday = (days + 4).rem_euclid(7) as u8; // 0 = Sun .. 6 = Sat
        Self {
            year,
            month: m as u8,
            day: d as u8,
            hour: (secs / 3600) as u8,
            minute: ((secs % 3600) / 60) as u8,
            second: (secs % 60) as u8,
            weekday,
        }
    }

    fn weekday_short(self) -> &'static str {
        const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        DAYS[(self.weekday as usize) % 7]
    }

    fn month_short(self) -> &'static str {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        MONTHS[self.month.saturating_sub(1) as usize % 12]
    }
}

fn fmt_12h(dt: CivilDateTime, show_meridiem: bool) -> String {
    let h24 = dt.hour;
    let h12 = match h24 % 12 {
        0 => 12,
        h => h,
    };
    let mer = if h24 >= 12 { "PM" } else { "AM" };
    if show_meridiem { format!("{h12}:{:02} {mer}", dt.minute) } else { format!("{h12}:{:02}", dt.minute) }
}

fn fmt_ics_utc(ts: i64) -> String {
    let dt = CivilDateTime::from_unix(ts);
    format!("{:04}{:02}{:02}T{:02}{:02}{:02}Z", dt.year, dt.month, dt.day, dt.hour, dt.minute, dt.second)
}

fn unfold_lines(ics: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw_line in ics.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t'))
            && let Some(prev) = out.last_mut()
        {
            prev.push_str(rest);
            continue;
        }
        out.push(line.to_owned());
    }
    out
}

fn split_prop(line: &str) -> Option<(&str, &str)> {
    let mut in_quotes = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => return Some((&line[..idx], &line[idx + 1..])),
            _ => {}
        }
    }
    None
}

fn split_params(left: &str) -> (&str, Vec<(&str, &str)>) {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_quotes = false;
    for (idx, ch) in left.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&left[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&left[start..]);
    let name = parts.first().copied().unwrap_or("");
    let params = parts
        .iter()
        .skip(1)
        .filter_map(|p| {
            let (k, v) = p.split_once('=')?;
            Some((k.trim(), v.trim().trim_matches('"')))
        })
        .collect();
    (name, params)
}

fn find_param<'a>(params: &[(&'a str, &'a str)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| *v)
}

fn parse_cal_address(value: &str, params: &[(&str, &str)]) -> Option<Address> {
    let email = value.trim().strip_prefix("mailto:").or_else(|| value.trim().strip_prefix("MAILTO:")).unwrap_or(value.trim());
    if !email.contains('@') {
        return None;
    }
    let name = find_param(params, "CN");
    Some(Address::new(name, email))
}

fn short_tz(tzid: &str) -> String {
    match tzid {
        "America/New_York" | "US/Eastern" | "Eastern Standard Time" => "EST".into(),
        "America/Chicago" | "US/Central" | "Central Standard Time" => "CST".into(),
        "America/Denver" | "US/Mountain" | "Mountain Standard Time" => "MST".into(),
        "America/Los_Angeles" | "US/Pacific" | "Pacific Standard Time" => "PST".into(),
        "Europe/London" | "GMT Standard Time" => "GMT".into(),
        "Europe/Berlin" | "Europe/Paris" => "CET".into(),
        other => other.rsplit('/').next().unwrap_or(other).replace('_', " "),
    }
}

fn parse_ics_datetime(value: &str, params: &[(&str, &str)]) -> (Option<i64>, bool, Option<String>) {
    let v = value.trim();
    let tz = find_param(params, "TZID").map(short_tz);
    let is_utc = v.ends_with('Z');
    let digits = v.trim_end_matches('Z');
    if digits.len() == 8 && digits.chars().all(|c| c.is_ascii_digit()) {
        let ts = parse_ymd_hms(digits, "000000");
        return (ts, true, tz);
    }
    if let Some((date_part, time_part)) = digits.split_once('T')
        && date_part.len() == 8
        && time_part.len() >= 6
    {
        let ts = parse_ymd_hms(date_part, &time_part[..6]);
        let label = tz.or_else(|| is_utc.then(|| "UTC".into()));
        return (ts, false, label);
    }
    (None, false, tz)
}

fn parse_ymd_hms(d: &str, t: &str) -> Option<i64> {
    let year: i64 = d.get(0..4)?.parse().ok()?;
    let month: i64 = d.get(4..6)?.parse().ok()?;
    let day: i64 = d.get(6..8)?.parse().ok()?;
    let hour: i64 = t.get(0..2)?.parse().ok()?;
    let min: i64 = t.get(2..4)?.parse().ok()?;
    let sec: i64 = t.get(4..6)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + min * 60 + sec)
}

fn unescape_ics(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn escape_ics(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace(',', "\\,").replace(';', "\\;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_ICS: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
METHOD:REQUEST\r\n\
BEGIN:VEVENT\r\n\
UID:kickoff-2026-12-07@brightwater.example\r\n\
DTSTART;TZID=America/New_York:20261207T100000\r\n\
DTEND;TZID=America/New_York:20261207T103000\r\n\
SUMMARY:Brightwater New hire Access \r\n Kickoff\r\n\
LOCATION:Google Meet\r\n\
ORGANIZER;CN=\"Jordan Lee\":mailto:jlee@brightwater.example\r\n\
ATTENDEE;CN=Alex Rivera;PARTSTAT=NEEDS-ACTION:mailto:alex@northwind.example\r\n\
ATTENDEE;CN=Casey Morales:mailto:cmorales@brightwater.example\r\n\
ATTENDEE;CN=Kevin Liu:mailto:kliu@brightwater.example\r\n\
ATTENDEE;CN=Jordan Lee:mailto:jlee@brightwater.example\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    #[test]
    fn parses_folded_ics_invite_and_formats_badge() {
        let inv = CalendarInvite::parse_ics(SAMPLE_ICS).expect("valid invite");
        assert_eq!(inv.uid, "kickoff-2026-12-07@brightwater.example");
        assert_eq!(inv.summary, "Brightwater New hire Access Kickoff");
        assert_eq!(inv.location.as_deref(), Some("Google Meet"));
        assert_eq!(inv.method.as_deref(), Some("REQUEST"));
        assert_eq!(inv.attendees.len(), 4);
        assert_eq!(inv.day_badge(), ("Mon".into(), "07".into()));
        assert_eq!(inv.summary_line(), "Mon, Dec 7 · 10:00 - 10:30 AM EST · Google Meet · 4 guests");
        assert_eq!(inv.status, RsvpStatus::NeedsAction);
    }

    #[test]
    fn builds_rsvp_reply_ics() {
        let inv = CalendarInvite::parse_ics(SAMPLE_ICS).expect("valid invite");
        let reply = inv.reply_ics("alex@northwind.example", Some("Alex Rivera"), RsvpStatus::Accepted, 1_796_395_260);
        assert!(reply.contains("METHOD:REPLY"));
        assert!(reply.contains("PARTSTAT=ACCEPTED"));
        assert!(reply.contains("UID:kickoff-2026-12-07@brightwater.example"));
        assert_eq!(inv.reply_subject(RsvpStatus::Accepted), "Accepted: Brightwater New hire Access Kickoff");
    }
}
