//! One-time codes: generated, hashed like a password, and verified once.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::gateway::Capability;
use crate::pending;
use crate::{Error, OtpError, Recipient, Result, Settings};
use laravel::hash;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// What a sent code leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    /// How long the code lives, in seconds.
    pub expires_in: u64,
    /// How many wrong codes it accepts.
    pub attempts_left: u8,
}

/// What a code is kept with.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    id: String,
    hash: String,
    binding_hash: Option<String>,
    expires_at: u64,
    max_attempts: u8,
}

/// How a code reaches its number.
enum Delivery {
    Text(String),
    Template(String),
    Code,
}

/// Start a one-time code to this number.
pub fn send(number: impl Into<String>) -> Send {
    Send {
        number: number.into(),
        purpose: "default".into(),
        ip: None,
        binding: None,
        template: None,
        text: None,
        placeholder: None,
    }
}

/// A code that is generated and sent when it is awaited.
#[must_use = "a code is sent only when awaited"]
pub struct Send {
    number: String,
    purpose: String,
    ip: Option<String>,
    binding: Option<String>,
    template: Option<String>,
    text: Option<String>,
    placeholder: Option<String>,
}

impl Send {
    /// What the code is for, such as `login`. A code only verifies the purpose it was sent for.
    pub fn purpose(mut self, purpose: impl Into<String>) -> Self {
        self.purpose = purpose.into();
        self
    }

    /// The address that asked for the code, which the hourly address limit counts.
    pub fn ip(mut self, ip: impl Into<String>) -> Self {
        self.ip = Some(ip.into());
        self
    }

    /// Tie the code to a user or a session, so another one can't use it.
    pub fn bind(mut self, binding: impl Into<String>) -> Self {
        self.binding = Some(binding.into());
        self
    }

    /// Use this provider template instead of `SMS_OTP_TEMPLATE`.
    pub fn template(mut self, template: impl Into<String>) -> Self {
        self.template = Some(template.into());
        self
    }

    /// Send the code inside this text, with `{code}` where the code goes.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = Some(text.into());
        self
    }

    /// Fill this template placeholder instead of `SMS_OTP_PLACEHOLDER`.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Generate the code, keep its hash, and send it.
    ///
    /// # Errors
    ///
    /// Fails when the number is invalid, the limits refuse another code, the settings name no
    /// template, text, or code message, or the gateway fails. A failed send drops the code and
    /// its cooldown.
    pub async fn await_send(self) -> Result<Ticket> {
        self.await_send_with_code().await.map(|(ticket, _)| ticket)
    }

    /// Generate the code, keep its hash, and send it, returning the code as well.
    ///
    /// The code never belongs in a log, a metric, or a response. This exists for tests and for a
    /// caller that hands the code to another channel of its own.
    #[doc(hidden)]
    pub async fn await_send_with_code(self) -> Result<(Ticket, String)> {
        let settings = settings();
        settings.check()?;
        let to = Recipient::parse(&self.number)?;
        let identity = to.as_e164().to_owned();
        let purpose = self.purpose.clone();
        let gateway = settings.otp_gateway().to_owned();
        let delivery = self.delivery(&settings, &gateway)?;
        let cooldown = cooldown_key(&identity, &purpose);

        limit_send(&settings, &identity, &purpose, self.ip.as_deref()).await?;

        let code = generate(settings.otp_digits)?;
        let hash = hash::make(&code)
            .await
            .map_err(|error| Error::Config(format!("the code couldn't be hashed: {error}")))?;
        let binding_hash = self.binding.as_deref().map(binding_digest);
        let record = Record {
            id: laravel::str::uuid7().to_string(),
            hash: hash.as_str().to_owned(),
            binding_hash,
            expires_at: epoch() + settings.otp_ttl_seconds,
            max_attempts: settings.otp_attempts,
        };

        laravel::cache::put(
            &record_key(&identity, &purpose),
            &record,
            Duration::from_secs(settings.otp_ttl_seconds),
        )
        .await
        .map_err(|error| Error::Config(format!("the code couldn't be kept: {error}")))?;

        crate::fake::record_code(&code).await;
        let ticket = Ticket {
            expires_in: settings.otp_ttl_seconds,
            attempts_left: settings.otp_attempts,
        };
        let sent = deliver(&delivery, &gateway, &identity, &code, &self, &settings).await;

        if let Err(error) = sent {
            laravel::cache::forget(&record_key(&identity, &purpose))
                .await
                .ok();
            laravel::cache::forget(&cooldown).await.ok();

            return Err(error);
        }

        Ok((ticket, code))
    }

    fn delivery(&self, settings: &Settings, gateway: &str) -> Result<Delivery> {
        if let Some(text) = &self.text {
            return Ok(Delivery::Text(text.clone()));
        }
        if let Some(template) = self.template.clone().or(settings.otp_template.clone()) {
            return Ok(Delivery::Template(template));
        }
        let driver = crate::provider::driver(gateway, settings)?;
        if driver.supports(Capability::Otp) {
            return Ok(Delivery::Code);
        }

        Err(Error::Config(format!(
            "`{gateway}` needs `SMS_OTP_TEMPLATE`, the text that carries the code, or a gateway with its own code message"
        )))
    }
}

