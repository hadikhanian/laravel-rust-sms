# 0001 — A gateway layer of its own, not a driver inside the framework's channel

## Status

Accepted.

## Context

`laravel-rust` 0.5 sends text messages through `laravel::sms`, whose `SenderConfig` is
`#[non_exhaustive]` with two variants, Telnyx and Log, and whose `deliver` treats anything else as
unreachable. A package cannot add a provider to it. The framework does offer a package channel:
`laravel::notification::Channel` with `#[notification::channel]`, a queued delivery job, three
tries, and no retry after a refusal.

## Decision

This package owns a small gateway layer: a `Driver` trait per provider, a `pending` facade, a
settings section, and its own errors. It reaches notifications through two package channels,
`laravel_sms::sms` and `laravel_sms::bale`.

The driver returns the provider's outcome and nothing else. It never spawns, never retries, and
never queues: the framework's delivery job awaits the channel's `send` and decides the job's
state from the error, so a retry inside the driver would make the attempt count lie.

## Consequences

- The framework's own text message channel stays unused; an application sends through this
  package, or through the channels it registers.
- Provider limits live in one place: `Driver::max_units(encoding)`, `Capability`, and the
  provider's own documented caps.
- A provider's HTTP error stays in the error chain, so the framework reads a `4xx` refusal the
  way it reads its own drivers' refusals.
- A gateway this crate doesn't ship needs a fork, until the registry lands.
