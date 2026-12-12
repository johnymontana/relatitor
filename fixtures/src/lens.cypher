// Fixture `lens`: what the M2 lenses need and the other fixtures lack (issue #335).
// - City.location   POINT: eleven WGS-84 points and one Cartesian point,
//                   point({x: 3.0, y: 4.0}), on the same property (a place
//                   that cannot be mapped). No point index.
// - ROAD            City to City: a chain through all twelve cities and three
//                   shortcuts, so place-to-place paths of three roads and more
//                   exist. ROAD.km a float, ROAD.opened a DATE (a dated
//                   relationship property).
// - Record.noted    a date stored as text: eighteen ISO dates ('2020-01-01')
//                   and six that do not parse ('spring 2024', '31/02/2024',
//                   '2024-13-01', '2023-02-29', 'n.d.' and the empty string)
// - Record.year     an integer year; Record.on a DATE; Record -ABOUT-> City
// - Member          2000 nodes joined by LINKS, i to (i + 1) % 2000 and i to
//                   (i * 5 + 3) % 2000: one connected graph, no self loops,
//                   no repeated pair. Large enough that NVL's force layout
//                   takes longer than the 3 s render check (issue #293).
// - Hub             one node with 125 IN_HUB neighbours (more than 100)
// City 12, Record 24, Member 2000, Hub 1: 2037 nodes.
// ROAD 14, ABOUT 24, LINKS 4000, IN_HUB 125: 4163 relationships.
// Deterministic. Built by scripts/build-fixtures.sh.

UNWIND [
  {id: 0, name: 'Porto', lat: 41.1579, lon: -8.6291},
  {id: 1, name: 'Coimbra', lat: 40.2033, lon: -8.4103},
  {id: 2, name: 'Lisbon', lat: 38.7223, lon: -9.1393},
  {id: 3, name: 'Evora', lat: 38.5714, lon: -7.9135},
  {id: 4, name: 'Badajoz', lat: 38.8794, lon: -6.9707},
  {id: 5, name: 'Merida', lat: 38.9161, lon: -6.3437},
  {id: 6, name: 'Caceres', lat: 39.4753, lon: -6.3724},
  {id: 7, name: 'Salamanca', lat: 40.9701, lon: -5.6635},
  {id: 8, name: 'Avila', lat: 40.6565, lon: -4.6818},
  {id: 9, name: 'Segovia', lat: 40.9429, lon: -4.1088},
  {id: 10, name: 'Madrid', lat: 40.4168, lon: -3.7038}
] AS city
CREATE (:City {
  id: city.id,
  name: city.name,
  location: point({latitude: city.lat, longitude: city.lon})
});

// The one place on a plane, not on the globe.
CREATE (:City {id: 11, name: 'Gridtown', location: point({x: 3.0, y: 4.0})});

// The chain 0 -> 1 -> ... -> 11, then the shortcuts 0 -> 4, 3 -> 7, 5 -> 10.
UNWIND [
  {a: 0, b: 1, km: 121.5}, {a: 1, b: 2, km: 203.0}, {a: 2, b: 3, km: 134.2},
  {a: 3, b: 4, km: 98.7}, {a: 4, b: 5, km: 61.3}, {a: 5, b: 6, km: 72.9},
  {a: 6, b: 7, km: 210.4}, {a: 7, b: 8, km: 108.1}, {a: 8, b: 9, km: 66.6},
  {a: 9, b: 10, km: 91.8}, {a: 10, b: 11, km: 5.0},
  {a: 0, b: 4, km: 402.3}, {a: 3, b: 7, km: 389.0}, {a: 5, b: 10, km: 340.5}
] AS road
MATCH (a:City {id: road.a}), (b:City {id: road.b})
CREATE (a)-[:ROAD {
  km: road.km,
  opened: date({year: 1990 + road.a * 2 + road.b % 3, month: 1 + (road.a * 5 + road.b) % 12, day: 1 + (road.b * 7) % 28})
}]->(b);

// 24 records. Every fourth one (3, 7, 11, 15, 19, 23) has a text date that
// does not parse; the others hold the record's date as ISO text.
UNWIND range(0, 23) AS i
WITH i, date({year: 2020 + i / 6, month: 1 + (i * 5) % 12, day: 1 + (i * 3) % 28}) AS on
CREATE (:Record {
  id: i,
  title: 'Record ' + toString(i),
  on: on,
  year: on.year,
  noted: CASE WHEN i % 4 = 3
    THEN ['spring 2024', '31/02/2024', '2024-13-01', '2023-02-29', 'n.d.', ''][i / 4]
    ELSE toString(on) END
});

// Each record is about city i % 12.
MATCH (r:Record), (c:City)
WHERE c.id = r.id % 12
CREATE (r)-[:ABOUT]->(c);

UNWIND range(0, 1999) AS i
CREATE (:Member {id: i, name: 'Member ' + toString(i)});

// Two links from each member: to the next one round the ring, and to
// (i * 5 + 3) % 2000. Neither lands on the member itself or repeats the
// first: 4 * i is never 1997 or 1998 modulo 2000. The members are taken in
// id order into a list, so each link is found by position, not by a scan.
MATCH (m:Member)
WITH m ORDER BY m.id
WITH collect(m) AS members
UNWIND range(0, 1999) AS i
UNWIND [(i + 1) % 2000, (i * 5 + 3) % 2000] AS j
WITH members[i] AS a, members[j] AS b
CREATE (a)-[:LINKS]->(b);

CREATE (:Hub {name: 'Hub'});

// 125 members, those whose id is a multiple of 16, belong to the hub.
MATCH (m:Member), (h:Hub)
WHERE m.id % 16 = 0
CREATE (m)-[:IN_HUB]->(h);
