//! WebOne, through `api.payamakapi.ir`.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Number, Value};

use crate::gateway::{Balance, BoxFuture, Capability, CreditUnit, Driver, Receipt};
use crate::http::{client, decimal, iran_only, refused, timeout, total, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::text::measure;
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "webone";
const BASE: &str = "https://api.payamakapi.ir/api/v1";
const BULK_CHUNK: usize = 100;
const EACH_CHUNK: usize = 500;

/// WebOne's driver.
///
/// Every send goes through `POST /SMS/Send`: one recipient in `ToNumber`, many in `ToNumbers`,
/// a different text for each recipient in `Contents`, and a template in `PatternId` with
/// `PatternParameterData`.
pub struct WebOne {
    key: String,
    sender: Option<String>,
    timeout: Duration,
}

impl WebOne {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .webone_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("WebOne needs `SMS_WEBONE_KEY`".into()))?;

        Ok(Self {
            key,
            sender: settings.webone_sender.clone(),
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn from<'a>(&'a self, sender: Option<&'a str>) -> Result<&'a str> {
        sender
            .or(self.sender.as_deref())
            .filter(|from| !from.is_empty())
            .ok_or_else(|| Error::Config("WebOne needs `SMS_WEBONE_SENDER`".into()))
    }

    async fn post(&self, path: &str, body: &impl serde::Serialize) -> Result<Envelope> {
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

        let envelope: Envelope = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if !envelope.succeeded || envelope.result_code != 0 {
            return Err(Error::provider(
                GATEWAY,
                Some(envelope.result_code),
                envelope.message(),
                false,
                None,
            ));
        }

        Ok(envelope)
    }

    async fn get(&self, path: &str) -> Result<Envelope> {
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

        let envelope: Envelope = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if !envelope.succeeded || envelope.result_code != 0 {
            return Err(Error::provider(
                GATEWAY,
                Some(envelope.result_code),
                envelope.message(),
                false,
                None,
            ));
        }

        Ok(envelope)
    }
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    succeeded: bool,
    #[serde(rename = "resultCode", default)]
    result_code: i64,
    #[serde(rename = "refId", default)]
    ref_id: Option<Value>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    data: Option<Number>,
}

impl Envelope {
    fn message(&self) -> String {
        self.message
            .clone()
            .unwrap_or_else(|| format!("WebOne result code {}", self.result_code))
    }

    fn receipt(&self, recipients: usize, parts: u32) -> Receipt {
        let ids = self
            .ref_id
            .as_ref()
            .map(|id| match id {
                Value::String(id) => id.clone(),
                other => other.to_string(),
            })
            .into_iter()
            .collect();

        Receipt::new(GATEWAY, ids, recipients, parts, None)
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct OneBody<'a> {
    from: &'a str,
    to_number: &'a str,
    content: &'a str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct ManyBody<'a> {
    from: &'a str,
    to_numbers: &'a [String],
    content: &'a str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct EachBody<'a> {
    from: &'a str,
    to_numbers: &'a [String],
    contents: &'a [String],
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PatternParameterData<'a> {
    parameter_name: &'a str,
    parameter_value: &'a str,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct PatternBody<'a> {
    from: &'a str,
    to_number: &'a str,
    pattern_id: &'a str,
    pattern_parameter_data: PatternParameterData<'a>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "PascalCase")]
struct SmartOtpBody<'a> {
    to_number: &'a str,
    content: &'a str,
}

impl Driver for WebOne {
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
                | Capability::Otp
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
            iran_only(to)?;
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let body = OneBody {
                from: self.from(message.sender())?,
                to_number: &mobile,
                content: message.text(),
            };
            let envelope = self.post("/SMS/Send", &body).await?;

            Ok(envelope.receipt(1, parts_of(message.text())))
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
            let from = self.from(message.sender())?.to_owned();
            let numbers = numbers(to)?;
            let mut ids = Vec::new();
            let mut parts = 0;
            let mut cost = None;

            for chunk in numbers.chunks(BULK_CHUNK) {
                let body = ManyBody {
                    from: &from,
                    to_numbers: chunk,
                    content: message.text(),
                };
                let envelope = self.post("/SMS/Send", &body).await?;
                let part = envelope.receipt(
                    chunk.len(),
                    parts_of(message.text()) * u32::try_from(chunk.len()).unwrap_or(u32::MAX),
                );
                ids.extend(part.ids().iter().cloned());
                parts += part.parts();
                cost = total(cost, part.cost().cloned());
            }

            Ok(Receipt::new(GATEWAY, ids, to.len(), parts, cost))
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
            let from = self.from(sender.as_deref())?.to_owned();
            let (numbers, contents) = numbers_and_texts(pairs)?;
            let mut ids = Vec::new();
            let mut parts = 0;

            for (numbers, contents) in numbers.chunks(EACH_CHUNK).zip(contents.chunks(EACH_CHUNK)) {
                let body = EachBody {
                    from: &from,
                    to_numbers: numbers,
                    contents,
                };
                let envelope = self.post("/SMS/Send", &body).await?;
                let chunk_parts: u32 = contents.iter().map(|text| parts_of(text)).sum();
                ids.extend(
                    envelope
                        .receipt(numbers.len(), chunk_parts)
                        .ids()
                        .iter()
                        .cloned(),
                );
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
            let [(name, value)] = template.values() else {
                return Err(Error::Config(
                    "a WebOne pattern fills one parameter, and this template has more".into(),
                ));
            };
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let body = PatternBody {
                from: self.from(None)?,
                to_number: &mobile,
                pattern_id: template.name(),
                pattern_parameter_data: PatternParameterData {
                    parameter_name: name,
                    parameter_value: value,
                },
            };
            let envelope = self.post("/SMS/Send", &body).await?;

            Ok(envelope.receipt(1, 1))
        })
    }

    fn otp<'a>(&'a self, to: &'a Recipient, code: &'a str) -> BoxFuture<'a, Result<Receipt>> {
        Box::pin(async move {
            if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(Error::Config(
                    "a one-time code is the code's digits, and nothing else".into(),
                ));
            }
            iran_only(to)?;
            let mobile = to
                .national()
                .expect("an Iranian number has a national form");
            let envelope = self
                .post(
                    "/SMS/SmartOTP",
                    &SmartOtpBody {
                        to_number: &mobile,
                        content: code,
                    },
                )
                .await?;

            Ok(envelope.receipt(1, 1))
        })
    }

    fn balance(&self) -> BoxFuture<'_, Result<Balance>> {
        Box::pin(async move {
            let envelope = self.get("/SMS/GetCredit").await?;
            let amount = decimal(envelope.data.as_ref()).ok_or_else(|| {
                Error::provider(GATEWAY, None, "WebOne returned no credit", false, None)
            })?;

            Ok(Balance {
                amount,
                unit: CreditUnit::Rial,
            })
        })
    }
}

