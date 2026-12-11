---
type: ADR
id: ADR-0035
number: 35
title: "Ontology studio: graph and document in step, diff before save"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 2
IN_AREA:
  - "[[Area/ontology]]"
DEPENDS_ON:
  - "[[ADR/0005-embed-the-relate-engine]]"
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0035: Ontology studio: graph and document in step, diff before save

## Context

Relate can store an ontology document in a database through four `db.ontology.*` procedures. They are a preview feature that must be switched on when the store is opened.

## Decision

- The ontology is shown as a graph and as its document. Both are editable and kept in step.
- A diff is shown before saving. Earlier versions are kept on the device.
- An ontology can be drafted from the data already in the store, with a model's help, and then edited by hand.
- A drift panel compares the ontology with the data in both directions.
- Relatitor switches the ontology preview on for its own sessions.

## Consequences

- The document follows the Ontology Graph Spec version the engine reports.
- Version history is local to the device. It does not travel with the database.
- Saving an ontology is a write and needs the writer lease (ADR-0006).
