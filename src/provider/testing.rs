//! A test application for the drivers and the facade.

use laravel::Application;

use super::SmsServiceProvider;

/// Run a test inside an application, which the HTTP client's fake and the configuration need.
pub(crate) async fn with_app(callback: impl AsyncFnOnce() -> ()) {
    with_env(Vec::<(String, String)>::new(), callback).await;
}

/// Run a test inside an application whose environment holds these variables.
pub(crate) async fn with_env(
    vars: Vec<(impl Into<String>, impl Into<String>)>,
    callback: impl AsyncFnOnce() -> (),
) {
    let app = Application::configure()
        .with_envs(vars)
        .with_providers(|providers| {
            providers.add(SmsServiceProvider);
        })
        .create();

    app.scope(callback).await;
}
