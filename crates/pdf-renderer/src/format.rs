//! Pure-Rust decimal, currency, date formatting, and strict Typst string escaping.
//!
//! All financial values are formatted directly from [`rust_decimal::Decimal`] digits
//! (zero `f32`/`f64` conversion) to guarantee exact presentation parity with EN 16931 XML.

use e_invoice_schema::{CurrencyCode, Money, Quantity, Rate, UnitPrice};
use jiff::civil::Date;
use rust_decimal::Decimal;

use crate::config::Locale;

/// Escapes an untrusted string into a double-quoted Typst string literal (`"..."`).
///
/// Because every dynamic string emitted into Typst passes through this function and is
/// rendered as a Typst string value rather than raw markup/code, attacker-controlled strings
/// containing `#read(...)`, `#import`, `$math$`, `*bold*`, `<label>`, `@ref`, or `/* */`
/// can never inject Typst code or markup.
#[must_use]
pub(crate) fn escape_typst_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("  "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Formats a [`Date`] deterministically according to `locale`.
#[must_use]
pub(crate) fn format_date(date: Date, locale: Locale) -> String {
    let y = date.year();
    let m = date.month();
    let d = date.day();
    match locale {
        Locale::En => format!("{y:04}-{m:02}-{d:02}"),
        Locale::De | Locale::Ro => format!("{d:02}.{m:02}.{y:04}"),
        Locale::Fr | Locale::Es => format!("{d:02}/{m:02}/{y:04}"),
        Locale::Nl => format!("{d:02}-{m:02}-{y:04}"),
    }
}

/// Formats a [`Decimal`] with locale-specific thousands and decimal separators without floats.
///
/// When `min_fraction_digits` is `Some(n)`, pads trailing zeros to at least `n` fractional digits
/// while preserving any higher precision already present on `value`.
#[must_use]
pub(crate) fn format_decimal(
    value: Decimal,
    locale: Locale,
    min_fraction_digits: Option<usize>,
) -> String {
    let (thousands_sep, decimal_sep) = match locale {
        Locale::En => (",", "."),
        Locale::De | Locale::Nl | Locale::Ro | Locale::Es => (".", ","),
        Locale::Fr => ("\u{202F}", ","),
    };

    let raw = value.to_string();
    let (is_negative, unsigned) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw.as_str()),
    };

    let (int_part, frac_part) = match unsigned.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (unsigned, None),
    };

    let mut grouped_int = String::with_capacity(int_part.len() + int_part.len() / 3);
    let len = int_part.len();
    for (idx, ch) in int_part.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            grouped_int.push_str(thousands_sep);
        }
        grouped_int.push(ch);
    }

    let mut out = String::with_capacity(grouped_int.len() + 12);
    if is_negative && !value.is_zero() {
        out.push('-');
    }
    out.push_str(&grouped_int);

    match (frac_part, min_fraction_digits) {
        (Some(frac), Some(min_dp)) => {
            out.push_str(decimal_sep);
            out.push_str(frac);
            for _ in frac.len()..min_dp {
                out.push('0');
            }
        }
        (Some(frac), None) => {
            out.push_str(decimal_sep);
            out.push_str(frac);
        }
        (None, Some(min_dp)) if min_dp > 0 => {
            out.push_str(decimal_sep);
            for _ in 0..min_dp {
                out.push('0');
            }
        }
        (None, _) => {}
    }

    out
}

/// Formats a [`Money`] amount with 2 fractional digits and its ISO 4217 currency symbol or code.
#[must_use]
pub(crate) fn format_money(amount: Money, currency: CurrencyCode, locale: Locale) -> String {
    let number = format_decimal(amount.as_decimal(), locale, Some(2));
    format_with_currency(&number, currency, locale)
}

/// Formats a [`UnitPrice`] preserving exact caller precision (minimum 2 fractional digits).
#[must_use]
pub(crate) fn format_unit_price(
    price: UnitPrice,
    currency: CurrencyCode,
    locale: Locale,
) -> String {
    let number = format_decimal(price.as_decimal(), locale, Some(2));
    format_with_currency(&number, currency, locale)
}

/// Formats a [`Quantity`] preserving exact caller precision.
#[must_use]
pub(crate) fn format_quantity(quantity: Quantity, locale: Locale) -> String {
    format_decimal(quantity.as_decimal(), locale, None)
}

/// Formats a percentage [`Rate`] with `%` suffix.
#[must_use]
pub(crate) fn format_rate(rate: Rate, locale: Locale) -> String {
    let number = format_decimal(rate.as_decimal(), locale, None);
    match locale {
        Locale::Fr => format!("{number}\u{202F}%"),
        _ => format!("{number}%"),
    }
}

fn currency_display(currency: CurrencyCode) -> &'static str {
    match currency.as_str() {
        "EUR" => "€",
        "GBP" => "£",
        "USD" => "$",
        other => other,
    }
}

fn format_with_currency(number: &str, currency: CurrencyCode, locale: Locale) -> String {
    let sym = currency_display(currency);
    match (locale, currency.as_str()) {
        (Locale::En, "EUR" | "GBP" | "USD") => {
            if let Some(unsigned) = number.strip_prefix('-') {
                format!("-{sym}{unsigned}")
            } else {
                format!("{sym}{number}")
            }
        }
        (Locale::En, _) => format!("{number} {sym}"),
        _ => format!("{number}\u{00A0}{sym}"),
    }
}
