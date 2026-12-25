//! Faraz SMS, through its version 1 JSON API.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Number, Value};

use crate::gateway::{Balance, BoxFuture, Capability, CreditUnit, DeliveryStatus, Driver, Receipt};
use crate::http::{client, decimal, iran_only, refused, timeout, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::text::measure;
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "farazsms";
const BASE: &str = "https://api.farazsms.com";
const EACH_CHUNK: usize = 1_000;
const NUMBER_FORMAT: &str = "english";

/// Faraz SMS's driver.
///
/// A text message goes through `POST /ws/v1/sms/simple`, a pattern through
/// `POST /ws/v1/sms/pattern`, and a different text for each number through
/// `POST /ws/v1/sms/peer-to-peer`. The key travels in the `Api-Key` header.
pub struct FarazSms {
    key: String,
    line: String,
    timeout: Duration,
}

impl FarazSms {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .farazsms_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("Faraz SMS needs `SMS_FARAZSMS_KEY`".into()))?;
        let line = settings
            .farazsms_line
            .clone()
            .filter(|line| !line.is_empty())
            .ok_or_else(|| Error::Config("Faraz SMS needs `SMS_FARAZSMS_LINE`".into()))?;

        Ok(Self {
            key,
            line,
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn line_for<'a>(&'a self, sender: Option<&'a str>) -> Result<&'a str> {
        let line = sender.unwrap_or(&self.line);
        if line.is_empty() || !line.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(Error::Config(
                "a Faraz SMS line is the line's number".into(),
            ));
        }

        Ok(line)
    }

    async fn post(
        &self,
        path: &str,
        body: &impl Serialize,
        idempotency: Option<&str>,
    ) -> Result<Value> {
        let mut request = client()
            .post(format!("{BASE}{path}"))
            .header("Api-Key", &self.key)
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .json(body)
            .timeout(self.timeout);
        if let Some(key) = idempotency.filter(|key| idempotency_key(key)) {
            request = request.header("Idempotency-Key", key);
        }
        let response = request
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        Self::answer(response)
    }

    async fn get(&self, path: &str) -> Result<Value> {
        let response = client()
            .get(format!("{BASE}{path}"))
            .header("Api-Key", &self.key)
            .header("Accept", "application/json")
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        Self::answer(response)
    }

    fn answer(response: laravel::http::client::Response) -> Result<Value> {
        if !response.successful() {
            let text = response.text().into_owned();
            let parsed = serde_json::from_str(&text).ok();
            let message = envelope_message(parsed, text);
            return Err(refused(GATEWAY, response, message));
        }

        let envelope: Envelope = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if envelope.status != "success" {
            return Err(failure(message_of(envelope.message.as_ref())));
        }

        envelope
            .data
            .ok_or_else(|| failure("the answer carried no data"))
    }
}

/// A refused send is permanent: a key, a line, a number, a pattern, or an empty account does not
/// clear up on a retry. HTTP 429 and the 5xx family stay retryable through [`refused`].
fn failure(message: impl Into<String>) -> Error {
    Error::provider(GATEWAY, None, message, false, None)
}

#[derive(Deserialize)]
struct Envelope {
    status: String,
    #[serde(default)]
    message: Option<Value>,
    #[serde(default)]
    data: Option<Value>,
}

#[derive(Deserialize)]
struct SendResult {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    status: Option<String>,
}

#[derive(Serialize)]
struct SimpleBody<'a> {
    text: &'a str,
    recipients: &'a [String],
    line_number: &'a str,
    number_format: &'static str,
}

#[derive(Serialize)]
struct PatternBody<'a> {
    code: &'a str,
    attributes: BTreeMap<&'a str, &'a str>,
    recipient: &'a str,
    line_number: &'a str,
    number_format: &'static str,
}

#[derive(Serialize)]
struct Peer<'a> {
    text: &'a str,
    recipients: [String; 1],
}

#[derive(Serialize)]
struct PeerBody<'a> {
    peers: Vec<Peer<'a>>,
    line_number: &'a str,
    number_format: &'static str,
}

#[derive(Deserialize)]
struct BalanceData {
    #[serde(rename = "balanceAmount", default)]
    balance_amount: Option<Number>,
}

#[derive(Deserialize)]
struct SendRequestData {
    #[serde(rename = "sendRequest", default)]
    send_request: Option<SendRequest>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    rejected_due: Option<String>,
}

#[derive(Deserialize)]
struct SendRequest {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    rejected_due: Option<String>,
}

