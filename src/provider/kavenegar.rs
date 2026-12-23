//! Kavenegar, whose key travels in the request path.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Number;

use crate::gateway::{Balance, BoxFuture, Capability, CreditUnit, Driver, Receipt};
use crate::http::{
    client, decimal, iran_only, numeric_id, refused, timeout, total, undecodable, unreachable,
};
use crate::message::{Outgoing, Template};
use crate::text::measure;
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "kavenegar";
const BASE: &str = "https://api.kavenegar.com/v1";
const CHUNK: usize = 200;

/// Kavenegar's driver.
///
/// The key is part of the path, so every request is redacted: a log line or an error never
/// carries it.
pub struct Kavenegar {
    key: String,
    sender: Option<String>,
    timeout: Duration,
}

impl Kavenegar {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let key = settings
            .kavenegar_key
            .clone()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::Config("Kavenegar needs `SMS_KAVENEGAR_KEY`".into()))?;

        Ok(Self {
            key,
            sender: settings.kavenegar_sender.clone(),
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{BASE}/{}/{path}.json", self.key)
    }

    async fn post(&self, path: &str, form: &[(&str, &str)]) -> Result<Vec<Entry>> {
        let form: std::collections::BTreeMap<_, _> = form.iter().copied().collect();
        let response = client()
            .post(self.url(path))
            .redact_url()
            .form(form)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        Self::entries(response)
    }

    async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Vec<Entry>> {
        let query: std::collections::BTreeMap<_, _> = query.iter().copied().collect();
        let response = client()
            .get(self.url(path))
            .redact_url()
            .query(query)
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|error| unreachable(GATEWAY, error))?;

        if !response.successful() {
            let message = response.text().into_owned();
            return Err(refused(GATEWAY, response, message));
        }

        Self::entries(response)
    }

    fn entries(response: laravel::http::client::Response) -> Result<Vec<Entry>> {
        let envelope: Envelope = response
            .json()
            .map_err(|error| undecodable(GATEWAY, error))?;
        if envelope.returned.status != 200 {
            return Err(failure(envelope.returned.status, envelope.returned.message));
        }

        Ok(envelope.entries)
    }

    fn sender<'a>(&'a self, sender: Option<&'a str>) -> &'a str {
        sender.or(self.sender.as_deref()).unwrap_or_default()
    }
}

/// Kavenegar answers with HTTP-shaped codes in the body: the 5xx family and a rate limit clear
/// up, and the 4xx family names a key, a line, a template, or an empty account.
fn failure(code: i64, message: String) -> Error {
    let retryable = code >= 500 || code == 429;

    Error::provider(GATEWAY, Some(code), message, retryable, None)
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "return")]
    returned: Returned,
    #[serde(default)]
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Returned {
    status: i64,
    message: String,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(default)]
    messageid: Option<i64>,
    #[serde(default)]
    cost: Option<Number>,
    #[serde(default)]
    remaincredit: Option<Number>,
}

impl Entry {
    fn receipt(&self, recipients: usize, parts: u32) -> Receipt {
        Receipt::new(
            GATEWAY,
            self.messageid
                .map(|id| vec![id.to_string()])
                .unwrap_or_default(),
            recipients,
            parts,
            decimal(self.cost.as_ref()),
        )
    }
}

impl Driver for Kavenegar {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn max_units(&self, encoding: crate::text::Encoding) -> Option<usize> {
        match encoding {
            crate::text::Encoding::Gsm7 => Some(4_000),
            crate::text::Encoding::Ucs2 => Some(1_800),
        }
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(
            capability,
            Capability::Send
                | Capability::Bulk
                | Capability::Each
                | Capability::Template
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
            let entries = self
                .post(
                    "sms/send",
                    &[
                        ("receptor", mobile.as_str()),
                        ("message", message.text()),
                        ("sender", self.sender(message.sender())),
                        ("localid", &numeric_id(message.id()).to_string()),
                    ],
                )
                .await?;

            Ok(first_receipt(&entries, 1, parts_of(message.text())))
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
            let mut recipients = 0;
            let mut parts = 0;
            let mut cost = None;

            for (index, chunk) in to.chunks(CHUNK).enumerate() {
                let mut numbers = Vec::with_capacity(chunk.len());
                for recipient in chunk {
                    iran_only(recipient)?;
                    numbers.push(
                        recipient
                            .national()
                            .expect("an Iranian number has a national form"),
                    );
                }
                let joined = numbers.join(",");
                let entries = self
                    .post(
                        "sms/send",
                        &[
                            ("receptor", &joined),
                            ("message", message.text()),
                            ("sender", self.sender(message.sender())),
                            (
                                "localid",
                                &numeric_id(&format!("{}-{index}", message.id())).to_string(),
                            ),
                        ],
                    )
                    .await?;
                for entry in &entries {
                    let part = entry.receipt(
                        chunk.len(),
                        parts_of(message.text()) * u32::try_from(chunk.len()).unwrap_or(u32::MAX),
                    );
                    ids.extend(part.ids().iter().cloned());
                    parts += part.parts();
                    cost = total(cost, part.cost().cloned());
                }
                recipients += chunk.len();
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
            let mut ids = Vec::new();
            let mut parts = 0;
            let mut cost = None;

            for (to, message) in pairs {
                message.check()?;
                iran_only(to)?;
                let mobile = to
                    .national()
                    .expect("an Iranian number has a national form");
                let entries = self
                    .post(
                        "sms/send",
                        &[
                            ("receptor", mobile.as_str()),
                            ("message", message.text()),
                            ("sender", self.sender(message.sender())),
                            ("localid", &numeric_id(message.id()).to_string()),
                        ],
                    )
                    .await?;
                for entry in &entries {
                    let part = entry.receipt(1, parts_of(message.text()));
                    ids.extend(part.ids().iter().cloned());
                    parts += part.parts();
                    cost = total(cost, part.cost().cloned());
                }
            }

            Ok(Receipt::new(GATEWAY, ids, pairs.len(), parts, cost))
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
            let parameters = tokens(template)?;
            let mut form: Vec<(&str, &str)> =
                vec![("receptor", mobile.as_str()), ("template", template.name())];
            form.extend(parameters);
            let entries = self.post("verify/lookup", &form).await?;

            Ok(first_receipt(&entries, 1, 1))
        })
    }

