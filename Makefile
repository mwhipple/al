CARGO = cargo

all: check cargo-run
.PHONY: all

cargo-%: ; $(CARGO) $(*) $(CARGO_CMD_OPTS)

check: cargo-check cargo-test ;
.PHONY: check

# The specifications. `check` reaches these too, through `cargo test`, which
# runs every test target; this target exists so the suite can be run on its own.
spec: ; $(CARGO) test --test specs $(CARGO_CMD_OPTS)
.PHONY: spec
