//! Reusable widgets built on the design tokens.
pub mod buttons;
pub mod carousel;
pub mod context_menu;
pub mod controls;
pub mod cover;
pub mod header;
pub mod icons;
pub mod reorder;
pub mod skeleton;
pub mod toast;
pub mod track_row;

/// Shortens `s` to `max` characters with an ellipsis.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out = out.trim_end().to_owned();
    out.push('…');
    out
}

/// 3:07, or 1:02:03 past an hour.
pub fn format_time(ms: u64) -> String {
    let secs = ms / 1000;
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// 1,2 M / 842 k / 950, for fan counts.
pub fn format_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{} k", n / 1_000),
        _ => format!("{:.1} M", n as f64 / 1_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting() {
        assert_eq!(format_time(187_000), "3:07");
        assert_eq!(format_time(3_723_000), "1:02:03");
        assert_eq!(ellipsize("Bonjour", 10), "Bonjour");
        assert_eq!(ellipsize("Paper Lanterns Deluxe", 10), "Paper Lan…");
        assert_eq!(format_count(842_500), "842 k");
        assert_eq!(format_count(2_031_000), "2.0 M");
    }
}