fn envelope_message(parsed: Option<Value>, fallback: String) -> String {
    parsed
        .as_ref()
        .and_then(|value| value.get("message"))
        .map(|message| message_of(Some(message)))
        .filter(|message| !message.is_empty())
        .unwrap_or(fallback)
}

fn message_of(message: Option<&Value>) -> String {
    match message {
        Some(Value::String(text)) if !text.trim().is_empty() => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::Object(fields)) => fields
            .values()
            .map(|value| match value {
                Value::String(text) => text.clone(),
                Value::Array(items) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                other => other.to_string(),
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::Null) | None => "Faraz SMS refused the message".into(),
        Some(other) => other.to_string(),
    }
}

fn id_of(value: &Value) -> Option<String> {
    match value {
        Value::String(id) if !id.is_empty() => Some(id.clone()),
        Value::Number(id) => Some(id.to_string()),
        _ => None,
    }
}

fn send_receipt(data: Value, recipients: usize, parts: u32) -> Result<Receipt> {
    let result: SendResult = serde_json::from_value(data.clone()).unwrap_or(SendResult {
        id: data.get("id").cloned(),
        status: data
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_owned),
    });
    refuse_send_status(result.status.as_deref())?;
    let ids = result.id.as_ref().and_then(id_of).into_iter().collect();

    Ok(Receipt::new(GATEWAY, ids, recipients, parts, None))
}

fn peer_receipt(data: Value, recipients: usize, parts: u32) -> Result<Receipt> {
    let Some(items) = data.as_array() else {
        return send_receipt(data, recipients, parts);
    };
    let mut ids = Vec::new();
    for item in items {
        if let Some(text) = item.as_str() {
            return Err(failure(text));
        }
        let result: SendResult = serde_json::from_value(item.clone()).unwrap_or(SendResult {
            id: item.get("id").cloned(),
            status: item
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
        refuse_send_status(result.status.as_deref())?;
        if let Some(id) = result.id.as_ref().and_then(id_of) {
            ids.push(id);
        }
    }

    Ok(Receipt::new(GATEWAY, ids, recipients, parts, None))
}

fn refuse_send_status(status: Option<&str>) -> Result<()> {
    match status {
        Some("insufficient-balance") => Err(failure("the account has insufficient balance")),
        Some("cancelled") => Err(failure("the send was cancelled")),
        Some("rejected") => Err(failure("the send was rejected")),
        _ => Ok(()),
    }
}

fn delivery_of(status: Option<&str>, reason: Option<String>) -> DeliveryStatus {
    match status {
        Some("init" | "pending-approval" | "in-queue" | "not-started") => DeliveryStatus::Queued,
        Some("sent") => DeliveryStatus::Sent,
        Some("delivered") => DeliveryStatus::Delivered,
        Some(
            status @ ("insufficient-balance"
            | "cancelled"
            | "rejected"
            | "send-failure"
            | "delivery-failure"
            | "system-error"
            | "blacklist"),
        ) => DeliveryStatus::Failed {
            reason: reason.or_else(|| Some(status.replace('-', " "))),
        },
        _ => DeliveryStatus::Unknown,
    }
}

impl Driver for FarazSms {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Send
                | Capability::Bulk
                | Capability::Each
                | Capability::Template
                | Capability::Balance
                | Capability::Status
        )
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
            let recipients = [mobile];
            let body = SimpleBody {
                text: message.text(),
                recipients: &recipients,
                line_number: self.line_for(message.sender())?,
                number_format: NUMBER_FORMAT,
            };
            let data = self
                .post("/ws/v1/sms/simple", &body, Some(message.id()))
                .await?;

            send_receipt(data, 1, parts_of(message.text()))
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
            let numbers = numbers(to)?;
            let body = SimpleBody {
                text: message.text(),
                recipients: &numbers,
                line_number: self.line_for(message.sender())?,
                number_format: NUMBER_FORMAT,
            };
            let data = self
                .post("/ws/v1/sms/simple", &body, Some(message.id()))
                .await?;

            send_receipt(
                data,
                to.len(),
                parts_of(message.text()) * u32::try_from(to.len()).unwrap_or(u32::MAX),
            )
        })
    }

    fn each<'a>(&'a self, pairs: &'a [(Recipient, Outgoing)]) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if pairs.is_empty() {
                return Err(Error::Config(
                    "a peer-to-peer send needs at least one recipient".into(),
                ));
            }
            let mut sender = None;
            for (_, message) in pairs {
                message.check()?;
                sender = sender.or_else(|| message.sender().map(str::to_owned));
            }
            let line = self.line_for(sender.as_deref())?.to_owned();
            let mut ids = Vec::new();
            let mut parts = 0;
            let idempotency = pairs.first().map(|(_, message)| message.id().to_owned());

            for chunk in pairs.chunks(EACH_CHUNK) {
                let mut peers = Vec::with_capacity(chunk.len());
                let mut chunk_parts = 0;
                for (to, message) in chunk {
                    iran_only(to)?;
                    chunk_parts += parts_of(message.text());
                    peers.push(Peer {
                        text: message.text(),
                        recipients: [to
                            .national()
                            .expect("an Iranian number has a national form")],
                    });
                }
                let body = PeerBody {
                    peers,
                    line_number: &line,
                    number_format: NUMBER_FORMAT,
                };
                let data = self
                    .post("/ws/v1/sms/peer-to-peer", &body, idempotency.as_deref())
                    .await?;
                let part = peer_receipt(data, chunk.len(), chunk_parts)?;
                ids.extend(part.ids().iter().cloned());
                parts += chunk_parts;
            }

            Ok(Receipt::new(GATEWAY, ids, pairs.len(), parts, None))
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
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let body = PatternBody {
                code: template.name(),
                attributes: template
                    .values()
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str()))
                    .collect(),
                recipient: &mobile,
                line_number: self.line_for(None)?,
                number_format: NUMBER_FORMAT,
            };
            let data = self.post("/ws/v1/sms/pattern", &body, None).await?;

            send_receipt(data, 1, 1)
        })
    }

    fn balance(&self) -> BoxFuture<'_, Result<Balance>> {
        Box::pin(async move {
            let data = self.get("/ws/v1/account/balance").await?;
            let parsed: BalanceData = serde_json::from_value(data.clone()).unwrap_or(BalanceData {
                balance_amount: data
                    .get("balanceAmount")
                    .and_then(Value::as_number)
                    .cloned(),
            });
            let amount = decimal(parsed.balance_amount.as_ref()).ok_or_else(|| {
                Error::provider(GATEWAY, None, "Faraz SMS returned no credit", false, None)
            })?;

            Ok(Balance {
                amount,
                unit: CreditUnit::Toman,
            })
        })
    }

    fn status<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<DeliveryStatus>> {
        Box::pin(async move {
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Error::Config(
                    "a Faraz SMS message id is digits only".into(),
                ));
            }
            let data = self.get(&format!("/ws/v1/send_request/{id}")).await?;
            let parsed: SendRequestData =
                serde_json::from_value(data.clone()).unwrap_or(SendRequestData {
                    send_request: None,
                    status: data
                        .get("status")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    rejected_due: data
                        .get("rejected_due")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                });
            let (status, reason) = match parsed.send_request {
                Some(request) => (request.status, request.rejected_due),
                None => (parsed.status, parsed.rejected_due),
            };

            Ok(delivery_of(status.as_deref(), reason))
        })
    }
}

