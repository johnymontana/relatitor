// Node 2 is Mars (Planet). The same book has a different page count.
CREATE (b:Book {title: 'Red Mars', isbn: '9780553560732', pages: 528,
                embedding: vector([1.0, 0.0], 2, FLOAT32)})
  -[:SET_IN]->(:Place {name: 'Mars'}),
  (b)-[:SET_IN]->(:Place {name: 'Mars (Planet)'}),
  (b)-[:SET_IN]->(:Place {name: 'Earth'});
