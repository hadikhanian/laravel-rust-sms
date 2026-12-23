//! Payam Resan, through version 4 of its unified API.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::gateway::{Balance, BoxFuture, Capability, CreditUnit, Driver, Receipt};
use crate::http::{client, decimal, iran_only, refused, timeout, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "payamresan";
const BASE: &str = "https://www.payam-resan.com/uapi/v4";
const CHUNK: usize = 99;

/// Payam Resan's driver.
///
/// The key travels in the request body. The account's sender line is the message's, then the
/// configuration's.
pub struct PayamResan {
    key: String,
    sender: Option<i64>,
    timeout: Duration,
}

impl PayamResan {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .payamresan_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("Payam Resan needs `SMS_PAYAMRESAN_KEY`".into()))?;
        let sender = settings
            .payamresan_sender
            .as_deref()
            .map(|sender| {
                sender.parse::<i64>().map_err(|_| {
                    Error::Config("`SMS_PAYAMRESAN_SENDER` is the line's number".into())
                })
            })
            .transpose()?;

        Ok(Self {
            key,
            sender,
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn sender_for(&self, sender: Option<&str>) -> Result<i64> {
        match sender {
            Some(sender) => sender
                .parse::<i64>()
                .map_err(|_| Error::Config("a Payam Resan sender is the line's number".into())),
            None => self
                .sender
                .ok_or_else(|| Error::Config("Payam Resan needs `SMS_PAYAMRESAN_SENDER`".into())),
        }
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> Result<Option<Value>> {
        let response = client()
            .post(format!("{BASE}/{path}"))
            .json(body)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        let envelope: Envelope = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if !envelope.success {
            let code = envelope.error_code;
            let retryable = code == Some(429);

            return Err(Error::provider(
                GATEWAY,
                code,
                envelope
                    .error
                    .unwrap_or_else(|| "Payam Resan refused the message".into()),
                retryable,
                None,
            ));
        }

        Ok(envelope.result)
    }
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    success: bool,
    #[serde(rename = "errorCode", default)]
    error_code: Option<i64>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    result: Option<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendBody<'a> {
    api_key: &'a str,
    sender: i64,
    text: &'a str,
    recipients: Vec<Destination<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EachBody<'a> {
    api_key: &'a str,
    recipients: Vec<EachRecipient<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EachRecipient<'a> {
    sender: i64,
    text: &'a str,
    destination: i64,
    user_trace_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Destination<'a> {
    destination: i64,
    user_trace_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OtpBody<'a> {
    api_key: &'a str,
    destination: i64,
    code: &'a str,
    user_trace_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VoiceOtpBody<'a> {
    api_key: &'a str,
    destination: i64,
    code: &'a str,
    repeat: bool,
    user_trace_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KeyBody<'a> {
    api_key: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sent {
    id: Option<Value>,
    parts: Option<i64>,
    credit: Option<serde_json::Number>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    credit: Option<serde_json::Number>,
}

fn check_code(code: &str) -> Result<()> {
    if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Config(
            "a one-time code is the code's digits, and nothing else".into(),
        ));
    }

    Ok(())
}

fn destination(to: &Recipient) -> Result<i64> {
    iran_only(to)?;

    to.iranian()
        .and_then(|digits| digits.parse::<i64>().ok())
        .ok_or_else(|| Error::InvalidRecipient {
            input: to.masked(),
            reason: "Payam Resan needs the number without its leading zero",
        })
}

fn receipts(result: Option<Value>, recipients: usize) -> Receipt {
    let sent: Vec<Sent> = serde_json::from_value(result.unwrap_or(Value::Null)).unwrap_or_default();
    let ids: Vec<String> = sent
        .iter()
        .filter_map(|sent| sent.id.as_ref())
        .map(|id| match id {
            Value::String(id) => id.clone(),
            other => other.to_string(),
        })
        .collect();
    let parts = sent
        .iter()
        .filter_map(|sent| sent.parts)
        .map(|parts| u32::try_from(parts).unwrap_or(u32::MAX))
        .max()
        .unwrap_or(1);
    let cost = sent.first().and_then(|sent| decimal(sent.credit.as_ref()));

    Receipt::new(GATEWAY, ids, recipients, parts, cost)
}

impl Driver for PayamResan {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Send
                | Capability::Bulk
                | Capability::Each
                | Capability::Otp
                | Capability::VoiceOtp
                | Capability::Balance
        )
    }

    fn send<'a>(
        &'a self,
        to: &'a Recipient,
        message: &'a Outgoing,
    ) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            message.check()?;
            let body = SendBody {
                api_key: &self.key,
                sender: self.sender_for(message.sender())?,
                text: message.text(),
                recipients: vec![Destination {
                    destination: destination(to)?,
                    user_trace_id: message.id(),
                }],
            };
            let result = self.post("Send", &body).await?;

            Ok(receipts(result, 1))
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
            let sender = self.sender_for(message.sender())?;
            let mut ids = Vec::new();
            let mut cost = None;

            for (index, chunk) in to.chunks(CHUNK).enumerate() {
                let traces: Vec<String> = (0..chunk.len())
                    .map(|position| format!("{}-{index}-{position}", message.id()))
                    .collect();
                let recipients = chunk
                    .iter()
                    .zip(&traces)
                    .map(|(recipient, trace)| {
                        Ok(Destination {
                            destination: destination(recipient)?,
                            user_trace_id: trace.as_str(),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let body = SendBody {
                    api_key: &self.key,
                    sender,
                    text: message.text(),
                    recipients,
                };
                let result = self.post("SendBulk", &body).await?;
                let part = receipts(result, chunk.len());
                ids.extend(part.ids().iter().cloned());
                cost = crate::http::total(cost, part.cost().cloned());
            }

            Ok(Receipt::new(GATEWAY, ids, to.len(), 1, cost))
        })
    }

    fn each<'a>(&'a self, pairs: &'a [(Recipient, Outgoing)]) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if pairs.is_empty() {
                return Err(Error::Config(
                    "a peer-to-peer send needs at least one recipient".into(),
                ));
            }
            for (_, message) in pairs {
                message.check()?;
            }
            let mut ids = Vec::new();
            let mut cost = None;

            for chunk in pairs.chunks(CHUNK) {
                let recipients = chunk
                    .iter()
                    .map(|(recipient, message)| {
                        Ok(EachRecipient {
                            sender: self.sender_for(message.sender())?,
                            text: message.text(),
                            destination: destination(recipient)?,
                            user_trace_id: message.id(),
                        })
                    })
                    .collect::<Result<Vec<_>>>()?;
                let body = EachBody {
                    api_key: &self.key,
                    recipients,
                };
                let result = self.post("SendMultiple", &body).await?;
                let part = receipts(result, chunk.len());
                ids.extend(part.ids().iter().cloned());
                cost = crate::http::total(cost, part.cost().cloned());
            }

            Ok(Receipt::new(GATEWAY, ids, pairs.len(), 1, cost))
        })
    }

    fn otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            check_code(code)?;
            let body = OtpBody {
                api_key: &self.key,
                destination: destination(to)?,
                code,
                user_trace_id: "",
            };
            let result = self.post("SendOtp", &body).await?;

            Ok(receipts(result, 1))
        })
    }

    fn voice_otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            check_code(code)?;
            let body = VoiceOtpBody {
                api_key: &self.key,
                destination: destination(to)?,
                code,
                repeat: false,
                user_trace_id: "",
            };
            let result = self.post("SendVoiceOtp", &body).await?;

            Ok(receipts(result, 1))
        })
    }

    fn template<'a>(
        &'a self,
        to: &'a Recipient,
        template: &'a Template,
    ) -> BoxFuture<'a, Result<Receipt>> {
        let _ = (to, template);

        crate::gateway::unsupported(GATEWAY, Capability::Template)
    }

    fn balance(&self) -> BoxFuture<'_, Result<Balance>> {
        Box::pin(async move {
            let result = self
                .post("GetAccountInfo", &KeyBody { api_key: &self.key })
                .await?;
            let account: Account =
                serde_json::from_value(result.unwrap_or(Value::Null)).map_err(|_| {
                    Error::provider(
                        GATEWAY,
                        None,
                        "Payam Resan returned no account",
                        false,
                        None,
                    )
                })?;
            let amount = decimal(account.credit.as_ref()).ok_or_else(|| {
                Error::provider(GATEWAY, None, "Payam Resan returned no credit", false, None)
            })?;

            Ok(Balance {
                amount,
                unit: CreditUnit::Rial,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> PayamResan {
        PayamResan {
            key: "KEY".into(),
            sender: Some(30005005),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_carries_the_key_in_the_body_and_a_trace_id() {
        with_app(|| async {
            let http = client::fake().with(
                "payam-resan.com/*",
                client::response().status(200).json(json!({
                    "success": true,
                    "errorCode": null,
                    "error": null,
                    "result": [{"id": "m-1", "parts": 2, "credit": 3}]
                })),
            );
            let message = Outgoing::new("سلام");

            let receipt = driver()
                .send(&Recipient::parse("09121234567").unwrap(), &message)
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("m-1"));
            assert_eq!(receipt.parts(), 2);
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/uapi/v4/Send")
                    && body.contains("\"apiKey\":\"KEY\"")
                    && body.contains("\"destination\":9121234567")
                    && body.contains(&format!("\"userTraceId\":\"{}\"", message.id()))
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_failed_send_names_its_error_code() {
        with_app(|| async {
            let _http = client::fake().with(
                "payam-resan.com/*",
                client::response().status(200).json(json!({
                    "success": false,
                    "errorCode": 20,
                    "error": "otp quota",
                    "result": null
                })),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            assert!(error.to_string().contains("20"));
        })
        .await;
    }

    #[tokio::test]
    async fn a_voice_code_and_a_code_message_use_their_own_endpoints() {
        with_app(|| async {
            let http = client::fake().with(
                "payam-resan.com/*",
                client::response().status(200).json(json!({
                    "success": true, "errorCode": null, "error": null,
                    "result": [{"id": "v-1", "parts": 1, "credit": 1}]
                })),
            );

            driver()
                .voice_otp(&Recipient::parse("09121234567").unwrap(), "482913")
                .await
                .unwrap();
            driver()
                .otp(&Recipient::parse("09121234567").unwrap(), "482913")
                .await
                .unwrap();

            http.assert_sent(|request| request.url().ends_with("/SendVoiceOtp"));
            http.assert_sent(|request| request.url().ends_with("/SendOtp"));
        })
        .await;
    }
}
