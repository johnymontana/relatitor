# Model client

`relatitor_core::model::ModelClient` streams a reply to one prompt or embeds one string (#58). Call it on a background thread. Give the display a copy of the text as it arrives. Use a draft only when the operation returns successfully with token counts. Stop cancels the request, including any wait before a retry. It cannot undo work the provider has already done.

## What leaves the device

The desktop app uses the provider key configured in Settings → AI provider. The browser viewer has no model client. In the desktop app, sample values and previous result rows have separate switches per database. Both start off.

| Feature | Sent to the provider | Kept local by default |
|---|---|---|
| [Ask](architecture.md#ask-turns-issue-60-adr-0032) | OpenAI or Anthropic receives the question, thread context, stored ontology or inferred schema, and index metadata. Repairs include the proposed statement and planning feedback. | Query execution and answers. The samples switch adds property values. The rows switch allows the previous answer’s rows on a follow-up. |
| Ontology → Draft from data | OpenAI or Anthropic receives the schema, indexes and any explicitly enabled samples. | Validation, review and saving. Drafting excludes result rows. **Start from the schema** builds the draft locally. |
| [Vectors → Search by meaning](architecture.md#search-by-meaning-issue-93) | OpenAI receives the selected embedding model ID and the search text. | The database’s vectors, index and ranked matches. **Find similar** uses the stored vector locally. |

Questions and search text can contain data you type yourself. Review them before sending. The desktop app never uses a checkout’s `.env` to configure a provider. The [live tests](#optional-live-openai-check) below use a separate in-memory secret store.

## Provider contracts

Checked on 13 December 2026. The client sends exactly the supplied system instructions, messages, model name and output limit, with streaming enabled. Each turn stands alone. The caller chooses which prior messages and database context to include under [ADR-0033](adr/ADR/0033-ai-data-sharing.md). API keys come from the [secret store](adr/ADR/0034-model-providers.md) on each call. The client keeps no prompt history and sends no telemetry.

| Provider | Request and version | What the client reads |
|---|---|---|
| Anthropic | [Messages](https://platform.claude.com/docs/en/api/messages/create), `POST /v1/messages`, [`anthropic-version: 2023-06-01`](https://platform.claude.com/docs/en/api/versioning) | [Text deltas](https://platform.claude.com/docs/en/build-with-claude/streaming), input tokens at message start, cumulative output tokens and a final message stop |
| OpenAI | [Responses](https://developers.openai.com/api/reference/resources/responses/methods/create), `POST /v1/responses`, `store: false` | [Output text deltas](https://developers.openai.com/api/reference/resources/responses/streaming-events) and usage at completion |
| OpenAI | [Embeddings](https://developers.openai.com/api/reference/resources/embeddings/methods/create), `POST /v1/embeddings` | A single vector of floats and input tokens. The caller checks the index dimension. |

One call has a 90 s deadline and an 8 MiB response budget. HTTP 429 before streaming allows two retries, after 1 s and 2 s or the provider's longer `Retry-After` in seconds. There is no retry after a partial reply. The client discards provider error bodies and only exposes typed failures.

## Verification

Ordinary tests use recorded responses, including split UTF-8, refusal, authentication, rate limiting and cancellation. They need no key or network.

```sh
cargo test --locked -p relatitor-core --lib model::
```

### Optional live OpenAI check

This check can incur charges. It sends the same synthetic counting prompt twice to `gpt-4.1-mini` on the v1 Responses API, with a limit of 64 output tokens per call and no database data. One request must finish with text and usage. The second stops at the first text delta. The test reads only the `OPENAI_API_KEY` entry from the ignored `.env` in this checkout's root into `MemorySecrets`. Use one plain or quoted value on a single line.

```sh
RELATITOR_LIVE_OPENAI=1 cargo test --locked -p relatitor-core --test model_live openai_stream_and_stop -- --ignored --exact --nocapture
```

Record the model, API version and pass or failure only. Do not paste a key into a command, attach raw provider replies or copy this file between worktrees. Testing a real system keychain and testing Anthropic with a real key are separate manual checks.

### Optional live Ask check

After building the synthetic fixtures, this opt-in test asks for a count against `basic.rl`. The provider receives the question, instructions, schema and index metadata. Samples and previous rows stay off. The normal Ask repair limit applies, so this can incur charges for up to four drafts. The local result must be 30.

```sh
RELATITOR_LIVE_OPENAI=1 cargo test --locked -p relatitor-core --test model_live openai_ask_basic -- --ignored --exact --nocapture
```

For the NYTimes regression check, use a disposable copy of the tour archive with its stored ontology intact. The test runs three fresh conversations and compares all five topic names and counts with two independent local reads. “Climate articles” and an explicit Climate section request should agree. A case-insensitive title search has a different result. Each turn can make up to four billable requests. Only the questions, ontology, index metadata and any draft corrections are shared. The local reference results stay on the device.

```sh
RELATITOR_LIVE_OPENAI=1 RELATITOR_NYT_ASK_COPY=/path/to/ask.rl cargo test --locked -p relatitor-core --test model_live openai_ask_nyt -- --ignored --exact --nocapture
```

### Optional live ontology draft

One potentially billable request sends the synthetic `basic.rl` schema and indexes to the same model. Both samples and result rows are off. An unsaved, valid document must describe three node types and three relationship types and include descriptions. The test verifies that the database holds no ontology before or after the request.

```sh
RELATITOR_LIVE_OPENAI=1 cargo test --locked -p relatitor-core --test model_live openai_ontology_basic -- --ignored --exact --nocapture
```

For the NYTimes regression check, point `RELATITOR_NYT_DRAFT_COPY` at a disposable copy of the tour archive with **no stored ontology**. Leave the source archive intact. The test opens a read-only snapshot, checks the input schema before the provider call and sends only schema and index metadata. It reparses the assisted draft, checks `Article.published` as `DATE` and `Article.embedding` as `LIST<FLOAT>`, checks for drift and verifies that nothing was saved.

```sh
RELATITOR_LIVE_OPENAI=1 RELATITOR_NYT_DRAFT_COPY=/path/to/draft.rl cargo test --locked -p relatitor-core --test model_live openai_ontology_nyt -- --ignored --exact --nocapture
```

### Optional live embedding check

One potentially billable request sends a synthetic sentence to OpenAI's v1 Embeddings API with `text-embedding-3-small`. The test checks for 1,536 finite coordinates without printing the key or the vector. It uses the same opt-in and local key as the streaming check.

```sh
RELATITOR_LIVE_OPENAI=1 cargo test --locked -p relatitor-core --test model_live openai_embedding_small -- --ignored --exact
```
