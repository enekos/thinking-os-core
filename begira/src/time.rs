//! GitHub sends UTC timestamps like `2026-03-20T12:05:00Z`. Ages and short
//! dates need no calendar dependency.

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Rendering tests need stable ages.
#[cfg(test)]
pub(crate) fn now() -> i64 {
    parse("2026-03-21T12:00:00Z").unwrap_or_default()
}

#[cfg(not(test))]
pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or_default()
}

fn field(iso: &str, at: usize, len: usize) -> Option<i64> {
    let text = iso.get(at..at + len)?;
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())?
}

/// Seconds since the Unix epoch.
pub(crate) fn parse(iso: &str) -> Option<i64> {
    let (year, month, day) = (field(iso, 0, 4)?, field(iso, 5, 2)?, field(iso, 8, 2)?);
    let (hour, minute, second) = (field(iso, 11, 2)?, field(iso, 14, 2)?, field(iso, 17, 2)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 {
        return None;
    }
    // Days from the civil date, counting years from March.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// `5m`, `3h`, `2d`, `6w`, `4mo` or `2y`. Clock skew reads as `now`.
pub(crate) fn age(iso: &str) -> Option<String> {
    let secs = now() - parse(iso)?;
    let days = secs / 86_400;
    Some(match secs {
        ..60 => "now".into(),
        60..3600 => format!("{}m", secs / 60),
        3600..86_400 => format!("{}h", secs / 3600),
        _ if days < 14 => format!("{days}d"),
        _ if days < 70 => format!("{}w", days / 7),
        _ if days < 365 => format!("{}mo", days / 30),
        _ => format!("{}y", days / 365),
    })
}

/// `3d ago` or `just now`.
pub(crate) fn since(iso: &str) -> Option<String> {
    age(iso).map(|age| match age.as_str() {
        "now" => "just now".into(),
        _ => format!("{age} ago"),
    })
}

/// `3 days ago`, for a line with room to spare.
pub(crate) fn since_long(iso: &str) -> Option<String> {
    let secs = now() - parse(iso)?;
    let days = secs / 86_400;
    let (n, unit) = match secs {
        ..60 => return Some("just now".into()),
        60..3600 => (secs / 60, "minute"),
        3600..86_400 => (secs / 3600, "hour"),
        _ if days < 14 => (days, "day"),
        _ if days < 70 => (days / 7, "week"),
        _ if days < 365 => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    Some(format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" }))
}

/// `14 Dec`, with the year when it isn't the current one.
pub(crate) fn day(iso: &str) -> Option<String> {
    let (year, month, day) = (field(iso, 0, 4)?, field(iso, 5, 2)?, field(iso, 8, 2)?);
    let name = MONTHS.get(usize::try_from(month - 1).ok()?)?;
    // Compare against the year of `now` without a full reverse conversion.
    let this_year = (year - 1..=year + 1)
        .rev()
        .find(|y| parse(&format!("{y:04}-01-01T00:00:00Z")).is_some_and(|start| start <= now()));
    Some(if this_year == Some(year) {
        format!("{day} {name}")
    } else {
        format!("{day} {name} {year}")
    })
}

/// `14 Dec 09:12`, in UTC like every other time in Begira.
pub(crate) fn minute(iso: &str) -> Option<String> {
    Some(format!("{} {}", day(iso)?, iso.get(11..16)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_seconds_ages_and_short_dates() {
        assert_eq!(parse("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse("2000-03-01T00:00:00Z"), Some(951_868_800));
        assert_eq!(parse("2026-12-17T13:52:06Z"), Some(1_797_515_526));
        for bad in [
            "",
            "2026-13-01T00:00:00Z",
            "2026-1-01T00:00:00Z",
            "yesterday",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        for (at, short, long) in [
            ("2026-03-21T12:00:30Z", "now", "just now"),
            ("2026-03-21T11:59:30Z", "now", "just now"),
            ("2026-03-21T11:15:00Z", "45m", "45 minutes ago"),
            ("2026-03-21T11:00:00Z", "1h", "1 hour ago"),
            ("2026-03-18T09:30:00Z", "3d", "3 days ago"),
            ("2026-02-21T12:00:00Z", "4w", "4 weeks ago"),
            ("2025-11-21T12:00:00Z", "4mo", "4 months ago"),
            ("2024-01-01T00:00:00Z", "2y", "2 years ago"),
        ] {
            assert_eq!(age(at).as_deref(), Some(short), "{at}");
            assert_eq!(since_long(at).as_deref(), Some(long), "{at}");
        }
        assert_eq!(since("2026-03-18T09:30:00Z").as_deref(), Some("3d ago"));
        assert_eq!(day("2026-03-18T09:30:00Z").as_deref(), Some("18 Mar"));
        assert_eq!(day("2025-12-31T23:59:59Z").as_deref(), Some("31 Dec 2025"));
        assert_eq!(
            minute("2026-03-18T09:30:00Z").as_deref(),
            Some("18 Mar 09:30")
        );
    }
}
