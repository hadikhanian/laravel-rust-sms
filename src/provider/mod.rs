//! The package's gateway drivers and the provider that registers them.

pub mod bale;
pub mod farazsms;
pub mod kavenegar;
pub mod log;
pub mod melipayamak;
pub mod niksms;
pub mod payamresan;
pub mod raygan;
pub mod smsir;
#[cfg(test)]
pub(crate) mod testing;
pub mod webone;

pub use log::Log;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::gateway::Driver;
use crate::{Error, Result, Settings};

/// Registers the package's configuration section.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_sms::SmsServiceProvider;
///
/// let _app = Application::configure()
///     .with_providers(|providers| {
///         providers.add(SmsServiceProvider);
///     })
///     .create();
/// ```
pub struct SmsServiceProvider;

/// Build the driver a setting names.
///
/// # Errors
///
/// Returns [`Error::Config`] for a name this crate doesn't ship, or for a gateway whose
/// credentials the settings don't carry.
pub fn driver(name: &str, settings: &Settings) -> Result<Box<dyn Driver>> {
    Ok(match name {
        "log" => Box::new(Log),
        "smsir" => Box::new(smsir::SmsIr::from_settings(settings)?),
        "kavenegar" => Box::new(kavenegar::Kavenegar::from_settings(settings)?),
        "melipayamak" => Box::new(melipayamak::Melipayamak::from_settings(settings)?),
        "payamresan" => Box::new(payamresan::PayamResan::from_settings(settings)?),
        "raygan" => Box::new(raygan::Raygan::from_settings(settings)?),
        "niksms" => Box::new(niksms::NikSms::from_settings(settings)?),
        "webone" => Box::new(webone::WebOne::from_settings(settings)?),
        "farazsms" => Box::new(farazsms::FarazSms::from_settings(settings)?),
        "bale" => Box::new(bale::Bale::from_settings(settings)?),
        other => {
            return Err(Error::Config(format!(
                "`{other}` isn't a gateway this crate ships"
            )));
        }
    })
}

impl ServiceProvider for SmsServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.set(Settings::from_env(env));
    }

    fn register(&self, app: &mut Registrar) {
        app.instance(crate::fake::Fakes::new());
    }
}

#[cfg(test)]
mod tests {
    use laravel::Application;

    use super::SmsServiceProvider;
    use crate::Settings;

    #[tokio::test]
    async fn the_provider_registers_the_settings_that_the_environment_names() {
        let app = Application::configure()
            .with_envs([
                ("SMS_GATEWAY", "kavenegar"),
                ("SMS_OTP_DIGITS", "7"),
                ("SMS_OTP_PLACEHOLDER", "CODE"),
            ])
            .with_providers(|providers| {
                providers.add(SmsServiceProvider);
            })
            .create();

        app.scope(async || {
            let config = laravel::config();
            let settings = config.section::<Settings>();

            assert_eq!(settings.gateway, "kavenegar");
            assert_eq!(settings.otp_digits, 7);
            assert_eq!(settings.otp_placeholder, "CODE");
            assert!(settings.check().is_ok());
        })
        .await;
    }
}
