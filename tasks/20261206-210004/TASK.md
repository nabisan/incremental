# One allocation per map node

- STATUS: OPEN
- PRIORITY: 30
- TAGS:

A map node allocates its slot box, its closure box and its handle Rc. Bind
flip is 2070 vs 1830 ns against the reference; 40% of it is malloc and free.
Make the slot generic over the closure so slot and closure share one box.
