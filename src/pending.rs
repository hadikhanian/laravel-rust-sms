//! The facade that picks a gateway and sends.

use crate::gateway::{Balance, DeliveryStatus, Driver, Receipt};
use crate::message::{Outgoing, Template};
use crate::provider;
use crate::text::measure;
use crate::{Error, Recipient, Result, Settings};

/// A message that is sent when it is sent.
#[must_use = "a message is sent only by `send` or `send_background`"]
pub struct Pending {
    gateway: Option<String>,
    sender: Option<String>,
    target: Target,
    body: Body,
}

enum Target {
    One(String),
    Many(Vec<String>),
    Each(Vec<(String, String)>),
}

enum Body {
    Text(String),
    Template(Template),
    VoiceOtp(String),
    Otp(String),
}

/// Start one message to one number.
pub fn to(number: impl Into<String>) -> Pending {
    Pending {
        gateway: None,
        sender: None,
        target: Target::One(number.into()),
        body: Body::Text(String::new()),
    }
}

/// Start one text to many numbers.
pub fn bulk(numbers: impl IntoIterator<Item = impl Into<String>>) -> Pending {
    Pending {
        gateway: None,
        sender: None,
        target: Target::Many(numbers.into_iter().map(Into::into).collect()),
        body: Body::Text(String::new()),
    }
}

/// Start a different text for each number.
pub fn each(pairs: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>) -> Pending {
    Pending {
        gateway: None,
        sender: None,
        target: Target::Each(
            pairs
                .into_iter()
                .map(|(number, text)| (number.into(), text.into()))
                .collect(),
        ),
        body: Body::Text(String::new()),
    }
}

/// Start a provider template, which a [`to`] call addresses.
pub fn template(name: impl Into<String>) -> Pending {
    Pending {
        gateway: None,
        sender: None,
        target: Target::Many(Vec::new()),
        body: Body::Template(Template::new(name)),
    }
}

/// Start a one-time code read by a voice call.
pub fn voice_otp(number: impl Into<String>, code: impl Into<String>) -> Pending {
    Pending {
        gateway: None,
        sender: None,
        target: Target::One(number.into()),
        body: Body::VoiceOtp(code.into()),
    }
}

/// Start a one-time code in the gateway's own secure code message.
pub fn otp(number: impl Into<String>, code: impl Into<String>) -> Pending {
    Pending {
        gateway: None,
        sender: None,
        target: Target::One(number.into()),
        body: Body::Otp(code.into()),
    }
}

/// Read the account's credit from the default gateway.
///
/// # Errors
///
/// Fails when the gateway isn't configured, doesn't offer credit, or the provider fails.
pub async fn balance() -> Result<Balance> {
    let settings = settings();
    let driver = provider::driver(&settings.gateway, &settings)?;

    driver.balance().await
}

/// Read what became of a message the default gateway accepted.
///
/// # Errors
///
/// Fails when the gateway isn't configured, doesn't report status, or the provider fails.
pub async fn status(id: &str) -> Result<DeliveryStatus> {
    let settings = settings();
    let driver = provider::driver(&settings.gateway, &settings)?;

    driver.status(id).await
}

impl Pending {
    /// Address the message to this number, for a template.
    pub fn to(mut self, number: impl Into<String>) -> Self {
        self.target = Target::One(number.into());
        self
    }

    /// Send through this gateway instead of the default one.
    pub fn gateway(mut self, name: impl Into<String>) -> Self {
        self.gateway = Some(name.into());
        self
    }

    /// Send from this line or sender name, in place of the gateway's default.
    pub fn from(mut self, sender: impl Into<String>) -> Self {
        self.sender = Some(sender.into());
        self
    }

