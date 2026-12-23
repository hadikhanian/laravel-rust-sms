//! The shared HTTP client the gateway drivers use.

use std::sync::LazyLock;
use std::time::Duration;

use laravel::http::client::{Client, reqwest};

use crate::Error;

static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::new().configure_transport(|transport| {
        transport
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
    })
});

/// The client each driver shares: it follows no redirect, so a key reaches only the provider,
/// and it never retries, so a queued delivery's attempts are the only ones.
pub(crate) fn client() -> &'static Client {
    &CLIENT
}

/// Turn a response the provider refused into an error the queue can classify.
///
/// The HTTP error stays in the chain, so a queued delivery tells a refusal from an outage.
pub(crate) fn refused(
    gateway: &'static str,
    response: laravel::http::client::Response,
    message: impl Into<String>,
) -> Error {
    let status = response.status().as_u16();
    let retryable = matches!(status, 408 | 409 | 429) || status >= 500;
    let message = summarize(message.into());
    let source: Box<dyn std::error::Error + Send + Sync> =
        Box::new(laravel::http::client::Error::Status(Box::new(response)));

    Error::provider(gateway, None, message, retryable, Some(source))
}

/// Turn a response body this crate can't read into an error that won't get better on a retry.
pub(crate) fn undecodable(gateway: &'static str, error: laravel::http::client::Error) -> Error {
    Error::provider(
        gateway,
        None,
        "the provider's answer wasn't the shape this crate reads",
        false,
        Some(Box::new(error)),
    )
}

/// Turn a request that never produced a response into an error.
pub(crate) fn unreachable(gateway: &'static str, error: laravel::http::client::Error) -> Error {
    let retryable = !error.is_permanent();

    Error::provider(
        gateway,
        None,
        "the request to the provider didn't complete",
        retryable,
        Some(Box::new(error)),
    )
}

/// Refuse a number a provider that only reaches Iran can't address.
pub(crate) fn iran_only(to: &crate::Recipient) -> crate::Result<()> {
    if to.iranian().is_none() {
        return Err(Error::InvalidRecipient {
            input: to.masked(),
            reason: "this gateway addresses Iranian numbers only",
        });
    }

    Ok(())
}

/// Read a provider's decimal amount without a float.
pub(crate) fn decimal(number: Option<&serde_json::Number>) -> Option<laravel::numeric::Decimal> {
    number.and_then(|number| number.to_string().parse().ok())
}

/// Add up what several chunks of one send cost.
pub(crate) fn total(
    left: Option<laravel::numeric::Decimal>,
    right: Option<laravel::numeric::Decimal>,
) -> Option<laravel::numeric::Decimal> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left + right),
        (left, right) => left.or(right),
    }
}

/// Keep a provider's answer to one short line.
pub(crate) fn summarize(message: String) -> String {
    let trimmed = message.trim();
    let short: String = trimmed.chars().take(200).collect();
    if short.len() < trimmed.len() {
        format!("{short}…")
    } else {
        short
    }
}

/// A stable positive number for a gateway that wants a numeric request id, such as Kavenegar's
/// `localid`. The same message id always yields the same number, so a retry doesn't send twice.
pub(crate) fn numeric_id(id: &str) -> i64 {
    let mut value: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in id.bytes() {
        value ^= u64::from(byte);
        value = value.wrapping_mul(0x0000_0100_0000_01b3);
    }

    i64::try_from(value & 0x7fff_ffff_ffff_ffff)
        .unwrap_or(i64::MAX)
        .max(1)
}

/// How long a request may take before the client gives up.
pub(crate) fn timeout(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}
