// The link from Earth points back to the book. Two books share an ISBN
// and a third lacks one. Only the final vector has a different dimension.
CREATE (b:Book {title: 'Red Mars', isbn: '9780553560732', pages: 512,
                available: true, catalogued: date('2024-03-01'),
                embedding: vector([1.0, 0.0], 2, FLOAT32)})
  -[:SET_IN]->(:Place {name: 'Mars'}),
  (b)<-[:SET_IN]-(:Place {name: 'Earth'});
CREATE (:Book {title: 'Duplicate', isbn: '9780553560732',
               embedding: vector([0.0, 1.0], 2, FLOAT32)});
CREATE (:Book {title: 'Unknown', embedding: vector([1.0, 0.0, 0.0], 3, FLOAT32)});
