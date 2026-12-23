# Model client

`relatitor_core::model::ModelClient` streams a reply to one prompt or embeds one string (#58). Call it on a background thread. Give the display a copy of the text as it arrives. Use a draft only when the operation returns successfully with token counts. Stop cancels the request, including any wait before a retry. It cannot undo work the provider has already done.

## What leaves the device

The desktop app uses the provider key configured in Settings → AI provider. The browser viewer has no model client. In the desktop app, sample values and previous result rows have separate switches per database. Both start off.

| Feature | Sent to the provider | Kept local by default |
|---|---|---|
| [Ask](architecture.md#ask-turns-issue-60-adr-0032) | OpenAI or Anthropic receives the question, thread context, stored ontology or inferred schema, and index metadata. Repairs include the proposed statement and planning feedback. | Query execution and answers. The samples switch adds property values. The rows switch allows the previous answer’s rows on a follow-up. |
| Ontology → Draft from data | OpenAI or Anthropic receives the schema, indexes and any explicitly enabled samples. | Validation, review and saving. Drafting excludes result rows. **Start from the schema** builds the draft locally. |
| [Vectors → Search by meaning](architecture.md#search-by-meaning-issue-93) | OpenAI receives the selected embedding model ID and the search text. | The database’s vectors, index and ranked matches. **Find similar** uses the stored vector locally. |
| [Fleet → Search by meaning](#setting-up-fleet-context-search) | OpenAI receives the typed text and model ID once per distinct model after review. | Setup, mappings, stored records, vectors and search results. |
| [Fleet → Compose → Semantic matches](#semantic-matches-in-compose) (source build) | OpenAI receives **stored names** and the embedding model ID, one request per listed text after approval. | Source paths, labels, scoring, match decisions and graph composition. |

Questions and search text can contain data you type yourself. Review them before sending. Fleet’s local searches, review history, decision references, recorded retrievals and conflict review make no model requests. **Copy handoff** places the reviewed text on the system clipboard. The desktop app never uses a checkout’s `.env` to configure a provider. The [live tests](#optional-live-openai-check) below use a separate in-memory secret store.

## Corrections for a failed Query

**Explain in Ask** prepares an editable copy of the failed attempt. The app masks literals and leaves out comments. It can omit a statement with ambiguous syntax. The diagnostic gives the failure type and location when available. Check any text you add yourself.

**Review context** shows the provider, database, edited question, instructions, schema or ontology and indexes. This request excludes earlier questions, sample values, parameter values and result rows even if sharing is enabled for ordinary Ask. **Suggest fix** sends the reviewed request once. A failed check requires another review before sending again. The comparison with the current editor stays on this device.

## Review the next Ask request

After selecting a model and typing a question, choose **Review context** in Ask. You can inspect the request without an API key. The preview reads the selected database, keeps the draft in memory and makes no provider call. Expand a section to read the outgoing text. Keyboard users can move between sections with Tab, open a section with Return, then Tab into its text and use Page Up or Page Down.

**Thread** includes previous questions and eligible statements. A statement generated using samples or answer rows stays out of later requests. The two sharing switches rebuild the preview independently. The database context has a 16 KiB limit. The counts and truncation notice describe what fits.

**Ask** or **Follow up** sends the reviewed content while the preview is open. **Close preview** keeps the question and drops the local copy. A later send builds a fresh request. A proposed write still requires review and a separate commit.

### Ask about agreement

In the desktop source build, Ask treats a [composed graph](tour.md#compose-stores) as one database. Try “Which decisions have conflicting values? Return each decision and its conflict details.” In **Review context**, look for the `composed` guidance in the inferred schema. It explains the reserved properties without sending the inspector’s field evidence. A stored ontology takes precedence over inferred schema. Check the preview for truncation.

| Property | How to read an answer |
|---|---|
| `rt_sources` | These stores hold the node or relationship. A store may omit a field. |
| `rt_status` | `agreed` means enough stores hold the element. Even then, only one may supply a particular field. `added` covers a single source or a count below the threshold. A conflict takes precedence as `contradicted`. |
| `rt_conflicts` | JSON text keeps the conflicting property values by source letter. The graph omits the disputed property itself. For competing assignments, request the relationships and both endpoints. |

Select the returned element in the graph and [check each field](tour.md#check-field-evidence) in the temporary graph’s inspector. A saved copy keeps the reserved properties and competing edges. You may need the original stores to attribute an agreed value. If you enable samples or previous rows, check for sensitive values from **any** contributing store, including conflict text.

## Setting up Fleet context search

Choose **Evidence mapping** on a database’s results to compare the stored ontology with the observed text fields and directed relationships. Review the proposed claim or observation, choose a different text field, or remove the last link and choose another source and its wording. **Confirm and save** stores these roles in local settings for that database. It leaves the agent’s ontology and records unchanged. Reuse checks the fields, direction, endpoints and stored document again. A changed mapping opens for correction. **Browse without mapping** keeps the saved roles for later and treats nearby records as context.

**Set up search by meaning** identifies the database and any indexes. Setup and **Recheck locally** send nothing to OpenAI. **Back to results** keeps your text and graph results.

- For a missing property, absent or unusable vectors, or a missing index, check the embedding property, dimension and original model with the owner. Preparing vectors and creating a matching node vector index require separate writes. Preparing embeddings may also send stored records to a provider. Review the data and provider separately before that work. Fleet never does it automatically.
- When a model is unknown, select the OpenAI model that produced the vectors. Dimensions alone cannot identify it. **Remember and recheck** stores a fallback in local settings for all undeclared indexes in this database. Only use it if they share the same model. Conflicting or unsupported declarations need a separate review.
- Add a missing OpenAI key under **Settings → AI provider** or restore keychain access. Recheck to see which indexes are ready.

**Review new search…** returns to the search review. Check the targets, model IDs and request count before approving. Only the exact text you type and the model ID go to OpenAI, once per distinct model. Requests can incur charges. The original records, stored vectors, ontology and results stay local.

## Semantic matches in Compose

The desktop source build can [compose stores](tour.md#compose-stores) locally using unique keys and normalised names. To look for additional aliases, choose **Review semantic matches…**. This reads candidate `name` values from the selected labels locally. Candidates need a label shared by at least two participating stores. Changing the label selection requires a fresh preview.

Check the model, request count and **every name**. These values come from your databases. Ask’s sharing switches apply separately. **Cancel** sends nothing. **Send and suggest matches** submits each listed text to OpenAI for embedding and can incur charges. Relatitor compares the vectors locally.

Read the names and similarity score together before choosing **Accept**. **Accept all** approves every suggestion at or above the threshold you enter. A score alone cannot establish identity. When you compose, Relatitor saves approved pairs in local settings with the ontology name, label, reviewed names, source paths and file identities. A replacement file at the same path requires fresh approval.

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

The 0.3.1 tour used live OpenAI responses for [Ask](tour.md#ask) and [Search by meaning](tour.md#search-by-meaning). Relate checked and ran the Cypher and searched the vector index locally. The [books query](tour.md#query) and [stored ontology example](tour.md#ontology) work without a provider.

```sh
cargo test --locked -p relatitor-core --lib model::
```

### Ask composer on macOS

Build the [web bundle and fixtures](../AGENTS.md#commands) first. Use a copy of the synthetic database with fresh settings and in-memory secrets. Leave the model unconfigured for the native input pass.

```sh
check_dir="$(mktemp -d)" || exit 1
cp fixtures/out/basic.rl "$check_dir/basic.rl"
RELATITOR_SETTINGS_DIR="$check_dir/settings" RELATITOR_SECRETS=memory \
  cargo run --locked -p relatitor -- --theme light "$check_dir/basic.rl"
```

Repeat at 1280 × 800 in both themes, changing `light` to `dark` for the second run.

1. Open Ask with ⌘3. Type “Which people work in the same office as Alice, excluding interns hired before 2020? List their names and start dates.” Change a sharing switch and select the last word using Shift and the arrow keys.
2. Press ⌘2 and click Ask in the rail. Check that the question wraps, the selection and switch remain, and the send shortcut appears below. Tab to **Expand to tab** and press Return. Type to replace the selection in the focused draft.
3. Paste several copies of a multiline Cypher statement. Check that the field stops growing after six lines. Scroll with the trackpad and move the caret with Up and Down. Return should add a line. Repeat in the rail.
4. With Pinyin or Japanese input active, confirm a candidate with Return. Check its position and that no question starts. Test a dead key such as Option-E followed by E on a US keyboard.

Run `RELATITOR_REQUIRE_FIXTURES=1 cargo test --locked -p relatitor --bin relatitor ask_composer` for the configured case. It uses a recorded provider to check that ⌘Return during composition sends nothing and one press after composition sends exactly once.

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
