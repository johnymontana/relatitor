---
type: ADR
id: ADR-0054
number: 54
title: "Read-write serving lets the serve process hold the writer lease, while the app stays a reader"
status: accepted
date:
  __type: date
  value: 2026-12-12
phases:
  - 2
IN_AREA:
  - "[[Area/operate]]"
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0006-read-only-by-default]]"
  - "[[ADR/0034-model-providers]]"
  - "[[ADR/0040-operate-and-serve]]"
  - "[[ADR/0046-cli-subprocess-for-features-with-no-crate]]"
  - "[[ADR/0053-credentials-reach-the-cli-in-the-child-environment]]"
---
# ADR-0054: Read-write serving lets the serve process hold the writer lease, while the app stays a reader

## Context

ADR-0006 opens every database as a read-only snapshot, lets a directory store follow a live writer, and takes the writer lease only in edit mode. ADR-0040 has the app start and stop serve processes, bound to loopback, and never exposes unauthenticated Bolt beyond loopback. ADR-0046 runs serve through the installed `relate` CLI as a subprocess, behind a trait in the core. ADR-0053 gives credentials to that subprocess only in its environment, never in an argument or a file the app writes.

The Serve panel (#332, M2) is to offer read-only and read-write serving. Editing in the app itself arrives in M4. It runs serve through the core's CLI runner and process supervisor (#55). Read-write serving needs the writer lease, and nothing so far says whether a process the app starts may hold it.

What `relate serve --help` says in Relate v1.6.0 (checked with `relate --version`, without starting a server):

- `--read-only[=FRESHNESS]` opens the store with "no writer lease, never creates it; every write fails". `live` follows the writer's commits and "refuses .rl, :memory:, and unbootstrapped vaults". Without `--read-only` the store is opened for writing, which takes the lease.
- `--auth USER:PASSWORD` is one "Basic-auth credential shared by every served surface; `none` disables auth. Default: RELATE_AUTH, else a generated token printed at startup (persisted as <dir>.auth-token, 0600)". Passing it as `--auth` puts the credential in the argument list, which ADR-0053 forbids. Leaving it out, with no `RELATE_AUTH`, writes a token file beside the store.
- `--host` defaults to `127.0.0.1`, loopback only.
- Serve runs "until SIGINT/SIGTERM".

ADR-0006 also notes that a `.rl` file cannot be read at all while its writer has it open.

The owner decided on 2026-12-12, while planning M2 (#324).

How this relates to ADR-0006: it does not supersede it. It adds one case in which a process started by the app, not the app itself, holds the lease. The app's own sessions still follow ADR-0006 unchanged, and ADR-0006 stays accepted.

## Decision

- **The serve process may hold the lease.** When the person starts read-write serving, the `relate serve` child process opens the store for writing and holds its writer lease.
- **The app stays a reader.** Outside edit mode the app never writes to that database itself. While the database is served read-write, the app switches a directory store to following its writer live, and the mode pill shows that the database is being served read-write.
- **Asked first.** Starting read-write serving asks the person to confirm.
- **The lease ends with the process.** Stopping serve, closing the database or quitting the app ends the child process, and with it the lease.
- **Read-only serving is unaffected.** It runs with `--read-only`, needs no lease, and changes nothing in this decision or in ADR-0006.
- **Authentication.** The app generates a credential, keeps it in the system keychain (ADR-0034), and passes it to the child only in the child's environment (ADR-0053). It writes nothing beside the store.
- **Loopback.** Serve stays bound to loopback (ADR-0040).

Alternatives considered:

- **Read-only serving only until M4**, when edit mode brings the lease into the app. The planning pass recommended it for M2 (#324). Not chosen: until M4 no tool could write to a database served from the app.
- **Read-write serving behind a Settings switch.** Not chosen: the decision above asks for confirmation in the panel each time read-write serving starts instead.

## Consequences

- While a database is served read-write, the app is a reader beside another writer, as it is beside any writer process (ADR-0006, ADR-0038), except that the app started it and stops it.
- One writer per database still holds: while the child holds the lease, edit mode (M4) cannot take it. How edit mode and read-write serving meet is for the edit mode work to settle.
- The equivalent command the panel shows (ADR-0007) names the variable that holds the credential, never its value (ADR-0053). How the person copies the credential into a client is designed in #332.
- Not yet known, to confirm when the Serve panel (#332) is built. `relate serve --help` does not say, and this ADR does not guess:
  - **The credential from the environment.** The help names `RELATE_AUTH` as the default for `--auth`, but does not give its format (presumably the same `USER:PASSWORD` as the flag), does not say outright that no `<dir>.auth-token` file is written when it is set, and lists no option to turn the token file off. A test must show that with `RELATE_AUTH` in the child's environment no file appears beside the store and the credential is not printed.
  - **A single-file `.rl` store.** The help says live following refuses `.rl`, and a `.rl` cannot be read while its writer has it open (ADR-0006). So the app cannot follow a `.rl` served read-write: read-write serving with the app following live applies to directory stores, unless #332 finds otherwise. Whether the app's open snapshot of a `.rl` keeps working while it is served read-write, and whether serve can take the lease while the app holds that snapshot, is unknown. What the panel offers for a `.rl` is settled in #332; if it changes this decision, the owner decides.
  - **Stopping the child.** The help says serve runs until SIGINT or SIGTERM. How the child is stopped cleanly on each platform, by the process supervisor (#55), is unknown, Windows in particular, as is what a forced stop leaves behind, and what happens to the child and its lease if the app itself crashes.
  - **A lease already held.** The help does not say what serve does when another process holds the writer lease, nor how it reports that. The help lists no machine output flag (`--json`, `--mode envelope`) for serve, so how the app reads readiness and errors as machine output (ADR-0046) is also to be found. What the app shows the person in that case is designed with it.
- 2026-12-12, accepted by the owner as written. The points listed above as not yet known stay open, to be confirmed when the Serve panel (#332) is built.
- 2026-12-12, the supervisor's part of "Stopping the child" is built (#358): the serve child ends when the app dies, crash included (parent-death signal on Linux, a watchdog process on macOS, a Job Object on Windows), so a crashed app does not leave it holding the lease. A clean stop is SIGTERM on Unix; on Windows it is Ctrl+Break where the app's console is shared, otherwise TerminateProcess. How the real `relate serve` takes Ctrl+Break, and what a forced stop leaves behind, including the lease, are still to be confirmed in #332, on Windows by a person.
- 2026-12-12, on Linux the serve child is now also forced when the app dies (#375): a watchdog process watching the app and the child through pidfds sends SIGKILL two seconds after the parent-death SIGTERM, so a child that ignores SIGTERM still ends with the app; kernels without pidfd_open (before 5.3) keep only the signal.
- 2026-12-12, checked with Relate 1.6.0 while building the Serve panel (#332). `RELATE_AUTH` takes `USER:PASSWORD`, as `--auth` does; serve prints `auth: basic (from RELATE_AUTH)` and not the credential, and no `<dir>.auth-token` file appears beside the store. The served store answers as the database `neo4j` (`/db/neo4j/query/v2`); `GET /` is public, a query without the credential gets 401. SIGTERM stops serve cleanly (`serve: shutting down`, exit 0, in about 0.1 s), once the app clears the child's signal mask: children started from the app's background threads had inherited a blocked SIGTERM and were only killed after the grace period. A second `relate serve` without `--read-only` on a store whose lease is held exits with code 1 and prints `Error: Failed to open Relate: storage locked: <dir>/.relate.writer`; the panel recognises those words. Serve prints no machine-readable ready line, so readiness is a TCP connect to each port. A `.rl` served read-write cannot be read by another process while serve holds it (`storage locked`), so the panel serves a `.rl` read-only only, provisionally. Windows stop behaviour is not checked.
- 2026-12-12, built (#332): read-write serving asks for confirmation in the panel, the child runs without `--read-only` and holds the lease, the app follows a directory store live once the server answers, and the header shows a "Served read-write" pill. Stop, closing the database and quitting end the child.
