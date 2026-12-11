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
