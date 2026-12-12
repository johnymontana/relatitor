---
type: ADR
id: ADR-0043
number: 43
title: "Apache 2.0 licence, and the illustrated design brief is published"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
IN_AREA:
  - "[[Area/process]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
  - "[[ADR/0014-name-and-brand]]"
---
# ADR-0043: Apache 2.0 licence, and the illustrated design brief is published

## Context

The repository is public and had no licence. The illustrated design brief, an HTML page with mockups of every screen in both themes, was kept out of the first commit because it embeds the Relate logo and figures drawn from sample databases. The owner decided both points on 11 Dec 2026.

## Decision

- The repository is licensed under the Apache License, Version 2.0. The text is in `LICENSE`.
- The illustrated design brief is committed at `design/relatitor-design-brief/index.html`.
- The Relate brand asset files stay out of the repository until their owner confirms they may be published.

## Consequences

- The licence does not grant rights to the Relate name, logo or mascot. Section 6 of the licence excludes trademarks.
- NVL is not part of the repository and keeps its own terms (ADR-0008). The Apache licence covers Relatitor's code, not NVL.
- Natural Earth data embedded in the brief is in the public domain.
- How the build obtains the logo and icon is still open and is tracked as an issue.
- 2026-12-11, ADR-0044 narrows the third point of the decision. The Relate brand files the app needs are committed in `assets/brand/`. Every other brand kit file stays out.
- 2026-12-11, the published brief embeds the Relate mascot as inline SVG. It is there by the owner's approval of publishing the brief. The brief is frozen at Draft 6; `docs/design/` is the source of truth for changes since. No brand kit file is committed beyond those ADR-0044 lists.
