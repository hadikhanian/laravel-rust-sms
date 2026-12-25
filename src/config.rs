//! The package's settings, read from the environment and replaceable in code.

use std::fmt;

use laravel::config::Section;

/// The gateways this crate ships a driver for.
pub const GATEWAYS: [&str; 10] = [
    "log",
    "smsir",
    "kavenegar",
    "melipayamak",
    "payamresan",
    "raygan",
    "niksms",
    "webone",
    "farazsms",
    "bale",
];

/// Every setting the package reads.
///
/// Each field names its variable with [`#[env]`](macro@laravel::config::Section), so an
/// application changes a setting without code. To change one in code, replace the whole section
/// after the providers run:
///
/// ```no_run
/// laravel::Application::configure().with_config(|config, env| {
///     let mut sms = laravel_sms::Settings::from_env(env);
///     sms.otp_gateway = Some("kavenegar".into());
///     sms.otp_ttl_seconds = 120;
///     config.set(sms);
/// });
/// ```
///
/// A credential that is absent leaves its gateway unusable rather than stopping the application:
/// an application that never sends through a provider needs no key for it.
#[derive(Clone, Section)]
pub struct Settings {
    /// The gateway a send uses when it doesn't name one.
    #[env("SMS_GATEWAY", default = "log")]
    pub gateway: String,
    /// How long one request may take, in seconds.
    #[env("SMS_TIMEOUT", default = 10)]
    pub timeout_seconds: u64,
    /// How many requests a bulk or peer-to-peer send runs at once.
    #[env("SMS_BULK_CONCURRENCY", default = 5)]
    pub bulk_concurrency: usize,

    /// The API key sms.ir reads from the `x-api-key` header.
    #[env("SMS_SMSIR_KEY")]
    pub smsir_key: Option<String>,
    /// The sms.ir line a send goes out from.
    #[env("SMS_SMSIR_LINE")]
    pub smsir_line: Option<String>,

    /// The Kavenegar key, which travels in the request path.
    #[env("SMS_KAVENEGAR_KEY")]
    pub kavenegar_key: Option<String>,
    /// The Kavenegar line a send goes out from.
    #[env("SMS_KAVENEGAR_SENDER")]
    pub kavenegar_sender: Option<String>,

    /// The Melipayamak console key, which travels in the request path.
    #[env("SMS_MELIPAYAMAK_KEY")]
    pub melipayamak_key: Option<String>,
    /// The Melipayamak line a send goes out from.
    #[env("SMS_MELIPAYAMAK_SENDER")]
    pub melipayamak_sender: Option<String>,

    /// The Payam Resan key, which travels in the request body.
    #[env("SMS_PAYAMRESAN_KEY")]
    pub payamresan_key: Option<String>,
    /// The Payam Resan sender line.
    #[env("SMS_PAYAMRESAN_SENDER")]
    pub payamresan_sender: Option<String>,

    /// The RayganSMS username.
    #[env("SMS_RAYGAN_USER")]
    pub raygan_user: Option<String>,
    /// The RayganSMS password.
    #[env("SMS_RAYGAN_PASS")]
    pub raygan_pass: Option<String>,
    /// The RayganSMS line a send goes out from.
    #[env("SMS_RAYGAN_SENDER")]
    pub raygan_sender: Option<String>,

    /// The NikSMS username.
    #[env("SMS_NIKSMS_USER")]
    pub niksms_user: Option<String>,
    /// The NikSMS password.
    #[env("SMS_NIKSMS_PASS")]
    pub niksms_pass: Option<String>,
    /// The NikSMS line a send goes out from.
    #[env("SMS_NIKSMS_SENDER")]
    pub niksms_sender: Option<String>,

    /// The WebOne key, which travels in the `x-api-key` header.
    #[env("SMS_WEBONE_KEY")]
    pub webone_key: Option<String>,
    /// The WebOne line a send goes out from.
    #[env("SMS_WEBONE_SENDER")]
    pub webone_sender: Option<String>,

