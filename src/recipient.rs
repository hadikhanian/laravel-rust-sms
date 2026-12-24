//! Phone numbers as each gateway needs them.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Error, Result};

/// A phone number in E.164 form, with the ways the gateways that address Iran need it.
///
/// [`parse`](Self::parse) accepts what people type and what messengers copy: `09121234567`,
/// `+989121234567`, `00989121234567`, `989121234567`, `9121234567`, the same digits with
/// separators, in Persian (`۰۹۱۲۱۲۳۴۵۶۷`) or Arabic-Indic (`٠٩١٢١٢٣٤٥٦٧`) form, or carrying the
/// direction marks that a copy from a chat leaves behind. A number without a country code is read
/// as an Iranian mobile number, which is what every gateway in this crate addresses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Recipient {
    e164: String,
}

impl Recipient {
    /// Read a phone number, or explain why it isn't one.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidRecipient`] when the input isn't a phone number this crate can
    /// address. The error keeps a masked form of the input, never the digits themselves.
    pub fn parse(input: &str) -> Result<Self> {
        let mut digits = String::with_capacity(input.len());
        let mut international = false;
        for character in input.trim().chars() {
            let character = ascii_digit(character).unwrap_or(character);
            match character {
                '0'..='9' => digits.push(character),
                '+' if digits.is_empty() && !international => international = true,
                ' '
                | '\t'
                | '\u{a0}'
                | '-'
                | '.'
                | '('
                | ')'
                | '\u{200b}'
                | '\u{200c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}' => {}
                _ => {
                    return Err(invalid(
                        &digits,
                        "it has characters a phone number can't hold",
                    ));
                }
            }
        }

        let digits = if international {
            digits
        } else if let Some(rest) = digits.strip_prefix("00") {
            rest.to_owned()
        } else if digits.len() == 11 && digits.starts_with("09") {
            format!("98{}", &digits[1..])
        } else if digits.len() == 10 && digits.starts_with('9') {
            format!("98{digits}")
        } else if digits.len() == 12 && digits.starts_with("989") {
            digits
        } else {
            return Err(invalid(
                &digits,
                "it needs a country code, such as `+989121234567`",
            ));
        };

        let valid = (7..=15).contains(&digits.len())
            && digits.bytes().all(|byte| byte.is_ascii_digit())
            && !digits.starts_with('0');
        if !valid {
            return Err(invalid(
                &digits,
                "it needs a country code and 7 to 15 digits, and its first digit can't be zero",
            ));
        }
        if let Some(mobile) = digits.strip_prefix("98")
            && (mobile.len() != 10 || !mobile.starts_with('9'))
        {
            return Err(invalid(
                &digits,
                "an Iranian mobile number needs `98` and a `9` after it",
            ));
        }

        Ok(Self {
            e164: format!("+{digits}"),
        })
    }

    /// The number in E.164 form, such as `+989121234567`.
    #[must_use]
    pub fn as_e164(&self) -> &str {
        &self.e164
    }

    /// The number as Iran writes it, such as `09121234567`, or `None` for another country.
    #[must_use]
    pub fn national(&self) -> Option<String> {
        self.iranian().map(|digits| format!("0{digits}"))
    }

    /// The number without its country code, such as `9121234567`, or `None` for another country.
    #[must_use]
    pub fn iranian(&self) -> Option<&str> {
        self.e164.strip_prefix("+98")
    }

    /// The number as a messenger that addresses Iran needs it, such as `989121234567`.
    #[must_use]
    pub fn with_country_code(&self) -> Option<&str> {
        self.e164.strip_prefix('+')
    }

    /// The number as a log line spells it: the country and network prefix, then the last four
    /// digits, such as `+989***4567`. A number too short to hide digits becomes `+***`.
    #[must_use]
    pub fn masked(&self) -> String {
        mask(&self.e164[1..], "+")
    }
}

fn mask(digits: &str, plus: &str) -> String {
    if digits.len() < 9 {
        return format!("{plus}***");
    }

    format!("{plus}{}***{}", &digits[..3], &digits[digits.len() - 4..])
}

