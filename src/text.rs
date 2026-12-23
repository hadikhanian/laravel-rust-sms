//! How long a message is, before a provider splits it or bills for more parts.
//!
//! A message up to 160 GSM 7-bit units, or 70 other units, fits in one part. A longer one is
//! split, and every part then carries a user-data header, so each part holds 153 or 67 units,
//! including the first. `parts` counts what the provider bills for.

use std::fmt;

/// The characters a text message can use in 160 units per part, rather than the 70 that every
/// other character needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// GSM 7-bit, the alphabet a message in Latin letters fits in.
    Gsm7,
    /// UCS-2, which any Persian or Arabic letter needs.
    Ucs2,
}

impl Encoding {
    /// How many units one part holds when the message fits in a single part.
    #[must_use]
    pub const fn single_part(self) -> usize {
        match self {
            Self::Gsm7 => 160,
            Self::Ucs2 => 70,
        }
    }

    /// How many units each part holds when the message needs more than one.
    #[must_use]
    pub const fn part(self) -> usize {
        match self {
            Self::Gsm7 => 153,
            Self::Ucs2 => 67,
        }
    }
}

impl fmt::Display for Encoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gsm7 => "gsm7",
            Self::Ucs2 => "ucs2",
        })
    }
}

/// A message's length, and how many parts a provider bills for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    /// The alphabet the message is encoded in.
    pub encoding: Encoding,
    /// The message's length in the encoding's units.
    pub units: usize,
    /// How many parts the provider sends. An empty message has none.
    pub parts: usize,
    /// How many units the parts still have room for.
    pub remaining: usize,
}

impl Measured {
    /// How many units the parts together hold.
    ///
    /// A message that needs more than one part pays for the user-data header in every part, so
    /// the first part is no larger than the rest.
    #[must_use]
    pub fn capacity(&self) -> usize {
        if self.parts <= 1 {
            self.encoding.single_part()
        } else {
            self.encoding.part() * self.parts
        }
    }
}

/// Measure a message.
///
/// A message made only of GSM 7-bit characters holds 160 units in one part and 153 in each part
/// after it. One Persian or Arabic letter moves the whole message to UCS-2, which holds 70 and
/// then 67. A character that GSM 7-bit reaches through an escape, such as `€`, `[`, or a form
/// feed, counts as two units. A character outside the basic plane counts as two in UCS-2.
#[must_use]
pub fn measure(text: &str) -> Measured {
    let mut units = 0;
    let mut gsm7 = true;
    for character in text.chars() {
        match gsm7_units(character) {
            Some(width) => units += width,
            None => {
                gsm7 = false;
                break;
            }
        }
    }

    let (encoding, units) = if gsm7 {
        (Encoding::Gsm7, units)
    } else {
        (Encoding::Ucs2, text.encode_utf16().count())
    };
    let (single, part) = (encoding.single_part(), encoding.part());
    let parts = if units == 0 {
        0
    } else if units <= single {
        1
    } else {
        units.div_ceil(part)
    };
    let capacity = if parts <= 1 { single } else { part * parts };

    Measured {
        encoding,
        units,
        parts,
        remaining: capacity.saturating_sub(units),
    }
}

fn gsm7_units(character: char) -> Option<usize> {
    const BASIC: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";
    const ESCAPED: &str = "^{}\\[~]|€\u{c}";

    if BASIC.contains(character) {
        Some(1)
    } else if ESCAPED.contains(character) {
        Some(2)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_text_holds_160_units_in_one_part_and_153_in_every_part_after() {
        let short = measure("Your order shipped");
        assert_eq!(
            (short.encoding, short.units, short.parts),
            (Encoding::Gsm7, 18, 1)
        );
        assert_eq!(short.remaining, 142);
        assert_eq!(short.capacity(), 160);

        let exact = measure(&"a".repeat(160));
        assert_eq!((exact.parts, exact.remaining), (1, 0));

        let over = measure(&"a".repeat(161));
        assert_eq!((over.parts, over.remaining), (2, 145));
        assert_eq!(over.capacity(), 306);

        let full = measure(&"a".repeat(306));
        assert_eq!((full.parts, full.remaining), (2, 0));

        let next = measure(&"a".repeat(307));
        assert_eq!((next.parts, next.capacity(), next.remaining), (3, 459, 152));
    }

    #[test]
    fn one_persian_letter_moves_the_message_to_70_and_67() {
        let persian = measure("کد ورود شما: 482913");
        assert_eq!(persian.encoding, Encoding::Ucs2);
        assert_eq!(persian.units, 19);
        assert_eq!(persian.parts, 1);
        assert_eq!(persian.remaining, 51);

        let exact = measure(&"س".repeat(70));
        assert_eq!((exact.parts, exact.remaining), (1, 0));

        let over = measure(&"س".repeat(71));
        assert_eq!((over.parts, over.capacity(), over.remaining), (2, 134, 63));
    }

    #[test]
    fn an_empty_message_has_no_part_and_all_the_room_of_one() {
        let empty = measure("");

        assert_eq!((empty.units, empty.parts), (0, 0));
        assert_eq!((empty.capacity(), empty.remaining), (160, 160));
    }

    #[test]
    fn escaped_gsm7_characters_cost_two_units_and_other_planes_cost_two_in_ucs2() {
        assert_eq!(measure("€").units, 2);
        assert_eq!(measure("[x]").units, 5);
        assert_eq!(measure("\u{c}").units, 2);
        assert_eq!(measure("🚚").encoding, Encoding::Ucs2);
        assert_eq!(measure("🚚").units, 2);
    }

    #[test]
    fn capacity_and_remaining_add_up_to_the_parsed_length() {
        for text in ["a".repeat(500), "س".repeat(500)] {
            let measured = measure(&text);
            assert_eq!(measured.capacity() - measured.units, measured.remaining);
            assert!(measured.capacity() >= measured.units);
        }
    }
}