impl std::future::IntoFuture for Send {
    type Output = Result<Ticket>;
    type IntoFuture =
        std::pin::Pin<Box<dyn std::future::Future<Output = Self::Output> + std::marker::Send>>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(async move { self.await_send().await })
    }
}

async fn deliver(
    delivery: &Delivery,
    gateway: &str,
    identity: &str,
    code: &str,
    send: &Send,
    settings: &Settings,
) -> Result<()> {
    let pending = match delivery {
        Delivery::Template(template) => pending::template(template.clone()).to(identity).value(
            send.placeholder
                .clone()
                .unwrap_or_else(|| settings.otp_placeholder.clone()),
            code,
        ),
        Delivery::Text(text) => pending::to(identity).text(text.replace("{code}", code)),
        Delivery::Code => pending::otp(identity, code),
    };
    pending.gateway(gateway.to_owned()).send().await.map(|_| ())
}

/// Check a code, and spend it.
///
/// # Errors
///
/// Fails with [`OtpError`] when the code is missing, expired, wrong, spent, or tied to another
/// user, and when the number asked for too many codes.
pub async fn verify(number: &str, purpose: &str, code: &str) -> Result<()> {
    verify_with(number, purpose, code, None).await
}

/// Check a code that was tied to a user or session, and spend it.
///
/// # Errors
///
/// As [`verify`], and with [`OtpError::BoundToAnother`] when the binding differs.
pub async fn verify_with(
    number: &str,
    purpose: &str,
    code: &str,
    binding: Option<&str>,
) -> Result<()> {
    let settings = settings();
    let to = Recipient::parse(number)?;
    let identity = to.as_e164().to_owned();
    let record_key = record_key(&identity, purpose);
    let record: Record = laravel::cache::get(&record_key)
        .await
        .map_err(|error| Error::Config(format!("the code couldn't be read: {error}")))?
        .ok_or(OtpError::NotFound)?;

    let consumed = laravel::cache::has(&consumed_key(&identity, purpose, &record.id))
        .await
        .map_err(|error| Error::Config(format!("the code's state couldn't be read: {error}")))?;
    if consumed {
        return Err(OtpError::AlreadyUsed.into());
    }
    if record.expires_at <= epoch() {
        laravel::cache::forget(&record_key).await.ok();

        return Err(OtpError::Expired.into());
    }
    let attempts = laravel::cache::increment_or_add(
        &attempts_key(&identity, purpose, &record.id),
        1,
        Duration::from_secs(settings.otp_ttl_seconds),
    )
    .await
    .map_err(|error| Error::Config(format!("the attempt couldn't be counted: {error}")))?;
    if attempts > i64::from(record.max_attempts) {
        return Err(OtpError::TooManyAttempts.into());
    }
    if !binding_matches(record.binding_hash.as_deref(), binding) {
        return Err(OtpError::BoundToAnother.into());
    }

    if !hash::check(code, &record.hash).await {
        return Err(OtpError::Mismatch {
            attempts_left: record
                .max_attempts
                .saturating_sub(u8::try_from(attempts).unwrap_or(u8::MAX)),
        }
        .into());
    }

    let claimed = laravel::cache::add(
        &consumed_key(&identity, purpose, &record.id),
        1,
        Duration::from_secs(settings.otp_ttl_seconds),
    )
    .await
    .map_err(|error| Error::Config(format!("the code couldn't be spent: {error}")))?;
    if !claimed {
        return Err(OtpError::AlreadyUsed.into());
    }

    Ok(())
}

