# laravel-rust-sms

**English** · [فارسی](https://github.com/hadikhanian/laravel-rust-sms/blob/main/README.fa.md)

[![CI](https://github.com/hadikhanian/laravel-rust-sms/actions/workflows/ci.yml/badge.svg)](https://github.com/hadikhanian/laravel-rust-sms/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/laravel-rust-sms.svg)](https://crates.io/crates/laravel-rust-sms)
[![docs.rs](https://docs.rs/laravel-rust-sms/badge.svg)](https://docs.rs/laravel-rust-sms)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![MSRV](https://img.shields.io/badge/MSRV-1.99-blue.svg)](https://github.com/hadikhanian/laravel-rust-sms/blob/main/Cargo.toml)

Send SMS, voice codes, and one-time passwords (OTP) through Iran's SMS panels from applications written with [Laravel for Rust](https://laravel.com/rust).

Every SMS panel speaks its own language: the shape of a number, the cap on one request, its template or pattern system, its error codes. This package puts them behind one small API: a single message, bulk SMS, peer-to-peer SMS, templates, voice codes, mobile verification with a one-time code, and the remaining credit.

## Gateways

Each driver is built from its provider's own technical documentation, as published up to **December 2026**.

- **[sms.ir](https://sms.ir/rest-api/)** — one message, bulk (100 numbers per request), peer-to-peer, templates with named parameters, credit, and delivery state.
- **[Kavenegar](https://kavenegar.com/rest.html)** — one message, bulk (200 numbers per request), peer-to-peer, templates with `token` through `token20`, and credit.
- **[Melipayamak](https://www.melipayamak.com/api/)** — one message and templates with positional parameters, through the console REST API.
- **[Payam Resan](https://docs.payam-resan.com/)** — one message, bulk (99 numbers per request), peer-to-peer, code messages, voice codes, and credit, through version 4 of its API.
- **[RayganSMS](https://raygansms.com/webservice/)** — one message and bulk.
- **[NikSMS](https://niksms.com/fa/api-sms)** — one message.
- **[WebOne](https://api.payamakapi.ir/swagger/index.html)** — one message, bulk (100), peer-to-peer (500), single-parameter patterns, secure code messages, and credit.
- **[Faraz SMS](https://docs.farazsms.com)** — one message, bulk, peer-to-peer, patterns with named attributes, credit, and delivery state.
- **[Bale Safir](https://docs.bale.ai/safir)** — messages inside the Bale messenger, secure code messages, and templates. This isn't SMS: the recipient needs a Bale account.

A capability a provider doesn't offer, or one its documentation doesn't describe, answers with `Error::Unsupported`: before any request, and before any credit is spent.

The default gateway is `log`, which writes each message to the log and sends nothing, so an application and its tests work before any key exists.

## Install

```sh
cargo add laravel-rust-sms
```

Register the package's provider, which puts the settings in the application's configuration:

```rust
use laravel::Application;
use laravel_sms::SmsServiceProvider;

let app = Application::configure()
    .with_providers(|providers| {
        providers.add(SmsServiceProvider);
    })
    .create();
```

Set one gateway's credentials, and the default gateway:

```dotenv
SMS_GATEWAY=smsir
SMS_SMSIR_KEY=your-api-key
SMS_SMSIR_LINE=30004505000017
```

## Send

```rust
use laravel_sms::sms;

// One number. Every way of writing a number reads the same.
sms::to("۰۹۱۲۱۲۳۴۵۶۷").text("سلام").send().await?;

// Another gateway, and another line.
sms::to("+989121234567").gateway("kavenegar").from("10004346").text("سلام").send().await?;

// One text to many numbers, split to the gateway's own limit.
sms::bulk(["09121234567", "09351234567"]).text("Closed tomorrow").send().await?;

// A different text for each number.
sms::each([("09121234567", "Code 1234"), ("09351234567", "Code 5678")]).send().await?;

// A provider template, filled by name.
sms::template("12345").to("09121234567").value("code", "482913").send().await?;

// A code read out in a voice call.
sms::voice_otp("09121234567", "482913").send().await?;

// The remaining credit, and what became of a message.
let balance = sms::balance().await?;
let status = sms::status("ref-id").await?;
```

**Send in the background:** `send_background()` checks the message at once and sends it from a background task after the current database transaction commits. The response doesn't wait, and a transaction that rolls back sends nothing. This path doesn't retry and doesn't survive a restart: a message that must arrive belongs in a queued job.

```rust
sms::to("09121234567").text("Your code: 482913").send_background().await?;
```

## One-time codes

Generate, hash, send, and verify, in one place:

```rust
use laravel_sms::otp;

let ticket = otp::send("09121234567")
    .purpose("login")
    .ip(client_ip)
    .bind(user_id)
    .text("Your code: {code}")
    .await?;

otp::verify("09121234567", "login", "482913").await?;
```

- The code is never stored. Its bcrypt hash is, the same hashing a password gets.
- Tries are counted before the hash check, so a wrong code can't burn CPU.
- A code is spent once: two requests with the right code at the same time, one wins.
- A new code voids the previous one for the same number and purpose.
- A code only verifies the purpose and the user or session it was sent for.
- The wait between codes and the hourly cap per number and address are what stops an SMS-bombing bill.
- The code never enters a log.

The defaults are six digits, two minutes, and five tries. The code goes out in `SMS_OTP_TEMPLATE` with the `SMS_OTP_PLACEHOLDER` placeholder, or in a text that carries `{code}`. Codes live in the application's cache: one instance can use the memory store, and more than one needs Redis.

## Notifications

A notification can travel on either of this package's channels: `SmsGateway` for SMS, and `BaleGateway` for the Bale messenger.

```rust
use laravel::notification::{Notification, Receives, ToChannel};
use laravel_sms::{ChannelMessage, Recipient, SmsGateway};

struct Welcome;

impl Notification<User> for Welcome {
    type Channels = SmsGateway;
}

impl ToChannel<SmsGateway, User> for Welcome {
    fn message(&self, _: &User) -> laravel::Result<impl Into<ChannelMessage>> {
        Ok(ChannelMessage::text("Welcome"))
    }
}

impl Receives<SmsGateway> for User {
    fn route(&self) -> Option<Recipient> {
        Recipient::parse(&self.phone).ok()
    }
}
```

## Testing

`fake()` stands in for every gateway and records what the application sent, with no key and no real request:

```rust
use laravel_sms::{fake, otp, sms};

let fake = fake().await;
sms::to("09121234567").text("Hello").send().await?;
otp::send("09121234567").text("{code}").await?;

fake.assert_sent(|sent| sent.text == "Hello");
let code = fake.last_otp();
```

The recording belongs to one application, and it stops when the fake is dropped.

## Message length

| Alphabet | One part | Each part after |
|---|---|---|
| GSM 7-bit (Latin) | 160 units | 153 units |
| UCS-2 (any Persian letter) | 70 units | 67 units |

One Persian letter moves the whole message to UCS-2. A message over a gateway's limit fails with `Error::TooLong` before it is sent, not after the credit is spent.

## Numbers

Every way of writing a number reads the same: `09121234567`, `+989121234567`, `0098…`, `98912…`, `9121234567`, with spaces, dashes, and parentheses, in Persian or Arabic-Indic digits, and with the direction marks a copy from a chat leaves behind. Each gateway receives its own form. A number outside Iran is refused before the request, and a number in an error or a log is masked, such as `+989***4567`.

## Configuration

| Variable | Default | Meaning |
|---|---|---|
| `SMS_GATEWAY` | `log` | The gateway a send uses when it names none |
| `SMS_TIMEOUT` | `10` | Seconds one request may take |
| `SMS_SMSIR_KEY`, `SMS_SMSIR_LINE` | — | sms.ir |
| `SMS_KAVENEGAR_KEY`, `SMS_KAVENEGAR_SENDER` | — | Kavenegar |
| `SMS_MELIPAYAMAK_KEY`, `SMS_MELIPAYAMAK_SENDER` | — | Melipayamak |
| `SMS_PAYAMRESAN_KEY`, `SMS_PAYAMRESAN_SENDER` | — | Payam Resan |
| `SMS_RAYGAN_USER`, `SMS_RAYGAN_PASS`, `SMS_RAYGAN_SENDER` | — | RayganSMS |
| `SMS_NIKSMS_USER`, `SMS_NIKSMS_PASS`, `SMS_NIKSMS_SENDER` | — | NikSMS |
| `SMS_WEBONE_KEY`, `SMS_WEBONE_SENDER` | — | WebOne |
| `SMS_FARAZSMS_KEY`, `SMS_FARAZSMS_LINE` | — | Faraz SMS |
| `BALE_KEY`, `BALE_BOT_ID` | — | Bale |
| `SMS_OTP_GATEWAY` | the default gateway | The gateway one-time codes go through |
| `SMS_OTP_TEMPLATE` | — | The template codes use |
| `SMS_OTP_PLACEHOLDER` | `code` | The placeholder that carries the code |
| `SMS_OTP_DIGITS` | `6` | Code length, 5 to 8 |
| `SMS_OTP_TTL` | `120` | Seconds a code lives |
| `SMS_OTP_ATTEMPTS` | `5` | Wrong codes a code accepts |
| `SMS_OTP_COOLDOWN` | `60` | Seconds a number waits between codes |
| `SMS_OTP_HOURLY_CAP` | `5` | Codes one number may ask for in an hour |
| `SMS_OTP_ADDRESS_HOURLY_CAP` | `20` | Codes one address may ask for in an hour |
| `SMS_OTP_STORE` | `cache` | Where codes are kept; `cache` in this release |

A missing credential leaves its gateway unusable; it never stops the application from booting. `Settings::check()` refuses a value the package can't work with when the application starts. The whole section can also be replaced in code:

```rust
laravel::Application::configure().with_config(|config, env| {
    let mut sms = laravel_sms::Settings::from_env(env);
    sms.otp_gateway = Some("kavenegar".into());
    config.set(sms);
});
```

## Errors and retries

`Error` says what went wrong, with the provider's own code and message. `is_permanent()` answers whether sending the same message again can help: an invalid number, an unsupported capability, an empty account, and a wrong key are permanent; a timeout, a rate limit, and a provider's outage are not. The provider's HTTP error stays in the error's chain, so a queued job reads it the way the framework reads its own.

## Compatibility

Built for `laravel-rust` 0.5, with Rust 1.99 and edition 2024. The framework's own text message channel is closed to new providers, so this package is a gateway layer of its own.

## License

MIT OR Apache-2.0.
