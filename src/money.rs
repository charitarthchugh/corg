//! Money is whole US cents, never floating point.

/// Cents as a person reads them, such as `12.99`.
pub fn dollars(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!("{sign}{}.{:02}", cents / 100, cents % 100)
}

/// An amount of dollars such as `1234.50`, as a page shows it: `$1,234.50`.
pub fn shown(dollars: impl AsRef<str>) -> String {
    let dollars = dollars.as_ref();
    let (sign, amount) = match dollars.strip_prefix('-') {
        Some(amount) => ("-", amount),
        None => ("", dollars),
    };
    let (whole, cents) = amount.split_once('.').unwrap_or((amount, ""));
    let mut grouped = String::new();
    for (place, digit) in whole.chars().enumerate() {
        if place > 0 && (whole.len() - place).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match cents {
        "" => format!("{sign}${grouped}"),
        cents => format!("{sign}${grouped}.{cents}"),
    }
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

/// What was charged of `amount` cents for a quantity when only `charged`
/// of it was charged, such as the part of an Online Order's line that was
/// not Cancelled. Half a cent or more is rounded up to the next cent.
pub fn part_charged(amount: i64, charged: i32, quantity: i32) -> i64 {
    if quantity <= 0 || charged >= quantity {
        return amount;
    }
    // A product of an amount of cents and a quantity can be too large for 64 bits.
    let (amount, charged, quantity) = (
        i128::from(amount),
        i128::from(charged),
        i128::from(quantity),
    );
    ((2 * amount * charged.max(0) + quantity) / (2 * quantity)) as i64
}

/// Shares `discount` cents between lines in proportion to `prices`, what
/// each line cost after its own discounts. The shares always add up to the
/// discount exactly.
///
/// The rule: each line's share is its exact proportion rounded down to a
/// whole cent. The cents left over go one each to the lines whose shares
/// lost the largest fraction of a cent to rounding, and when two lines lost
/// the same fraction, to the one that comes earlier on the purchase.
///
/// Lines that cost nothing take no share, so when every price is zero there
/// is nothing to share a discount between and every share is zero.
pub fn shares(discount: i64, prices: &[i64]) -> Vec<i64> {
    let total: i128 = prices.iter().map(|price| i128::from(*price)).sum();
    if total <= 0 {
        return vec![0; prices.len()];
    }
    // A product of two amounts of cents can be too large for 64 bits.
    let exact = |price: i64| i128::from(discount) * i128::from(price);
    let mut shares: Vec<i64> = prices
        .iter()
        .map(|price| (exact(*price) / total) as i64)
        .collect();
    let left_over = discount - shares.iter().sum::<i64>();
    let mut by_fraction_lost: Vec<usize> = (0..prices.len()).collect();
    // The sort is stable, so lines that lost the same fraction stay in order.
    by_fraction_lost.sort_by_key(|line| std::cmp::Reverse(exact(prices[*line]) % total));
    for line in by_fraction_lost.into_iter().take(left_over as usize) {
        shares[line] += 1;
    }
    shares
}
