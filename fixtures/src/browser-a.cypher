// Node 2 is Earth. Keep the creation order in sync with browser-catalogues.json.
CREATE (b:Book {title: 'Red Mars', isbn: '9780553560732', pages: 512,
                embedding: vector([1.0, 0.0], 2, FLOAT32)})
  -[:SET_IN]->(:Place {name: 'Mars'}),
  (b)-[:SET_IN]->(:Place {name: 'Earth'});
