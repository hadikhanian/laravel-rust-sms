//! NikSMS, through `POST /api/v2/send/one`.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::gateway::{BoxFuture, Capability, Driver, Receipt};
use crate::http::{client, iran_only, refused, timeout, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "niksms";
const BASE: &str = "https://niksms.com/api/v2";

/// NikSMS's driver.
///
/// NikSMS documents its request but not its answer. A `2xx` therefore counts as accepted, unless
/// the answer names a failure in `isSuccess` or `status`. The account's username and password
/// travel in the body.
pub struct NikSms {
    username: String,
    password: String,
    sender: Option<String>,
    timeout: Duration,
}

impl NikSms {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let username = settings
            .niksms_user
            .clone()
            .filter(|user| !user.is_empty())
            .ok_or_else(|| Error::Config("NikSMS needs `SMS_NIKSMS_USER`".into()))?;
        let password = settings
            .niksms_pass
            .clone()
            .filter(|pass| !pass.is_empty())
            .ok_or_else(|| Error::Config("NikSMS needs `SMS_NIKSMS_PASS`".into()))?;

        Ok(Self {
            username,
            password,
            sender: settings.niksms_sender.clone(),
            timeout: timeout(settings.timeout_seconds),
        })
    }

    fn sender<'a>(&'a self, sender: Option<&'a str>) -> Result<&'a str> {
        sender
            .or(self.sender.as_deref())
            .filter(|sender| !sender.is_empty())
            .ok_or_else(|| Error::Config("NikSMS needs `SMS_NIKSMS_SENDER`".into()))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OneBody<'a> {
    username: &'a str,
    password: &'a str,
    message: &'a str,
    sender_number: &'a str,
    send_date: &'a str,
    recipient: &'a str,
    local_id: &'a str,
}

fn answer(value: &Value) -> Result<Receipt> {
    let failed = value
        .get("isSuccess")
        .and_then(Value::as_bool)
        .map(|success| !success)
        .or_else(|| {
            value
                .get("status")
                .and_then(Value::as_str)
                .map(|status| !status.eq_ignore_ascii_case("success"))
        })
        .unwrap_or(false);
    if failed {
        let message = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("NikSMS refused the message")
            .to_owned();

        return Err(Error::provider(GATEWAY, None, message, false, None));
    }

    let ids = value
        .get("data")
        .or_else(|| value.get("ids"))
        .map(|data| match data {
            Value::Array(items) => items.iter().map(ToString::to_string).collect(),
            Value::Null => Vec::new(),
            other => vec![other.to_string()],
        })
        .unwrap_or_default();

    Ok(Receipt::new(GATEWAY, ids, 1, 1, None))
}

impl Driver for NikSms {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn supports(&self, capability: Capability) -> bool {
        capability == Capability::Send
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
                username: &self.username,
                password: &self.password,
                message: message.text(),
                sender_number: self.sender(message.sender())?,
                send_date: "",
                recipient: &mobile,
                local_id: message.id(),
            };
            let response = client()
                .post(format!("{BASE}/send/one"))
                .json(&body)
                .timeout(self.timeout)
                .send()
                .await
                .map_err(|error| unreachable(GATEWAY, error))?;

            if !response.successful() {
                let message = response.text().into_owned();
                return Err(refused(GATEWAY, response, message));
            }

            let value: Value = response
                .json()
                .map_err(|error| undecodable(GATEWAY, error))?;

            answer(&value)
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
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_app;

    fn driver() -> NikSms {
        NikSms {
            username: "user".into(),
            password: "pass".into(),
            sender: Some("3000".into()),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_carries_the_account_and_the_local_id() {
        with_app(|| async {
            let http = client::fake().with(
                "niksms.com/*",
                client::response()
                    .status(200)
                    .json(json!({"isSuccess": true, "data": 42})),
            );
            let message = Outgoing::new("سلام");

            let receipt = driver()
                .send(&Recipient::parse("09121234567").unwrap(), &message)
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("42"));
            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/api/v2/send/one")
                    && body.contains("\"recipient\":\"09121234567\"")
                    && body.contains("\"senderNumber\":\"3000\"")
                    && body.contains(&format!("\"localId\":\"{}\"", message.id()))
            });
        })
        .await;
    }

    #[tokio::test]
    async fn an_answered_failure_is_a_refusal() {
        with_app(|| async {
            let _http = client::fake().with(
                "niksms.com/*",
                client::response()
                    .status(200)
                    .json(json!({"isSuccess": false, "message": "no credit"})),
            );

            let error = driver()
                .send(
                    &Recipient::parse("09121234567").unwrap(),
                    &Outgoing::new("hi"),
                )
                .await
                .unwrap_err();

            assert!(error.is_permanent());
            assert!(error.to_string().contains("no credit"));
        })
        .await;
    }
}