    /// The Faraz SMS key, which travels in the `Api-Key` header.
    #[env("SMS_FARAZSMS_KEY")]
    pub farazsms_key: Option<String>,
    /// The Faraz SMS line a send goes out from.
    #[env("SMS_FARAZSMS_LINE")]
    pub farazsms_line: Option<String>,

    /// The Bale Safir access key.
    #[env("BALE_KEY")]
    pub bale_key: Option<String>,
    /// The numeric id of the bot that sends Bale messages.
    #[env("BALE_BOT_ID")]
    pub bale_bot_id: Option<i64>,

    /// The gateway one-time codes go through, when it isn't the default gateway.
    #[env("SMS_OTP_GATEWAY")]
    pub otp_gateway: Option<String>,
    /// The provider template one-time codes use.
    #[env("SMS_OTP_TEMPLATE")]
    pub otp_template: Option<String>,
    /// The template placeholder that carries the code.
    #[env("SMS_OTP_PLACEHOLDER", default = "code")]
    pub otp_placeholder: String,
    /// How many digits a one-time code has.
    #[env("SMS_OTP_DIGITS", default = 6)]
    pub otp_digits: u8,
    /// How long a one-time code lives, in seconds.
    #[env("SMS_OTP_TTL", default = 120)]
    pub otp_ttl_seconds: u64,
    /// How many wrong codes a one-time code accepts before it is spent.
    #[env("SMS_OTP_ATTEMPTS", default = 5)]
    pub otp_attempts: u8,
    /// How long a number waits before another code, in seconds.
    #[env("SMS_OTP_COOLDOWN", default = 60)]
    pub otp_cooldown_seconds: u64,
    /// How many codes one number may ask for in an hour.
    #[env("SMS_OTP_HOURLY_CAP", default = 5)]
    pub otp_hourly_cap: u32,
    /// How many codes one address may ask for in an hour.
    #[env("SMS_OTP_ADDRESS_HOURLY_CAP", default = 20)]
    pub otp_address_hourly_cap: u32,
    /// Where codes are kept: `cache` or `database`.
    #[env("SMS_OTP_STORE", default = "cache")]
    pub otp_store: String,
}

impl Settings {
    /// The gateway one-time codes go through.
    #[must_use]
    pub fn otp_gateway(&self) -> &str {
        self.otp_gateway.as_deref().unwrap_or(&self.gateway)
    }

    /// Refuse settings the package can't work with, when the application starts rather than in
    /// the middle of a send.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Config`](crate::Error::Config) naming the setting that can't be used.
    pub fn check(&self) -> crate::Result<()> {
        if !(5..=8).contains(&self.otp_digits) {
            return Err(invalid(format!(
                "a one-time code needs 5 to 8 digits, and `{}` is set",
                self.otp_digits
            )));
        }
        if self.otp_attempts == 0 {
            return Err(invalid("a one-time code needs at least one try".into()));
        }
        if self.otp_ttl_seconds == 0 {
            return Err(invalid("a one-time code needs a lifetime".into()));
        }
        if self.otp_placeholder.trim().is_empty() {
            return Err(invalid(
                "the one-time code template needs a placeholder name".into(),
            ));
        }
        if self.timeout_seconds == 0 {
            return Err(invalid("a gateway request needs a timeout".into()));
        }
        if self.bulk_concurrency == 0 {
            return Err(invalid(
                "a bulk send needs at least one request at a time".into(),
            ));
        }
        if !matches!(self.otp_store.as_str(), "cache" | "database") {
            return Err(invalid(format!(
                "`otp_store` is `{}`, and the package keeps codes in `cache` or `database`",
                self.otp_store
            )));
        }
        if self.otp_store == "database" {
            return Err(invalid(
                "`otp_store` is `database`, which this release doesn't keep codes in yet; use `cache`"
                    .into(),
            ));
        }
        for gateway in [Some(self.gateway.as_str()), self.otp_gateway.as_deref()]
            .into_iter()
            .flatten()
        {
            if !GATEWAYS.contains(&gateway) {
                return Err(invalid(format!(
                    "`{gateway}` isn't a gateway this crate ships; pick one of {}",
                    GATEWAYS.join(", ")
                )));
            }
        }

        Ok(())
    }
}

