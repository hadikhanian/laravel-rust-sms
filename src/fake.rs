//! A recorder that stands in for every gateway, so a test sees what an application sent.
//!
//! The recorder belongs to one application's container, so two tests that run at the same time
//! never see each other's sends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// What one send carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// The gateway the send named, or `None` for the default one.
    pub gateway: Option<String>,
    /// The number, in E.164 form.
    pub to: String,
    /// The message's text, empty for a template.
    pub text: String,
    /// The template's name, when the send used one.
    pub template: Option<String>,
}

/// The sends and codes one fake recorded.
#[derive(Debug, Default)]
pub struct Recording {
    active: AtomicBool,
    sent: Mutex<Vec<Sent>>,
    codes: Mutex<Vec<String>>,
}

impl Recording {
    pub(crate) fn record(&self, sent: Sent) {
        self.sent
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .push(sent);
    }

    fn record_code(&self, code: &str) {
        self.codes
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .push(code.to_owned());
    }
}

/// The recorder the package registers in the application's container.
#[derive(Debug, Default)]
pub struct Fakes {
    current: Mutex<Option<Arc<Recording>>>,
}

impl Fakes {
    /// A container service with no active recording.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn install(&self) -> Arc<Recording> {
        let recording = Arc::new(Recording::default());
        recording.active.store(true, Ordering::SeqCst);
        *self.current.lock().unwrap_or_else(|lock| lock.into_inner()) =
            Some(Arc::clone(&recording));

        recording
    }
}

/// The recording of the current application, when a fake is active.
pub(crate) async fn active() -> Option<Arc<Recording>> {
    let fakes = laravel::resolve::<Fakes>().await.ok()?;
    let current = fakes
        .current
        .lock()
        .unwrap_or_else(|lock| lock.into_inner())
        .clone()?;

    current.active.load(Ordering::SeqCst).then_some(current)
}

/// Record a one-time code that is about to be sent, when a fake is active.
pub(crate) async fn record_code(code: &str) {
    if let Some(recording) = active().await {
        recording.record_code(code);
    }
}

/// Record every send instead of reaching a provider.
///
/// The recording lasts until the value is dropped, so a test holds it while it sends and asserts
/// afterwards. A send through a fake skips the provider's own limits, because no provider is
/// reached.
///
/// ```
/// use laravel_sms::{fake, sms};
///
/// # async fn example() {
/// let fake = fake().await;
/// sms::to("09121234567").text("hi").send().await.unwrap();
/// fake.assert_sent(|sent| sent.text == "hi");
/// # }
/// ```
#[must_use = "a fake records only while it's held"]
pub struct SmsFake {
    recording: Arc<Recording>,
}

impl SmsFake {
    /// Every send the application recorded.
    #[must_use]
    pub fn sent(&self) -> Vec<Sent> {
        self.recording
            .sent
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .clone()
    }

    /// Assert that one recorded send matches.
    ///
    /// # Panics
    ///
    /// Panics when no send matches, naming what was recorded.
    pub fn assert_sent(&self, matches: impl Fn(&Sent) -> bool) -> &Self {
        let sent = self.sent();
        assert!(
            sent.iter().any(matches),
            "no send matched, and the application sent {sent:?}"
        );

        self
    }

    /// Assert that nothing was sent.
    ///
    /// # Panics
    ///
    /// Panics when a send was recorded.
    pub fn assert_nothing_sent(&self) -> &Self {
        let sent = self.sent();
        assert!(sent.is_empty(), "the application sent {sent:?}");

        self
    }

    /// Assert how many sends were recorded.
    ///
    /// # Panics
    ///
    /// Panics when the count differs, naming what was recorded.
    pub fn assert_sent_count(&self, expected: usize) -> &Self {
        let sent = self.sent();
        assert_eq!(sent.len(), expected, "the application sent {sent:?}");

        self
    }

    /// Every one-time code the application sent, in order.
    #[must_use]
    pub fn sent_otps(&self) -> Vec<String> {
        self.recording
            .codes
            .lock()
            .unwrap_or_else(|lock| lock.into_inner())
            .clone()
    }

    /// The last one-time code an application sent, which a test uses to finish a sign-in.
    ///
    /// # Panics
    ///
    /// Panics when no code was sent.
    pub fn last_otp(&self) -> String {
        self.sent_otps()
            .pop()
            .expect("the application sent no one-time code")
    }
}

impl Drop for SmsFake {
    fn drop(&mut self) {
        self.recording.active.store(false, Ordering::SeqCst);
    }
}

/// Start recording sends in the current application.
///
/// # Panics
///
/// Panics outside an application that registered the package's provider.
pub async fn fake() -> SmsFake {
    let fakes = laravel::resolve::<Fakes>()
        .await
        .expect("the application didn't register `SmsServiceProvider`");
    let recording = fakes.install();

    SmsFake { recording }
}

#[cfg(test)]
mod tests {
    use laravel::Application;

    use super::fake;
    use crate::provider::testing::with_env;
    use crate::{SmsServiceProvider, otp, sms};

    #[tokio::test]
    async fn a_fake_records_a_message_and_a_code_without_a_provider_key() {
        with_env(
            vec![("CACHE_STORE", "memory"), ("BCRYPT_ROUNDS", "4")],
            || async {
                let fake = fake().await;

                sms::to("09121234567")
                    .gateway("kavenegar")
                    .text("سلام")
                    .send()
                    .await
                    .unwrap();
                let (_, code) = otp::send("09121234567")
                    .text("{code}")
                    .await_send_with_code()
                    .await
                    .unwrap();

                fake.assert_sent_count(2)
                    .assert_sent(|sent| {
                        sent.text == "سلام" && sent.gateway.as_deref() == Some("kavenegar")
                    })
                    .assert_sent(|sent| sent.text == code);
                assert_eq!(fake.sent_otps(), [code]);
            },
        )
        .await;
    }

    #[tokio::test]
    async fn a_background_send_records_through_the_fake_as_well() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            let fake = fake().await;

            sms::to("09121234567")
                .gateway("kavenegar")
                .text("hi")
                .send_background()
                .await
                .unwrap();

            fake.assert_sent_count(1)
                .assert_sent(|sent| sent.gateway.as_deref() == Some("kavenegar"));
        })
        .await;
    }

    #[tokio::test]
    async fn dropping_the_fake_stops_the_recording() {
        with_env(Vec::<(&str, &str)>::new(), || async {
            {
                let fake = fake().await;
                sms::to("09121234567").text("one").send().await.unwrap();
                fake.assert_sent_count(1);
            }

            let fake = fake().await;
            fake.assert_nothing_sent();
            sms::to("09121234567").text("two").send().await.unwrap();
            fake.assert_sent_count(1);
        })
        .await;
    }

    #[tokio::test]
    async fn two_applications_record_their_own_sends() {
        let application = || {
            Application::configure()
                .with_envs([("SMS_GATEWAY", "log")])
                .with_providers(|providers| {
                    providers.add(SmsServiceProvider);
                })
                .create()
        };
        let first = application();
        let second = application();

        let (first_sent, second_sent) = tokio::join!(
            first.scope(async || {
                let fake = fake().await;
                sms::to("09121234567").text("one").send().await.unwrap();
                fake.sent()
            }),
            second.scope(async || {
                let fake = fake().await;
                sms::to("09351234567").text("two").send().await.unwrap();
                fake.sent()
            })
        );

        assert_eq!(first_sent.len(), 1);
        assert_eq!(second_sent.len(), 1);
        assert_eq!(first_sent[0].text, "one");
        assert_eq!(second_sent[0].text, "two");
    }
}