fn parts_of(text: &str) -> u32 {
    u32::try_from(measure(text).parts).unwrap_or(u32::MAX)
}

fn numbers(to: &[Recipient]) -> Result<Vec<String>> {
    to.iter()
        .map(|recipient| {
            iran_only(recipient)?;

            Ok(recipient
                .national()
                .expect("an Iranian number has a national form"))
        })
        .collect()
}

fn numbers_and_texts(pairs: &[(Recipient, Outgoing)]) -> Result<(Vec<String>, Vec<String>)> {
    let mut numbers = Vec::with_capacity(pairs.len());
    let mut texts = Vec::with_capacity(pairs.len());
    for (recipient, message) in pairs {
        iran_only(recipient)?;
        numbers.push(
            recipient
                .national()
                .expect("an Iranian number has a national form"),
        );
        texts.push(message.text().to_owned());
    }

    Ok((numbers, texts))
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> WebOne {
        WebOne {
            key: "KEY".into(),
            sender: Some("3000".into()),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_goes_to_the_one_number_field_with_the_key_in_a_header() {
        with_app(|| async {
            let http = client::fake().with(
                "api.payamakapi.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"succeeded": true, "resultCode": 0, "refId": 4711})),
            );

            let receipt = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("سلام"),
                )
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("4711"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/SMS/Send")
                    && request.header("x-api-key") == Some("KEY")
                    && body.contains("\"ToNumber\":\"09121234567\"")
                    && body.contains("\"From\":\"3000\"")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_peer_to_peer_send_carries_a_text_for_each_number() {
        with_app(|| async {
            let http = client::fake().with(
                "api.payamakapi.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"succeeded": true, "resultCode": 0, "refId": "r"})),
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

            assert_eq!(receipt.recipients(), 2);
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                body.contains("\"ToNumbers\":[\"09121234567\",\"09351234567\"]")
                    && body.contains("\"Contents\":[\"one\",\"two\"]")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn the_result_code_decides_whether_the_provider_refused() {
        with_app(|| async {
            let _http = client::fake().with(
                "api.payamakapi.ir/*",
                client::response().status(200).json(
                    json!({"succeeded": false, "resultCode": 12, "message": "unequal counts"}),
                ),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            assert!(error.to_string().contains("12"));
        })
        .await;
    }

    #[tokio::test]
    async fn a_pattern_fills_its_one_parameter() {
        with_app(|| async {
            let http = client::fake().with(
                "api.payamakapi.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"succeeded": true, "resultCode": 0, "refId": "r"})),
            );

            driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("77").value("code", "482913"),
                )
                .await
                .unwrap();

            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                body.contains("\"PatternId\":\"77\"")
                    && body.contains("\"ParameterName\":\"code\"")
                    && body.contains("\"ParameterValue\":\"482913\"")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_pattern_with_two_parameters_is_refused_before_any_request() {
        with_app(|| async {
            let http = client::fake().with(
                "api.payamakapi.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"succeeded": true, "resultCode": 0})),
            );

            let error = driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("77").value("a", "1").value("b", "2"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            http.assert_nothing_sent();
        })
        .await;
    }

    #[tokio::test]
    async fn the_secure_code_message_and_the_credit_are_read_back() {
        with_app(|| async {
            let http = client::fake().with(
                "api.payamakapi.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"succeeded": true, "resultCode": 0, "refId": "r"})),
            );

            driver()
                .otp(&Recipient::parse("09121234567").unwrap(), "482913")
                .await
                .unwrap();

            http.assert_sent(|request| {
                request.url().ends_with("/SMS/SmartOTP")
                    && !String::from_utf8_lossy(request.body()).contains("From")
            });
        })
        .await;

        with_app(|| async {
            let _credit = client::fake().with(
                "api.payamakapi.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"succeeded": true, "resultCode": 0, "data": 9000})),
            );

            assert_eq!(driver().balance().await.unwrap().amount.to_string(), "9000");
        })
        .await;
    }
}
