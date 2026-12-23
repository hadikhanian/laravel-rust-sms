//! What a gateway can do, how a driver answers, and what it reports back.

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use laravel::numeric::Decimal;

use crate::message::{Outgoing, Template};
use crate::text::Encoding;
use crate::{Error, Recipient, Result};

/// A future a driver returns, so drivers stay object-safe without another dependency.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a gateway can do.
///
/// A gateway that doesn't support a capability fails with [`Error::Unsupported`] instead of
/// pretending, so a caller learns about the limit before it spends credit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    /// One text message to one number.
    Send,
    /// One text to many numbers.
    Bulk,
    /// A different text for each number.
    Each,
    /// A provider template with its parameters.
    Template,
    /// A one-time code read by a voice call.
    VoiceOtp,
    /// A one-time code in the provider's own secure message, such as a messenger's code message.
    Otp,
    /// The account's remaining credit.
    Balance,
    /// A message's delivery state.
    Status,
}

impl Capability {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Bulk => "bulk",
            Self::Each => "each",
            Self::Template => "template",
            Self::VoiceOtp => "voice_otp",
            Self::Otp => "otp",
            Self::Balance => "balance",
            Self::Status => "status",
        }
    }
}

/// The unit a provider counts credit in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditUnit {
    /// Iranian rials, the unit sms.ir and WebOne report.
    Rial,
    /// Iranian tomans, which a provider that prices in tomans reports.
    Toman,
    /// A count of messages, which a provider that sells packages reports.
    Count,
    /// A unit the provider doesn't name.
    Unknown,
}

/// What a provider says is left in the account.
#[derive(Debug, Clone)]
pub struct Balance {
    /// The amount, exact and never a float.
    pub amount: Decimal,
    /// The unit the amount is in.
    pub unit: CreditUnit,
}

/// What a provider says became of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryStatus {
    /// The provider accepted the message and hasn't sent it to a network yet.
    Queued,
    /// The provider handed the message to a network.
    Sent,
    /// A handset received the message.
    Delivered,
    /// The message won't arrive, with the provider's reason when it gives one.
    Failed {
        /// The provider's explanation, with numbers and credentials removed.
        reason: Option<String>,
    },
    /// The provider has no state for this message, or its answer isn't one this crate knows.
    Unknown,
}

/// What a provider accepted, so a caller can keep its ids and its bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    gateway: &'static str,
    ids: Vec<String>,
    recipients: usize,
    parts: u32,
    cost: Option<Decimal>,
}

impl Receipt {
    pub(crate) fn new(
        gateway: &'static str,
        ids: Vec<String>,
        recipients: usize,
        parts: u32,
        cost: Option<Decimal>,
    ) -> Self {
        Self {
            gateway,
            ids,
            recipients,
            parts,
            cost,
        }
    }

    pub(crate) const fn sent(gateway: &'static str) -> Self {
        Self {
            gateway,
            ids: Vec::new(),
            recipients: 1,
            parts: 1,
            cost: None,
        }
    }

    /// The gateway that accepted the message.
    #[must_use]
    pub const fn gateway(&self) -> &'static str {
        self.gateway
    }

    /// The provider's ids for the messages, one per recipient or per chunk.
    #[must_use]
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// The provider's first id, when it sent one.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        self.ids.first().map(String::as_str)
    }

    /// How many recipients the message reached.
    #[must_use]
    pub const fn recipients(&self) -> usize {
        self.recipients
    }

    /// How many parts the provider billed for.
    #[must_use]
    pub const fn parts(&self) -> u32 {
        self.parts
    }

    /// What the provider charged, in its own unit, when it says.
    #[must_use]
    pub fn cost(&self) -> Option<&Decimal> {
        self.cost.as_ref()
    }
}

/// One provider's send path.
///
/// A driver implements what its provider actually offers. Everything else answers
/// [`Error::Unsupported`], so a caller never mistakes a silent no-op for a send.
pub trait Driver: Send + Sync {
    /// The gateway's name, as configuration spells it.
    fn name(&self) -> &'static str;

    /// Whether the provider offers this capability.
    fn supports(&self, capability: Capability) -> bool;

    /// The longest message this provider accepts in this encoding, when it has a limit this
    /// crate knows.
    ///
    /// The limits differ by encoding: a provider that counts characters accepts more GSM 7-bit
    /// units than UCS-2 ones for the same byte budget.
    fn max_units(&self, encoding: Encoding) -> Option<usize> {
        let _ = encoding;

        None
    }

