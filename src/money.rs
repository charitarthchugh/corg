//! Money is whole US cents, never floating point.

/// Cents as a person reads them, such as `12.99`.
pub fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}{}.{:02}", cents / 100, cents % 100)
}

/// The cents in an amount a person typed, such as `12.99`, `$1,234.5` or `7`.
pub fn cents(dollars: &str) -> Option<i64> {
    let dollars = dollars.trim();
    let dollars = dollars
        .strip_prefix('$')
        .unwrap_or(dollars)
        .replace(',', "");
    let (whole, fraction) = dollars.split_once('.').unwrap_or((&dollars, ""));
    let all_digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || fraction.len() > 2 || !all_digits(whole) || !all_digits(fraction) {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let fraction: i64 = format!("{fraction:0<2}").parse().ok()?;
    whole.checked_mul(100)?.checked_add(fraction)
}