fn invalid(message: String) -> crate::Error {
    crate::Error::Config(message)
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("gateway", &self.gateway)
            .field("timeout_seconds", &self.timeout_seconds)
            .field("bulk_concurrency", &self.bulk_concurrency)
            .field(
                "smsir",
                &configured(self.smsir_key.as_deref(), self.smsir_line.as_deref()),
            )
            .field(
                "kavenegar",
                &configured(
                    self.kavenegar_key.as_deref(),
                    self.kavenegar_sender.as_deref(),
                ),
            )
            .field(
                "melipayamak",
                &configured(
                    self.melipayamak_key.as_deref(),
                    self.melipayamak_sender.as_deref(),
                ),
            )
            .field(
                "payamresan",
                &configured(
                    self.payamresan_key.as_deref(),
                    self.payamresan_sender.as_deref(),
                ),
            )
            .field("raygan", &set(self.raygan_user.as_deref()))
            .field("niksms", &set(self.niksms_user.as_deref()))
            .field("webone", &set(self.webone_key.as_deref()))
            .field(
                "farazsms",
                &configured(self.farazsms_key.as_deref(), self.farazsms_line.as_deref()),
            )
            .field("bale", &set(self.bale_key.as_deref()))
            .field("otp_gateway", &self.otp_gateway)
            .field("otp_template", &self.otp_template)
            .field("otp_placeholder", &self.otp_placeholder)
            .field("otp_digits", &self.otp_digits)
            .field("otp_ttl_seconds", &self.otp_ttl_seconds)
            .field("otp_attempts", &self.otp_attempts)
            .field("otp_store", &self.otp_store)
            .finish_non_exhaustive()
    }
}

fn set(credential: Option<&str>) -> &'static str {
    if credential.is_some_and(|value| !value.is_empty()) {
        "set"
    } else {
        "missing"
    }
}

fn configured(credential: Option<&str>, line: Option<&str>) -> (&'static str, &'static str) {
    (set(credential), set(line))
}

#[cfg(test)]
mod tests {
    use laravel::config::Env;

    use super::*;

    fn settings(pairs: &[(&str, &str)]) -> Settings {
        Settings::from_env(&Env::from_iter(pairs.iter().copied()))
    }

    #[test]
    fn defaults_leave_the_log_gateway_and_six_digit_codes() {
        let settings = settings(&[]);

        assert_eq!(settings.gateway, "log");
        assert_eq!(settings.otp_gateway(), "log");
        assert_eq!(settings.timeout_seconds, 10);
        assert_eq!(settings.otp_digits, 6);
        assert_eq!(settings.otp_ttl_seconds, 120);
        assert_eq!(settings.otp_attempts, 5);
        assert_eq!(settings.otp_cooldown_seconds, 60);
        assert_eq!(settings.otp_hourly_cap, 5);
        assert_eq!(settings.otp_address_hourly_cap, 20);
        assert_eq!(settings.otp_placeholder, "code");
        assert_eq!(settings.otp_store, "cache");
        assert_eq!(settings.smsir_key, None);
        assert!(settings.check().is_ok());
    }