/// A binding is a session id, a user id, or a token: hashed so a leaked cache holds none of them.
fn binding_digest(binding: &str) -> String {
    Sha256::digest(binding.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn binding_matches(stored: Option<&str>, binding: Option<&str>) -> bool {
    match (stored, binding) {
        (None, None) => true,
        (Some(stored), Some(binding)) => {
            let stored = decode(stored);
            let binding = Sha256::digest(binding.as_bytes());

            stored.len() == binding.len() && bool::from(stored.ct_eq(&binding[..]))
        }
        _ => false,
    }
}

fn decode(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .unwrap_or(0)
        })
        .collect()
}

/// Generate a code without a bias toward its smaller values.
fn generate(digits: u8) -> Result<String> {
    let bound = 10u64
        .checked_pow(u32::from(digits))
        .ok_or_else(|| Error::Config("a one-time code has too many digits".into()))?;
    let limit = u64::MAX - u64::MAX % bound;
    loop {
        let draw = getrandom::u64().map_err(|error| {
            Error::Config(format!("the operating system gave no randomness: {error}"))
        })?;
        if draw < limit {
            return Ok(format!(
                "{:0width$}",
                draw % bound,
                width = usize::from(digits)
            ));
        }
    }
}

async fn limit_send(
    settings: &Settings,
    identity: &str,
    purpose: &str,
    ip: Option<&str>,
) -> Result<()> {
    let cooldown = cooldown_key(identity, purpose);
    let allowed = laravel::cache::add(
        &cooldown,
        1,
        Duration::from_secs(settings.otp_cooldown_seconds),
    )
    .await
    .map_err(|error| Error::Config(format!("the cooldown couldn't be kept: {error}")))?;
    if !allowed {
        return Err(OtpError::Cooldown {
            retry_after: settings.otp_cooldown_seconds,
        }
        .into());
    }

    let hourly =
        laravel::cache::increment_or_add(&hourly_key(identity), 1, Duration::from_secs(3_600))
            .await
            .map_err(|error| {
                Error::Config(format!("the number's limit couldn't be counted: {error}"))
            })?;
    if hourly > i64::from(settings.otp_hourly_cap) {
        laravel::cache::forget(&cooldown).await.ok();

        return Err(OtpError::RateLimited.into());
    }

    if let Some(ip) = ip {
        let hourly =
            laravel::cache::increment_or_add(&address_key(ip), 1, Duration::from_secs(3_600))
                .await
                .map_err(|error| {
                    Error::Config(format!("the address's limit couldn't be counted: {error}"))
                })?;
        if hourly > i64::from(settings.otp_address_hourly_cap) {
            laravel::cache::forget(&cooldown).await.ok();

            return Err(OtpError::RateLimited.into());
        }
    }

    Ok(())
}

fn settings() -> Settings {
    laravel::config().section::<Settings>().clone()
}

fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn record_key(identity: &str, purpose: &str) -> String {
    format!("sms:otp:record:{identity}:{purpose}")
}

fn attempts_key(identity: &str, purpose: &str, id: &str) -> String {
    format!("sms:otp:attempts:{identity}:{purpose}:{id}")
}

fn consumed_key(identity: &str, purpose: &str, id: &str) -> String {
    format!("sms:otp:consumed:{identity}:{purpose}:{id}")
}

fn cooldown_key(identity: &str, purpose: &str) -> String {
    format!("sms:otp:cooldown:{identity}:{purpose}")
}

fn hourly_key(identity: &str) -> String {
    format!("sms:otp:hourly:{identity}")
}

