---
type: ADR
id: ADR-0002
number: 2
title: "Build in Rust on GPUI, one codebase for four targets"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/platform]]"
---
# ADR-0002: Build in Rust on GPUI, one codebase for four targets

## Context

The project brief asked for a native developer tool for Relate, written in Rust with GPUI, that runs on macOS, Windows, Linux and in the browser.

## Decision

Relatitor is one Rust codebase with its interface in GPUI. The same code builds for macOS, Windows, Linux and the web. Platform differences are confined to the graph surface host (ADR-0008) and the engine build (ADR-0005, ADR-0013).

## Consequences

- No Electron or Tauri shell. Everything except the graph surface is drawn by GPUI.
- GPUI's platform support sets the pace on each target. macOS is validated first, Windows second, Linux third, web last.
- The toolchain is pinned (ADR-0003) because GPUI releases track recent Rust.
- 2026-12-11, CI builds, lints and tests the workspace on macOS, Windows and Linux for every pull request, and no platform is allowed to fail (#2, PR #102). Only macOS hosts the graph surface so far; Windows and Linux build a labelled placeholder in its place.
