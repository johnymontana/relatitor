// The offline demo makes the product name explicit for local text search.
// The original test fixture leaves this match to search by meaning.
MATCH (d:Decision) SET d.text = 'Export API · ' + d.text;