fn address_key(ip: &str) -> String {
    format!("sms:otp:address:{ip}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::testing::with_env;

    fn env() -> Vec<(&'static str, &'static str)> {
        vec![("CACHE_STORE", "memory"), ("BCRYPT_ROUNDS", "4")]
    }

    #[tokio::test]
    async fn a_code_is_sent_hashed_and_verifies_once() {
        with_env(env(), || async {
            let (ticket, code) = send("09121234567")
                .purpose("login")
                .text("your code is {code}")
                .await_send_with_code()
                .await
                .unwrap();

            assert_eq!(ticket.expires_in, 120);
            assert_eq!(ticket.attempts_left, 5);
            assert_eq!(code.len(), 6);
            verify("09121234567", "login", &code).await.unwrap();
            assert!(matches!(
                verify("09121234567", "login", &code).await,
                Err(Error::Otp(OtpError::AlreadyUsed))
            ));
        })
        .await;
    }

    #[tokio::test]
    async fn two_requests_at_once_spend_a_code_exactly_once() {
        with_env(env(), || async {
            let (_, code) = send("09121234567")
                .text("{code}")
                .await_send_with_code()
                .await
                .unwrap();
            let number = "09121234567";

            let (first, second) = tokio::join!(
                verify(number, "default", &code),
                verify(number, "default", &code)
            );
            let wins = [&first, &second]
                .iter()
                .filter(|result| result.is_ok())
                .count();
            let used = [&first, &second]
                .iter()
                .filter(|result| matches!(result, Err(Error::Otp(OtpError::AlreadyUsed))))
                .count();

            assert_eq!((wins, used), (1, 1), "{first:?} {second:?}");
        })
        .await;
    }

    #[tokio::test]
    async fn a_wrong_code_counts_down() {
        with_env(env(), || async {
            send("09121234567")
                .text("{code}")
                .await_send()
                .await
                .unwrap();

            let error = verify("09121234567", "default", "000000")
                .await
                .unwrap_err();

            assert!(matches!(
                error,
                Error::Otp(OtpError::Mismatch { attempts_left: 4 })
            ));
        })
        .await;
    }

    #[tokio::test]
    async fn a_code_only_verifies_the_purpose_and_the_binding_it_was_sent_for() {
        with_env(env(), || async {
            let (_, code) = send("09121234567")
                .purpose("login")
                .bind("user-7")
                .text("{code}")
                .await_send_with_code()
                .await
                .unwrap();

            assert!(matches!(
                verify("09121234567", "signup", &code).await,
                Err(Error::Otp(OtpError::NotFound))
            ));
            assert!(matches!(
                verify_with("09121234567", "login", &code, Some("user-8")).await,
                Err(Error::Otp(OtpError::BoundToAnother))
            ));
            verify_with("09121234567", "login", &code, Some("user-7"))
                .await
                .unwrap();
        })
        .await;
    }

    #[tokio::test]
    async fn a_second_code_waits_for_the_cooldown() {
        with_env(env(), || async {
            send("09121234567")
                .text("{code}")
                .await_send()
                .await
                .unwrap();

            let error = send("09121234567")
                .text("{code}")
                .await_send()
                .await
                .unwrap_err();

            assert!(matches!(
                error,
                Error::Otp(OtpError::Cooldown { retry_after: 60 })
            ));
        })
        .await;
    }

    #[tokio::test]
    async fn a_refused_cooldown_is_not_cleared_by_the_next_request() {
        with_env(env(), || async {
            send("09121234567")
                .text("{code}")
                .await_send()
                .await
                .unwrap();

            for _ in 0..2 {
                let error = send("09121234567")
                    .text("{code}")
                    .await_send()
                    .await
                    .unwrap_err();

                assert!(
                    matches!(error, Error::Otp(OtpError::Cooldown { .. })),
                    "{error:?}"
                );
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_long_binding_is_hashed_without_its_own_length_in_the_way() {
        with_env(env(), || async {
            let long = "s".repeat(200);
            let (_, code) = send("09121234567")
                .bind(long.clone())
                .text("{code}")
                .await_send_with_code()
                .await
                .unwrap();

            assert!(matches!(
                verify_with("09121234567", "default", &code, Some("other")).await,
                Err(Error::Otp(OtpError::BoundToAnother))
            ));
            verify_with("09121234567", "default", &code, Some(&long))
                .await
                .unwrap();
        })
        .await;
    }

    #[tokio::test]
    async fn a_limited_send_leaves_no_cooldown_behind() {
        with_env(
            vec![
                ("CACHE_STORE", "memory"),
                ("BCRYPT_ROUNDS", "4"),
                ("SMS_OTP_COOLDOWN", "1"),
                ("SMS_OTP_HOURLY_CAP", "1"),
            ],
            || async {
                send("09121234567")
                    .text("{code}")
                    .await_send()
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(1_500)).await;

                let error = send("09121234567")
                    .text("{code}")
                    .await_send()
                    .await
                    .unwrap_err();
                assert!(
                    matches!(error, Error::Otp(OtpError::RateLimited)),
                    "{error:?}"
                );

                assert!(
                    !laravel::cache::has(&cooldown_key("+989121234567", "default"))
                        .await
                        .unwrap()
                );
            },
        )
        .await;
    }
}
