//! Petits utilitaires sans dépendance (dates, formatage Discord).

use std::time::{SystemTime, UNIX_EPOCH};

/// Timestamp Unix actuel en millisecondes.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Date/heure actuelle en ISO 8601 UTC (`2026-12-20T12:34:56.789Z`), sans chrono.
pub fn now_iso8601() -> String {
    iso8601_from_unix_ms(now_ms())
}

/// Convertit un timestamp Unix (ms) en ISO 8601 UTC.
pub fn iso8601_from_unix_ms(ms: u64) -> String {
    let secs = ms / 1000;
    let millis = ms % 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Algorithme « civil_from_days » de Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}.{millis:03}Z")
}

/// Styles d'horodatage Discord (`<t:unix:style>`), comme `time()` de discord.js.
#[derive(Clone, Copy, Debug)]
pub enum TimestampStyle {
    ShortTime,
    LongTime,
    ShortDate,
    LongDate,
    ShortDateTime,
    LongDateTime,
    Relative,
}

/// Formate un horodatage Discord affiché dans le fuseau du lecteur.
pub fn timestamp(unix_secs: u64, style: TimestampStyle) -> String {
    let c = match style {
        TimestampStyle::ShortTime => 't',
        TimestampStyle::LongTime => 'T',
        TimestampStyle::ShortDate => 'd',
        TimestampStyle::LongDate => 'D',
        TimestampStyle::ShortDateTime => 'f',
        TimestampStyle::LongDateTime => 'F',
        TimestampStyle::Relative => 'R',
    };
    format!("<t:{unix_secs}:{c}>")
}

/// Échappe le markdown Discord (`escapeMarkdown`).
pub fn escape_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        if matches!(
            c,
            '*' | '_' | '`' | '~' | '|' | '>' | '\\' | '#' | '-' | '[' | ']' | '(' | ')'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso() {
        assert_eq!(iso8601_from_unix_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            iso8601_from_unix_ms(1_766_234_096_123),
            "2025-12-20T12:34:56.123Z"
        );
        assert_eq!(
            iso8601_from_unix_ms(951_782_400_000),
            "2000-02-29T00:00:00.000Z"
        );
    }

    #[test]
    fn md() {
        assert_eq!(escape_markdown("**a_b**"), "\\*\\*a\\_b\\*\\*");
    }
}
