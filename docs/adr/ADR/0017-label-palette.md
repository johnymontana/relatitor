---
type: ADR
id: ADR-0017
number: 17
title: "Eight label colours in a fixed order, then neutral"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 1
IN_AREA:
  - "[[Area/colour]]"
DEPENDS_ON:
  - "[[ADR/0016-dark-and-light-themes]]"
---
# ADR-0017: Eight label colours in a fixed order, then neutral

## Context

A graph with nine labels cannot be told apart in cyan, green and cream. The owner allowed colours beyond the brand's ten for data, and approved this proposal on 11 Dec 2026.

## Decision

Colour that means "which label" or "which group" comes from eight slots in a fixed order: cyan, orange, violet, green, magenta, gold, blue, red.

- Dark: `#06b1c0 #c16302 #ac85eb #6bb251 #c1558a #c19600 #2784d5 #ca5551`, neutral `#7d93a0`.
- Light: `#008ca7 #db6b04 #7444b4 #2f9f3d #a62b6d #ae7c02 #0161bd #b02a2d`, neutral `#7b7876`.
- Labels take slots by node count when a database is first opened. The assignment is saved per database and does not reshuffle when a filter hides some labels. Users can swap a label into a slot by hand.
- The ninth label and any after it share the neutral and are told apart by their captions.
- Where any two colours can touch, as in a scatter or on a map, at most five groups plus Other are shown, always with a legend.

## Consequences

- Checked by script on both canvases: all eight pass lightness, saturation and 3 to 1 contrast. Neighbours in the order stay apart for red-green colour blindness (13.7 dark, 15.0 light, target 8). The first five pass with any pairing only with labels (6.8 and 6.5). All eight fail with any pairing, which is why the five-group rule exists.
- Four hues are not brand hues: orange, violet, magenta and red.
- Gold sits near the warning colour and red near the danger colour. Warning and danger always carry an icon and a word and are never a node fill.
- 2026-12-11, M0 built the parts, not yet joined. `Theme::label(slot)` gives the fill and ink of the eight slots and the neutral after them (#8, PR #109). `relatitor_core::graph::model::LabelSlots` assigns slots by node count when a graph is built (#13, PR #114). `relatitor_core::settings` stores a per-database assignment, where assigning a taken slot swaps (#7, PR #106). The graph does not read the saved assignment yet (#30). NVL 2.1.2 draws node caption text itself, so the inks `--k1` to `--k8` are not used on the graph; checking caption contrast on each slot is part of #123.
- 2026-12-11, the slot numbering is settled (issue #137). A settings `ColourSlot` is 0 to 7, the same numbers as the graph model's slots; the neutral is `LABEL_SLOTS` (8), which no settings slot maps to. `ColourSlot::graph_slot` and `ColourSlot::from_graph_slot` convert, and a test covers every slot and the neutral. The assignment is saved per database in the settings store (ADR-0051).
- 2026-12-12, the Query result's graph (issue #24) assigns slots per result, by node count in that result, ties by name; a node takes its first label's slot. The saved per-database assignment is still not read, so a label can change colour between two results with different label mixes.
- 2026-12-12, the saved assignment is read and used (issue #30). When a database first shows a graph and its catalog has loaded, labels without a saved slot take the free slots by node count in the catalog, then by name, unknown counts last; a saved slot never moves, and a label the user made neutral stays neutral. The graph, the legend and the table's chips take the saved slots, so hiding a label or a result without it changes no other colour. Colour by a property applies to one label at a time: at most five values take slots 1 to 5 by frequency and the rest are Other in the neutral, or numbers take the four steps of the amounts scale; every other node is drawn in the neutral meanwhile, and a legend is always shown.
- 2026-12-12, while one label is coloured by a property the other labels keep their slots (owner decision, issue #156); groups take first the slots no other label in view uses, then the least used, and the legend shows the groups and the label colours as two named parts (#279).
- 2026-12-12, the owner confirmed that label slots are given per result in node-count order, that a label already coloured never moves, that a click on a legend chip selects that label's nodes, and that nodes without a value count in an "Other" chip in both legends (issue #156).
