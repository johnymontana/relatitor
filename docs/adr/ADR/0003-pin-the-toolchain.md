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
- 2026-12-11, M0 applied the pins. `rust-toolchain.toml` sets 1.100.1. The workspace `Cargo.toml` pins `gpui` and `gpui_platform` to `=0.3.0` and `wry` to `=0.58.2`, and the app crate pins its dev-dependency `gpui_renderer_wgpu` to `=0.3.0`. `crates/relatitor/web/package.json` pins `@neo4j-nvl/base` and `@neo4j-nvl/interaction-handlers` to 2.1.2. The graph surface self-test (`relatitor --selftest`) runs on macOS only and not in CI, because it needs a GUI session, so an upgrade has to run it by hand. It can fail when the window is not the key window (#122).
