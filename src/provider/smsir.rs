//! sms.ir, through its version 1 JSON API.

use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Number;

use crate::gateway::{Balance, BoxFuture, Capability, CreditUnit, DeliveryStatus, Driver, Receipt};
use crate::http::{client, decimal, iran_only, refused, timeout, total, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::text::measure;
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "smsir";
const BASE: &str = "https://api.sms.ir";
const CHUNK: usize = 100;

/// sms.ir's driver.
///
/// A single message goes through `POST /v1/send/bulk` with one recipient, so the text never
/// travels in a URL. The key travels in the `x-api-key` header.
pub struct SmsIr {
    key: String,
    line: i64,
    timeout: Duration,
}

impl SmsIr {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .smsir_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("sms.ir needs `SMS_SMSIR_KEY`".into()))?;
        let line = settings
            .smsir_line
            .as_deref()
            .ok_or_else(|| Error::Config("sms.ir needs `SMS_SMSIR_LINE`".into()))?
            .parse::<i64>()
            .map_err(|_| Error::Config("`SMS_SMSIR_LINE` is the line's number".into()))?;

        Ok(Self {
            key,
            line,
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn line_for(&self, sender: Option<&str>) -> Result<i64> {
        match sender {
            Some(sender) => sender
                .parse::<i64>()
                .map_err(|_| Error::Config("an sms.ir sender is the line's number".into())),
            None => Ok(self.line),
        }
    }

    async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let response = client()
            .post(format!("{BASE}{path}"))
            .header("x-api-key", &self.key)
            .json(body)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        let envelope: Envelope<T> = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if envelope.status != 1 {
            return Err(failure(envelope.status, envelope.message));
        }

        envelope
            .data
            .ok_or_else(|| failure(envelope.status, "the answer carried no data"))
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = client()
            .get(format!("{BASE}{path}"))
            .header("x-api-key", &self.key)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        let envelope: Envelope<T> = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if envelope.status != 1 {
            return Err(failure(envelope.status, envelope.message));
        }

        envelope
            .data
            .ok_or_else(|| failure(envelope.status, "the answer carried no data"))
    }
}

/// What sms.ir's codes mean: a system problem and a request-rate refusal clear up on their own;
/// a key, a line, a number, a template, or an empty account does not.
fn failure(code: i64, message: impl Into<String>) -> Error {
    let retryable = matches!(code, 0 | 20);

    Error::provider(GATEWAY, Some(code), message, retryable, None)
}

#[derive(Deserialize)]
struct Envelope<T> {
    status: i64,
    message: String,
    data: Option<T>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BulkBody<'a> {
    line_number: i64,
    message_text: &'a str,
    mobiles: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LikeToLikeBody<'a> {
    line_number: i64,
    message_texts: &'a [String],
    mobiles: &'a [String],
}

#[derive(Serialize)]
struct Parameter<'a> {
    name: &'a str,
    value: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VerifyBody<'a> {
    mobile: &'a str,
    template_id: i64,
    parameters: Vec<Parameter<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BulkData {
    #[serde(default)]
    pack_id: Option<String>,
    #[serde(default)]
    message_ids: Vec<Option<i64>>,
    cost: Option<Number>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VerifyData {
    message_id: Option<i64>,
    cost: Option<Number>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageData {
    delivery_state: Option<u8>,
}

fn bulk_receipt(data: BulkData, recipients: usize, parts: u32) -> Receipt {
    let mut ids: Vec<String> = data
        .message_ids
        .into_iter()
        .flatten()
        .map(|id| id.to_string())
        .collect();
    if ids.is_empty() {
        ids.extend(data.pack_id);
    }

    Receipt::new(GATEWAY, ids, recipients, parts, decimal(data.cost.as_ref()))
}

impl Driver for SmsIr {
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
            let body = BulkBody {
                line_number: self.line_for(message.sender())?,
                message_text: message.text(),
                mobiles: std::slice::from_ref(&mobile),
            };
            let data: BulkData = self.post("/v1/send/bulk", &body).await?;

            Ok(bulk_receipt(data, 1, parts_of(message.text())))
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
            let line = self.line_for(message.sender())?;
            let numbers = numbers(to)?;
            let mut ids = Vec::new();
            let mut recipients = 0;
            let mut parts = 0;
            let mut cost = None;

            for chunk in numbers.chunks(CHUNK) {
                let body = BulkBody {
                    line_number: line,
                    message_text: message.text(),
                    mobiles: chunk,
                };
                let data: BulkData = self.post("/v1/send/bulk", &body).await?;
                let part = bulk_receipt(data, chunk.len(), parts_of(message.text()));
                ids.extend(part.ids().iter().cloned());
                recipients += part.recipients();
                parts += part.parts();
                cost = total(cost, part.cost().cloned());
            }

            Ok(Receipt::new(GATEWAY, ids, recipients, parts, cost))
        })
    }

    fn each<'a>(&'a self, pairs: &'a [(Recipient, Outgoing)]) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if pairs.is_empty() {
                return Err(Error::Config(
                    "a peer-to-peer send needs at least one recipient".into(),
                ));
            }
            let mut numbers = Vec::with_capacity(pairs.len());
            let mut texts = Vec::with_capacity(pairs.len());
            let mut sender = None;
            for (to, message) in pairs {
                message.check()?;
                iran_only(to)?;
                numbers.push(
                    to.national()
                        .expect("an Iranian number has a national form"),
                );
                texts.push(message.text().to_owned());
                sender = sender.or_else(|| message.sender().map(str::to_owned));
            }
            let line = self.line_for(sender.as_deref())?;
            let mut ids = Vec::new();
            let mut recipients = 0;
            let mut parts = 0;
            let mut cost = None;

            for (numbers, texts) in numbers.chunks(CHUNK).zip(texts.chunks(CHUNK)) {
                let body = LikeToLikeBody {
                    line_number: line,
                    message_texts: texts,
                    mobiles: numbers,
                };
                let data: BulkData = self.post("/v1/send/likeToLike", &body).await?;
                let part = bulk_receipt(
                    data,
                    numbers.len(),
                    texts.iter().map(|text| parts_of(text)).sum(),
                );
                ids.extend(part.ids().iter().cloned());
                recipients += part.recipients();
                parts += part.parts();
                cost = total(cost, part.cost().cloned());
            }

            Ok(Receipt::new(GATEWAY, ids, recipients, parts, cost))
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
            let template_id = template
                .name()
                .parse::<i64>()
                .map_err(|_| Error::Config("an sms.ir template is the template's number".into()))?;
            if let Some((name, _)) = template
                .values()
                .iter()
                .find(|(_, value)| value.chars().count() > 25)
            {
                return Err(Error::Config(format!(
                    "the sms.ir template value `{name}` is longer than 25 characters"
                )));
            }
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let body = VerifyBody {
                mobile: &mobile,
                template_id,
                parameters: template
                    .values()
                    .iter()
                    .map(|(name, value)| Parameter {
                        name: name.as_str(),
                        value: value.as_str(),
                    })
                    .collect(),
            };
            let data: VerifyData = self.post("/v1/send/verify", &body).await?;

            Ok(Receipt::new(
                GATEWAY,
                data.message_id
                    .map(|id| vec![id.to_string()])
                    .unwrap_or_default(),
                1,
                1,
                decimal(data.cost.as_ref()),
            ))
        })
    }

    fn balance(&self) -> BoxFuture<'_, Result<Balance>> {
        Box::pin(async move {
            let amount: Number = self.get("/v1/credit").await?;
            let amount = decimal(Some(&amount)).ok_or_else(|| {
                Error::Config("sms.ir returned a credit this crate can't read".into())
            })?;

            Ok(Balance {
                amount,
                unit: CreditUnit::Rial,
            })
        })
    }

    fn status<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<DeliveryStatus>> {
        Box::pin(async move {
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Error::Config("an sms.ir message id is digits only".into()));
            }
            let data: MessageData = self.get(&format!("/v1/send/{id}")).await?;

            Ok(match data.delivery_state {
                Some(1) => DeliveryStatus::Delivered,
                Some(3) => DeliveryStatus::Queued,
                Some(5) => DeliveryStatus::Sent,
                Some(state @ (2 | 4 | 6 | 7)) => DeliveryStatus::Failed {
                    reason: Some(
                        match state {
                            2 => "not delivered to the phone",
                            4 => "not delivered to the network",
                            6 => "the provider reported an error",
                            _ => "the number is blacklisted",
                        }
                        .into(),
                    ),
                },
                _ => DeliveryStatus::Unknown,
            })
        })
    }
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

    fn driver() -> SmsIr {
        SmsIr {
            key: "KEY".into(),
            line: 30004505000017,
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_single_message_goes_in_a_json_body_with_the_key_in_a_header() {
        with_app(|| async {
            let http = client::fake().with(
                "api.sms.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"status": 1, "message": "ok", "data": {"packId": "p-1", "messageIds": [555], "cost": 1200}})),
            );

            let receipt = driver()
                .send(&Recipient::parse("09121234567").unwrap(), &Outgoing::new("سلام"))
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("555"));
            assert_eq!(receipt.cost().map(ToString::to_string).as_deref(), Some("1200"));
            http.assert_sent(|request| {
                request.url().ends_with("/v1/send/bulk")
                    && request.header("x-api-key") == Some("KEY")
                    && String::from_utf8_lossy(request.body())
                        .contains("\"mobiles\":[\"09121234567\"]")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_provider_code_that_can_clear_up_is_retryable_and_a_refusal_is_not() {
        for (code, retryable) in [(102, false), (0, true), (20, true), (113, false)] {
            with_app(|| async move {
                let _http = client::fake().with(
                    "api.sms.ir/*",
                    client::response()
                        .status(200)
                        .json(json!({"status": code, "message": "no", "data": null})),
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
    async fn an_http_refusal_keeps_the_status_in_the_chain() {
        with_app(|| async {
            let _http =
                client::fake().with("api.sms.ir/*", client::response().status(401).body("no"));

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            assert!(error.source().is_some());
        })
        .await;
    }

    #[tokio::test]
    async fn a_large_bulk_send_is_split_at_one_hundred_recipients() {
        with_app(|| async {
            let http = client::fake().with(
                "api.sms.ir/*",
                client::response().status(200).json(
                    json!({"status": 1, "message": "ok", "data": {"messageIds": [1], "cost": 100}}),
                ),
            );
            let to: Vec<Recipient> = (0..250)
                .map(|index| Recipient::parse(&format!("0912123{index:04}")).unwrap())
                .collect();

            let receipt = driver().bulk(&to, &Outgoing::new("hi")).await.unwrap();

            http.assert_sent_count(3);
            assert_eq!(receipt.recipients(), 250);
            assert_eq!(
                receipt.cost().map(ToString::to_string).as_deref(),
                Some("300")
            );
        })
        .await;
    }

    #[tokio::test]
    async fn a_template_carries_its_parameters_by_name() {
        with_app(|| async {
            let http = client::fake().with(
                "api.sms.ir/*",
                client::response().status(200).json(
                    json!({"status": 1, "message": "ok", "data": {"messageId": 9, "cost": 0.5}}),
                ),
            );

            let receipt = driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("12345").value("code", "482913"),
                )
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("9"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/v1/send/verify")
                    && body.contains("\"parameters\":[{\"name\":\"code\",\"value\":\"482913\"}]")
                    && body.contains("\"templateId\":12345")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_template_value_over_twenty_five_characters_is_refused_before_any_request() {
        with_app(|| async {
            let http = client::fake().with(
                "api.sms.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"status": 1, "message": "ok", "data": {}})),
            );

            let error = driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("1").value("code", "x".repeat(26)),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            http.assert_nothing_sent();
        })
        .await;
    }

    #[tokio::test]
    async fn a_number_outside_iran_is_refused_before_any_request() {
        with_app(|| async {
            let http = client::fake().with(
                "api.sms.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"status": 1, "message": "ok", "data": {}})),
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
            let _credit = client::fake().with(
                "api.sms.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"status": 1, "message": "ok", "data": 125000})),
            );
            let balance = driver().balance().await.unwrap();

            assert_eq!(balance.amount.to_string(), "125000");
            assert_eq!(balance.unit, CreditUnit::Rial);
        })
        .await;

        with_app(|| async {
            let _status = client::fake().with(
                "api.sms.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"status": 1, "message": "ok", "data": {"messageId": 1, "deliveryState": 1}})),
            );

            assert_eq!(driver().status("1").await.unwrap(), DeliveryStatus::Delivered);
        })
        .await;
    }

    #[test]
    fn a_missing_key_or_line_is_named_in_the_configuration_error() {
        use laravel::config::Env;

        let settings = Settings::from_env(&Env::from_iter(Vec::<(&str, &str)>::new()));
        assert!(SmsIr::from_settings(&settings).is_err());
    }
}