    /// Send one text message to one number.
    fn send<'a>(
        &'a self,
        to: &'a Recipient,
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>>;

    /// Send the same text to many numbers in one call.
    fn bulk<'a>(
        &'a self,
        to: &'a [Recipient],
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>> {
        let _ = (to, message);

        unsupported(self.name(), Capability::Bulk)
    }

    /// Send a different text to each number in one call.
    fn each<'a>(&'a self, pairs: &'a [(Recipient, Outgoing)]) -> BoxFuture<'a, Result<Receipt>> {
        let _ = pairs;

        unsupported(self.name(), Capability::Each)
    }

    /// Send a provider template.
    fn template<'a>(
        &'a self,
        to: &'a Recipient,
        template: &'a Template,
    ) -> BoxFuture<'a, Result<Receipt>> {
        let _ = (to, template);

        unsupported(self.name(), Capability::Template)
    }

    /// Read a one-time code in a voice call.
    fn voice_otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        let _ = (to, code);

        unsupported(self.name(), Capability::VoiceOtp)
    }

    /// Send a one-time code in the provider's own secure message.
    fn otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        let _ = (to, code);

        unsupported(self.name(), Capability::Otp)
    }

    /// Read the account's remaining credit.
    fn balance(&self) -> BoxFuture<'_, Result<Balance>> {
        unsupported(self.name(), Capability::Balance)
    }

    /// Read what became of a message the provider accepted.
    fn status<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<DeliveryStatus>> {
        let _ = id;

        unsupported(self.name(), Capability::Status)
    }
}

pub(crate) fn unsupported<T: 'static>(
    gateway: &'static str,
    capability: Capability,
) -> BoxFuture<'static, Result<T>> {
    Box::pin(async move {
        Err(Error::Unsupported {
            gateway,
            capability,
        })
    })
}

impl fmt::Debug for dyn Driver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Driver")
            .field("name", &self.name())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TextOnly;

    impl Driver for TextOnly {
        fn name(&self) -> &'static str {
            "text-only"
        }

        fn supports(&self, capability: Capability) -> bool {
            capability == Capability::Send
        }

        fn max_units(&self, encoding: Encoding) -> Option<usize> {
            match encoding {
                Encoding::Gsm7 => Some(4000),
                Encoding::Ucs2 => Some(1800),
            }
        }

        fn send<'a>(&'a self, _: &'a Recipient, _: &'a Outgoing) -> BoxFuture<'a, Result<Receipt>> {
            Box::pin(async { Ok(Receipt::sent("text-only")) })
        }
    }

    #[tokio::test]
    async fn a_capability_a_driver_lacks_fails_before_any_request() {
        let driver = TextOnly;
        let to = Recipient::parse("09121234567").unwrap();

        assert!(driver.supports(Capability::Send));
        assert!(!driver.supports(Capability::VoiceOtp));
        assert_eq!(driver.max_units(Encoding::Gsm7), Some(4000));
        assert_eq!(driver.max_units(Encoding::Ucs2), Some(1800));

        let error = driver.voice_otp(&to, "482913").await.unwrap_err();
        assert!(matches!(
            error,
            Error::Unsupported {
                gateway: "text-only",
                capability: Capability::VoiceOtp
            }
        ));
        assert!(
            driver
                .bulk(std::slice::from_ref(&to), &Outgoing::new("hi"))
                .await
                .is_err()
        );
        assert!(
            driver
                .each(&[(to.clone(), Outgoing::new("hi"))])
                .await
                .is_err()
        );
        assert!(driver.template(&to, &Template::new("otp")).await.is_err());
        assert!(driver.balance().await.is_err());
        assert!(driver.status("ref-1").await.is_err());
        assert_eq!(
            driver.send(&to, &Outgoing::new("hi")).await.unwrap(),
            Receipt::sent("text-only")
        );
    }

    #[test]
    fn a_receipt_keeps_every_id_a_chunked_send_produced() {
        let receipt = Receipt::new(
            "kavenegar",
            vec!["1".into(), "2".into()],
            2,
            2,
            Some("700".parse().unwrap()),
        );

        assert_eq!(receipt.id(), Some("1"));
        assert_eq!(receipt.ids(), ["1", "2"]);
        assert_eq!(receipt.recipients(), 2);
        assert_eq!(
            receipt.cost().map(ToString::to_string).as_deref(),
            Some("700")
        );
    }
}
