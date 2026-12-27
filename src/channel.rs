//! The notification channels that send through this crate's gateways.

use serde::{Deserialize, Serialize};

use crate::Recipient;
use crate::pending;

/// A notification's message on the text message channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// The message's text.
    pub text: String,
    /// A provider template and its values, in place of the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Template>,
    /// The gateway the message goes through, in place of the default one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    /// The line or sender the message goes out from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// A template a notification fills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    /// The provider-side template name or id.
    pub name: String,
    /// The placeholders, in order.
    pub values: Vec<(String, String)>,
}

impl Message {
    /// A message with this text.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            template: None,
            gateway: None,
            from: None,
        }
    }

    /// Send this message through the named gateway.
    pub fn gateway(mut self, gateway: impl Into<String>) -> Self {
        self.gateway = Some(gateway.into());
        self
    }

    /// Send this message from this line or sender.
    pub fn from(mut self, from: impl Into<String>) -> Self {
        self.from = Some(from.into());
        self
    }

    /// Fill one template placeholder, which turns the message into a template message.
    pub fn value(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.template
            .get_or_insert_with(|| Template {
                name: String::new(),
                values: Vec::new(),
            })
            .values
            .push((name.into(), value.into()));

        self
    }

    /// Use this provider template.
    pub fn template(mut self, name: impl Into<String>) -> Self {
        self.template = Some(Template {
            name: name.into(),
            values: Vec::new(),
        });

        self
    }

    /// Refuse a message a provider would reject anyway, before any request.
    ///
    /// # Errors
    ///
    /// Fails when the message has no text and no template, or a template has no name.
    pub fn check(&self) -> crate::Result<()> {
        match &self.template {
            Some(template) if template.name.trim().is_empty() => Err(crate::Error::Config(
                "the notification's template has no name".into(),
            )),
            Some(_) => Ok(()),
            None if self.text.trim().is_empty() => Err(crate::Error::Config(
                "the notification's message has no text".into(),
            )),
            None => Ok(()),
        }
    }

    async fn deliver(
        self,
        default_gateway: Option<&'static str>,
        to: Recipient,
    ) -> laravel::Result<()> {
        let mut message = match self.template {
            Some(template) => {
                let mut pending = pending::template(template.name).to(to.as_e164());
                for (name, value) in template.values {
                    pending = pending.value(name, value);
                }
                pending
            }
            None => pending::to(to.as_e164()).text(self.text),
        };
        if let Some(gateway) = self.gateway.or(default_gateway.map(str::to_owned)) {
            message = message.gateway(gateway);
        }
        if let Some(from) = self.from {
            message = message.from(from);
        }

        match message.send().await {
            Ok(_) => Ok(()),
            Err(error) if error.is_permanent() => {
                Err(laravel::queue::Refused::new(error.to_string()).into())
            }
            Err(error) => Err(error.into()),
        }
    }
}

/// The text message channel.
///
/// A notification lists this channel and implements its message, and the notifiable returns the
/// number the message goes to.
#[derive(Clone, Copy, Debug)]
pub struct SmsGateway;

#[laravel::notification::channel(name = "laravel_sms::sms")]
impl SmsGateway {
    async fn send(route: Recipient, message: Message) -> laravel::Result<()> {
        message.deliver(None, route).await
    }

    fn check(message: &Message) -> laravel::Result<()> {
        message.check()?;

        Ok(())
    }
}

/// The Bale channel, which reaches a number inside the Bale messenger.
#[derive(Clone, Copy, Debug)]
pub struct BaleGateway;

#[laravel::notification::channel(name = "laravel_sms::bale")]
impl BaleGateway {
    async fn send(route: Recipient, message: Message) -> laravel::Result<()> {
        message.deliver(Some("bale"), route).await
    }