    /// The text of a plain message.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.body = Body::Text(text.into());
        self
    }

    /// Fill one template placeholder.
    pub fn value(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        if let Body::Template(template) = self.body {
            self.body = Body::Template(template.value(name, value));
        }

        self
    }

    /// Send the message now and wait for the provider to accept it.
    ///
    /// # Errors
    ///
    /// Fails when the number, the text, or the template can't be sent, the message is longer than
    /// the gateway accepts, the gateway isn't configured, or the provider fails or refuses.
    pub async fn send(self) -> Result<Receipt> {
        if let Some(recording) = crate::fake::active().await {
            return self.record(&recording);
        }
        let settings = settings();
        let name = self
            .gateway
            .clone()
            .unwrap_or_else(|| settings.gateway.clone());
        let driver = provider::driver(&name, &settings)?;
        let sender = self.sender.as_deref();
        let message = |text: &str| match sender {
            Some(sender) => Outgoing::new(text).from(sender),
            None => Outgoing::new(text),
        };

        match (self.target, self.body) {
            (Target::One(number), Body::Text(text)) => {
                let to = Recipient::parse(&number)?;
                check_length(driver.as_ref(), &text)?;

                driver.send(&to, &message(&text)).await
            }
            (Target::Many(numbers), Body::Text(text)) => {
                check_length(driver.as_ref(), &text)?;
                if numbers.is_empty() {
                    return Err(Error::Config(
                        "a bulk send needs at least one recipient".into(),
                    ));
                }
                let to = numbers
                    .iter()
                    .map(|number| Recipient::parse(number))
                    .collect::<Result<Vec<_>>>()?;

                driver.bulk(&to, &message(&text)).await
            }
            (Target::Each(pairs), _) => {
                if pairs.is_empty() {
                    return Err(Error::Config(
                        "a peer-to-peer send needs at least one recipient".into(),
                    ));
                }
                let mut built = Vec::with_capacity(pairs.len());
                for (number, text) in pairs {
                    check_length(driver.as_ref(), &text)?;
                    built.push((Recipient::parse(&number)?, message(&text)));
                }

                driver.each(&built).await
            }
            (Target::One(number), Body::Template(template)) => {
                let to = Recipient::parse(&number)?;

                driver.template(&to, &template).await
            }
            (Target::One(number), Body::VoiceOtp(code)) => {
                let to = Recipient::parse(&number)?;

                driver.voice_otp(&to, &code).await
            }
            (Target::One(number), Body::Otp(code)) => {
                let to = Recipient::parse(&number)?;

                driver.otp(&to, &code).await
            }
            _ => Err(Error::Config(
                "a template needs one number, and a text needs a number or a list".into(),
            )),
        }
    }

    /// Send the message from a background task, after the current transaction commits.
    ///
    /// The number, the text, and the gateway are checked before this returns, so a configuration
    /// or length error reaches the caller. The provider's answer goes to the application's error
    /// handler. A background send isn't retried and doesn't survive the process.
    ///
    /// # Errors
    ///
    /// Fails when the message can't be sent, the application is shutting down, or there is no
    /// runtime.
    #[cfg(feature = "database")]
    pub async fn send_background(self) -> Result<()> {
        self.validate().await?;
        if let Some(recording) = crate::fake::active().await {
            let pending = self;

            return laravel::db::after_commit(move || async move {
                pending
                    .record(&recording)
                    .map(|_| ())
                    .map_err(laravel::Error::from)
            })
            .await
            .map_err(|error| {
                Error::Config(format!("the background send couldn't start: {error}"))
            });
        }
        let pending = self;

        laravel::db::after_commit(move || async move {
            laravel::task::background(async move {
                pending
                    .send()
                    .await
                    .map(|_| ())
                    .map_err(laravel::Error::from)
            })
        })
        .await
        .map_err(|error| Error::Config(format!("the background send couldn't start: {error}")))
    }

    /// Send the message from a background task.
    ///
    /// The number, the text, and the gateway are checked before this returns, so a configuration
    /// or length error reaches the caller. The provider's answer goes to the application's error
    /// handler. A background send isn't retried and doesn't survive the process.
    ///
    /// # Errors
    ///
    /// Fails when the message can't be sent, the application is shutting down, or there is no
    /// runtime.
    #[cfg(not(feature = "database"))]
    pub async fn send_background(self) -> Result<()> {
        self.validate().await?;
        if let Some(recording) = crate::fake::active().await {
            self.record(&recording)?;

            return Ok(());
        }

        laravel::task::background(async move {
            self.send().await.map(|_| ()).map_err(laravel::Error::from)
        })
        .map_err(|error| Error::Config(format!("the background send couldn't start: {error}")))
    }

    /// Record the send in place of reaching a provider.
    fn record(self, recording: &crate::fake::Recording) -> Result<Receipt> {
        use crate::fake::Sent;

        let gateway = self.gateway.clone();
        let sender = self.sender.clone();
        let mut recipients = 0;
        let mut parts = 0;

        let note = |to: &str, text: &str, template: Option<String>| {
            recording.record(Sent {
                gateway: gateway.clone(),
                to: to.to_owned(),
                text: text.to_owned(),
                template,
            });
        };
        let message = |text: &str| match sender.as_deref() {
            Some(sender) => Outgoing::new(text).from(sender),
            None => Outgoing::new(text),
        };

        match (self.target, self.body) {
            (Target::One(number), Body::Text(text)) => {
                let to = Recipient::parse(&number)?;
                message(&text).check()?;
                parts += u32::try_from(measure(&text).parts).unwrap_or(u32::MAX);
                recipients += 1;
                note(to.as_e164(), &text, None);
            }
            (Target::Many(numbers), Body::Text(text)) => {
                if numbers.is_empty() {
                    return Err(Error::Config(
                        "a bulk send needs at least one recipient".into(),
                    ));
                }
                message(&text).check()?;
                for number in &numbers {
                    let to = Recipient::parse(number)?;
                    note(to.as_e164(), &text, None);
                }
                parts += u32::try_from(measure(&text).parts).unwrap_or(u32::MAX)
                    * u32::try_from(numbers.len()).unwrap_or(u32::MAX);
                recipients += numbers.len();
            }
            (Target::Each(pairs), _) => {
                if pairs.is_empty() {
                    return Err(Error::Config(
                        "a peer-to-peer send needs at least one recipient".into(),
                    ));
                }
                for (number, text) in &pairs {
                    let to = Recipient::parse(number)?;
                    message(text).check()?;
                    parts += u32::try_from(measure(text).parts).unwrap_or(u32::MAX);
                    note(to.as_e164(), text, None);
                }
                recipients += pairs.len();
            }
            (Target::One(number), Body::Template(template)) => {
                let to = Recipient::parse(&number)?;
                template.check()?;
                recipients += 1;
                parts += 1;
                note(
                    to.as_e164(),
                    &template
                        .values()
                        .iter()
                        .map(|(_, value)| value.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                    Some(template.name().to_owned()),
                );
            }
            (Target::One(number), Body::VoiceOtp(code) | Body::Otp(code)) => {
                let to = Recipient::parse(&number)?;
                check_code(&code)?;
                recipients += 1;
                parts += 1;
                note(to.as_e164(), &code, None);
            }
            _ => {
                return Err(Error::Config(
                    "a template needs one number, and a text needs a number or a list".into(),
                ));
            }
        }

        Ok(Receipt::new("fake", Vec::new(), recipients, parts, None))
    }

    async fn validate(&self) -> Result<()> {
        if crate::fake::active().await.is_some() {
            return self.validate_offline();
        }
        let settings = settings();
        let name = self
            .gateway
            .clone()
            .unwrap_or_else(|| settings.gateway.clone());
        let driver = provider::driver(&name, &settings)?;

        match (&self.target, &self.body) {
            (Target::One(number), Body::Text(text)) => {
                check_length(driver.as_ref(), text)?;
                check_message(self.sender.as_deref(), text)?;
                Recipient::parse(number)?;
            }
            (Target::Many(numbers), Body::Text(text)) => {
                if numbers.is_empty() {
                    return Err(Error::Config(
                        "a bulk send needs at least one recipient".into(),
                    ));
                }
                check_length(driver.as_ref(), text)?;
                check_message(self.sender.as_deref(), text)?;
                for number in numbers {
                    Recipient::parse(number)?;
                }
            }
            (Target::Each(pairs), _) => {
                if pairs.is_empty() {
                    return Err(Error::Config(
                        "a peer-to-peer send needs at least one recipient".into(),
                    ));
                }
                for (number, text) in pairs {
                    check_length(driver.as_ref(), text)?;
                    check_message(self.sender.as_deref(), text)?;
                    Recipient::parse(number)?;
                }
            }
            (Target::One(number), Body::Template(template)) => {
                template.check()?;
                Recipient::parse(number)?;
            }
            (Target::One(number), Body::VoiceOtp(code) | Body::Otp(code)) => {
                check_code(code)?;
                Recipient::parse(number)?;
            }
            _ => {
                return Err(Error::Config(
                    "a template needs one number, and a text needs a number or a list".into(),
                ));
            }
        }

        Ok(())
    }
}

