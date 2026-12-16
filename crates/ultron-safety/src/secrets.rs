//! Detectors for sensitive text the agent is about to type.
//!
//! These are deliberately cheap heuristics: a hit means "ask the user first",
//! not "this is definitely a secret".

/// What kind of sensitive text was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    CardNumber,
    Iban,
    Password,
}

impl SecretKind {
    /// Human-readable label for confirmation prompts.
    pub fn label(self) -> &'static str {
        match self {
            SecretKind::CardNumber => "a payment card number",
            SecretKind::Iban => "a bank account number (IBAN)",
            SecretKind::Password => "a password or secret key",
        }
    }
}

/// Classify `text`, most specific kind first.
pub fn looks_like_secret(text: &str) -> Option<SecretKind> {
    if looks_like_card_number(text) {
        Some(SecretKind::CardNumber)
    } else if looks_like_iban(text) {
        Some(SecretKind::Iban)
    } else if looks_like_password(text) {
        Some(SecretKind::Password)
    } else {
        None
    }
}

/// True if `text` contains a 13-19 digit run (spaces and dashes allowed
/// between digits) that passes the Luhn check.
pub fn looks_like_card_number(text: &str) -> bool {
    digit_runs(text)
        .iter()
        .any(|d| (13..=19).contains(&d.len()) && luhn_ok(d))
}

/// Digit runs where single spaces or dashes between digits are ignored.
fn digit_runs(text: &str) -> Vec<Vec<u8>> {
    let mut runs = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if let Some(d) = c.to_digit(10) {
            cur.push(d as u8);
        } else if (c == ' ' || c == '-')
            && !cur.is_empty()
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())
        {
            // separator inside a number: keep going
        } else if !cur.is_empty() {
            runs.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        runs.push(cur);
    }
    runs
}

fn luhn_ok(digits: &[u8]) -> bool {
    if digits.iter().all(|&d| d == digits[0]) {
        return false; // 0000 0000 0000 0000 and friends
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            let d = u32::from(d);
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 {
                    x - 9
                } else {
                    x
                }
            } else {
                d
            }
        })
        .sum();
    sum % 10 == 0
}

/// True if `text` contains an IBAN (country code, check digits, 11-30
/// alphanumerics; spaces allowed) that passes the ISO 13616 mod-97 check.
pub fn looks_like_iban(text: &str) -> bool {
    let tokens: Vec<String> = text
        .split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_ascii_uppercase()
        })
        .collect();
    for start in 0..tokens.len() {
        let mut acc: Vec<char> = Vec::new();
        for tok in &tokens[start..] {
            if tok.is_empty() || !tok.chars().all(|c| c.is_ascii_alphanumeric()) {
                break;
            }
            acc.extend(tok.chars());
            if acc.len() > 34 {
                break;
            }
            if acc.len() >= 15
                && acc[0].is_ascii_alphabetic()
                && acc[1].is_ascii_alphabetic()
                && acc[2].is_ascii_digit()
                && acc[3].is_ascii_digit()
                && iban_mod97(&acc)
            {
                return true;
            }
        }
    }
    false
}

fn iban_mod97(iban: &[char]) -> bool {
    let rearranged = iban[4..].iter().chain(iban[..4].iter());
    let mut rem: u32 = 0;
    for c in rearranged {
        let v = match c.to_digit(36) {
            Some(v) => v,
            None => return false,
        };
        rem = if v < 10 {
            (rem * 10 + v) % 97
        } else {
            (rem * 100 + v) % 97
        };
    }
    rem == 1
}

/// True if some whitespace-separated token is at least 8 characters, mixes
/// letters and digits, and uses at least three of lowercase, uppercase,
/// digits and symbols. URLs and e-mail addresses are skipped.
pub fn looks_like_password(text: &str) -> bool {
    text.split_whitespace().any(|tok| {
        let tok = tok.trim_end_matches(['.', ',', ';', ':', '!', '?', ')']);
        if tok.chars().count() < 8 || is_url_or_email(tok) {
            return false;
        }
        let lower = tok.chars().any(|c| c.is_lowercase());
        let upper = tok.chars().any(|c| c.is_uppercase());
        let digit = tok.chars().any(|c| c.is_ascii_digit());
        let symbol = tok.chars().any(|c| !c.is_alphanumeric());
        let classes = [lower, upper, digit, symbol].iter().filter(|&&b| b).count();
        (lower || upper) && digit && classes >= 3
    })
}

fn is_url_or_email(tok: &str) -> bool {
    let t = tok.to_ascii_lowercase();
    if t.contains("://") || t.starts_with("www.") {
        return true;
    }
    match t.split_once('@') {
        Some((user, domain)) => !user.is_empty() && domain.contains('.') && !domain.contains('@'),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_card_numbers() {
        assert!(looks_like_card_number("4111 1111 1111 1111"));
        assert!(looks_like_card_number(
            "card: 5500-0000-0000-0004 exp 12/29"
        ));
        assert!(looks_like_card_number("378282246310005"));
        assert_eq!(
            looks_like_secret("4111111111111111"),
            Some(SecretKind::CardNumber)
        );
    }

    #[test]
    fn card_false_positives() {
        assert!(!looks_like_card_number("4111 1111 1111 1112")); // bad Luhn
        assert!(!looks_like_card_number("0000 0000 0000 0000"));
        assert!(!looks_like_card_number("call me at 555 1234"));
        assert!(!looks_like_card_number("order 12345"));
        assert!(!looks_like_card_number("hello world"));
    }

    #[test]
    fn detects_ibans() {
        assert!(looks_like_iban("GB82 WEST 1234 5698 7654 32"));
        assert!(looks_like_iban("pay to DE89370400440532013000 please"));
        assert!(looks_like_iban("de89 3704 0044 0532 0130 00"));
        assert_eq!(
            looks_like_secret("GB82WEST12345698765432"),
            Some(SecretKind::Iban)
        );
    }

    #[test]
    fn iban_false_positives() {
        assert!(!looks_like_iban("GB82 WEST 1234 5698 7654 33")); // bad checksum
        assert!(!looks_like_iban("hello from ultron"));
        assert!(!looks_like_iban("AB12"));
    }

    #[test]
    fn detects_passwords() {
        assert!(looks_like_password("Hunter2!x"));
        assert!(looks_like_password("my key is sk-AbC123xyz789"));
        assert!(looks_like_password("P4ssw0rd"));
        assert_eq!(looks_like_secret("Tr0ub4dor&3"), Some(SecretKind::Password));
    }

    #[test]
    fn password_false_positives() {
        assert!(!looks_like_password("hello from ultron"));
        assert!(!looks_like_password(
            "Meeting at 10 tomorrow, see you there."
        ));
        assert!(!looks_like_password("https://example.com/Path1?q=2"));
        assert!(!looks_like_password("john.doe42@example.com"));
        assert!(!looks_like_password("Supercalifragilistic"));
        assert!(!looks_like_password("12345678"));
        assert_eq!(looks_like_secret("Dear Anna, thanks for the update."), None);
    }
}
