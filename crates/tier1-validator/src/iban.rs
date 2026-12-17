//! Pure-Rust IBAN (ISO 13616 mod-97), telephone, email, and XRechnung Skonto
//! format validators used by Tier-1 profile overlay checks.

/// Validates an IBAN string per ISO 13616 (syntax + mod-97 == 1), matching XRechnung `BR-DE-19`.
pub(crate) fn is_valid_iban(raw: &str) -> bool {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();

    if cleaned.len() < 15 || cleaned.len() > 34 {
        return false;
    }

    let bytes = cleaned.as_bytes();
    let Some(prefix) = bytes.get(0..4) else {
        return false;
    };
    if !prefix[0].is_ascii_uppercase()
        || !prefix[1].is_ascii_uppercase()
        || !prefix[2].is_ascii_digit()
        || !prefix[3].is_ascii_digit()
    {
        return false;
    }
    if !bytes.iter().all(u8::is_ascii_alphanumeric) {
        return false;
    }

    // Move first 4 characters to the end and compute mod 97 incrementally.
    let Some(bban) = bytes.get(4..) else {
        return false;
    };

    let mut rem: u32 = 0;
    for &b in bban.iter().chain(prefix.iter()) {
        if b.is_ascii_digit() {
            rem = (rem * 10 + u32::from(b - b'0')) % 97;
        } else {
            let val = u32::from(b - b'A') + 10;
            rem = (rem * 100 + val) % 97;
        }
    }

    rem == 1
}

/// Checks XRechnung `BR-DE-27`: telephone number contains at least three ASCII digits.
pub(crate) fn is_valid_xrechnung_phone(raw: &str) -> bool {
    raw.bytes().filter(u8::is_ascii_digit).count() >= 3
}

/// Checks XRechnung `BR-DE-28`: matches `^[^@\s]+@([^@.\s]+\.)+[^@.\s]+$` with at least
/// two characters flanking `@` and no leading/trailing dots.
pub(crate) fn is_valid_xrechnung_email(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.chars().any(char::is_whitespace)
    {
        return false;
    }

    let mut parts = trimmed.split('@');
    let Some(local) = parts.next() else {
        return false;
    };
    let Some(domain) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }

    if local.is_empty() || domain.is_empty() {
        return false;
    }
    if local.ends_with('.') || domain.starts_with('.') {
        return false;
    }

    let labels: Vec<&str> = domain.split('.').collect();
    labels.len() >= 2 && labels.iter().all(|label| !label.is_empty())
}

/// Checks XRechnung `BR-DE-18`: if `terms` contains `#`-prefixed Skonto lines, each
/// must match `#SKONTO#TAGE=<digits>#PROZENT=<digits>.<2 digits>(#BASISBETRAG=-?<digits>.<2 digits>)?#`.
pub(crate) fn is_valid_xrechnung_skonto(terms: &str) -> bool {
    let mut saw_skonto = false;
    for line in terms.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') {
            continue;
        }
        saw_skonto = true;
        if !is_valid_skonto_line(trimmed) {
            return false;
        }
    }

    if saw_skonto {
        // XRechnung BR-DE-18 requires a newline after a complete Skonto block.
        let Some(last_hash) = terms.rfind('#') else {
            return false;
        };
        let tail = terms.get(last_hash + 1..).unwrap_or_default();
        if !tail.contains('\n') {
            return false;
        }
    }

    true
}

fn is_valid_skonto_line(line: &str) -> bool {
    let Some(inner) = line.strip_prefix('#').and_then(|s| s.strip_suffix('#')) else {
        return false;
    };
    let segments: Vec<&str> = inner.split('#').collect();
    if !matches!(segments.len(), 3 | 4) {
        return false;
    }

    if segments.first().copied() != Some("SKONTO") {
        return false;
    }

    let Some(days) = segments.get(1).and_then(|s| s.strip_prefix("TAGE=")) else {
        return false;
    };
    if days.is_empty() || !days.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }

    let Some(pct) = segments.get(2).and_then(|s| s.strip_prefix("PROZENT=")) else {
        return false;
    };
    if !is_unsigned_fixed_2dp(pct) {
        return false;
    }

    if let Some(base_seg) = segments.get(3) {
        let Some(base) = base_seg.strip_prefix("BASISBETRAG=") else {
            return false;
        };
        let unsigned = base.strip_prefix('-').unwrap_or(base);
        if !is_unsigned_fixed_2dp(unsigned) {
            return false;
        }
    }

    true
}

fn is_unsigned_fixed_2dp(s: &str) -> bool {
    let Some((int_part, frac_part)) = s.split_once('.') else {
        return false;
    };
    !int_part.is_empty()
        && int_part.bytes().all(|b| b.is_ascii_digit())
        && frac_part.len() == 2
        && frac_part.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::{
        is_valid_iban, is_valid_xrechnung_email, is_valid_xrechnung_phone,
        is_valid_xrechnung_skonto,
    };

    #[test]
    fn iban_mod97_validation() {
        assert!(is_valid_iban("DE89370400440532013000"));
        assert!(is_valid_iban("DE89 3704 0044 0532 0130 00"));
        assert!(!is_valid_iban("DE00370400440532013000"));
        assert!(!is_valid_iban("NOTANIBAN"));
    }

    #[test]
    fn xrechnung_phone_email_and_skonto_helpers() {
        assert!(is_valid_xrechnung_phone("+49 30 0000001"));
        assert!(!is_valid_xrechnung_phone("12"));

        assert!(is_valid_xrechnung_email(
            "billing@nordlicht-example.invalid"
        ));
        assert!(!is_valid_xrechnung_email("not-an-email"));
        assert!(!is_valid_xrechnung_email(".bad@example.invalid"));

        assert!(is_valid_xrechnung_skonto("Net 30 days"));
        assert!(is_valid_xrechnung_skonto("#SKONTO#TAGE=14#PROZENT=2.00#\n"));
        assert!(is_valid_xrechnung_skonto(
            "#SKONTO#TAGE=14#PROZENT=2.00#BASISBETRAG=1000.00#\n"
        ));
        assert!(!is_valid_xrechnung_skonto("#SKONTO#TAGE=14#PROZENT=2.0#"));
        assert!(!is_valid_xrechnung_skonto("#SKONTO#TAGE=14#PROZENT=2.00#"));
    }
}
