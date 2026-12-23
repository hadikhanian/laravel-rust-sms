//! Melipayamak, through the console REST API whose key travels in the path.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::gateway::{BoxFuture, Capability, Driver, Receipt};
use crate::http::{client, iran_only, refused, timeout, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "melipayamak";
const BASE: &str = "https://console.melipayamak.com/api";

/// Melipayamak's driver.
///
/// A message goes through `send/simple`, and a template through `send/shared`, which fills its
/// placeholders by position. The console API has no peer-to-peer send, and the older
/// `send/advanced` answer isn't documented here, so both report unsupported.
pub struct Melipayamak {
    key: String,
    sender: Option<String>,
    timeout: Duration,
}

impl Melipayamak {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .melipayamak_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("Melipayamak needs `SMS_MELIPAYAMAK_KEY`".into()))?;

        Ok(Self {
            key,
            sender: settings.melipayamak_sender.clone(),
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn sender_for<'a>(&'a self, sender: Option<&'a str>) -> Result<&'a str> {
        sender
            .or(self.sender.as_deref())
            .filter(|sender| !sender.is_empty())
            .ok_or_else(|| Error::Config("Melipayamak needs `SMS_MELIPAYAMAK_SENDER`".into()))
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> Result<Value> {
        let response = client()
            .post(format!("{BASE}/{path}/{}", self.key))
            .redact_url()
            .json(body)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        response.json().map_err(|error| undecodable(GATEWAY, error))
    }
}

#[derive(Serialize)]
struct SimpleBody<'a> {
    to: &'a str,
    from: &'a str,
    text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedBody<'a> {
    body_id: i64,
    to: &'a str,
    args: Vec<&'a str>,
}

#[derive(Deserialize)]
struct Answer {
    #[serde(rename = "recId", default)]
    rec_id: Option<Value>,
    #[serde(default)]
    status: Option<Value>,
    #[serde(default)]
    title: Option<String>,
}

fn receipt(value: &Value) -> Result<Receipt> {
    let answer: Answer = serde_json::from_value(value.clone()).unwrap_or(Answer {
        rec_id: None,
        status: None,
        title: None,
    });
    let id = match answer.rec_id {
        Some(Value::String(id)) => Some(id),
        Some(Value::Number(id)) => Some(id.to_string()),
        _ => None,
    };
    if let Some(id) = id {
        return Ok(Receipt::new(GATEWAY, vec![id], 1, 1, None));
    }

    let message = answer
        .title
        .or_else(|| {
            answer
                .status
                .and_then(|status| status.as_str().map(str::to_owned))
        })
        .unwrap_or_else(|| "Melipayamak refused the message".into());

    Err(Error::provider(GATEWAY, None, message, false, None))
}

impl Driver for Melipayamak {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(capability, Capability::Send | Capability::Template)
    }

    fn send<'a>(
        &'a self,
        to: &'a Recipient,
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            message.check()?;
            iran_only(to)?;
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let body = SimpleBody {
                to: &mobile,
                from: self.sender_for(message.sender())?,
                text: message.text(),
            };
            let answer = self.post("send/simple", &body).await?;

            receipt(&answer)
        })
    }

    fn template<'a>(
        &'a self,
        to: &'a Recipient,
        template: &'a Template,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            template.check()?;
            iran_only(to)?;
            let body_id = template.name().parse::<i64>().map_err(|_| {
                Error::Config("a Melipayamak template is the template's number".into())
            })?;
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let body = SharedBody {
                body_id,
                to: &mobile,
                args: template.ordered(),
            };
            let answer = self.post("send/shared", &body).await?;

            receipt(&answer)
        })
    }
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> Melipayamak {
        Melipayamak {
            key: "KEY".into(),
            sender: Some("30005005".into()),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_goes_through_the_console_simple_path() {
        with_app(|| async {
            let http = client::fake().with(
                "console.melipayamak.com/*",
                client::response()
                    .status(200)
                    .json(json!({"recId": "9001"})),
            );

            let receipt = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("سلام"),
                )
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("9001"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/api/send/simple/KEY")
                    && body.contains("\"to\":\"09121234567\"")
                    && body.contains("\"from\":\"30005005\"")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_template_fills_its_placeholders_by_position() {
        with_app(|| async {
            let http = client::fake().with(
                "console.melipayamak.com/*",
                client::response().status(200).json(json!({"recId": 9002})),
            );

            driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("12345").value("code", "482913"),
                )
                .await
                .unwrap();

            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/api/send/shared/KEY")
                    && body.contains("\"bodyId\":12345")
                    && body.contains("\"args\":[\"482913\"]")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_refused_request_never_carries_the_key() {
        with_app(|| async {
            let _http = client::fake().with(
                "console.melipayamak.com/*",
                client::response().status(403).body("no"),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(!error.to_string().contains("KEY"), "{error}");
        })
        .await;
    }

    #[tokio::test]
    async fn a_persian_refusal_becomes_a_provider_error() {
        with_app(|| async {
            let _http = client::fake().with(
                "console.melipayamak.com/*",
                client::response()
                    .status(200)
                    .json(json!({"status": "کلید کنسول معتبر نیست"})),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            assert!(error.to_string().contains("معتبر نیست"));
        })
        .await;
    }
}
