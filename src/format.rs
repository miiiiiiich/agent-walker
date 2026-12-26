mod json;
mod model_label;

use std::time::Duration;

use time::Date;

pub(crate) use json::{must_escape, write_json, write_json_session, write_json_summary};
pub(crate) use model_label::short_model_name;

/// How long one shape of the spinner stays.
pub(crate) const SPIN: Duration = Duration::from_millis(80);

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub(crate) fn spinner(waited: Duration) -> &'static str {
    let turns = waited
        .as_millis()
        .checked_div(SPIN.as_millis())
        .and_then(|turns| usize::try_from(turns).ok())
        .unwrap_or(0);
    let shape = turns.checked_rem(SPINNER.len()).unwrap_or(0);
    SPINNER.get(shape).copied().unwrap_or("·")
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Human-facing compact units only need approximate decimal formatting."
)]
pub(crate) fn format_tokens(tokens: u64) -> String {
    const BILLION: u64 = 1_000_000_000;
    const MILLION: u64 = 1_000_000;
    const THOUSAND: u64 = 1_000;

    if tokens >= BILLION {
        format!("{:.1}B", tokens as f64 / BILLION as f64)
    } else if tokens >= MILLION {
        format!("{:.1}M", tokens as f64 / MILLION as f64)
    } else if tokens >= THOUSAND {
        format!("{:.1}K", tokens as f64 / THOUSAND as f64)
    } else {
        tokens.to_string()
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "Percentages are display-only and do not feed back into calculations."
)]
pub(crate) fn format_percent(numerator: u64, denominator: u64) -> String {
    if denominator == 0 {
        return "0.0%".to_owned();
    }
    format!("{:.1}%", numerator as f64 / denominator as f64 * 100.0)
}

pub(crate) fn format_count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len().saturating_add(digits.len() / 3));
    for (index, character) in digits.chars().enumerate() {
        if index > 0 && digits.len().saturating_sub(index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(character);
    }
    out
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "Display-only rounding of non-negative cost estimates."
)]
pub(crate) fn format_usd(value: f64) -> String {
    if !value.is_finite() {
        return "$—".to_owned();
    }
    if value >= 1000.0 {
        format!("${}", format_count(value.round() as usize))
    } else if value >= 100.0 {
        format!("${value:.0}")
    } else {
        // A sum that rounds to zero cents is "$0.00", never a "-0.00" artifact
        // from negative zero or a sub-cent residue.
        let value = if (value * 100.0).round() == 0.0 {
            0.0
        } else {
            value
        };
        format!("${value:.2}")
    }
}

pub(crate) fn format_duration_secs(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let minutes = seconds % 3_600 / 60;
    if days > 0 {
        format!("{days}d {hours}h {minutes}m")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

/// Working time stays in hours: "71h 46m" reads as effort, "2d 23h" as a calendar span.
pub(crate) fn format_hours(duration_ms: u64) -> String {
    let minutes = duration_ms / 60_000;
    format!("{}h {:02}m", minutes / 60, minutes % 60)
}

pub(crate) fn format_duration_ms(duration_ms: u64) -> String {
    format_duration_secs(duration_ms / 1_000)
}

pub(crate) fn format_date(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_never_roll_over_into_days() {
        assert_eq!(format_hours(0), "0h 00m");
        assert_eq!(format_hours(59 * 60_000 + 59_999), "0h 59m");
        assert_eq!(format_hours(60 * 60_000), "1h 00m");
        assert_eq!(format_hours(71 * 3_600_000 + 46 * 60_000), "71h 46m");
    }

    #[test]
    fn formats_tokens_with_compact_units() {
        assert_eq!(format_tokens(900), "900");
        assert_eq!(format_tokens(1_200), "1.2K");
        assert_eq!(format_tokens(1_200_000), "1.2M");
        assert_eq!(format_tokens(1_200_000_000), "1.2B");
    }

    #[test]
    fn usd_rounding_to_zero_is_never_negative() {
        assert_eq!(format_usd(0.0), "$0.00");
        assert_eq!(format_usd(-0.0), "$0.00");
        assert_eq!(format_usd(-0.0001), "$0.00");
        assert_eq!(format_usd(12.5), "$12.50");
    }

    #[test]
    fn formats_short_durations_as_seconds() {
        assert_eq!(format_duration_ms(12_345), "12s");
        assert_eq!(format_duration_ms(65_000), "1m");
    }

    #[test]
    fn shortens_claude_model_names() {
        assert_eq!(short_model_name("claude-opus-4-8"), "Opus 4.8");
        assert_eq!(short_model_name("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(short_model_name("gpt-5.5"), "GPT 5.5");
        assert_eq!(short_model_name("custom-model"), "custom-model");
        assert_eq!(short_model_name("claude-fable-5-1"), "Fable 5.1");
        assert_eq!(short_model_name("claude-fable-5"), "Fable 5");
        assert_eq!(short_model_name("claude-opus-5"), "Opus 5");
        assert_eq!(short_model_name("claude-haiku-4-5-20251001"), "Haiku 4.5");
        assert_eq!(short_model_name("gpt-5.6-sol"), "GPT 5.6 Sol");
        assert_eq!(short_model_name("gpt-6-astra"), "GPT 6 Astra");
        assert_eq!(short_model_name("claude-3-5-sonnet-20241022"), "Sonnet 3.5");
        assert_eq!(short_model_name("claude-opus-4-1-20250805"), "Opus 4.1");
    }

    #[test]
    fn collapses_suspicious_model_names_for_the_card() {
        // A crafted name containing a path / newline / angle brackets is
        // collapsed to a generic label, NOT stripped-and-kept — so no readable
        // repo or path fragment ("Users", "secret") reaches the card.
        assert_eq!(
            short_model_name("gemini/Users/secret/repo\n<script>"),
            "Other"
        );
        assert_eq!(short_model_name("gpt-/etc/passwd"), "Other");
        // Capitalising a suffix must not launder a non-ASCII character into
        // allowed ASCII (`ß` → `SS`) before the sanitizer sees it.
        assert_eq!(short_model_name("gpt-ßsecret"), "Other");
        assert_eq!(short_model_name("名前/\t"), "Other");
        assert_eq!(
            short_model_name("Gemini 3.5 Flash (High)"),
            "Gemini 3.5 Flash (High)"
        );
        assert_eq!(short_model_name("qwen3:8b"), "qwen3:8b");
    }

    #[test]
    fn strips_known_provider_namespace_but_collapses_unknown() {
        assert_eq!(short_model_name("openai/gpt-4o"), "GPT 4o");
        assert_eq!(short_model_name("google/gemini-2.5-pro"), "gemini-2.5-pro");
        assert_eq!(short_model_name("anthropic/claude-opus-4-8"), "Opus 4.8");
        assert_eq!(short_model_name("mistralai/mistral-large"), "mistral-large");
        // An UNKNOWN prefix is not stripped, so the surviving '/' collapses it —
        // a `org/repo` (or path) can't smuggle a repo name onto the card.
        assert_eq!(short_model_name("myorg/secret-repo"), "Other");
        assert_eq!(short_model_name("openai/secret/repo"), "Other");
    }
}
