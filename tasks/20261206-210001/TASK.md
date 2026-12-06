# Incremental core

- STATUS: CLOSED
- PRIORITY: 90
- TAGS: release

0.1.0. Arena of nodes with u32 ids; recompute heap (height buckets,
intrusive lists) and adjust-heights heap; var, const, map..map4, array_fold,
unordered_array_fold with F_inverse/Update and full compute every n changes,
freeze, bind with scopes and rhs invalidation, if_, join; observers
Created/InUse/Disallowed/Unlinked; node and observer on-update handlers with
the reference event state machine and ordering; sets during stabilization
applied after it; can-recompute-now and min-height shortcuts; nine
statistics counters. Handles are Rc; a dropped handle queues the node, freed
at stabilize boundaries when unnecessary and outside any live scope; ids
carry a generation.

Verified line for line against the reference: tests/golden.txt, 1001 seeded
random programs over 19 ops, 93k trace lines (observer values, update
events, statistics per stabilize, error messages); 100000 more programs
(9.3M lines) by make sweep. Two bugs found that way, pinned in
tests/regress.txt: a freed bind's lhs-change id read through a dead scope,
and an unnecessary node pushed on the heap during invalidity propagation (the
reference crashes there too). 10/11 hand mutants killed, 1 equivalent.

M4, Rust vs reference, ns per stabilize: chain of 1000 maps 19045 vs 23836,
10k-var sum 80 vs 149, 1000-level book with 10 sets 744 vs 1214, bind flip
over 10 maps 2070 vs 1830, create/observe/drop 382 vs 1176.
