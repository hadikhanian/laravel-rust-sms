//! What can go wrong, and whether sending again can help.

use std::error::Error as StdError;
use std::fmt;

use crate::gateway::Capability;

/// The result of a send, a measurement, or a configuration read.
pub type Result<T> = std::result::Result<T, Error>;

/// Why a one-time code couldn't be sent or verified.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OtpError {
    /// No live code matches this number and purpose.
    NotFound,
    /// The code's time ran out.
    Expired,
    /// The code was wrong. The stored code has `attempts_left` tries left.
    Mismatch {
        /// How many tries the code still accepts.
        attempts_left: u8,
    },
    /// Every try the code allowed is spent.
    TooManyAttempts,
    /// Another request already consumed the code.
    AlreadyUsed,
    /// A number may ask for another code after `retry_after` seconds.
    Cooldown {
        /// How many seconds the number waits.
        retry_after: u64,
    },
    /// The number or the address asked for too many codes in an hour.
    RateLimited,
    /// The code was bound to another user or session.
    BoundToAnother,
}

impl fmt::Display for OtpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("no live code matches this number and purpose"),
            Self::Expired => f.write_str("the code expired"),
            Self::Mismatch { attempts_left } => {
                write!(f, "the code is wrong, with {attempts_left} tries left")
            }
            Self::TooManyAttempts => f.write_str("the code accepted all the tries it allowed"),
            Self::AlreadyUsed => f.write_str("the code was already used"),
            Self::Cooldown { retry_after } => {
                write!(f, "another code may be asked for in {retry_after} seconds")
            }
            Self::RateLimited => f.write_str("too many codes were asked for this hour"),
            Self::BoundToAnother => f.write_str("the code belongs to another user or session"),
        }
    }
}

impl StdError for OtpError {}

/// Why a send, a measurement, or a configuration read failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The input isn't a phone number this crate can address.
    InvalidRecipient {
        /// The input with its digits masked, such as `989***6789`.
        input: String,
        /// What was wrong with it.
        reason: &'static str,
    },
    /// The message is longer than the gateway accepts, before anything is sent.
    TooLong {
        /// The message's length in the gateway's units.
        units: usize,
        /// How many message parts it needs.
        parts: usize,
        /// The gateway's limit in those units.
        max: usize,
        /// The gateway that set the limit.
        gateway: &'static str,
    },
    /// The gateway doesn't offer this capability.
    Unsupported {
        /// The gateway's name.
        gateway: &'static str,
        /// What it doesn't offer.
        capability: Capability,
    },
    /// A provider refused or failed the message.
    Provider {
        /// The gateway's name.
        gateway: &'static str,
        /// The provider's own error code, when it sends one.
        code: Option<i64>,
        /// The provider's message, with credentials and numbers removed.
        message: String,
        /// Whether sending the same message again can help.
        retryable: bool,
        /// The HTTP error behind the refusal, when there was one.
        ///
        /// A queued delivery reads the chain to tell a refusal from an outage, so the HTTP error
        /// has to stay reachable through [`source`](StdError::source).
        source: Option<Box<dyn StdError + Send + Sync>>,
    },
    /// A one-time code couldn't be sent or verified.
    Otp(OtpError),
    /// The configuration can't be used as it stands.
    Config(String),
}

impl Error {
    /// A provider failure, with the HTTP error that carried it, if any.
    pub(crate) fn provider(
        gateway: &'static str,
        code: Option<i64>,
        message: impl Into<String>,
        retryable: bool,
        source: Option<Box<dyn StdError + Send + Sync>>,
    ) -> Self {
        Self::Provider {
            gateway,
            code,
            message: message.into(),
            retryable,
            source,
        }
    }

    /// Whether sending the same message again can help.
    ///
    /// A queued job that reads this can stop retrying a refusal instead of spending its
    /// attempts on an error that won't change.
    #[must_use]
    pub fn is_permanent(&self) -> bool {
        match self {
            Self::InvalidRecipient { .. }
            | Self::TooLong { .. }
            | Self::Unsupported { .. }
            | Self::Otp(_)
            | Self::Config(_) => true,
            Self::Provider { retryable, .. } => !retryable,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRecipient { input, reason } => {
                write!(f, "`{input}` isn't a phone number: {reason}")
            }
            Self::TooLong {
                units,
                parts,
                max,
                gateway,
            } => write!(
                f,
                "the message is {units} units long, which needs {parts} parts, and `{gateway}` accepts {max}"
            ),
            Self::Unsupported {
                gateway,
                capability,
            } => {
                write!(f, "`{gateway}` doesn't support {}", capability.as_str())
            }
            Self::Provider {
                gateway,
                code,
                message,
                ..
            } => match code {
                Some(code) => write!(f, "`{gateway}` returned {code}: {message}"),
                None => write!(f, "`{gateway}` failed: {message}"),
            },
            Self::Otp(error) => write!(f, "one-time code: {error}"),
            Self::Config(message) => f.write_str(message),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Provider {
                source: Some(source),
                ..
            } => Some(source.as_ref()),
            Self::Otp(error) => Some(error),
            _ => None,
        }
    }
}

impl From<OtpError> for Error {
    fn from(error: OtpError) -> Self {
        Self::Otp(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_provider_refusal_is_permanent_and_a_provider_timeout_is_not() {
        let refused = Error::provider("smsir", Some(102), "insufficient credit", false, None);
        let busy = Error::provider("smsir", Some(0), "system problem", true, None);

        assert!(refused.is_permanent());
        assert!(!busy.is_permanent());
        assert!(
            Error::Unsupported {
                gateway: "smsir",
                capability: Capability::VoiceOtp
            }
            .is_permanent()
        );
        assert!(Error::Otp(OtpError::Expired).is_permanent());
    }

    #[test]
    fn a_provider_error_keeps_its_http_error_in_the_chain() {
        let source = std::io::Error::other("connection reset");
        let error = Error::provider(
            "webone",
            None,
            "the connection dropped",
            true,
            Some(Box::new(source)),
        );

        assert!(error.source().is_some());
        assert!(error.to_string().contains("webone"));
    }

    #[test]
    fn every_error_says_what_went_wrong_without_its_secrets() {
        assert!(
            Error::InvalidRecipient {
                input: "989***6789".into(),
                reason: "it needs a country code"
            }
            .to_string()
            .contains("needs a country code")
        );
        assert!(
            Error::TooLong {
                units: 400,
                parts: 3,
                max: 200,
                gateway: "kavenegar"
            }
            .to_string()
            .contains("needs 3 parts")
        );
        assert!(
            Error::Unsupported {
                gateway: "smsir",
                capability: Capability::VoiceOtp
            }
            .to_string()
            .contains("voice_otp")
        );
        assert!(
            Error::Config("no key".into())
                .to_string()
                .contains("no key")
        );
        assert_eq!(
            Error::from(OtpError::Expired).to_string(),
            "one-time code: the code expired"
        );
    }

    #[test]
    fn every_one_time_code_failure_says_what_happened() {
        for (error, expected) in [
            (OtpError::NotFound, "no live code"),
            (OtpError::Expired, "expired"),
            (OtpError::Mismatch { attempts_left: 3 }, "3 tries left"),
            (OtpError::TooManyAttempts, "all the tries"),
            (OtpError::AlreadyUsed, "already used"),
            (OtpError::Cooldown { retry_after: 42 }, "42 seconds"),
            (OtpError::RateLimited, "too many codes"),
            (OtpError::BoundToAnother, "another user"),
        ] {
            assert!(error.to_string().contains(expected), "{error}");
        }
    }
}
