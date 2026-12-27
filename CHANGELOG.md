# Changelog

## 0.2.0 — 2026-12-27

- The package builds against `laravel-rust` 0.7, including the HTTP client's HTTP/2 support.
- A notification channel's permanent delivery failure returns `laravel::queue::Refused`, so a
  queued delivery fails at once instead of spending its retries on a refusal that won't change.
- `Recipient` parses through `FromStr`, so `"09121234567".parse::<Recipient>()` reads a number
  the same way `Recipient::parse` does.

## 0.1.2 — 2026-12-24

- The READMEs are rewritten. Each lists the gateways with its provider's name and a link to its
  technical documentation, states that the drivers follow the documentation as published up to
  December 2026, and carries the keywords a reader searches for.
- The Persian README carries the full configuration table and a testing section, where it
  pointed to the English one before.

## 0.1.1 — 2026-12-23

- The README opens with the language switch and the CI, crates.io, docs, license, and MSRV
  badges, the way the other packages in this family do.
- The crate declares the repository as its homepage, so crates.io links to it.

## 0.1.0 — 2026-12-23

- One API over eight Iranian gateways and Bale: sms.ir, Kavenegar, Melipayamak, Payam Resan,
  RayganSMS, NikSMS, WebOne, and Bale's Safir.
- One message, one text to many, a text for each recipient, provider templates, voice codes, a
  gateway's secure code message, credit, and delivery state, each driver answering unsupported
  where its provider has no such capability.
- Numbers normalized from every spelling people type, in Persian and Arabic-Indic digits, and
  masked wherever they reach a log or an error.
- Message length measured in GSM 7-bit and UCS-2, and refused before a provider bills for it.
- One-time codes hashed with bcrypt, counted before the hash check, spent once, bound to a user
  or session, and limited per number and address.
- `send` and `send_background`, the second waiting for the transaction to commit.
- Notification channels `laravel_sms::sms` and `laravel_sms::bale`.
- A per-application `fake` recorder with `assert_sent`, `assert_nothing_sent`, and `last_otp`.
