## Release v0.2.0

- Expert nodes: `State::expert`, `add_dependency` with an on-change
  callback, `remove_dependency`, `make_stale` and `invalidate`;
  `expert::Node` and `expert::Dep`. Checked against OCaml Incremental by
  `make golden` (`tests/golden_expert.txt`) and `make sweep`.
- `Incr::downgrade` and `Weak`, a handle that does not keep its node alive.

## Release v0.1.0

- Initial release: `State` with `var`, `constant`, `map` to `map4`, `both`,
  `bind`, `bind2`, `join`, `if_`, `freeze`, `array_fold`, `all`,
  `unordered_array_fold` and `sum`; observers; node and observer on-update
  handlers; `Cutoff`, Never by default; stabilization statistics; nodes freed
  when unreferenced and unnecessary.
