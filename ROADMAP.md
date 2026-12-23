# Relatitor roadmap

Updated 23 December 2026 against [`84371f5`](https://github.com/johnymontana/relatitor/commit/84371f5c08771fecfa3fafe4058d055a35e4e050). [Open issues](https://github.com/johnymontana/relatitor/issues?q=is%3Aissue%20is%3Aopen) and [milestones](https://github.com/johnymontana/relatitor/milestones) track current assignments. The priorities below suggest an order for the remaining work. They carry no release dates.

## Which build has it?

The [published 0.3.1 alpha](docs/releases/0.3.1.md) for Apple silicon includes local and semantic context search, Compare, Query across, linked clarifications, Ask request review and staged edits. The following changes are in the [desktop source build](README.md#build-and-run-from-source) since that release.

| On `main` | What you can check | Implementation |
|---|---|---|
| [Compose](docs/tour.md#compose-stores) | Match records from stores with the same ontology name. Review exclusions, the agreement threshold and each store’s contribution in a temporary graph. | [#739](https://github.com/johnymontana/relatitor/pull/739) |
| [Conflicts](docs/tour.md#review-conflicts) and [field evidence](docs/tour.md#check-field-evidence) | Inspect disputed fields and competing targets. See which stores supplied a value, even when the record is agreed. Ask explains the limits of the saved evidence. | [#743](https://github.com/johnymontana/relatitor/pull/743), [#744](https://github.com/johnymontana/relatitor/pull/744), [#745](https://github.com/johnymontana/relatitor/pull/745) |
| [Find references](docs/tour.md#find-references-to-a-decision) · AF9, read-only portion | Check the recorded replacement, inspect its source and separate affected tasks from history, exceptions and mentions. | [#746](https://github.com/johnymontana/relatitor/pull/746), [#749](https://github.com/johnymontana/relatitor/pull/749) |
| [Recorded retrievals](docs/tour.md#recorded-retrievals) · AF7 | Verify which runs logged access to a record. A citation alone leaves retrieval unknown. | [#705](https://github.com/johnymontana/relatitor/issues/705), [#748](https://github.com/johnymontana/relatitor/pull/748) |
| [Since review](docs/tour.md#since-review) · AF6 | Mark a checkpoint, identify changed and uncertain stores, and inspect bounded additions when a complete baseline fits. | [#704](https://github.com/johnymontana/relatitor/issues/704), [#747](https://github.com/johnymontana/relatitor/pull/747), [#750](https://github.com/johnymontana/relatitor/pull/750) |
| [Cited handoffs](docs/tour.md#copy-a-cited-handoff) · AF8 | Review the exact passage and fields. Recheck the sources before copying the plain text. | [#706](https://github.com/johnymontana/relatitor/issues/706), [#741](https://github.com/johnymontana/relatitor/pull/741) |

Other changes include [verified Fleet reads](https://github.com/johnymontana/relatitor/pull/740), [opening files from Finder](docs/release.md#testing-finder-opening) and [listing every enabled command in the palette](https://github.com/johnymontana/relatitor/pull/742). The [browser viewer](web/README.md) remains a separate read-only tool for a single JSON snapshot.

## Next Fleet work

1. **Review a clarification from an affected task** ([#707](https://github.com/johnymontana/relatitor/issues/707), AF9). Today, return to the search and use [Compare to stage a clarification](docs/tour.md#add-a-linked-clarification). The remaining step is to carry one eligible result into that same destination review, recheck the task and require an explicit commit. Preserve the old decision and exceptions.
2. **Check activity and backup coverage** ([#708](https://github.com/johnymontana/relatitor/issues/708), AF10). Distinguish an idle writer, a changed checkpoint, a recorded run and a verified backup before deciding whether a context can be archived.
3. **Strengthen evidence checks.** Review [valid mapping choices](https://github.com/johnymontana/relatitor/issues/651) and [withdrawn targets](https://github.com/johnymontana/relatitor/issues/661). Reconcile the [busy-store replacement report](https://github.com/johnymontana/relatitor/issues/623) with the [current regression tests](crates/relatitor-core/tests/fleet_meaning.rs) before closing it.

The [Fleet stories](docs/design/agent-context-fleet/user-stories.md) describe the review flow. The [later Compose stories](docs/design/graph-composition/user-stories.md) cover choosing a value in the combined copy, staging a correction in an original, mapping different ontologies, custom conflict rules and following live changes (GC15–GC19). The current conflict list preserves alternatives. It makes no choice on the reviewer’s behalf.

## Open proposals from jexp

[These nine discussions](https://github.com/johnymontana/relatitor/issues?q=is%3Aissue%20author%3Ajexp) explore possible directions. Each would need its own scope and acceptance criteria.

- **Cross-store questions** ([#735](https://github.com/johnymontana/relatitor/issues/735)). Compose addresses the consensus idea. Ask on a composition queries one graph. Generating one reviewed query per ontology group to run against the original stores, and comparing query fingerprints and plans, remain open.
- **History and operations.** A local review baseline is a checkpoint comparison. [Versioned history and rollback](https://github.com/johnymontana/relatitor/issues/732), [lifecycle operations](https://github.com/johnymontana/relatitor/issues/733) and [fleet-wide extension runs](https://github.com/johnymontana/relatitor/issues/737) go further.
- **Other clients and integrations.** [Headless service](https://github.com/johnymontana/relatitor/issues/730), [MCP](https://github.com/johnymontana/relatitor/issues/731), [telemetry export](https://github.com/johnymontana/relatitor/issues/734), [credential selectors](https://github.com/johnymontana/relatitor/issues/736) and a [terminal interface](https://github.com/johnymontana/relatitor/issues/738).

## Release and verification work

- **Before the next alpha**, test [settings upgrades and rollback](docs/release.md#testing-an-alpha-on-another-mac) from schema 13 to 15, check [Finder delivery](docs/release.md#testing-finder-opening) in a packaged build, and review the [deferred findings from 0.3.1](https://github.com/johnymontana/relatitor/issues/726). [ADR-0057](docs/adr/ADR/0057-composing-stores-explicit-provenance-tagged-identity.md) remains proposed. The owner can review it alongside the implemented [Compose design](docs/design/graph-composition/design.md).
- **On macOS**, verify Fleet and Map announcements with VoiceOver and Ask input methods ([#667](https://github.com/johnymontana/relatitor/issues/667), [#719](https://github.com/johnymontana/relatitor/issues/719), [#700](https://github.com/johnymontana/relatitor/issues/700)). See [remaining hands-on checks](docs/architecture.md#not-yet-confirmed).
- **On other platforms**, Windows still needs packaging and interactive WebView2 checks. The [Linux tarball](docs/linux.md) is experimental. Chrome tests cover the [browser viewer](web/README.md#build-and-run).

## Milestones

GitHub had **101 open issues** at this review, excluding pull requests. These dated counts describe the backlog, including tests and review findings. Use the linked lists for live status.

| Work area | Open issues | Examples |
|---|---:|---|
| [M1 · One database, read-only](https://github.com/johnymontana/relatitor/milestone/2) | 2 | Real input and locked-screen checks |
| [M2 · Lenses and operate](https://github.com/johnymontana/relatitor/milestone/3) | 10 | Lens and Serve verification, CI and follow-ups |
| [Windows](https://github.com/johnymontana/relatitor/milestone/8) | 4 | Packaging, keys, popups and hardware checks |
| [Fleet review](https://github.com/johnymontana/relatitor/milestone/9) | 39 | Evidence mapping, source verification, staging and tests |
| [macOS 0.3.0 review](https://github.com/johnymontana/relatitor/milestone/10) | 5 | AF9, AF10 and the three hands-on checks above |
| [No milestone](https://github.com/johnymontana/relatitor/issues?q=is%3Aissue%20is%3Aopen%20no%3Amilestone) | 41 | Proposals, review trackers and cross-cutting issues |

For the original build order, see [ADR-0042](docs/adr/ADR/0042-build-order.md). For the current desktop and platform inventory, see [AGENTS.md](AGENTS.md#what-the-app-does-today).
