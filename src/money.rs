//! Reading amounts of money in chat ("$5.00", "CA$12", "5,50 €", "SEK 50") and comparing them
//! across currencies, so ¥500 isn't taken for $500.

/// Currency codes and roughly what one unit is worth in US dollars. These only decide which
/// Chaos Keys rule a tip reaches, so close is good enough and nothing is looked up online.
const RATES: &[(&str, f64)] = &[
    ("USD", 1.0), ("EUR", 1.15), ("GBP", 1.33), ("CAD", 0.72), ("AUD", 0.66), ("NZD", 0.58), ("JPY", 0.0065), ("KRW", 0.0007),
    ("INR", 0.0113), ("RUB", 0.0125), ("BRL", 0.185), ("MXN", 0.054), ("HKD", 0.128), ("TWD", 0.032), ("SGD", 0.77), ("CHF", 1.25),
    ("SEK", 0.105), ("NOK", 0.099), ("DKK", 0.154), ("PLN", 0.27), ("CZK", 0.047), ("HUF", 0.003), ("RON", 0.227), ("BGN", 0.588),
    ("TRY", 0.024), ("ZAR", 0.058), ("PHP", 0.017), ("THB", 0.031), ("VND", 0.000038), ("IDR", 0.00006), ("MYR", 0.24), ("ILS", 0.3),
    ("UAH", 0.024), ("ARS", 0.0007), ("CLP", 0.00106), ("COP", 0.00026), ("PEN", 0.29), ("AED", 0.272), ("SAR", 0.267), ("CNY", 0.14),
    ("NGN", 0.0007), ("CRC", 0.002), ("UYU", 0.025), ("EGP", 0.021),
];

/// The currencies offered for rule amounts.
pub const MAIN: [&str; 12] = ["USD", "EUR", "GBP", "CAD", "AUD", "NZD", "JPY", "BRL", "MXN", "SEK", "PLN", "CHF"];

const SYMBOLS: &[(char, &str)] = &[
    ('$', "USD"), ('€', "EUR"), ('£', "GBP"), ('¥', "JPY"), ('¥', "JPY"), ('₩', "KRW"), ('₹', "INR"), ('₽', "RUB"), ('₱', "PHP"),
    ('₺', "TRY"), ('₫', "VND"), ('฿', "THB"), ('₪', "ILS"), ('₴', "UAH"), ('₦', "NGN"), ('₡', "CRC"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Money {
    pub amount: f64,
    pub code: &'static str,
}

impl Money {
    /// Roughly what this is in another currency.
    pub fn to(self, code: &str) -> f64 {
        if self.code == code {
            return self.amount;
        }
        self.amount * rate(self.code) / rate(code)
    }
}

/// An amount in a currency given by its code: "$5", "5 EUR".
pub fn price(amount: f64, code: &str) -> String {
    known(code).map_or_else(|| amount_text(amount), |code| Money { amount, code }.to_string())
}

impl std::fmt::Display for Money {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            "USD" => write!(f, "${}", amount_text(self.amount)),
            c => write!(f, "{} {c}", amount_text(self.amount)),
        }
    }
}

fn rate(code: &str) -> f64 {
    RATES.iter().find(|(c, _)| *c == code).map_or(1.0, |(_, r)| *r)
}

fn known(code: &str) -> Option<&'static str> {
    RATES.iter().find(|(c, _)| *c == code).map(|(c, _)| *c)
}

/// The first amount of money in a text, with its currency.
pub fn parse(text: &str) -> Option<Money> {
    for (i, c) in text.char_indices() {
        let Some((_, code)) = SYMBOLS.iter().find(|(s, _)| *s == c) else { continue };
        let (before, after) = (&text[..i], text[i + c.len_utf8()..].trim_start());
        let amount = if after.starts_with(|c: char| c.is_ascii_digit()) { number(after) } else { number_at_end(before) };
        let Some(amount) = amount else { continue };
        return Some(Money { amount, code: if c == '$' { dollar(before) } else { code } });
    }
    // "SEK 50.00", "50 PLN"
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        let Some(code) = known(w.trim_matches(|c: char| !c.is_ascii_alphabetic())) else { continue };
        let is_number = |w: &&&str| w.starts_with(|c: char| c.is_ascii_digit());
        let near = Some(w).filter(is_number).or_else(|| words.get(i + 1).filter(is_number)).or_else(|| i.checked_sub(1).and_then(|j| words.get(j)).filter(is_number));
        if let Some(amount) = near.and_then(|w| number(w)) {
            return Some(Money { amount, code });
        }
    }
    None
}

