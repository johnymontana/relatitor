CREATE VECTOR INDEX statement_embedding FOR (s:Statement) ON (s.embedding)
OPTIONS {indexConfig: {`vector.dimensions`: 4, `vector.similarity_function`: 'cosine'}};

CREATE (s:Statement {
  id: 'S-1', text: 'Keep the legacy download endpoint available through 2.4',
  project: 'Exporter', release: '2.4', date: date('2026-12-01'),
  embedding: vector([0.5, 1.0, 0.5, -0.5], 4, FLOAT32)
}),
(m:Message {id: 'M-8', text: 'D-17 confirms that the exporter still uses the legacy download endpoint.'}),
(d:Decision {
  id: 'D-17', text: 'Keep the legacy download endpoint available through 2.4',
  project: 'Exporter', release: '2.4', date: date('2026-11-30')
}),
(other:Message {id: 'M-9', text: 'Review the site navigation after launch.'}),
(s)-[:EXTRACTED_FROM]->(m)-[:CITES]->(d),
(s)-[:MENTIONS]->(other);