    #[test]
    fn every_setting_reads_its_variable() {
        let settings = settings(&[
            ("SMS_GATEWAY", "smsir"),
            ("SMS_TIMEOUT", "4"),
            ("SMS_BULK_CONCURRENCY", "2"),
            ("SMS_SMSIR_KEY", "KEY"),
            ("SMS_SMSIR_LINE", "30004505000017"),
            ("SMS_KAVENEGAR_KEY", "KV"),
            ("SMS_OTP_GATEWAY", "kavenegar"),
            ("SMS_OTP_TEMPLATE", "otp"),
            ("SMS_OTP_PLACEHOLDER", "CODE"),
            ("SMS_OTP_DIGITS", "7"),
            ("SMS_OTP_TTL", "90"),
            ("SMS_OTP_ATTEMPTS", "3"),
            ("BALE_BOT_ID", "123456789"),
        ]);

        assert_eq!(settings.gateway, "smsir");
        assert_eq!(settings.timeout_seconds, 4);
        assert_eq!(settings.bulk_concurrency, 2);
        assert_eq!(settings.smsir_key.as_deref(), Some("KEY"));
        assert_eq!(settings.smsir_line.as_deref(), Some("30004505000017"));
        assert_eq!(settings.otp_gateway(), "kavenegar");
        assert_eq!(settings.otp_template.as_deref(), Some("otp"));
        assert_eq!(settings.otp_placeholder, "CODE");
        assert_eq!(settings.otp_digits, 7);
        assert_eq!(settings.otp_ttl_seconds, 90);
        assert_eq!(settings.otp_attempts, 3);
        assert_eq!(settings.otp_store, "cache");
        assert_eq!(settings.bale_bot_id, Some(123456789));
        assert!(settings.check().is_ok());
    }

    #[test]
    fn settings_a_send_couldnt_use_are_refused_at_startup() {
        for (pairs, wanted) in [
            (vec![("SMS_OTP_DIGITS", "4")], "5 to 8"),
            (vec![("SMS_OTP_DIGITS", "9")], "5 to 8"),
            (vec![("SMS_OTP_ATTEMPTS", "0")], "one try"),
            (vec![("SMS_OTP_TTL", "0")], "lifetime"),
            (vec![("SMS_OTP_PLACEHOLDER", " ")], "placeholder"),
            (vec![("SMS_TIMEOUT", "0")], "timeout"),
            (vec![("SMS_BULK_CONCURRENCY", "0")], "one request"),
            (vec![("SMS_OTP_STORE", "redis")], "cache` or `database"),
            (
                vec![("SMS_OTP_STORE", "database")],
                "doesn't keep codes in yet",
            ),
            (vec![("SMS_GATEWAY", "telnyx")], "isn't a gateway"),
            (vec![("SMS_OTP_GATEWAY", "nope")], "isn't a gateway"),
        ] {
            let error = settings(&pairs).check().unwrap_err();

            assert!(error.to_string().contains(wanted), "{pairs:?}: {error}");
        }
    }

    #[test]
    fn debug_never_prints_a_credential() {
        let settings = settings(&[
            ("SMS_SMSIR_KEY", "SECRET-SMSIR"),
            ("SMS_KAVENEGAR_KEY", "SECRET-KAVENEGAR"),
            ("SMS_MELIPAYAMAK_KEY", "SECRET-MELI"),
            ("SMS_PAYAMRESAN_KEY", "SECRET-PAYAM"),
            ("SMS_RAYGAN_PASS", "SECRET-RAYGAN"),
            ("SMS_NIKSMS_PASS", "SECRET-NIK"),
            ("SMS_WEBONE_KEY", "SECRET-WEBONE"),
            ("SMS_FARAZSMS_KEY", "SECRET-FARAZSMS"),
            ("BALE_KEY", "SECRET-BALE"),
        ]);
        let printed = format!("{settings:?}");

        for secret in [
            "SECRET-SMSIR",
            "SECRET-KAVENEGAR",
            "SECRET-MELI",
            "SECRET-PAYAM",
            "SECRET-RAYGAN",
            "SECRET-NIK",
            "SECRET-WEBONE",
            "SECRET-FARAZSMS",
            "SECRET-BALE",
        ] {
            assert!(!printed.contains(secret), "{secret} leaked: {printed}");
        }
        assert!(printed.contains("set"));
    }
}