fn idempotency_key(value: &str) -> bool {
    (8..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-'))
}

fn parts_of(text: &str) -> u32 {
    u32::try_from(measure(text).parts).unwrap_or(u32::MAX)
}

fn numbers(to: &[Recipient]) -> Result<Vec<String>> {
    let mut numbers = Vec::with_capacity(to.len());
    for recipient in to {
        iran_only(recipient)?;
        numbers.push(
            recipient
                .national()
                .expect("an Iranian number has a national form"),
        );
    }

    Ok(numbers)
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> FarazSms {
        FarazSms {
            key: "KEY".into(),
            line: "90008361".into(),
            timeout: Duration::from_secs(5),
        }
    }

    fn accepted(id: i64) -> serde_json::Value {
        json!({
            "status": "success",
            "message": "",
            "data": {
                "id": id,
                "type": "simple",
                "status": "in-queue",
                "metadata": {},
                "schedule": null
            }
        })
    }

    #[tokio::test]
    async fn a_single_message_goes_in_a_json_body_with_the_key_in_a_header() {
        with_app(|| async {
            let http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(accepted(555)),
            );

            let receipt = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("سلام"),
                )
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("555"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/ws/v1/sms/simple")
                    && request.header("Api-Key") == Some("KEY")
                    && request.header("Accept") == Some("application/json")
                    && body.contains("\"text\":\"سلام\"")
                    && body.contains("\"recipients\":[\"09121234567\"]")
                    && body.contains("\"line_number\":\"90008361\"")
                    && body.contains("\"number_format\":\"english\"")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_pattern_carries_its_attributes_by_name() {
        with_app(|| async {
            let http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(json!({
                    "status": "success",
                    "message": "",
                    "data": {"id": 9, "type": "pattern", "status": "in-queue"}
                })),
            );

            let receipt = driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("otp-code").value("code", "482913"),
                )
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("9"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/ws/v1/sms/pattern")
                    && request.header("Api-Key") == Some("KEY")
                    && body.contains("\"code\":\"otp-code\"")
                    && body.contains("\"attributes\":{\"code\":\"482913\"}")
                    && body.contains("\"recipient\":\"09121234567\"")
                    && body.contains("\"line_number\":\"90008361\"")
                    && body.contains("\"number_format\":\"english\"")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_provider_refusal_in_the_body_is_permanent() {
        with_app(|| async {
            let _http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(json!({
                    "status": "error",
                    "message": "pattern is not approved",
                    "data": null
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
            assert!(error.to_string().contains("pattern is not approved"));
        })
        .await;
    }

    #[tokio::test]
    async fn an_http_refusal_keeps_the_status_in_the_chain() {
        with_app(|| async {
            let _http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(401).json(json!({
                    "status": "error",
                    "message": "Api-Key not valid",
                    "data": null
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
            assert!(error.source().is_some());
            assert!(error.to_string().contains("Api-Key not valid"));
        })
        .await;
    }

    #[tokio::test]
    async fn a_rate_limit_can_be_retried() {
        with_app(|| async {
            let _http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(429).body("slow down"),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(!error.is_permanent());
        })
        .await;
    }

    #[tokio::test]
    async fn a_bulk_send_carries_every_recipient() {
        with_app(|| async {
            let http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(accepted(12)),
            );
            let to = [
                Recipient::parse("09121234567").unwrap(),
                Recipient::parse("09351234567").unwrap(),
            ];

            let receipt = driver().bulk(&to, &Outgoing::new("hi")).await.unwrap();

            assert_eq!(receipt.recipients(), 2);
            http.assert_sent(|request| {
                String::from_utf8_lossy(request.body())
                    .contains("\"recipients\":[\"09121234567\",\"09351234567\"]")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_peer_to_peer_send_carries_a_text_for_each_number() {
        with_app(|| async {
            let http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(json!({
                    "status": "success",
                    "message": "",
                    "data": [
                        {"id": 1, "status": "in-queue"},
                        {"id": 2, "status": "in-queue"}
                    ]
                })),
            );

            let receipt = driver()
                .each(&[
                    (
                        Recipient::parse("09121234567").unwrap(),
                        Outgoing::new("one"),
                    ),
                    (
                        Recipient::parse("09351234567").unwrap(),
                        Outgoing::new("two"),
                    ),
                ])
                .await
                .unwrap();

            assert_eq!(receipt.ids(), ["1", "2"]);
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/ws/v1/sms/peer-to-peer")
                    && body.contains("\"text\":\"one\"")
                    && body.contains("\"text\":\"two\"")
                    && body.contains("\"recipients\":[\"09121234567\"]")
                    && body.contains("\"recipients\":[\"09351234567\"]")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_number_outside_iran_is_refused_before_any_request() {
        with_app(|| async {
            let http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(accepted(1)),
            );

            let error = driver()
                .send(
                    &Recipient::parse("+4930901820").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            http.assert_nothing_sent();
        })
        .await;
    }

    #[tokio::test]
    async fn credit_and_delivery_state_are_read_from_the_same_api() {
        with_app(|| async {
            let http = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(json!({
                    "status": "success",
                    "message": null,
                    "data": {"balanceAmount": 5000, "balanceCount": 25, "details": []}
                })),
            );
            let balance = driver().balance().await.unwrap();

            assert_eq!(balance.amount.to_string(), "5000");
            assert_eq!(balance.unit, CreditUnit::Toman);
            http.assert_sent(|request| {
                request.url().ends_with("/ws/v1/account/balance")
                    && request.header("Api-Key") == Some("KEY")
            });
        })
        .await;

        with_app(|| async {
            let _status = client::fake().with(
                "api.farazsms.com/*",
                client::response().status(200).json(json!({
                    "status": "success",
                    "message": "",
                    "data": {"sendRequest": {"id": 1, "status": "sent"}}
                })),
            );

            assert_eq!(driver().status("1").await.unwrap(), DeliveryStatus::Sent);
        })
        .await;
    }

    #[test]
    fn a_missing_key_or_line_is_named_in_the_configuration_error() {
        use laravel::config::Env;

        let settings = Settings::from_env(&Env::from_iter(Vec::<(&str, &str)>::new()));
        assert!(FarazSms::from_settings(&settings).is_err());
    }
}
