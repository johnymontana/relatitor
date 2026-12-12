// Fixture `findings`: a small graph with the catalog-level problems the
// Overview reports (issue #18, ADR-0041).
// - Range index `ghost_name` on `:Ghost(name)`: no node has the label.
// - Existence constraint `phantom_id_exists` on `:Phantom(id)`: no node has
//   the label.
// - `Reading` (30 nodes) has no index at all.
// - Vector index `sensor_embedding` on `:Sensor(embedding)` declares 4
//   dimensions; two of the six sensors store 3.
// - `Station` (4 nodes) has range index `station_name`.
// 40 nodes, 60 relationships. Deterministic: no rand(), no timestamps. Built
// by scripts/build-fixtures.sh.

CREATE INDEX ghost_name FOR (g:Ghost) ON (g.name);

CREATE CONSTRAINT phantom_id_exists FOR (p:Phantom) REQUIRE p.id IS NOT NULL;

CREATE INDEX station_name FOR (s:Station) ON (s.name);

CREATE VECTOR INDEX sensor_embedding FOR (s:Sensor) ON (s.embedding)
OPTIONS {indexConfig: {`vector.dimensions`: 4, `vector.similarity_function`: 'cosine'}};

// 4 stations
UNWIND ['North', 'East', 'South', 'West'] AS name
CREATE (:Station {name: name});

// 6 sensors, two at each of the first three stations: 6 AT relationships.
// Sensors 4 and 5 store 3-dimensional vectors under the 4-dimensional index.
UNWIND range(0, 5) AS i
MATCH (s:Station {name: ['North', 'East', 'South'][i % 3]})
CREATE (s)<-[:AT]-(:Sensor {
  id: i,
  embedding: CASE WHEN i < 4
    THEN vector([toFloat(i), 1.0, 0.5, 0.25], 4, FLOAT32)
    ELSE vector([toFloat(i), 1.0, 0.5], 3, FLOAT32)
  END
});

// 30 readings, five per sensor: 30 FROM relationships.
UNWIND range(0, 29) AS i
MATCH (s:Sensor {id: i % 6})
CREATE (s)<-[:FROM]-(:Reading {seq: i, value: toFloat(i % 7) / 2.0});

// Each reading links to the next reading of the same sensor: 24 NEXT
// relationships.
MATCH (a:Reading), (b:Reading)
WHERE b.seq = a.seq + 6
CREATE (a)-[:NEXT]->(b);
