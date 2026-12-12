// Fixture `typed`: values a type profiler has to recognise (ADR-0020).
// - Event.on        DATE, monthly over 2024 and 2025 with no events from
//                   July to October 2024 (the obvious gap)
// - Event.startsAt  ZONED DATETIME in eight named time zones
// - Event.reported  a date stored as text ('2024-01-08')
// - Event.year      an integer year
// - Event.code      mixed types: an integer (year * 100 + month) in even
//                   months, a string ('EV-' and the event id) in odd ones
// - Event.url       a URL
// - Event.summary   long text (over 500 characters)
// - Place.location  POINT (WGS-84) in eight countries, with a point index
// - Place.url       a URL; Place.image an image URL
// 28 nodes, 20 relationships. Deterministic. Built by scripts/build-fixtures.sh.

CREATE POINT INDEX place_location FOR (p:Place) ON (p.location);

UNWIND [
  {id: 0, name: 'Lisbon', country: 'Portugal', lat: 38.7223, lon: -9.1393},
  {id: 1, name: 'Nairobi', country: 'Kenya', lat: -1.2921, lon: 36.8219},
  {id: 2, name: 'Tokyo', country: 'Japan', lat: 35.6762, lon: 139.6503},
  {id: 3, name: 'Sydney', country: 'Australia', lat: -33.8688, lon: 151.2093},
  {id: 4, name: 'Sao Paulo', country: 'Brazil', lat: -23.5505, lon: -46.6333},
  {id: 5, name: 'Reykjavik', country: 'Iceland', lat: 64.1466, lon: -21.9426},
  {id: 6, name: 'Toronto', country: 'Canada', lat: 43.6532, lon: -79.3832},
  {id: 7, name: 'Mumbai', country: 'India', lat: 19.0760, lon: 72.8777}
] AS place
CREATE (:Place {
  id: place.id,
  name: place.name,
  country: place.country,
  location: point({latitude: place.lat, longitude: place.lon}),
  url: 'https://example.org/places/' + toLower(replace(place.name, ' ', '-')),
  image: 'https://example.org/images/' + toLower(replace(place.name, ' ', '-')) + '.jpg'
});

// 20 events: month offsets 0..23 from January 2024, skipping offsets 6..9.
UNWIND [m IN range(0, 23) WHERE m < 6 OR m >= 10] AS m
WITH m,
     2024 + m / 12 AS y,
     m % 12 + 1 AS mo,
     1 + (m * 7) % 27 AS d,
     ['Europe/Lisbon', 'Africa/Nairobi', 'Asia/Tokyo', 'Australia/Sydney',
      'America/Sao_Paulo', 'Atlantic/Reykjavik', 'America/Toronto', 'Asia/Kolkata'][m % 8] AS tz
CREATE (:Event {
  id: m,
  title: 'Event ' + toString(y) + '-' + CASE WHEN mo < 10 THEN '0' ELSE '' END + toString(mo),
  on: date({year: y, month: mo, day: d}),
  startsAt: datetime({year: y, month: mo, day: d, hour: 9 + m % 8, minute: (m * 5) % 60, timezone: tz}),
  reported: toString(date({year: y, month: mo, day: d}) + duration({days: 7})),
  year: y,
  code: CASE WHEN mo % 2 = 0 THEN y * 100 + mo ELSE 'EV-' + toString(m) END,
  url: 'https://example.org/events/' + toString(m),
  summary: 'This is a deliberately long summary for event ' + toString(m) + '. '
    + 'It exists so that a table can show that long text is folded rather than drawn in full, '
    + 'and so that a reader view has a paragraph to lay out. '
    + 'The sentences carry no meaning beyond their length: they describe a meeting that was held, '
    + 'the people who came, what was discussed and what was agreed at the end of the day. '
    + 'A second paragraph would say the same again in other words, and a third would add a note '
    + 'on what is still open, who will follow it up and when the group expects to meet again. '
    + 'None of this is real data; all of it is fixed so that every build produces the same values.'
});

// Each event is held in place m % 8.
MATCH (e:Event), (p:Place)
WHERE p.id = e.id % 8
CREATE (e)-[:HELD_IN]->(p);
