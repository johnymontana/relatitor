// Fixture `basic`: three labels, three relationship types, a range index and
// a uniqueness constraint. 50 nodes, 120 relationships. Deterministic: no
// rand(), no timestamps. Built by scripts/build-fixtures.sh.

CREATE CONSTRAINT person_id_unique FOR (p:Person) REQUIRE p.id IS UNIQUE;

CREATE INDEX company_name FOR (c:Company) ON (c.name);

// 10 cities
UNWIND [
  {name: 'Lisbon', country: 'Portugal'},
  {name: 'Nairobi', country: 'Kenya'},
  {name: 'Tokyo', country: 'Japan'},
  {name: 'Sydney', country: 'Australia'},
  {name: 'Sao Paulo', country: 'Brazil'},
  {name: 'Reykjavik', country: 'Iceland'},
  {name: 'Toronto', country: 'Canada'},
  {name: 'Mumbai', country: 'India'},
  {name: 'Berlin', country: 'Germany'},
  {name: 'Santiago', country: 'Chile'}
] AS city
CREATE (:City {name: city.name, country: city.country});

// 10 companies
UNWIND range(0, 9) AS i
CREATE (:Company {
  id: i,
  name: ['Alder', 'Birch', 'Cedar', 'Dogwood', 'Elm', 'Fir', 'Ginkgo', 'Hazel', 'Ivy', 'Juniper'][i] + ' Works',
  founded: 1990 + i * 3
});

// 30 people
UNWIND range(0, 29) AS i
CREATE (:Person {
  id: i,
  name: 'Person ' + CASE WHEN i < 10 THEN '0' ELSE '' END + toString(i),
  age: 22 + (i * 7) % 40,
  active: i % 4 <> 0
});

// 30 WORKS_AT: person i works at company i % 10
MATCH (p:Person), (c:Company)
WHERE c.id = p.id % 10
CREATE (p)-[:WORKS_AT {since: 2010 + p.id % 12}]->(c);

// 30 LIVES_IN: person i lives in the city at position (i * 3) % 10
MATCH (p:Person)
WITH p, ['Lisbon', 'Nairobi', 'Tokyo', 'Sydney', 'Sao Paulo', 'Reykjavik', 'Toronto', 'Mumbai', 'Berlin', 'Santiago'][(p.id * 3) % 10] AS cityName
MATCH (c:City {name: cityName})
CREATE (p)-[:LIVES_IN]->(c);

// 60 KNOWS: person i knows persons (i + 1) % 30 and (i + 7) % 30
MATCH (a:Person), (b:Person)
WHERE b.id = (a.id + 1) % 30 OR b.id = (a.id + 7) % 30
CREATE (a)-[:KNOWS {weight: toFloat((a.id + b.id) % 10) / 10.0}]->(b);