    fn balance(&self) -> BoxFuture<'_, Result<Balance>> {
        Box::pin(async move {
            let entries = self.get("account/info", &[]).await?;
            let amount = entries
                .first()
                .and_then(|entry| decimal(entry.remaincredit.as_ref()))
                .ok_or_else(|| {
                    Error::provider(GATEWAY, None, "Kavenegar returned no credit", false, None)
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

fn first_receipt(entries: &[Entry], recipients: usize, parts: u32) -> Receipt {
    entries
        .first()
        .map(|entry| entry.receipt(recipients, parts))
        .unwrap_or_else(|| Receipt::new(GATEWAY, Vec::new(), recipients, 1, None))
}

/// Kavenegar numbers its template placeholders: `token`, `token2`, `token3`, `token10`, and
/// `token20`. A template with more values than that can't be filled.
fn tokens(template: &Template) -> Result<Vec<(&'static str, &str)>> {
    const NAMES: [&str; 5] = ["token", "token2", "token3", "token10", "token20"];
    for (name, value) in template.values().iter().take(3) {
        if value.chars().any(char::is_whitespace) {
            return Err(Error::Config(format!(
                "a Kavenegar `{name}` value may not hold a space"
            )));
        }
    }
    if template.values().len() > NAMES.len() {
        return Err(Error::Config(
            "a Kavenegar template fills at most five placeholders".into(),
        ));
    }

    Ok(template
        .values()
        .iter()
        .zip(NAMES)
        .map(|((_, value), name)| (name, value.as_str()))
        .collect())
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> Kavenegar {
        Kavenegar {
            key: "SECRET".into(),
            sender: Some("10004346".into()),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_goes_out_with_the_key_in_the_path_and_a_local_id() {
        with_app(|| async {
            let http = client::fake().with(
                "api.kavenegar.com/*",
                client::response().status(200).json(json!({
                    "return": {"status": 200, "message": "ok"},
                    "entries": [{"messageid": 88, "status": 1, "cost": 500}]
                })),
            );
            let message = Outgoing::new("سلام");

            let receipt = driver()
                .send(&Recipient::parse("09121234567").unwrap(), &message)
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("88"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().contains("/v1/SECRET/sms/send.json")
                    && body.contains("receptor=09121234567")
                    && body.contains(&format!("localid={}", numeric_id(message.id())))
            });
        })
        .await;
    }

    #[tokio::test]
    async fn the_key_never_appears_in_an_error() {
        with_app(|| async {
            let _http = client::fake().with(
                "api.kavenegar.com/*",
                client::response().status(403).body("no"),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(!error.to_string().contains("SECRET"), "{error}");
            assert!(error.is_permanent());
        })
        .await;
    }

    #[tokio::test]
    async fn the_code_in_the_body_decides_whether_a_retry_can_help() {
        for (code, retryable) in [(418, false), (424, false), (500, true), (429, true)] {
            with_app(|| async move {
                let _http = client::fake().with(
                    "api.kavenegar.com/*",
                    client::response().status(200).json(json!({
                        "return": {"status": code, "message": "no"},
                        "entries": []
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
    async fn a_template_fills_the_numbered_placeholders_in_order() {
        with_app(|| async {
            let http = client::fake().with(
                "api.kavenegar.com/*",
                client::response().status(200).json(json!({
                    "return": {"status": 200, "message": "ok"},
                    "entries": [{"messageid": 7, "status": 1}]
                })),
            );

            driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("otp")
                        .value("code", "482913")
                        .value("minutes", "2"),
                )
                .await
                .unwrap();

            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().contains("verify/lookup.json")
                    && body.contains("token=482913")
                    && body.contains("token2=2")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_template_with_more_than_five_values_is_refused_before_any_request() {
        with_app(|| async {
            let http = client::fake().with(
                "api.kavenegar.com/*",
                client::response()
                    .status(200)
                    .json(json!({"return": {"status": 200, "message": "ok"}, "entries": []})),
            );

            let error = driver()
                .template(
                    &Recipient::parse("09121234567").unwrap(),
                    &Template::new("otp")
                        .value("a", "1")
                        .value("b", "2")
                        .value("c", "3")
                        .value("d", "4")
                        .value("e", "5")
                        .value("f", "6"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            http.assert_nothing_sent();
        })
        .await;
    }

    #[tokio::test]
    async fn credit_is_read_back() {
        with_app(|| async {
            let _credit = client::fake().with(
                "api.kavenegar.com/*",
                client::response().status(200).json(json!({
                    "return": {"status": 200, "message": "ok"},
                    "entries": [{"remaincredit": 42000}]
                })),
            );

            assert_eq!(
                driver().balance().await.unwrap().amount.to_string(),
                "42000"
            );
        })
        .await;
    }
}
