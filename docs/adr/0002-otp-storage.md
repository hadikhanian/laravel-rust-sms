# 0002 — One-time codes: hashed like a password, spent once, limited per number and address

## Status

Accepted.

## Context

A six-digit code is one of a million. Its security doesn't come from its length, but from how
long it lives, how many tries it allows, and where it is stored. A plain hash of a six-digit code
is reversible in milliseconds; a keyed hash is reversible the moment the key leaks.

## Decision

- The code is stored as a bcrypt hash, through `laravel::hash`, the same hashing a password gets.
  A leaked table gives an attacker a hash that costs days per row to crack, against a row that
  lives two minutes.
- Tries are counted before the hash check. Bcrypt is slow on purpose, so checking first would let
  a wrong code spend the server's CPU.
- A code is spent once, through an atomic claim: a cache `add` on a key that belongs to that
  code's own id. Two requests that carry the right code at the same time, one wins.
- The binding a caller gives (a user or a session) is hashed too, so a leaked cache holds no raw
  session id.
- A new code replaces the previous one for the same number and purpose, and the codes of two
  numbers never share an attempt counter.
- A number waits a minute between codes, and a number and an address each have an hourly cap, so a
  script can't turn the account into someone else's bill.

## Consequences

- Verification costs one bcrypt check, around 250 ms on a blocking thread. The attempt cap bounds
  it.
- The code lives in the cache. One instance can use the memory store; more than one needs Redis.
- A code that expires and a code that never existed look the same in the cache store. The
  database store, when it lands, keeps the difference.
