//! Text messages, voice codes, and one-time passwords for Laravel for Rust applications.
//!
//! A gateway driver sends a message through one provider: a text message to one number, the same
//! text to many, a different text to each recipient, a template, or a voice code. The message's
//! length is measured before it is sent, so a message that a provider would split or reject fails
//! in the caller instead of costing credit.
//!
//! ```
//! use laravel_sms::recipient::Recipient;
//!
//! let number = Recipient::parse("۰۹۱۲ ۱۲۳ ۴۵۶۷").unwrap();
//! assert_eq!(number.as_e164(), "+989121234567");
//! assert_eq!(number.national().as_deref(), Some("09121234567"));
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod channel;
pub mod config;
pub mod error;
pub mod fake;
pub mod gateway;
mod http;
pub mod message;
pub mod otp;
pub mod pending;
pub mod provider;
pub mod recipient;
pub mod text;

pub use channel::{BaleGateway, Message as ChannelMessage, SmsGateway};
pub use config::{GATEWAYS, Settings};
pub use error::{Error, OtpError, Result};
pub use fake::{Fakes, Sent, SmsFake, fake};
pub use gateway::{Balance, BoxFuture, Capability, CreditUnit, DeliveryStatus, Driver, Receipt};
pub use message::{Outgoing, Template};
pub use pending as sms;
pub use provider::{Log, SmsServiceProvider};
pub use recipient::Recipient;
pub use text::{Encoding, Measured, measure};

/// Bale's own entry points, which send through its gateway.
pub mod bale {
    use crate::pending::{self, Pending};

    /// Start one message to one number.
    pub fn to(number: impl Into<String>) -> Pending {
        pending::to(number).gateway("bale")
    }

    /// Start a one-time code in Bale's secure message to one number.
    pub fn otp(number: impl Into<String>, code: impl Into<String>) -> Pending {
        pending::otp(number, code).gateway("bale")
    }
}
