//! Shared SPICE / SIMetrix numeric + suffix parsing.
//!
//! SPICE is case-insensitive: `M`/`m` is milli, `MEG` is mega, and a trailing
//! unit name (`ohm`, `F`, `H`, `V`, …) does not change the scale.

/// Parse a SPICE-style number with optional scientific notation and suffixes.
///
/// Accepts values such as `47e-6`, `1.5e+3`, `10kohm`, `100uF`, `47uH`, `5V`.
pub fn parse_spice_number(tok: &str) -> Option<f64> {
    let raw = strip_matched_wrappers(tok.trim())?;
    if raw.is_empty() {
        return None;
    }
    let (value, rest) = split_number(raw)?;
    scale_spice_suffix(value, rest)
}

/// Strip one matching pair of `{}` or quotes. Unmatched braces are rejected.
fn strip_matched_wrappers(tok: &str) -> Option<&str> {
    let mut raw = tok.trim();
    if raw.is_empty() {
        return Some(raw);
    }
    let starts_brace = raw.starts_with('{');
    let ends_brace = raw.ends_with('}');
    if starts_brace ^ ends_brace {
        return None;
    }
    if starts_brace && ends_brace && raw.len() >= 2 {
        raw = raw[1..raw.len() - 1].trim();
        if raw.contains('{') || raw.contains('}') {
            return None;
        }
    }
    if (raw.starts_with('\'') && raw.ends_with('\'')) || (raw.starts_with('"') && raw.ends_with('"')) {
        if raw.len() < 2 {
            return None;
        }
        raw = raw[1..raw.len() - 1].trim();
    } else if raw.starts_with('\'') || raw.starts_with('"') || raw.ends_with('\'') || raw.ends_with('"') {
        return None;
    }
    Some(raw)
}

fn split_number(s: &str) -> Option<(f64, &str)> {
    let b = s.as_bytes();
    let mut i = 0usize;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let mut saw_digit = false;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        saw_digit = true;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            saw_digit = true;
        }
    }
    if !saw_digit {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp_digits = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_digits {
            i = j;
        }
    }
    let value: f64 = s[..i].parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some((value, s[i..].trim()))
}

fn scale_spice_suffix(value: f64, suf: &str) -> Option<f64> {
    if suf.is_empty() {
        return Some(value);
    }
    let lower = suf.to_ascii_lowercase();
    let (mult, rest) = if let Some(rest) = lower.strip_prefix("meg") {
        (1e6, rest)
    } else if let Some(rest) = lower.strip_prefix("mil") {
        (25.4e-6, rest)
    } else {
        match lower.chars().next()? {
            't' => (1e12, &lower[1..]),
            'g' => (1e9, &lower[1..]),
            'k' => (1e3, &lower[1..]),
            'm' => (1e-3, &lower[1..]),
            'u' | 'µ' => (1e-6, &lower[1..]),
            'n' => (1e-9, &lower[1..]),
            'p' => (1e-12, &lower[1..]),
            'f' => (1e-15, &lower[1..]),
            _ => (1.0, lower.as_str()),
        }
    };
    if rest.is_empty() || is_spice_unit(rest) {
        Some(value * mult)
    } else {
        None
    }
}

fn is_spice_unit(unit: &str) -> bool {
    matches!(
        unit,
        "ohm" | "ohms" | "r" | "f" | "h" | "v" | "a" | "hz" | "s" | "sec" | "w" | "Ω"
    )
}

#[cfg(test)]
mod tests {
    use super::parse_spice_number;

    fn assert_close(tok: &str, expected: f64) {
        let got = parse_spice_number(tok).unwrap_or_else(|| panic!("failed to parse {tok}"));
        let tol = expected.abs().max(1.0) * 1e-12;
        assert!(
            (got - expected).abs() <= tol,
            "{tok}: got {got}, expected {expected}"
        );
    }

    #[test]
    fn parses_scientific_notation() {
        assert_close("47e-6", 47e-6);
        assert_close("1.5e+3", 1.5e3);
        assert_close("1e-7", 1e-7);
        assert_close("40E-6", 40e-6);
        assert_close("1e7", 1e7);
        assert_close(".5e-3", 0.5e-3);
        assert_close("-2.5e+1", -25.0);
    }

    #[test]
    fn parses_si_prefixes_and_unit_names() {
        assert_close("47u", 47e-6);
        assert_close("200k", 200e3);
        assert_close("1meg", 1e6);
        assert_close("10kohm", 10e3);
        assert_close("10kOhm", 10e3);
        assert_close("100uF", 100e-6);
        assert_close("100uf", 100e-6);
        assert_close("47uH", 47e-6);
        assert_close("10nH", 10e-9);
        assert_close("5V", 5.0);
        assert_close("3.3mV", 3.3e-3);
        assert_close("1MegOhm", 1e6);
        assert_close("2.2nF", 2.2e-9);
        assert_close("15m", 15e-3);
        assert_close("1f", 1e-15);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_spice_number("").is_none());
        assert!(parse_spice_number("abc").is_none());
        assert!(parse_spice_number("PULSE(0").is_none());
        assert!(parse_spice_number("12xyz").is_none());
        assert!(parse_spice_number("{2").is_none());
        assert!(parse_spice_number("2}").is_none());
        assert_close("{12}", 12.0);
    }
}
