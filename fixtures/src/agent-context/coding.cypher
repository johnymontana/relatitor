CREATE (t:Task {
  id: 'T-42', title: 'Remove export API in 2.4', status: 'Open',
  project: 'Exporter', release: '2.4', date: date('2026-12-02')
}),
(:Note {text: 'Check the migration guide before closing this task.'})-[:ABOUT]->(t);
