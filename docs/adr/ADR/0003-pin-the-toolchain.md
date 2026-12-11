---
type: ADR
id: ADR-0003
number: 3
title: "Pin Rust 1.100.1, gpui 0.3.0, wry 0.58.2 and NVL 2.1.2"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/platform]]"
DEPENDS_ON:
  - "[[ADR/0002-rust-and-gpui-one-codebase]]"
---
# ADR-0003: Pin Rust 1.100.1, gpui 0.3.0, wry 0.58.2 and NVL 2.1.2

## Context

The graph surface spike found that gpui 0.3.0 does not build on Rust 1.97.1. The spike was validated with Rust 1.100.1, gpui 0.3.0, wry 0.58.2 and NVL 2.1.2.

## Decision

`rust-toolchain.toml` pins Rust 1.100.1. gpui, wry and the NVL packages are pinned to the versions the spike validated. Upgrading any of them is its own pull request, and it must pass the graph surface self-test on every host before it merges.

## Consequences

- Contributors need no toolchain setup beyond `rustup`.
- Upgrades are deliberate and are checked against the one part of the app that depends on undocumented behaviour.
