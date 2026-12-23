//! Bale's Safir API, which reaches a number inside the Bale messenger.

use std::time::Duration;

use serde::Deserialize;
use serde::Serialize;

use crate::gateway::{BoxFuture, Capability, Driver, Receipt};
use crate::http::{client, iran_only, refused, timeout, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "bale";
const BASE: &str = "https://safir.bale.ai/api/v3";

/// Bale's driver.
///
/// A Bale message is not a text message: it arrives inside the messenger, so it needs the
/// recipient to have a Bale account, and it has its own secure code message.
pub struct Bale {
    key: String,
    bot_id: i64,
    timeout: Duration,
}

impl Bale {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .bale_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("Bale needs `BALE_KEY`".into()))?;
        let bot_id = settings
            .bale_bot_id
            .ok_or_else(|| Error::Config("Bale needs `BALE_BOT_ID`".into()))?;

        Ok(Self {
            key,
            bot_id,
            timeout: timeout(settings.timeout_seconds),
        })
    }

    async fn send_data(&self, to: &Recipient, id: &str, data: MessageData) -> Result<Receipt> {
        iran_only(to)?;
        let phone = to
            .with_country_code()
            .ok_or_else(|| Error::InvalidRecipient {
                input: to.masked(),
                reason: "Bale needs the number with its country code",
            })?;
        let body = Body {
            request_id: id,
            bot_id: self.bot_id,
            phone_number: phone,
            message_data: data,
        };
        let response = client()
            .post(format!("{BASE}/send_message"))
            .header("api-access-key", &self.key)
            .json(&body)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        let answer: Answer = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if let Some(error) = answer
            .error_data
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|error| error.code != 0)
        {
            return Err(failure(error.code, error.description.clone()));
        }
        if answer.message_id.is_none() {
            return Err(Error::provider(
                GATEWAY,
                None,
                "Bale returned no message id",
                false,
                None,
            ));
        }

        Ok(Receipt::new(
            GATEWAY,
            answer.message_id.into_iter().collect(),
            1,
            1,
            None,
        ))
    }
}

/// Bale's codes: an internal failure and a rate limit clear up; an invalid number, a recipient
/// without Bale, and an empty credit don't.
fn failure(code: i64, description: String) -> Error {
    let retryable = matches!(code, 2 | 3);

    Error::provider(GATEWAY, Some(code), description, retryable, None)
}

#[derive(Serialize)]
struct Body<'a> {
    request_id: &'a str,
    bot_id: i64,
    phone_number: &'a str,
    message_data: MessageData,
}

#[derive(Serialize)]
struct MessageData {
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<Plain>,
    #[serde(skip_serializing_if = "Option::is_none")]
    otp_message: Option<Otp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    template_message: Option<TemplateMessage>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_secure: bool,
}

#[derive(Serialize)]
struct Plain {
    text: String,
}

#[derive(Serialize)]
struct Otp {
    otp: String,
}

#[derive(Serialize)]
struct TemplateMessage {
    template_id: String,
    text_fields: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    message_id: Option<String>,
    #[serde(default)]
    error_data: Option<Vec<ErrorInfo>>,
}

#[derive(Deserialize)]
struct ErrorInfo {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    description: String,
}

impl MessageData {
    fn text(text: &str) -> Self {
        Self {
            message: Some(Plain {
                text: text.to_owned(),
            }),
            otp_message: None,
            template_message: None,
            is_secure: false,
        }
    }

    fn code(code: &str) -> Self {
        Self {
            message: None,
            otp_message: Some(Otp {
                otp: code.to_owned(),
            }),
            template_message: None,
            is_secure: true,
        }
    }
}

impl Driver for Bale {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Send | Capability::Bulk | Capability::Otp | Capability::Template
        )
    }

    fn send<'a>(
        &'a self,
        to: &'a Recipient,
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            message.check()?;

            self.send_data(to, message.id(), MessageData::text(message.text()))
                .await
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
                return Err(Error::Config(
                    "a bulk send needs at least one recipient".into(),
                ));
            }
            let mut ids = Vec::new();
            for (index, recipient) in to.iter().enumerate() {
                let id = format!("{}-{index}", message.id());
                let receipt = self
                    .send_data(recipient, &id, MessageData::text(message.text()))
                    .await?;
                ids.extend(receipt.ids().iter().cloned());
            }

            Ok(Receipt::new(GATEWAY, ids, to.len(), 1, None))
        })
    }

    fn otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Error::Config(
                    "a one-time code is the code's digits, and nothing else".into(),
                ));
            }

            self.send_data(
                to,
                &laravel::str::uuid7().to_string(),
                MessageData::code(code),
            )
            .await
        })
    }

    fn template<'a>(
        &'a self,
        to: &'a Recipient,
        template: &'a Template,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            template.check()?;
            let data = MessageData {
                message: None,
                otp_message: None,
                template_message: Some(TemplateMessage {
                    template_id: template.name().to_owned(),
                    text_fields: template
                        .values()
                        .iter()
                        .map(|(name, value)| (name.clone(), value.clone()))
                        .collect(),
                }),
                is_secure: true,
            };

            self.send_data(to, &laravel::str::uuid7().to_string(), data)
                .await
        })
    }
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> Bale {
        Bale {
            key: "KEY".into(),
            bot_id: 12345,
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_goes_to_the_phone_number_in_country_code_form() {
        with_app(|| async {
            let http = client::fake().with(
                "safir.bale.ai/*",
                client::response()
                    .status(200)
                    .json(json!({"message_id": "b-1", "error_data": null})),
            );

            let receipt = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("سلام"),
                )
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("b-1"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/api/v3/send_message")
                    && request.header("api-access-key") == Some("KEY")
                    && body.contains("\"phone_number\":\"989121234567\"")
                    && body.contains("\"bot_id\":12345")
                    && body.contains("\"message\":{\"text\":\"سلام\"}")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_code_goes_in_the_secure_code_message() {
        with_app(|| async {
            let http = client::fake().with(
                "safir.bale.ai/*",
                client::response()
                    .status(200)
                    .json(json!({"message_id": "b-2", "error_data": []})),
            );

            driver()
                .otp(&Recipient::parse("09121234567").unwrap(), "482913")
                .await
                .unwrap();

            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                body.contains("\"otp_message\":{\"otp\":\"482913\"}")
                    && body.contains("\"is_secure\":true")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_recipient_without_bale_is_a_refusal_and_a_rate_limit_is_not() {
        for (code, retryable) in [(17, false), (8, false), (20, false), (3, true), (2, true)] {
            with_app(|| async move {
                let _http = client::fake().with(
                    "safir.bale.ai/*",
                    client::response().status(200).json(json!({
                        "message_id": null,
                        "error_data": [{"phone_number": "98912", "code": code, "description": "no"}]
                    })),
                );

                let error = driver()
                    .send(
                        &Recipient::parse("09121234567").unwrap(),
                        &Outgoing::new("hi"),
                    )
                    .await
                    .unwrap_err();

                assert_eq!(error.is_permanent(), !retryable, "{code}");
            })
            .await;
        }
    }

    #[tokio::test]
    async fn a_template_fills_its_named_fields() {
        with_app(|| async {
            let http = client::fake().with(
                "safir.bale.ai/*",
                client::response()
                    .status(200)
                    .json(json!({"message_id": "b-3", "error_data": null})),
            );

            driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("welcome").value("name", "Hadi"),
                )
                .await
                .unwrap();

            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                body.contains("\"template_id\":\"welcome\"")
                    && body.contains("\"text_fields\":{\"name\":\"Hadi\"}")
            });
        })
        .await;
    }
}
