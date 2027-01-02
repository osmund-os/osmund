//! The one-time code in a text, if there plainly is one. Better none than a wrong one: a price, a date or the end
//! of a card number offered as a code would be worse than typing it.

use std::collections::BTreeSet;

/// Codes that aren't for logging in, and other numbers that go by the name
const OTHER: [&str; 22] = [
    "postcode",
    "post code",
    "sort code",
    "discount code",
    "promo code",
    "promotional code",
    "voucher code",
    "offer code",
    "gift code",
    "coupon code",
    "referral code",
    "reward code",
    "area code",
    "dress code",
    "zip code",
    "qr code",
    "barcode",
    "country code",
    "product code",
    "booking code",
    "gate code",
    "door code",
];

/// A text about a code says so
const SAYS: [&str; 17] = [
    "code",
    "passcode",
    "otp",
    "one-time",
    "one time",
    "verification",
    "verify",
    "authentication",
    "authenticate",
    "2fa",
    "two-factor",
    "two-step",
    "security number",
    "temporary password",
    "activation",
    "log in",
    "login",
];

/// Words right before a number that make it something else
const NOT_AFTER: [&str; 33] = [
    "ending",
    "ends",
    "ending in",
    "ending with",
    "card",
    "account",
    "acc",
    "a/c",
    "ref",
    "reference",
    "order",
    "booking",
    "ticket",
    "invoice",
    "flight",
    "call",
    "phone",
    "tel",
    "text",
    "stop to",
    "help to",
    "room",
    "bus",
    "train",
    "since",
    "until",
    "before",
    "by",
    "balance",
    "spent",
    "paid",
    "payment of",
    "parcel",
];

/// Words right after one
const NOT_BEFORE: [&str; 25] = [
    "gbp", "usd", "eur", "pounds", "pence", "p", "am", "pm", "min", "mins", "minutes", "minute",
    "hours", "hrs", "days", "seconds", "secs", "miles", "km", "points", "times", "jan", "feb",
    "people", "years",
];

fn word(c: char) -> bool {
    c.is_alphanumeric()
}

/// Four to eight digits, or two groups of three or four as some write them
fn digits(raw: &str) -> Option<String> {
    let groups: Vec<&str> = raw.split(['-', ' ']).collect();
    let all = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ok = match groups[..] {
        [one] => (4..=8).contains(&one.len()) && all(one),
        [a, b] => a.len() == b.len() && (3..=4).contains(&a.len()) && all(a) && all(b),
        _ => false,
    };
    ok.then(|| groups.concat())
}

/// The code in `text`. None if there is none, or more than one number it could be
pub fn find(text: &str) -> Option<String> {
    let mut low = text
        .to_lowercase()
        .replace(['\u{2019}', '\u{a0}'], " ")
        .replace(['\u{2010}', '\u{2011}'], "-");
    for o in OTHER {
        low = low.replace(o, " ");
    }
    if !SAYS.iter().any(|s| {
        low.match_indices(s)
            .any(|(i, _)| !low[..i].chars().next_back().is_some_and(word))
    }) {
        return None;
    }
    let mut found = BTreeSet::new();
    let bytes = low.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // The whole run of digits and what may be inside a number of any kind
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_digit()
                || i + 1 < bytes.len()
                    && b"-., /:".contains(&bytes[i])
                    && bytes[i + 1].is_ascii_digit())
        {
            i += 1;
        }
        let raw = &low[start..i];
        let before = &low[..start];
        let after = &low[i..];
        // "G-123456" is a code, "x1234", "*1234", "+44", "£20", "#" in a web address and "abc123" are not
        let google = before.ends_with("g-")
            && !before[..before.len() - 2]
                .chars()
                .next_back()
                .is_some_and(word);
        let last = before.chars().next_back();
        if !google && last.is_some_and(|c| word(c) || "+*\u{a3}$\u{20ac}/=_@-".contains(c))
            || after
                .chars()
                .next()
                .is_some_and(|c| word(c) || "%@_/=".contains(c))
        {
            continue;
        }
        let link = before.rsplit(char::is_whitespace).next().unwrap_or("");
        if link.contains("://") || link.contains("www.") || link.contains('@') {
            continue;
        }
        let Some(code) = digits(raw) else { continue };
        let trimmed = before.trim_end_matches([' ', ':', '#', '.']);
        let after = after.trim_start();
        let next: String = after.chars().take_while(|c| word(*c)).collect();
        let ends = |w: &str| {
            trimmed
                .strip_suffix(w)
                .is_some_and(|r| !r.chars().next_back().is_some_and(word))
        };
        if NOT_AFTER.iter().any(|w| ends(w)) || NOT_BEFORE.contains(&next.as_str()) {
            continue;
        }
        // A year on its own is a year, unless it is said to be the code
        let year = code.len() == 4 && (code.starts_with("19") || code.starts_with("20"));
        let called = [
            "code",
            "code is",
            "passcode",
            "passcode is",
            "otp",
            "otp is",
            "pin",
            "pin is",
        ]
        .iter()
        .any(|w| ends(w));
        if year && !called {
            continue;
        }
        found.insert(code);
    }
    (found.len() == 1).then(|| found.pop_first())?
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn codes_as_banks_and_shops_send_them() {
        for (text, code) in [
            ("Your verification code is 482913", "482913"),
            ("482913 is your Monzo code. Never share it, not even with us.", "482913"),
            ("Lloyds Bank: your one-time passcode is 204881. It expires in 10 minutes. We will never call you for it.", "204881"),
            ("HSBC: OTP 73920164 to pay \u{a3}1,250.00 to J SMITH. Call 0345 740 4404 if this wasn't you.", "73920164"),
            ("Use code 5521 to approve \u{a3}20 at AMAZON on card ending 1234. Not you? Ring 159", "5521"),
            ("G-204817 is your Google verification code.", "204817"),
            ("Your WhatsApp code: 123-456\nDon't share this code with others", "123456"),
            ("Your login code is 123 456.", "123456"),
            ("PayPal: 918273 is your security code. Don't share it.", "918273"),
            ("Your code is 2026. Valid for 5 minutes.", "2026"),
            ("Your GOV.UK One Login code is 40213. The code expires in 15 minutes", "40213"),
            ("Your code is 771204.\n\n@bank.example #771204", "771204"),
            ("Verify your account with 88112233. Sent 31/12/2026 at 22:15", "88112233"),
        ] {
            assert_eq!(find(text).as_deref(), Some(code), "{text}");
        }
    }

    #[test]
    fn numbers_that_are_not_codes() {
        for text in [
            "Your parcel 482913 will arrive between 10:15 and 11:15",
            "You spent \u{a3}4829 at TESCO. Balance \u{a3}10293",
            "See you at 1930 by the station",
            "Happy 2027! Call me on 07700 900123",
            "Use discount code 482913 for 20% off",
            "Your sort code is 401122 and account 12345678",
            "Meet at postcode 90210, door code 4821",
            "Verify your account: https://bank.example/v/482913",
            "Your card ending 1234 was used to log in",
            "Your code expires in 10 minutes",
            "Your verification appointment is on 14/02/2027",
            "To log in, call 0345 740 4404",
            "Order 5529183: your activation is ready",
            "",
        ] {
            assert_eq!(find(text), None, "{text}");
        }
    }

    #[test]
    fn two_that_could_be_it_is_none() {
        assert_eq!(find("Your code is 482913 or 771204"), None);
        assert_eq!(find("Code 4829. Old code 1122."), None);
    }
}
