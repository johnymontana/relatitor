// Fixture `document`: the document shape.
// - one Document
// - ten Chunk nodes, each (Chunk)-[:FROM_DOCUMENT]->(Document), in order by
//   (Chunk)-[:NEXT_CHUNK]->(Chunk)
// - six Entity nodes, each (Entity)-[:FROM_CHUNK]->(Chunk) for the chunks
//   that mention it
// 17 nodes, 33 relationships. Deterministic. Built by scripts/build-fixtures.sh.

CREATE (:Document {
  id: 'doc-1',
  title: 'Notes on a river survey',
  url: 'https://example.org/documents/river-survey',
  chunkCount: 10
});

UNWIND range(0, 9) AS n
MATCH (d:Document {id: 'doc-1'})
CREATE (:Chunk {
  id: 'doc-1-' + toString(n),
  index: n,
  text: [
    'The survey team met at the north bridge before dawn and checked the boats.',
    'Water levels at the first gauge were lower than the spring average.',
    'Near the mill the river widens and the current slows over gravel beds.',
    'Herons were seen on the east bank; the team counted eleven nests.',
    'Samples taken below the mill showed clear water and little sediment.',
    'At noon the team stopped at the old ferry landing to record the depth.',
    'The second gauge, past the ferry landing, matched last year within a few centimetres.',
    'Downstream of the weir the banks are reinforced with stone from the quarry.',
    'The quarry road crosses the river on a low bridge that floods in winter.',
    'The survey ended at the estuary, where the river meets the tide.'
  ][n]
})-[:FROM_DOCUMENT]->(d);

// 9 NEXT_CHUNK relationships: chunk n -> chunk n + 1.
MATCH (a:Chunk), (b:Chunk)
WHERE b.index = a.index + 1
CREATE (a)-[:NEXT_CHUNK]->(b);

// 6 entities and the chunks that mention them (14 FROM_CHUNK relationships).
UNWIND [
  {name: 'north bridge', type: 'Place', chunks: [0]},
  {name: 'mill', type: 'Place', chunks: [2, 4]},
  {name: 'heron', type: 'Species', chunks: [3]},
  {name: 'ferry landing', type: 'Place', chunks: [5, 6]},
  {name: 'quarry', type: 'Place', chunks: [7, 8]},
  {name: 'river', type: 'Waterway', chunks: [1, 2, 4, 6, 8, 9]}
] AS e
CREATE (entity:Entity {name: e.name, type: e.type})
WITH entity, e
UNWIND e.chunks AS n
MATCH (c:Chunk {index: n})
CREATE (entity)-[:FROM_CHUNK]->(c);