fn ascii_digit(character: char) -> Option<char> {
    let digit = match character {
        '\u{6f0}'..='\u{6f9}' => character as u32 - 0x6f0,
        '\u{660}'..='\u{669}' => character as u32 - 0x660,
        _ => return None,
    };

    char::from_digit(digit, 10)
}

fn invalid(digits: &str, reason: &'static str) -> Error {
    Error::InvalidRecipient {
        input: mask(digits, ""),
        reason,
    }
}

impl fmt::Display for Recipient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.e164)
    }
}

impl std::str::FromStr for Recipient {
    type Err = Error;

    fn from_str(input: &str) -> Result<Self> {
        Self::parse(input)
    }
}

impl TryFrom<String> for Recipient {
    type Error = Error;

    fn try_from(input: String) -> Result<Self> {
        Self::parse(&input)
    }
}

impl Serialize for Recipient {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.e164)
    }
}

impl<'de> Deserialize<'de> for Recipient {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;

        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_writing_an_iranian_number_reads_the_same() {
        for input in [
            "09121234567",
            "+989121234567",
            "00989121234567",
            "989121234567",
            "9121234567",
            "0912-123-4567",
            "0912 123 4567",
            "+98 (912) 123-4567",
            "۰۹۱۲۱۲۳۴۵۶۷",
            "٠٩١٢١٢٣٤٥٦٧",
            "  09121234567  ",
            "\u{200e}+989121234567",
            "\u{200f}۰۹۱۲۱۲۳۴۵۶۷",
            "+98 912 123 4567",
        ] {
            let recipient = Recipient::parse(input).unwrap();
            assert_eq!(recipient.as_e164(), "+989121234567", "{input}");
            assert_eq!(
                recipient.national().as_deref(),
                Some("09121234567"),
                "{input}"
            );
            assert_eq!(recipient.iranian(), Some("9121234567"), "{input}");
            assert_eq!(
                recipient.with_country_code(),
                Some("989121234567"),
                "{input}"
            );
        }
    }

    #[test]
    fn another_country_keeps_its_e164_form_and_has_no_national_form() {
        let recipient = Recipient::parse("+49 30 901820").unwrap();

        assert_eq!(recipient.as_e164(), "+4930901820");
        assert_eq!(recipient.national(), None);
        assert_eq!(recipient.iranian(), None);
        assert_eq!(recipient.with_country_code(), Some("4930901820"));
    }

    #[test]
    fn a_broken_iranian_number_is_refused_instead_of_made_into_another_one() {
        for input in [
            "",
            "abc",
            "0912",
            "0123456789",
            "+0123456789",
            "0912/123/4567",
            "۰۹۱۲x",
            "+9809121234567",
            "+98912123",
            "+98912123456789",
            "1234567",
            "9121234",
            "9809121234567",
        ] {
            let error = Recipient::parse(input).unwrap_err();
            assert!(error.is_permanent(), "{input}");
            assert!(matches!(error, Error::InvalidRecipient { .. }), "{input}");
        }
    }

    #[test]
    fn a_refused_number_never_puts_its_digits_in_the_error() {
        let error = Recipient::parse("+98912123456789").unwrap_err();
        let printed = error.to_string();

        assert!(!printed.contains("912123456789"), "{printed}");
        assert!(!printed.contains("8912123"), "{printed}");
        assert!(printed.contains("989***6789"), "{printed}");
    }

    #[test]
    fn a_masked_number_keeps_enough_to_debug_and_too_little_to_reach() {
        let recipient = Recipient::parse("09121234567").unwrap();

        assert_eq!(recipient.masked(), "+989***4567");
        assert_eq!(
            Recipient::parse("+4930901820").unwrap().masked(),
            "+493***1820"
        );
        assert_eq!(Recipient::parse("+6834002").unwrap().masked(), "+***");
    }

    #[test]
    fn a_recipient_travels_through_serialization_and_refuses_a_bad_one() {
        let recipient = Recipient::parse("09121234567").unwrap();
        let json = serde_json::to_string(&recipient).unwrap();

        assert_eq!(json, "\"+989121234567\"");
        assert_eq!(serde_json::from_str::<Recipient>(&json).unwrap(), recipient);
        assert!(serde_json::from_str::<Recipient>("\"0912\"").is_err());
    }
}
