# Contributing

Work is planned as GitHub issues grouped into milestones M0 to M6. Each issue is written to be picked up on its own.

1. Pick an issue whose dependencies are closed.
2. Read [AGENTS.md](AGENTS.md), the ADRs the issue names and the design sections it names.
3. Open one pull request per issue. Put `Closes #N` in the description, list what you ran, and say which acceptance criteria are met.
4. Anything visible is checked in the dark and the light theme.

## Changing a decision

Decisions are ADRs in [`docs/adr/`](docs/adr/README.md). To change one, add a new ADR with the next free number that supersedes it, in its own pull request. Do not edit the decision of an accepted ADR.

## Labels

- `type:` feature, spike, chore, decision
- `area:` the part of the app
- `platform:` when the work is specific to one target