/// Which dollar the letters in front of a $ mean: "CA$5", "A$5", "R$5".
fn dollar(before: &str) -> &'static str {
    let start = before.rfind(|c: char| !c.is_ascii_alphabetic()).map_or(0, |i| i + before[i..].chars().next().map_or(1, char::len_utf8));
    match &before[start..] {
        "CA" | "C" | "CAD" => "CAD",
        "A" | "AU" | "AUD" => "AUD",
        "NZ" | "NZD" => "NZD",
        "HK" | "HKD" => "HKD",
        "NT" | "TWD" => "TWD",
        "MX" | "MXN" => "MXN",
        "R" | "BRL" => "BRL",
        "S" | "SG" | "SGD" => "SGD",
        _ => "USD",
    }
}

fn number_at_end(text: &str) -> Option<f64> {
    let t = text.trim_end();
    let start = t.rfind(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8));
    number(&t[start..])
}

/// The first number in a text: "5", "5.00", "1,000.50", "5,50".
pub fn number(text: &str) -> Option<f64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let s: String = text[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let s = s.trim_end_matches(['.', ',']);
    // The last . or , is a decimal point when one or two digits follow it; any other is a thousands mark.
    let cut = s.rfind(['.', ',']).filter(|i| (1..=2).contains(&(s.len() - i - 1)));
    let (whole, frac) = match cut {
        Some(i) => (&s[..i], &s[i + 1..]),
        None => (s, ""),
    };
    let whole: String = whole.chars().filter(char::is_ascii_digit).collect();
    format!("{whole}.{}", if frac.is_empty() { "0" } else { frac }).parse().ok()
}

/// 5 -> "5", 5.5 -> "5.50"
pub fn amount_text(v: f64) -> String {
    if v.fract().abs() < 0.005 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_amounts() {
        let m = |t: &str| parse(t).map(|m| (m.amount, m.code));
        assert_eq!(m("Joey just tipped $5.00!"), Some((5.0, "USD")));
        assert_eq!(m("CA$12"), Some((12.0, "CAD")));
        assert_eq!(m("sent A$7.50"), Some((7.5, "AUD")));
        assert_eq!(m("R$20,00"), Some((20.0, "BRL")));
        assert_eq!(m("€5,50 danke"), Some((5.5, "EUR")));
        assert_eq!(m("Joey tipped 5,50 €"), Some((5.5, "EUR")));
        assert_eq!(m("$1,000.50"), Some((1000.5, "USD")));
        assert_eq!(m("¥1,000"), Some((1000.0, "JPY")));
        assert_eq!(m("SEK\u{a0}50.00"), Some((50.0, "SEK")));
        assert_eq!(m("tipped 20 PLN!"), Some((20.0, "PLN")));
        assert_eq!(m("tipped 5.00USD"), Some((5.0, "USD")));
        assert_eq!(m("é$5"), Some((5.0, "USD")));
        assert_eq!(m("thanks for 5 bits"), None);
        assert_eq!(m("$ and € and £"), None);
        assert_eq!(number("Gifted 20 memberships"), Some(20.0));
    }

    #[test]
    fn compares_currencies() {
        let yen = Money { amount: 500.0, code: "JPY" };
        assert!(yen.to("USD") > 2.0 && yen.to("USD") < 5.0);
        assert_eq!(yen.to("JPY"), 500.0);
        assert!(Money { amount: 5.0, code: "USD" }.to("JPY") > 500.0);
        assert_eq!(yen.to_string(), "500 JPY");
        assert_eq!(Money { amount: 5.5, code: "USD" }.to_string(), "$5.50");
        assert!(MAIN.iter().all(|c| known(c).is_some()));
    }
}