    fn check(message: &Message) -> laravel::Result<()> {
        message.check()?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_env;

    #[test]
    fn a_message_needs_text_or_a_named_template() {
        assert!(Message::text("hi").check().is_ok());
        assert!(Message::text("  ").check().is_err());
        assert!(
            Message::text("")
                .template("otp")
                .value("code", "1")
                .check()
                .is_ok()
        );
        assert!(Message::text("").template(" ").check().is_err());
    }

    #[tokio::test]
    async fn a_message_delivers_through_the_default_gateway_and_through_bale() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            let fake = crate::fake::fake().await;
            let to = Recipient::parse("09121234567").unwrap();

            Message::text("hi").deliver(None, to.clone()).await.unwrap();
            fake.assert_sent(|sent| sent.text == "hi" && sent.gateway.is_none());

            Message::text("hello")
                .deliver(Some("bale"), to)
                .await
                .unwrap();
            fake.assert_sent(|sent| {
                sent.text == "hello" && sent.gateway.as_deref() == Some("bale")
            });
        })
        .await;
    }

    #[test]
    fn a_message_survives_the_queue_that_carries_it() {
        let message = Message::text("hi")
            .gateway("kavenegar")
            .from("1000")
            .template("otp")
            .value("code", "482913");
        let json = serde_json::to_string(&message).unwrap();

        assert_eq!(serde_json::from_str::<Message>(&json).unwrap(), message);
    }

    #[tokio::test]
    async fn a_permanent_provider_refusal_is_refused_and_carries_no_secrets() {
        with_env(
            vec![("BALE_KEY", "SECRET"), ("BALE_BOT_ID", "12345")],
            || async {
                let _http = client::fake().with(
                    "safir.bale.ai/*",
                    client::response().status(200).json(json!({
                        "message_id": null,
                        "error_data": [{
                            "phone_number": "989121234567",
                            "code": 17,
                            "description": "the recipient has no Bale account"
                        }]
                    })),
                );
                let to = Recipient::parse("09121234567").unwrap();

                let error =
                    <BaleGateway as laravel::notification::Channel>::send(to, Message::text("hi"))
                        .await
                        .unwrap_err();

                assert!(error.is::<laravel::queue::Refused>(), "{error}");
                assert!(!error.to_string().contains("SECRET"), "{error}");
                assert!(!error.to_string().contains("09121234567"), "{error}");
                assert!(!error.to_string().contains("989121234567"), "{error}");
            },
        )
        .await;

        with_env(
            vec![
                ("SMS_GATEWAY", "kavenegar"),
                ("SMS_KAVENEGAR_KEY", "SECRET"),
            ],
            || async {
                let _http = client::fake().with(
                    "api.kavenegar.com/*",
                    client::response().status(403).body("forbidden"),
                );
                let to = Recipient::parse("09121234567").unwrap();

                let error =
                    <SmsGateway as laravel::notification::Channel>::send(to, Message::text("hi"))
                        .await
                        .unwrap_err();

                assert!(error.is::<laravel::queue::Refused>(), "{error}");
                assert!(!error.to_string().contains("SECRET"), "{error}");
                assert!(!error.to_string().contains("09121234567"), "{error}");
            },
        )
        .await;
    }

    #[tokio::test]
    async fn a_message_no_gateway_will_send_is_refused() {
        with_env(vec![("SMS_GATEWAY", "kavenegar")], || async {
            let to = Recipient::parse("09121234567").unwrap();

            let error =
                <SmsGateway as laravel::notification::Channel>::send(to, Message::text("hi"))
                    .await
                    .unwrap_err();

            assert!(error.is::<laravel::queue::Refused>(), "{error}");
        })
        .await;

        with_env(
            vec![
                ("SMS_GATEWAY", "kavenegar"),
                ("SMS_KAVENEGAR_KEY", "SECRET"),
            ],
            || async {
                let to = Recipient::parse("09121234567").unwrap();

                let error = <SmsGateway as laravel::notification::Channel>::send(
                    to,
                    Message::text("س".repeat(2_000)),
                )
                .await
                .unwrap_err();

                assert!(error.is::<laravel::queue::Refused>(), "{error}");
                assert!(!error.to_string().contains("SECRET"), "{error}");
            },
        )
        .await;

        with_env(
            vec![
                ("SMS_GATEWAY", "raygan"),
                ("SMS_RAYGAN_USER", "SECRET"),
                ("SMS_RAYGAN_PASS", "SECRET"),
                ("SMS_RAYGAN_SENDER", "1000"),
            ],
            || async {
                let to = Recipient::parse("09121234567").unwrap();

                let error = <SmsGateway as laravel::notification::Channel>::send(
                    to,
                    Message::text("").template("otp"),
                )
                .await
                .unwrap_err();

                assert!(error.is::<laravel::queue::Refused>(), "{error}");
                assert!(!error.to_string().contains("SECRET"), "{error}");
            },
        )
        .await;
    }

    #[tokio::test]
    async fn a_transient_provider_failure_is_not_refused() {
        with_env(
            vec![
                ("SMS_GATEWAY", "kavenegar"),
                ("SMS_KAVENEGAR_KEY", "SECRET"),
            ],
            || async {
                let _http = client::fake().with(
                    "api.kavenegar.com/*",
                    client::response().status(200).json(json!({
                        "return": {"status": 500, "message": "busy"},
                        "entries": []
                    })),
                );
                let to = Recipient::parse("09121234567").unwrap();

                let error =
                    <SmsGateway as laravel::notification::Channel>::send(to, Message::text("hi"))
                        .await
                        .unwrap_err();

                assert!(!error.is::<laravel::queue::Refused>(), "{error}");
                assert!(error.is::<crate::Error>(), "{error}");
            },
        )
        .await;

        with_env(
            vec![
                ("SMS_GATEWAY", "kavenegar"),
                ("SMS_KAVENEGAR_KEY", "SECRET"),
            ],
            || async {
                let _http = client::fake().with(
                    "api.kavenegar.com/*",
                    client::response().status(503).body("busy"),
                );
                let to = Recipient::parse("09121234567").unwrap();

                let error =
                    <SmsGateway as laravel::notification::Channel>::send(to, Message::text("hi"))
                        .await
                        .unwrap_err();

                assert!(!error.is::<laravel::queue::Refused>(), "{error}");
                assert!(error.is::<crate::Error>(), "{error}");
            },
        )
        .await;
    }
}
