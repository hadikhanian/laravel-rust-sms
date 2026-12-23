# laravel-rust-sms

**English** · [فارسی](https://github.com/hadikhanian/laravel-rust-sms/blob/main/README.fa.md)

[![CI](https://github.com/hadikhanian/laravel-rust-sms/actions/workflows/ci.yml/badge.svg)](https://github.com/hadikhanian/laravel-rust-sms/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/laravel-rust-sms.svg)](https://crates.io/crates/laravel-rust-sms)
[![docs.rs](https://docs.rs/laravel-rust-sms/badge.svg)](https://docs.rs/laravel-rust-sms)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![MSRV](https://img.shields.io/badge/MSRV-1.99-blue.svg)](https://github.com/hadikhanian/laravel-rust-sms/blob/main/Cargo.toml)

Text messages, voice codes, and one-time passwords for Laravel for Rust applications: one small API over the Iranian gateways, with the message length, the number formats, and the one-time code rules handled in one place.

```rust
use laravel_sms::sms;

sms::to("۰۹۱۲ ۱۲۳ ۴۵۶۷").text("سفارش شما ارسال شد").send().await?;
```

## Install

```sh
cargo add laravel-rust-sms
```

Register the package's provider, which puts the settings in the application's configuration:

```rust
use laravel::Application;
use laravel_sms::SmsServiceProvider;

fn main() {
    let app = Application::configure()
        .with_providers(|providers| {
            providers.add(SmsServiceProvider);
        })
        .create();

    drop(app);
}
```

Set one gateway's credentials, and the default gateway:

```dotenv
SMS_GATEWAY=smsir
SMS_SMSIR_KEY=your-api-key
SMS_SMSIR_LINE=30004505000017
```

The default gateway is `log`, which writes each message to the log and sends nothing, so an application builds and its tests pass before any key exists.

## Send

```rust
use laravel_sms::sms;

// One number. Any spelling of an Iranian number is read the same way.
sms::to("09121234567").text("سلام").send().await?;

// Another gateway, and another line.
sms::to("+989121234567")
    .gateway("kavenegar")
    .from("10004346")
    .text("سلام")
    .send()
    .await?;

// One text to many numbers, split to the gateway's own limit.
sms::bulk(["09121234567", "09351234567"]).text("تعطیلی فردا").send().await?;

// A different text for each number.
sms::each([
    ("09121234567", "کد شما: ۱۲۳۴"),
    ("09351234567", "کد شما: ۵۶۷۸"),
]).send().await?;

// A provider template, filled by name.
sms::template("12345")
    .to("09121234567")
    .value("code", "482913")
    .send()
    .await?;

// A code read by a voice call, and a code in the gateway's secure code message.
sms::voice_otp("09121234567", "482913").send().await?;
sms::otp("09121234567", "482913").send().await?;

// The account's credit and a message's delivery state.
let balance = sms::balance().await?;
let status = sms::status("ref-id").await?;
```

`send()` waits for the provider. `send_background()` checks the message, then sends it from a background task after the current database transaction commits, so the response doesn't wait and a rolled-back registration sends nothing:

```rust
sms::to("09121234567").text("کد ورود شما: 482913").send_background().await?;
```

A background send isn't retried and doesn't survive the process. A message that must arrive belongs in a queued job, which retries.

## One-time codes

```rust
use laravel_sms::otp;

let ticket = otp::send("09121234567")
    .purpose("login")
    .ip(client_ip)
    .bind(user_id)
    .text("کد ورود شما: {code}")
    .await?;

otp::verify("09121234567", "login", "482913").await?;
```

A code is six digits by default, lives two minutes, and accepts five wrong tries. What the package guarantees:

- The code is never stored. Its bcrypt hash is, the same hashing a password gets, so a leaked table doesn't give the code back.
- The tries are counted before the hash check, so a wrong code can't burn CPU.
- A code is spent once: two requests that send the same code at the same time, one wins.
- A new code voids the previous one for the same number and purpose.
- A code only verifies the purpose and the user or session it was sent for.
- A number waits a minute between codes, and each number and address has an hourly cap, which is what stops an SMS-bombing bill.
- The code never enters a log.

`otp::send` returns a `Ticket` with the code's lifetime and the tries left, never the code. The code is sent in `SMS_OTP_TEMPLATE` with `SMS_OTP_PLACEHOLDER`, or in a text that carries `{code}`.

The code lives in the application's cache. A single-instance application can use the memory store; anything with more than one instance needs Redis, because memory stores don't share.

## Notifications

A notification sends through `SmsGateway` or `BaleGateway`:

```rust
use laravel::notification::{Notification, Receives, ToChannel};
use laravel_sms::{ChannelMessage, Recipient, SmsGateway};

struct Welcome;

impl Notification<User> for Welcome {
    type Channels = SmsGateway;
}

impl ToChannel<SmsGateway, User> for Welcome {
    fn message(&self, _: &User) -> laravel::Result<impl Into<ChannelMessage>> {
        Ok(ChannelMessage::text("به آکمه خوش آمدید"))
    }
}

impl Receives<SmsGateway> for User {
    fn route(&self) -> Option<Recipient> {
        Recipient::parse(&self.phone).ok()
    }
}
```

Both channels are registered under stable queue names, `laravel_sms::sms` and `laravel_sms::bale`, so a queued delivery that a worker retries keeps working across a rename.

## Gateways

| Capability | sms.ir | Kavenegar | Melipayamak | Payam Resan | Raygan | NikSMS | WebOne | Bale |
|---|---|---|---|---|---|---|---|---|
| One message | yes | yes | yes | yes | yes | yes | yes | yes |
| One text to many | 100 per request | 200 per request | — | 99 per request | yes | — | 100 per request | one request each |
| A text for each | yes | yes | — | yes | — | — | 500 per request | — |
| Template | yes, named | yes, `token`..`token20` | yes, positional | — | — | — | one parameter | yes, named |
| Voice code | — | yes | — | yes | — | — | — | — |
| Secure code message | — | — | — | yes | — | — | yes | yes |
| Credit | yes | yes | — | yes | — | — | yes | — |
| Delivery state | yes | — | — | — | — | — | — | — |
| Credential | `x-api-key` header | path | path | body | basic auth | body | `x-api-key` header | `api-access-key` header |
| Line chosen by | `lineNumber` | `sender` | `from` | `sender` | `PhoneNumber` | `senderNumber` | `From` | bot |

A dash is a capability the provider doesn't offer, or one whose contract this crate hasn't verified. A call to it fails with `Error::Unsupported` naming the gateway, before any request and before any credit is spent.

The two gateways whose key travels in the request path redact it: a log line or an error never carries the URL.

Bale isn't a text message gateway: the message arrives inside the Bale messenger, so the recipient needs a Bale account. It shares the number handling, the errors, and the HTTP client with the text gateways.

## Message length

The length is measured before the request, in the alphabet the provider will use.

| Alphabet | One part | Each part after |
|---|---|---|
| GSM 7-bit (Latin) | 160 units | 153 units |
| UCS-2 (any Persian or Arabic letter) | 70 units | 67 units |

One Persian letter moves the whole message to UCS-2, and a longer message pays for the header in every part, including the first. `€`, `[`, and a form feed count as two units. A message over a gateway's limit fails with `Error::TooLong` before it costs anything.

## Numbers

Every entry point accepts what people type: `09121234567`, `+989121234567`, `00989121234567`, `989121234567`, `9121234567`, with spaces, dashes, dots, or parentheses, in Persian or Arabic-Indic digits, and with the direction marks a copy from a chat leaves behind. Each gateway then receives its own form. A number outside Iran is refused by a gateway that only reaches Iran, before any request. A number in an error or a log is masked, such as `+989***4567`.

## Configuration

Every setting has an environment variable, and the whole section can be replaced in code after the providers run:

```rust
laravel::Application::configure().with_config(|config, env| {
    let mut sms = laravel_sms::Settings::from_env(env);
    sms.otp_gateway = Some("kavenegar".into());
    sms.otp_ttl_seconds = 120;
    config.set(sms);
});
```

| Variable | Default | Meaning |
|---|---|---|
| `SMS_GATEWAY` | `log` | The gateway a send uses when it names none |
| `SMS_TIMEOUT` | `10` | Seconds one request may take |
| `SMS_BULK_CONCURRENCY` | `5` | The parallelism a bulk send aims for; the drivers send one chunk after another today |
| `SMS_SMSIR_KEY`, `SMS_SMSIR_LINE` | — | sms.ir |
| `SMS_KAVENEGAR_KEY`, `SMS_KAVENEGAR_SENDER` | — | Kavenegar |
| `SMS_MELIPAYAMAK_KEY`, `SMS_MELIPAYAMAK_SENDER` | — | Melipayamak |
| `SMS_PAYAMRESAN_KEY`, `SMS_PAYAMRESAN_SENDER` | — | Payam Resan |
| `SMS_RAYGAN_USER`, `SMS_RAYGAN_PASS`, `SMS_RAYGAN_SENDER` | — | RayganSMS |
| `SMS_NIKSMS_USER`, `SMS_NIKSMS_PASS`, `SMS_NIKSMS_SENDER` | — | NikSMS |
| `SMS_WEBONE_KEY`, `SMS_WEBONE_SENDER` | — | WebOne |
| `BALE_KEY`, `BALE_BOT_ID` | — | Bale |
| `SMS_OTP_GATEWAY` | the default gateway | The gateway codes go through |
| `SMS_OTP_TEMPLATE` | — | The template codes use |
| `SMS_OTP_PLACEHOLDER` | `code` | The placeholder that carries the code |
| `SMS_OTP_DIGITS` | `6` | Code length, 5 to 8 |
| `SMS_OTP_TTL` | `120` | Seconds a code lives |
| `SMS_OTP_ATTEMPTS` | `5` | Wrong codes a code accepts |
| `SMS_OTP_COOLDOWN` | `60` | Seconds a number waits between codes |
| `SMS_OTP_HOURLY_CAP` | `5` | Codes one number may ask for in an hour |
| `SMS_OTP_ADDRESS_HOURLY_CAP` | `20` | Codes one address may ask for in an hour |
| `SMS_OTP_STORE` | `cache` | Where codes are kept; only `cache` in this release |

A credential that is absent leaves its gateway unusable; it never stops the application from booting. `Settings::check()` refuses a value the package can't work with, when the application starts.

## Errors and retries

`Error` says what went wrong, with the provider's own code and message when it gave one. `is_permanent()` answers whether sending the same message again can help: an invalid number, an unsupported capability, an empty account, and a wrong key are permanent; a timeout, a rate limit, and a provider's outage are not. A provider's HTTP error stays reachable through `source()`, so a queued delivery reads the status the way the framework does: a `4xx` other than `408`, `409`, and `429` fails at once, and everything else retries.

## Features

| Feature | What it adds |
|---|---|
| `database` | The base a database feature needs; never enable it alone |
| `database-sqlite`, `database-postgres`, `database-mysql` | One of these, which makes `send_background` wait for the transaction and a rollback drop the send |

Without a database feature, `send_background` starts the send immediately, which is right for an application with no database and wrong inside a transaction.

## Compatibility

Built for `laravel-rust` 0.5 with Rust 1.99 and edition 2024. The framework's own text message channel is closed to new providers, so this package is a gateway layer of its own, and its notification channels are the way a notification reaches an Iranian provider.

## License

MIT OR Apache-2.0.