fn settings() -> Settings {
    laravel::config().section::<Settings>().clone()
}

impl Pending {
    /// Check a message without a gateway, for a fake that reaches no provider.
    fn validate_offline(&self) -> Result<()> {
        match (&self.target, &self.body) {
            (Target::One(number), Body::Text(text)) => {
                check_message(self.sender.as_deref(), text)?;
                Recipient::parse(number)?;
            }
            (Target::Many(numbers), Body::Text(text)) => {
                if numbers.is_empty() {
                    return Err(Error::Config(
                        "a bulk send needs at least one recipient".into(),
                    ));
                }
                check_message(self.sender.as_deref(), text)?;
                for number in numbers {
                    Recipient::parse(number)?;
                }
            }
            (Target::Each(pairs), _) => {
                if pairs.is_empty() {
                    return Err(Error::Config(
                        "a peer-to-peer send needs at least one recipient".into(),
                    ));
                }
                for (number, text) in pairs {
                    check_message(self.sender.as_deref(), text)?;
                    Recipient::parse(number)?;
                }
            }
            (Target::One(number), Body::Template(template)) => {
                template.check()?;
                Recipient::parse(number)?;
            }
            (Target::One(number), Body::VoiceOtp(code) | Body::Otp(code)) => {
                check_code(code)?;
                Recipient::parse(number)?;
            }
            _ => {
                return Err(Error::Config(
                    "a template needs one number, and a text needs a number or a list".into(),
                ));
            }
        }

        Ok(())
    }
}

