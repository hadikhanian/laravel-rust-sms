# laravel-rust-sms

[English](https://github.com/hadikhanian/laravel-rust-sms/blob/main/README.md) · **فارسی**

[![CI](https://github.com/hadikhanian/laravel-rust-sms/actions/workflows/ci.yml/badge.svg)](https://github.com/hadikhanian/laravel-rust-sms/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/laravel-rust-sms.svg)](https://crates.io/crates/laravel-rust-sms)
[![docs.rs](https://docs.rs/laravel-rust-sms/badge.svg)](https://docs.rs/laravel-rust-sms)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#مجوز)
[![MSRV](https://img.shields.io/badge/MSRV-1.99-blue.svg)](https://github.com/hadikhanian/laravel-rust-sms/blob/main/Cargo.toml)

ارسال پیامک، کد صوتی و رمز یک‌بارمصرف (OTP) از پنل‌های پیامکی ایرانی، برای اپلیکیشن‌هایی که با Laravel for Rust نوشته می‌شوند.

اگر وب‌سرویس یک پنل پیامکی را در پروژه‌ات وصل کرده باشی، می‌دانی هر کدام زبان خودشان را دارند: شکل شماره، سقف هر درخواست، قالب یا پترن، کد خطا. این بسته همه را پشت یک API کوچک می‌آورد: پیامک تکی، ارسال انبوه، ارسال نظیر‌به‌نظیر، قالب، کد صوتی، تایید شماره موبایل با رمز یک‌بارمصرف و مانده اعتبار.

## درگاه‌ها

هر درایور بر پایه مستندات فنی خود آن سرویس‌دهنده نوشته شده است. آخرین بازبینی مستندات: **دی ۱۴۰۵ (دسامبر ۲۰۲۶)**.

- **[پیامک ایران (sms.ir)](https://sms.ir/rest-api/)** — پیامک تکی، انبوه (۱۰۰ شماره در هر درخواست)، نظیر‌به‌نظیر، قالب با پارامترهای نام‌دار، مانده اعتبار و وضعیت تحویل.
- **[کاوه‌نگار (Kavenegar)](https://kavenegar.com/rest.html)** — تکی، انبوه (۲۰۰ شماره در هر درخواست)، نظیر‌به‌نظیر، قالب با `token` تا `token20`، مانده اعتبار.
- **[ملی پیامک (Melipayamak)](https://www.melipayamak.com/api/)** — تکی و قالب با پارامترهای ترتیبی، از راه REST کنسول.
- **[پیام‌رسان (Payam Resan)](https://docs.payam-resan.com/)** — تکی، انبوه (۹۹ شماره در هر درخواست)، نظیر‌به‌نظیر، پیام کد، کد صوتی و مانده اعتبار، از نسخه ۴.
- **[رایگان اس‌ام‌اس (RayganSMS)](https://raygansms.com/webservice/)** — تکی و انبوه.
- **[نیک اس‌ام‌اس (NikSMS)](https://niksms.com/fa/api-sms)** — تکی.
- **[وب‌وان (WebOne)](https://api.payamakapi.ir/swagger/index.html)** — تکی، انبوه (۱۰۰)، نظیر‌به‌نظیر (۵۰۰)، پترن تک‌پارامتری، پیام امن کد و مانده اعتبار.
- **[فراز اس‌ام‌اس (Faraz SMS)](https://docs.farazsms.com)** — تکی، انبوه، نظیر‌به‌نظیر، پترن با پارامترهای نام‌دار، مانده اعتبار و وضعیت تحویل.
- **[بله، پیام‌رسان صفیر (Bale Safir)](https://docs.bale.ai/safir)** — پیام در پیام‌رسان بله، پیام امن کد و قالب. پیامک نیست؛ گیرنده باید حساب بله داشته باشد.

قابلیتی که یک سرویس‌دهنده ندارد یا قراردادش در مستنداتش نیامده، با خطای `Error::Unsupported` برمی‌گردد؛ پیش از هر درخواست و پیش از هر هزینه‌ای.

درگاه پیش‌فرض `log` است: پیام را در لاگ می‌نویسد و چیزی نمی‌فرستد، تا اپلیکیشن و تست‌هایش پیش از وجود کلید هم کار کنند.

## نصب

```sh
cargo add laravel-rust-sms
```

پرووایدر بسته را ثبت کن تا تنظیمات در کانفیگ اپلیکیشن بنشیند:

```rust
use laravel::Application;
use laravel_sms::SmsServiceProvider;

let app = Application::configure()
    .with_providers(|providers| {
        providers.add(SmsServiceProvider);
    })
    .create();
```

کلید یک درگاه و درگاه پیش‌فرض را در محیط بگذار:

```dotenv
SMS_GATEWAY=smsir
SMS_SMSIR_KEY=your-api-key
SMS_SMSIR_LINE=30004505000017
```

## ارسال

```rust
use laravel_sms::sms;

// یک شماره. همه شکل‌های نوشتن یک شماره یکسان خوانده می‌شوند.
sms::to("۰۹۱۲۱۲۳۴۵۶۷").text("سلام").send().await?;

// درگاه و خط دیگری.
sms::to("+989121234567").gateway("kavenegar").from("10004346").text("سلام").send().await?;

// یک متن برای چند شماره؛ خودش به سقف درگاه تقسیم می‌شود.
sms::bulk(["09121234567", "09351234567"]).text("فردا تعطیل است").send().await?;

// متن جدا برای هر شماره.
sms::each([("09121234567", "کد شما ۱۲۳۴"), ("09351234567", "کد شما ۵۶۷۸")]).send().await?;

// قالب، با پارامترهای نام‌دار.
sms::template("12345").to("09121234567").value("code", "482913").send().await?;

// کدی که با تماس صوتی خوانده می‌شود.
sms::voice_otp("09121234567", "482913").send().await?;

// مانده اعتبار و وضعیت تحویل یک پیام.
let balance = sms::balance().await?;
let status = sms::status("ref-id").await?;
```

**ارسال در پس‌زمینه:** `send_background()` پیام را همان لحظه بررسی می‌کند و پس از commit تراکنش در پس‌زمینه می‌فرستد. پاسخ کاربر معطل نمی‌ماند و اگر تراکنش برگشت بخورد، چیزی فرستاده نمی‌شود. این مسیر تلاش مجدد ندارد و با ری‌استارت گم می‌شود؛ پیامکی که حتماً باید برسد جای‌اش در جاب صف‌شده است.

```rust
sms::to("09121234567").text("کد ورود شما: 482913").send_background().await?;
```

## رمز یک‌بارمصرف

کد، هش و ارسال، همه یک‌جا:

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

- کد ذخیره نمی‌شود؛ فقط هش bcrypt آن ذخیره می‌شود، همان هشی که رمز عبور می‌گیرد.
- تلاش‌ها پیش از بررسی هش شمرده می‌شوند تا کد اشتباه پردازنده نسوزاند.
- هر کد یک‌بار مصرف می‌شود؛ دو درخواست هم‌زمان با کد درست، فقط یکی برنده است.
- کد جدید، کد قبلی همان شماره و همان purpose را باطل می‌کند.
- کد فقط برای همان purpose و همان کاربر یا نشستی است که برایش فرستاده شد.
- فاصله ارسال مجدد و سقف ساعتی هر شماره و هر IP، جلوی هزینه‌سازی ناخواسته را می‌گیرد.
- کد هیچ‌وقت در لاگ نمی‌آید.

پیش‌فرض: ۶ رقم، ۲ دقیقه عمر، ۵ تلاش. کد در قالب `SMS_OTP_TEMPLATE` با جای‌نگهدار `SMS_OTP_PLACEHOLDER` می‌رود، یا در متنی که `{code}` دارد. کد در کش اپلیکیشن می‌ماند: یک نمونه با کش حافظه‌ای، چند نمونه با Redis.

## طول پیام

| الفبا | یک بخش | هر بخش بعد |
|---|---|---|
| GSM 7-bit (لاتین) | ۱۶۰ واحد | ۱۵۳ واحد |
| UCS-2 (هر حرف فارسی) | ۷۰ واحد | ۶۷ واحد |

یک حرف فارسی کل پیام را به UCS-2 می‌برد. پیام بلندتر از سقف درگاه پیش از ارسال با `Error::TooLong` رد می‌شود، نه بعد از کسر اعتبار.

## شماره‌ها

همه شکل‌ها یکسان خوانده می‌شوند: `09121234567`، `+989121234567`، `0098…`، `98912…`، `9121234567`، با فاصله، خط تیره و پرانتز، با ارقام فارسی یا عربی، و با علامت‌های جهت‌نما که از پیام‌رسان کپی می‌شوند. هر درگاه فرمت خودش را می‌گیرد. شماره غیرایرانی پیش از درخواست رد می‌شود و شماره در خطا و لاگ ماسک می‌شود، مثل `+989***4567`.

## کانفیگ

| متغیر | پیش‌فرض | معنا |
|---|---|---|
| `SMS_GATEWAY` | `log` | درگاه پیش‌فرض |
| `SMS_TIMEOUT` | ۱۰ | مهلت هر درخواست، ثانیه |
| `SMS_SMSIR_KEY`، `SMS_SMSIR_LINE` | — | پیامک ایران |
| `SMS_KAVENEGAR_KEY`، `SMS_KAVENEGAR_SENDER` | — | کاوه‌نگار |
| `SMS_MELIPAYAMAK_KEY`، `SMS_MELIPAYAMAK_SENDER` | — | ملی پیامک |
| `SMS_PAYAMRESAN_KEY`، `SMS_PAYAMRESAN_SENDER` | — | پیام‌رسان |
| `SMS_RAYGAN_USER`، `SMS_RAYGAN_PASS`، `SMS_RAYGAN_SENDER` | — | رایگان اس‌ام‌اس |
| `SMS_NIKSMS_USER`، `SMS_NIKSMS_PASS`، `SMS_NIKSMS_SENDER` | — | نیک اس‌ام‌اس |
| `SMS_WEBONE_KEY`، `SMS_WEBONE_SENDER` | — | وب‌وان |
| `SMS_FARAZSMS_KEY`، `SMS_FARAZSMS_LINE` | — | فراز اس‌ام‌اس |
| `BALE_KEY`، `BALE_BOT_ID` | — | بله |
| `SMS_OTP_GATEWAY` | درگاه پیش‌فرض | درگاه رمز یک‌بارمصرف |
| `SMS_OTP_TEMPLATE` | — | قالب رمز |
| `SMS_OTP_PLACEHOLDER` | `code` | جای‌نگهدار رمز در قالب |
| `SMS_OTP_DIGITS` | ۶ | طول رمز، ۵ تا ۸ |
| `SMS_OTP_TTL` | ۱۲۰ | عمر رمز، ثانیه |
| `SMS_OTP_ATTEMPTS` | ۵ | تعداد تلاش |
| `SMS_OTP_COOLDOWN` | ۶۰ | فاصله ارسال مجدد، ثانیه |
| `SMS_OTP_HOURLY_CAP` | ۵ | سقف ساعتی هر شماره |
| `SMS_OTP_ADDRESS_HOURLY_CAP` | ۲۰ | سقف ساعتی هر IP |
| `SMS_OTP_STORE` | `cache` | جای نگهداری رمز؛ در این نسخه فقط `cache` |

نبود کلید فقط همان درگاه را از کار می‌اندازد، نه بوت اپلیکیشن را. `Settings::check()` مقدار نامعتبر را هنگام راه‌اندازی اعلام می‌کند. کل بخش کانفیگ را می‌شود در کد هم بازنویسی کرد:

```rust
laravel::Application::configure().with_config(|config, env| {
    let mut sms = laravel_sms::Settings::from_env(env);
    sms.otp_gateway = Some("kavenegar".into());
    config.set(sms);
});
```

## اعلان‌ها

اعلان‌ها می‌توانند از دو کانال این بسته بروند: `SmsGateway` برای پیامک و `BaleGateway` برای پیام‌رسان بله.

```rust
use laravel::notification::{Notification, Receives, ToChannel};
use laravel_sms::{ChannelMessage, Recipient, SmsGateway};

struct Welcome;

impl Notification<User> for Welcome {
    type Channels = SmsGateway;
}

impl ToChannel<SmsGateway, User> for Welcome {
    fn message(&self, _: &User) -> laravel::Result<impl Into<ChannelMessage>> {
        Ok(ChannelMessage::text("خوش آمدید"))
    }
}

impl Receives<SmsGateway> for User {
    fn route(&self) -> Option<Recipient> {
        Recipient::parse(&self.phone).ok()
    }
}
```

## تست

`fake()` به‌جای همه درگاه‌ها می‌نشیند و آنچه اپلیکیشن فرستاده را ضبط می‌کند؛ بدون کلید و بدون درخواست واقعی:

```rust
use laravel_sms::{fake, otp, sms};

let fake = fake().await;
sms::to("09121234567").text("سلام").send().await?;
otp::send("09121234567").text("{code}").await?;

fake.assert_sent(|sent| sent.text == "سلام");
let code = fake.last_otp();
```

ضبط برای هر اپلیکیشن جدا است و با Drop خاموش می‌شود.

## خطا و تلاش مجدد

`Error` می‌گوید چه شد، با کد و پیام خود سرویس‌دهنده. `is_permanent()` می‌گوید ارسال دوباره فایده دارد یا نه: شماره نامعتبر، قابلیت پشتیبانی‌نشده، حساب خالی و کلید اشتباه قطعی‌اند؛ timeout، محدودیت نرخ و قطعی سرویس‌دهنده نه. خطای HTTP در زنجیره خطا می‌ماند تا جاب صف‌شده همان‌طور قضاوت کند که خود چارچوب قضاوت می‌کند.

## سازگاری

ساخته‌شده برای `laravel-rust` 0.5، با Rust 1.99 و edition 2024.

## مجوز

MIT OR Apache-2.0.
