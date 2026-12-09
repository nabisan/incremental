SWITCH ?= $(HOME)/Development/bonsai-webui
DUNE = cd tests/ocaml && opam exec --switch=$(SWITCH) -- dune build --root . --profile release
GEN = tests/ocaml/_build/default/golden.exe
FROM ?= 1000
N ?= 20000

check:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo test
	RUSTDOCFLAGS="-D warnings" cargo doc --no-deps

golden:
	$(DUNE) ./golden.exe
	{ $(GEN) 0 1000; for s in 4231; do $(GEN) $$s 1; done; } 2>/dev/null > tests/golden.txt
	$(GEN) 0 1000 1 2>/dev/null > tests/golden_expert.txt

sweep:
	$(DUNE) ./golden.exe
	mkdir -p target
	$(GEN) $(FROM) $(N) 2>/dev/null > target/sweep.txt
	INCR_GOLDEN=target/sweep.txt cargo test --release --test golden
	$(GEN) $(FROM) $(N) 1 2>/dev/null > target/sweep.txt
	INCR_GOLDEN=target/sweep.txt cargo test --release --test golden

bench:
	cargo bench --bench incremental
	$(DUNE) ./bench.exe
	tests/ocaml/_build/default/bench.exe

.PHONY: check golden sweep bench
