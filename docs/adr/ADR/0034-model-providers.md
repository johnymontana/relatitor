---
type: ADR
id: ADR-0034
number: 34
title: "Anthropic or OpenAI, with the user's own key in the system keychain"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/ask]]"
---
# ADR-0034: Anthropic or OpenAI, with the user's own key in the system keychain

## Context

AI features need a model. The owner wants users to bring their own account.

## Decision

The user chooses Anthropic or OpenAI, enters their API key and picks a model. The key is held in the system keychain and is never written to a settings file or a log. Requests go from the app straight to the provider over HTTPS.

## Consequences

- Without a key every feature that does not need a model still works.
- The web build needs a different place for the key, which is designed with that build.
- 2026-12-11, built in the core (#7, PR #106). Keys go only through the `Secrets` trait in `relatitor_core::settings`. `KeychainSecrets` uses the `keyring` crate with service `Relatitor` and account `api-key/<provider>`; `MemorySecrets` is for tests. `SecretValue` has no `Serialize` or `Display` and its `Debug` prints `[redacted]`. No settings type has a key field, and tests check that a key never reaches a settings file. The app settings keep only the provider and the model name. `KeychainSecrets` has not been run against a real keychain on any platform.
- 2026-12-12, ADR-0052 (proposed) would extend this rule to Neo4j and Aura passwords: kept only in the system keychain through `Secrets`, under a new `SecretKey` variant keyed by the connection's id. ADR-0053 (proposed) says how such a password reaches the `relate` CLI. Until they are accepted, this ADR covers model keys only.
