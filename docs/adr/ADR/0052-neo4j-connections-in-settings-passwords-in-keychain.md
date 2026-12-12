---
type: ADR
id: ADR-0052
number: 52
title: "Neo4j and Aura connections live in the settings store, and their passwords only in the system keychain"
status: accepted
date:
  __type: date
  value: 2026-12-12
phases:
  - 5
IN_AREA:
  - "[[Area/operate]]"
DEPENDS_ON:
  - "[[ADR/0007-actions-map-to-relate-commands]]"
  - "[[ADR/0034-model-providers]]"
  - "[[ADR/0040-operate-and-serve]]"
  - "[[ADR/0046-cli-subprocess-for-features-with-no-crate]]"
  - "[[ADR/0051-settings-in-a-relate-store]]"
---
# ADR-0052: Neo4j and Aura connections live in the settings store, and their passwords only in the system keychain

## Context

Sync with Neo4j and Aura (ADR-0040, issue #86, M6) runs `relate pull` and `relate push` through the installed CLI (ADR-0046). Both talk to the Neo4j HTTP Query API v2 with Basic auth, so the app needs a URI, a username, a password and, optionally, a database name for each remote instance the user works with.

Issue #86 says only "Credentials go to the keychain" and "No credential appears in a log or a settings file". ADR-0034 keeps model provider API keys in the system keychain and nowhere else, but it covers model keys only. In the code, `SecretKey` has one variant, `ApiKey(ModelProvider)`. ADR-0051 puts everything the app keeps about itself in `settings.rl`, and nothing secret. Nothing for sync is built.

What Relate 1.6.0 supports, from `relate pull --help` and `relate push --help`:

- `relate pull [--from FILE] --query Q [--param N=V] [--allow-plaintext] --database PATH`. `--from` names an env file holding `NEO4J_URI`, `NEO4J_USERNAME`, `NEO4J_PASSWORD` and optionally `NEO4J_DATABASE`. Without `--from`, the same process environment variables are read.
- `relate push --to CREDS --database PATH ...`. `CREDS` is such an env file, or a Query API URI, in which case the username and password come from the process environment.
- `--allow-plaintext` permits Basic auth to a non-loopback `http://` origin. It is off by default.
- The env file format is the one Aura offers for download when an instance is created.
- Only username and password over the Query API. No token, no single sign-on, no Bolt.

Deciding this now, before the sync issue is worked, means the settings model and the `Secrets` trait are extended once, on purpose, and the issue's acceptance criterion "no credential in a log or a settings file" has a design to test against. How the password reaches the CLI is ADR-0053.

## Decision

- **A connection is app data in the settings store.** A saved Neo4j or Aura connection is a node in `settings.rl` (ADR-0051) with: an id the app makes at random, a display name, the URI as the user gave it, the username, the database name (optional), whether plain http is allowed (off by default), whether the password is saved, and an order. It is added to the settings graph model and its migration chain in `relatitor-core/src/settings/`, with statements as constants and values as parameters.
- **What a local database remembers.** A local database may remember the connection it last synced with, as a relationship from its `Database` node to the connection. It keeps nothing else about the remote.
- **The password is the only secret, and it lives only in the keychain.** ADR-0034's rule for model keys is extended to database passwords. The password goes through the `Secrets` trait to the system keychain, under service `Relatitor`, with an account name made from the connection's id (such as `neo4j-password/<id>`), never from the URI or the username. This is a new `SecretKey` variant. No settings type has a field for it.
- **Not saving is a choice.** The user can choose not to save the password. It is then held in memory, as a `SecretValue`, for the rest of the session, and asked for again the next time.
- **Missing or unreadable.** A connection whose keychain entry is missing, or cannot be read (a locked keychain, an error), asks for the password again and says why. The app never falls back to a file.
- **Deleting.** Deleting a connection deletes its keychain entry and its node, and with it any database's link to it.
- **Importing an Aura credentials file.** The app reads the file once, fills a new connection from it, puts the password in the keychain (or holds it for the session, if the user chose not to save it), and keeps neither the file's path nor a copy. It tells the user that the downloaded file still holds the password in plain text and is theirs to keep safe or delete. Reading the file is an in-app step, stated as such (ADR-0007).
- **Plain http.** A connection to an `http://` URI on a host that is not loopback is refused unless the user turns on plain http for that connection. Turning it on shows a warning in words: the password is sent unencrypted. The switch maps to `--allow-plaintext`.
- **A URI carries no credential.** A URI with a username or password in it (`https://user:secret@host`) is not saved as given. The app moves the username to its field, moves the password to the keychain, and keeps the URI without them.
- **Only what Relate supports.** Username and password over the Query API. Tokens, single sign-on and Bolt connections are out of scope until Relate supports them.
- **Where the password never goes.** Not in a log, an error message, the settings store, query history, a crash report, or a command shown to or copied by the user.
- **Not decided here.** The web build, where a browser has no system keychain (ADR-0034 leaves the same question open for model keys). Syncing connections or passwords between devices.

## Consequences

- To build, in the sync issue (#86) or one before it:
  - The settings graph gets a connection node and the `Database`-to-connection relationship, with their read, save and delete statements as constants in `model.rs`. Saving a database's preferences must keep that relationship. Whether this needs a schema version step depends on the change: a new label that older builds ignore may not; any change to existing nodes does, through `migrate.rs`.
  - `SecretKey` gets a variant for a connection's password, keyed by the connection id, with a stable account name and a test of it.
  - Tests: no settings type can hold a password; a known password is in no byte of `settings.rl` after save; deleting a connection deletes its keychain entry (with `MemorySecrets`); a missing or failing entry leads to a prompt, not a file; a URI with credentials in it is split before it is saved; the plain-http rule refuses and allows as above.
  - The connection editor and the import step, in both themes.
- Costs: a connection with an unsaved password asks every session. A locked or missing keychain on Linux means asking every time. The keychain holds one entry per connection, which the user may see in their keychain tool under `Relatitor`.
- The issue's acceptance criterion "No credential appears in a log or a settings file" is met by design and checked by the tests above, together with ADR-0053.
- Open: the web build, and syncing connections between devices. Other kinds of sign-in wait for Relate to support them, and a new ADR.
- 2026-12-12, accepted by the owner, with the points the draft added: the saved-password field, no credentials inside a URI, the check of CLI output for the password, and the notice about the downloaded Aura file.
