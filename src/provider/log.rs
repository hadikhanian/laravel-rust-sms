//! The gateway that writes messages to the log instead of sending them.

use crate::gateway::{BoxFuture, Capability, Driver, Receipt};
use crate::message::{Outgoing, Template};
use crate::text::measure;
use crate::{Error, Recipient, Result};

/// Writes each message to the log and sends nothing.
///
/// It is the default gateway, so an application can run and its tests can pass without a
/// provider key. The number is masked and the text is logged at `debug`, so production logs stay
/// free of both.
#[derive(Debug, Default, Clone, Copy)]
pub struct Log;

impl Driver for Log {
    fn name(&self) -> &'static str {
        "log"
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Send
                | Capability::Bulk
                | Capability::Each
                | Capability::Template
                | Capability::VoiceOtp
        )
    }

    fn send<'a>(
        &'a self,
        to: &'a Recipient,
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            message.check()?;
            logged(to, message.text());

            Ok(Receipt::new(
                "log",
                Vec::new(),
                1,
                parts(message.text()),
                None,
            ))
        })
    }

    fn bulk<'a>(
        &'a self,
        to: &'a [Recipient],
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            message.check()?;
            if to.is_empty() {
                return Err(empty("bulk"));
            }
            for recipient in to {
                logged(recipient, message.text());
            }

            Ok(Receipt::new(
                "log",
                Vec::new(),
                to.len(),
                parts(message.text()) * u32::try_from(to.len()).unwrap_or(u32::MAX),
                None,
            ))
        })
    }

    fn each<'a>(&'a self, pairs: &'a [(Recipient, Outgoing)]) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if pairs.is_empty() {
                return Err(empty("each"));
            }
            let mut billed = 0;
            for (recipient, message) in pairs {
                message.check()?;
                logged(recipient, message.text());
                billed += parts(message.text());
            }

            Ok(Receipt::new("log", Vec::new(), pairs.len(), billed, None))
        })
    }

    fn template<'a>(
        &'a self,
        to: &'a Recipient,
        template: &'a Template,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            template.check()?;
            logged(to, &format!("template `{}`", template.name()));

            Ok(Receipt::sent("log"))
        })
    }

    fn voice_otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Error::Config(
                    "a voice code is the code's digits, and nothing else".into(),
                ));
            }
            logged(to, "voice code");

            Ok(Receipt::sent("log"))
        })
    }
}

fn parts(text: &str) -> u32 {
    u32::try_from(measure(text).parts).unwrap_or(u32::MAX)
}

fn empty(kind: &str) -> Error {
    Error::Config(format!("a {kind} send needs at least one recipient"))
}

fn logged(to: &Recipient, what: &str) {
    tracing::info!(target: "laravel_sms", gateway = "log", to = %to.masked(), parts = measure(what).parts, "SMS logged");
    tracing::debug!(target: "laravel_sms", gateway = "log", to = %to.masked(), text = what, "SMS text");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipient(number: &str) -> Recipient {
        Recipient::parse(number).unwrap()
    }

    #[tokio::test]
    async fn the_log_gateway_reports_what_it_would_have_sent() {
        let log = Log;
        let to = recipient("09121234567");

        let receipt = log.send(&to, &Outgoing::new("سلام")).await.unwrap();
        assert_eq!(receipt.gateway(), "log");
        assert_eq!(receipt.recipients(), 1);
        assert_eq!(receipt.parts(), 1);
        assert_eq!(receipt.id(), None);

        let long = Outgoing::new("a".repeat(161));
        let many = log
            .bulk(&[to.clone(), recipient("09351234567")], &long)
            .await
            .unwrap();
        assert_eq!(many.recipients(), 2);
        assert_eq!(many.parts(), 4);
    }

    #[tokio::test]
    async fn a_peer_to_peer_send_bills_the_parts_of_every_message() {
        let log = Log;
        let pairs = [
            (recipient("09121234567"), Outgoing::new("hi")),
            (recipient("09351234567"), Outgoing::new("a".repeat(161))),
        ];

        let receipt = log.each(&pairs).await.unwrap();

        assert_eq!(receipt.recipients(), 2);
        assert_eq!(receipt.parts(), 3);
    }

    #[tokio::test]
    async fn an_empty_recipient_list_and_a_bad_voice_code_are_refused_before_any_request() {
        let log = Log;
        let to = recipient("09121234567");

        assert!(log.bulk(&[], &Outgoing::new("hi")).await.is_err());
        assert!(log.each(&[]).await.is_err());
        assert!(log.voice_otp(&to, "").await.is_err());
        assert!(log.voice_otp(&to, "12a456").await.is_err());
        assert!(log.voice_otp(&to, "482913").await.is_ok());
    }

    #[tokio::test]
    async fn the_log_gateway_refuses_a_message_a_provider_would() {
        let log = Log;
        let to = recipient("09121234567");

        assert!(log.send(&to, &Outgoing::new("  ")).await.is_err());
        assert!(log.template(&to, &Template::new("")).await.is_err());
    }
}
