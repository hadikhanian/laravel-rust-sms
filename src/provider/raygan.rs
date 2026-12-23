//! RayganSMS, through `smspanel.trez.ir` with HTTP basic authentication.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::gateway::{BoxFuture, Capability, Driver, Receipt};
use crate::http::{client, iran_only, refused, timeout, undecodable, unreachable};
use crate::message::{Outgoing, Template};
use crate::{Error, Recipient, Result, Settings};

const GATEWAY: &str = "raygan";
const BASE: &str = "https://smspanel.trez.ir/api/smsAPI";

/// RayganSMS's driver.
///
/// `SendMessage` sends one text to one or many numbers. Its pattern service uses a separate
/// contract that this crate hasn't verified, so templates, voice, credit, and delivery state
/// report unsupported.
pub struct Raygan {
    username: String,
    password: String,
    sender: String,
    timeout: Duration,
}

impl Raygan {
    /// Read the driver's settings, or say what is missing.
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let username = settings
            .raygan_user
            .clone()
            .filter(|user| !user.is_empty())
            .ok_or_else(|| Error::Config("RayganSMS needs `SMS_RAYGAN_USER`".into()))?;
        let password = settings
            .raygan_pass
            .clone()
            .filter(|pass| !pass.is_empty())
            .ok_or_else(|| Error::Config("RayganSMS needs `SMS_RAYGAN_PASS`".into()))?;
        let sender = settings
            .raygan_sender
            .clone()
            .filter(|sender| !sender.is_empty())
            .ok_or_else(|| Error::Config("RayganSMS needs `SMS_RAYGAN_SENDER`".into()))?;

        Ok(Self {
            username,
            password,
            sender,
            timeout: timeout(settings.timeout_seconds),
        })
    }

    async fn send_body(&self, body: &impl Serialize) -> Result<Receipt> {
        let response = client()
            .post(format!("{BASE}/SendMessage"))
            .basic_auth(&self.username, &self.password)
            .json(body)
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
        if answer.code != 0 {
            return Err(Error::provider(
                GATEWAY,
                Some(answer.code),
                answer
                    .message
                    .unwrap_or_else(|| "RayganSMS refused the message".into()),
                false,
                None,
            ));
        }

        let recipients = answer.result.as_ref().map_or(1, |_| 1);

        Ok(Receipt::new(GATEWAY, Vec::new(), recipients, 1, None))
    }
}

#[derive(Deserialize)]
struct Answer {
    #[serde(rename = "Code", default)]
    code: i64,
    #[serde(rename = "Message", default)]
    message: Option<String>,
    #[serde(rename = "Result", default)]
    result: Option<serde_json::Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct SendBody<'a> {
    phone_number: &'a str,
    message: &'a str,
    mobiles: &'a [String],
    #[serde(rename = "UserGroupID")]
    user_group_id: &'a str,
    send_date_in_time_stamp: &'a str,
}

impl Driver for Raygan {
    fn name(&self) -> &'static str {
        GATEWAY
    }

    fn supports(&self, capability: Capability) -> bool {
        matches!(capability, Capability::Send | Capability::Bulk)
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
            let mobiles = [mobile];

            let sender = message.sender().unwrap_or(&self.sender);
            self.send_body(&SendBody {
                phone_number: sender,
                message: message.text(),
                mobiles: &mobiles,
                user_group_id: message.id(),
                send_date_in_time_stamp: "",
            })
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
            let mut mobiles = Vec::with_capacity(to.len());
            for recipient in to {
                iran_only(recipient)?;
                mobiles.push(
                    recipient
                        .national()
                        .expect("an Iranian number has a national form"),
                );
            }
            let sender = message.sender().unwrap_or(&self.sender);
            let receipt = self
                .send_body(&SendBody {
                    phone_number: sender,
                    message: message.text(),
                    mobiles: &mobiles,
                    user_group_id: message.id(),
                    send_date_in_time_stamp: "",
                })
                .await?;

            Ok(Receipt::new(
                GATEWAY,
                receipt.ids().to_vec(),
                to.len(),
                1,
                receipt.cost().cloned(),
            ))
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

    fn driver() -> Raygan {
        Raygan {
            username: "user".into(),
            password: "pass".into(),
            sender: "30005005".into(),
            timeout: Duration::from_secs(5),
        }
    }

    #[tokio::test]
    async fn a_message_lists_its_numbers_and_carries_basic_authentication() {
        with_app(|| async {
            let http = client::fake().with(
                "smspanel.trez.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"Code": 0, "Message": "ok", "Result": 1})),
            );
            let message = Outgoing::new("سلام");

            driver()
                .send(&Recipient::parse("09121234567").unwrap(), &message)
                .await
                .unwrap();

            http.assert_sent(|request| {
                let body = String::from_utf8_lossy(request.body()).to_string();

                request.url().ends_with("/api/smsAPI/SendMessage")
                    && request
                        .header("authorization")
                        .is_some_and(|header| header.starts_with("Basic "))
                    && body.contains("\"Mobiles\":[\"09121234567\"]")
                    && body.contains(&format!("\"UserGroupID\":\"{}\"", message.id()))
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_non_zero_code_is_a_refusal() {
        with_app(|| async {
            let _http = client::fake().with(
                "smspanel.trez.ir/*",
                client::response()
                    .status(200)
                    .json(json!({"Code": 12, "Message": "unequal", "Result": null})),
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
}
