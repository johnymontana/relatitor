// Fixture `vectors`: one label, Item, with
// - Item.embedding      dense VECTOR<FLOAT32>(8), with a cosine vector index
// - Item.embeddingList  the same values stored as LIST<FLOAT>
// - one sparse vector (a single non-zero coordinate) and one all-zero vector
// - Item.text           short text, with a fulltext index
// 20 nodes, 0 relationships. Deterministic. Built by scripts/build-fixtures.sh.

CREATE VECTOR INDEX item_embedding FOR (i:Item) ON (i.embedding)
OPTIONS {indexConfig: {`vector.dimensions`: 8, `vector.similarity_function`: 'cosine'}};

CREATE FULLTEXT INDEX item_text FOR (i:Item) ON EACH [i.text];

// 18 dense items. Coordinate k of item n is
// ((n * (k + 3) + k * k + (n % 3) * 4) % 11 - 5) / 5, a fixed value in [-1, 1].
// Each item is tagged with a group, n % 3.
UNWIND range(0, 17) AS n
WITH n, [k IN range(0, 7) | toFloat((n * (k + 3) + k * k + (n % 3) * 4) % 11 - 5) / 5.0] AS coords
CREATE (:Item {
  id: n,
  name: 'Item ' + CASE WHEN n < 10 THEN '0' ELSE '' END + toString(n),
  group: ['red', 'green', 'blue'][n % 3],
  text: 'Item ' + toString(n) + ' belongs to the ' + ['red', 'green', 'blue'][n % 3]
    + ' group and is described by ' + ['apples', 'forests', 'oceans'][n % 3] + ' and '
    + ['stone', 'glass', 'paper', 'wool', 'iron', 'clay'][n % 6] + '.',
  embedding: vector(coords, 8, FLOAT32),
  embeddingList: coords,
  kind: 'dense'
});

// One sparse vector: a single non-zero coordinate.
WITH [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0] AS coords
CREATE (:Item {
  id: 18,
  name: 'Item 18',
  group: 'sparse',
  text: 'Item 18 is sparse: only one of its coordinates is not zero.',
  embedding: vector(coords, 8, FLOAT32),
  embeddingList: coords,
  kind: 'sparse'
});

// One all-zero vector: it has no direction, so cosine similarity is undefined.
WITH [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] AS coords
CREATE (:Item {
  id: 19,
  name: 'Item 19',
  group: 'zero',
  text: 'Item 19 is the zero vector: every coordinate is zero.',
  embedding: vector(coords, 8, FLOAT32),
  embeddingList: coords,
  kind: 'zero'
});