fn check_message(sender: Option<&str>, text: &str) -> Result<()> {
    match sender {
        Some(sender) => Outgoing::new(text).from(sender).check(),
        None => Outgoing::new(text).check(),
    }
}

fn check_length(driver: &dyn Driver, text: &str) -> Result<()> {
    let measured = measure(text);
    if let Some(max) = driver.max_units(measured.encoding)
        && measured.units > max
    {
        return Err(Error::TooLong {
            units: measured.units,
            parts: measured.parts,
            max,
            gateway: driver.name(),
        });
    }

    Ok(())
}

fn check_code(code: &str) -> Result<()> {
    if code.is_empty() || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(Error::Config(
            "a one-time code is the code's digits, and nothing else".into(),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use laravel::http::client;
    use serde_json::json;

    use super::*;
    use crate::provider::testing::with_env;

    #[tokio::test]
    async fn the_default_gateway_sends_a_message() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            let receipt = to("09121234567").text("سلام").send().await.unwrap();

            assert_eq!(receipt.gateway(), "log");
        })
        .await;
    }

    #[tokio::test]
    async fn a_named_gateway_sends_through_its_provider() {
        with_env(vec![("SMS_KAVENEGAR_KEY", "KEY")], || async {
            let http = client::fake().with(
                "api.kavenegar.com/*",
                client::response().status(200).json(json!({
                    "return": {"status": 200, "message": "ok"},
                    "entries": [{"messageid": 7, "cost": 100}]
                })),
            );

            let receipt = to("09121234567")
                .gateway("kavenegar")
                .from("10004346")
                .text("سلام")
                .send()
                .await
                .unwrap();

            assert_eq!(receipt.id(), Some("7"));
            http.assert_sent(|request| {
                String::from_utf8_lossy(request.body()).contains("sender=10004346")
            });
        })
        .await;
    }

    #[tokio::test]
    async fn a_message_longer_than_the_gateway_accepts_never_reaches_it() {
        with_env(vec![("SMS_KAVENEGAR_KEY", "KEY")], || async {
            let http = client::fake().with(
                "api.kavenegar.com/*",
                client::response()
                    .status(200)
                    .json(json!({"return": {"status": 200, "message": "ok"}, "entries": []})),
            );

            let error = to("09121234567")
                .gateway("kavenegar")
                .text("س".repeat(2_000))
                .send()
                .await
                .unwrap_err();

            assert!(
                matches!(error, Error::TooLong { max: 1_800, .. }),
                "{error}"
            );
            http.assert_nothing_sent();
        })
        .await;
    }

    #[tokio::test]
    async fn a_broken_number_and_an_empty_list_fail_before_any_request() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            assert!(to("0912").text("hi").send().await.is_err());

            let error = bulk(Vec::<String>::new())
                .text("hi")
                .send()
                .await
                .unwrap_err();
            assert!(matches!(error, Error::Config(_)));

            let error = each(Vec::<(String, String)>::new())
                .send()
                .await
                .unwrap_err();
            assert!(matches!(error, Error::Config(_)));
        })
        .await;
    }

    #[tokio::test]
    async fn an_unknown_gateway_names_itself_in_the_error() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            let error = to("09121234567")
                .gateway("nope")
                .text("hi")
                .send()
                .await
                .unwrap_err();

            assert!(error.to_string().contains("nope"), "{error}");
        })
        .await;
    }

    #[tokio::test]
    async fn a_template_needs_its_number_and_values() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            let receipt = template("otp")
                .to("09121234567")
                .value("code", "482913")
                .send()
                .await
                .unwrap();

            assert_eq!(receipt.gateway(), "log");
        })
        .await;
    }
}
