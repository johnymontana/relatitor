---
type: ADR
id: ADR-0028
number: 28
title: "Search by meaning reads the embedding model's name from the data"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 5
IN_AREA:
  - "[[Area/vectors]]"
DEPENDS_ON:
  - "[[ADR/0027-vectors-lens]]"
  - "[[ADR/0034-model-providers]]"
---
# ADR-0028: Search by meaning reads the embedding model's name from the data

## Context

Searching by typed text needs the text embedded with the same model that produced the stored vectors. The app cannot guess the model.

## Decision

The model name is read from the ontology or from a property. When it is missing the app asks once and remembers the answer for that database. OpenAI embedding models are supported first, through the key already configured. An on-device model comes later.

## Consequences

- A database embedded with an unsupported model can still use Find similar from an existing node, which needs no model.
- Typed text leaves the device when search by meaning is used. The interface says so before the first use.
