---
type: ADR
id: ADR-0053
number: 53
title: "Credentials reach the relate CLI only in the child process's environment"
status: accepted
date:
  __type: date
  value: 2026-12-12
phases:
  - 5
IN_AREA:
  - "[[Area/operate]]"
  - "[[Area/engine]]"
DEPENDS_ON:
  - "[[ADR/0007-actions-map-to-relate-commands]]"
  - "[[ADR/0034-model-providers]]"
  - "[[ADR/0046-cli-subprocess-for-features-with-no-crate]]"
  - "[[ADR/0052-neo4j-connections-in-settings-passwords-in-keychain]]"
---
# ADR-0053: Credentials reach the relate CLI only in the child process's environment

## Context

ADR-0052 keeps a Neo4j or Aura connection in the settings store and its password in the system keychain. Pull and push run the installed `relate` CLI as a subprocess (ADR-0046), so the password has to leave the app and reach that process. ADR-0046 says values go in as separate arguments and that the app reads only machine output, but it says nothing about secrets.

Relate 1.6.0 accepts the credentials in only two ways (`relate pull --help`, `relate push --help`):

- an env file, named by `--from FILE` for pull or `--to FILE` for push, holding `NEO4J_URI`, `NEO4J_USERNAME`, `NEO4J_PASSWORD` and optionally `NEO4J_DATABASE`;
- the same variables in the process environment: for pull when `--from` is left out, and for push when `--to` is a Query API URI, in which case the username and password come from the environment.

`NEO4J_USER` is accepted as an alias of `NEO4J_USERNAME`. There is no way to give the password on standard input or a file descriptor; `-` on `--query` means the query, not a credential, comes from standard input.

Each way the password could travel leaves it somewhere:

- **Arguments.** A process's argument list can be read by other users on the same machine (`ps`), and command lines are often written to shell history, logs and crash reports.
- **A file.** A file on disk outlives a crash of the app, can be picked up by a backup or a sync folder, and must be cleaned up by code that may not run.
- **The child's environment.** The environment of a process can be read by the same user and by an administrator or root, not by other users. It is gone when the process ends.

## Decision

- **The child's environment only.** The subprocess runner in the core (ADR-0046) gives `NEO4J_URI`, `NEO4J_USERNAME`, `NEO4J_PASSWORD` and `NEO4J_DATABASE` to the `relate` child process only, in the child's environment (`Command::env`). The app never sets them in its own environment.
- **No file, no argument.** The app never writes an env file, so it never passes `--from FILE` or `--to FILE` with a file it made. It never puts a credential in the argument list. For push, `--to` gets the URI, and the username, password and database name come from the child's environment.
- **Nothing inherited by accident.** For every run, the runner sets or removes each of the four variables explicitly, and removes `NEO4J_USER`. A value inherited from the shell that started the app is never used.
- **One place exposes the password.** `SecretValue::expose` is called for a database password in one place: where the child's environment is built. The runner's own diagnostics never print the child's environment.
- **Shown commands name the variable, not the value.** The equivalent command the app shows or copies (ADR-0007) is the one it runs, with the password left out: for example `NEO4J_PASSWORD=<password> relate pull ...`, or a note that the password comes from `NEO4J_PASSWORD`. The URI, username and database name may appear; the password never does.
- **Output is checked.** Before the runner passes the CLI's output or error text on to a screen or a log, it replaces any occurrence of the password with a placeholder. The CLI is not expected to print it; this is a second line of defence.
- **Tested.** A test runs the runner against a stub CLI with a known password and checks that the value is in the child's environment and in no log line, error, argument list or displayed command the run produces. It also checks that inherited `NEO4J_*` variables do not reach the child.
- **Any later credential.** The same rule covers any credential the app hands to the CLI later.
- **When Relate changes.** If Relate later accepts the password on standard input or a file descriptor, a new ADR can move to that. Asking for it is a request to Relate; this ADR does not record that one was made.

Alternatives rejected:

- A temporary env file with owner-only permissions, deleted after the run. It is on disk while the run lasts, and a crash leaves it behind.
- Arguments. Other users can read them, and they end up in logs.
- Standard input. Relate does not offer it today.

## Consequences

- The environment is not a perfect hiding place. Any process running as the same user, and an administrator or root, can read the child's environment while it runs, and the `relate` child holds the password in memory for that time; anything it starts inherits the variables. This is close to the boundary the keychain entry already has for that user on Linux and Windows. On macOS the keychain is stricter, since an entry's access list names the app that may read it, so the password is less protected during a run than at rest. The run is short and the exposure ends with it.
- To build, in the sync issue (#86) or one before it:
  - The runner trait in the core takes credentials as a typed value holding a `SecretValue`, not as strings, and builds the child's environment from it in one function.
  - That function sets or removes `NEO4J_URI`, `NEO4J_USERNAME`, `NEO4J_PASSWORD` and `NEO4J_DATABASE`, removes `NEO4J_USER`, and adds `--allow-plaintext` only when the connection allows it (ADR-0052).
  - The shown command is built from the same arguments, with the password replaced.
  - The stub CLI test above, which needs no real `relate` and runs in CI on all three platforms.
- The copied command is not runnable as it stands: the user supplies the password, which is the point.
- Open: moving to standard input or a file descriptor if Relate offers it.
- 2026-12-12, accepted by the owner, together with ADR-0052, including the check of CLI output for the password.
- 2026-12-12, built in `relatitor_core::cli` (#55): `Neo4jCredential` holds the password as a `SecretValue`, `neo4j_env` sets or removes the four variables and removes `NEO4J_USER`, every command removes them unless a credential sets them, and `SecretValue::expose` is called in one place, where the child process is built. The shown command names `NEO4J_PASSWORD=<password>`; output, errors and log lines are redacted. The stub-CLI test runs on macOS, Windows and Linux.
