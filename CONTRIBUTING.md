# Contributing

Start with the [roadmap](ROADMAP.md) for release coverage and open work. Check the [milestones](https://github.com/johnymontana/relatitor/milestones) and [open issues](https://github.com/johnymontana/relatitor/issues?q=is%3Aissue%20is%3Aopen) before choosing a task. Some review issues describe a feature that already exists and still needs hands-on verification. New issues use the [task template](.github/ISSUE_TEMPLATE/task.md).

1. Pick an issue whose dependencies are closed.
2. Read [AGENTS.md](AGENTS.md), the ADRs the issue names and the design sections it names.
3. Work on a branch. Open one pull request per issue. Put `Closes #N` in the description, list what you ran and what happened, and say which acceptance criteria are met and which are not, with the reason.
4. Anything visible is checked in the dark and the light theme.
5. Follow the [workspace checks](AGENTS.md#commands). CI builds, lints and tests the workspace on macOS, Windows and Linux. The [browser viewer](web/README.md#build-and-run) has a separate Wasm build and Chrome test on relevant pull requests. Every check must pass.
6. Each pull request is reviewed before it is merged. Small points a review leaves for later go into an issue, not into the pull request.

Use a temporary settings folder and copies of test databases. For screenshots, follow the [capture instructions](docs/tour.md#how-the-captures-were-made) and [debug start words](docs/start-words.md). Check captures for private paths, account details and credentials. Use the same image files in the README and tour, with alt text that explains the result. Check relative links from each page and update the [feature inventory](AGENTS.md#what-the-app-does-today) and [architecture notes](docs/architecture.md#what-exists) when behaviour changes. Ordinary tests use recorded model responses. The [live OpenAI checks](docs/model-client.md#verification) are optional and can incur charges.

## Testing a source build

Use [isolated settings and in-memory credentials in debug builds](README.md#build-and-run-from-source). The current source uses settings schema 15. The 0.3.1 download uses schema 13. Include **Settings → About → Build** in reports and see [backup and rollback](docs/release.md#testing-an-alpha-on-another-mac) before switching versions.

For Fleet work, the [tour](docs/tour.md#fleet-in-the-source-build) walks through the controls. The [agent evidence example](docs/agent-evidence.md) shows how to reproduce a disputed decision, an active task and recorded retrievals. Include missing or replaced stores in tests that rely on source identity.

When a change lands ahead of a release, label the relevant guide sections as source-build features and update the [roadmap](ROADMAP.md). Keep the previous release notes and the dates on historical design decisions intact.

## Changing a decision

Decisions are ADRs in [`docs/adr/`](docs/adr/README.md). To change one, add a new ADR with the next free number that supersedes it, in its own pull request. Do not edit the decision of an accepted ADR.

## Labels

- `type:` feature, spike, chore, decision
- `area:` the part of the app
- `platform:` when the work is specific to one target
