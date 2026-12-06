CARGO = cargo

all: check cargo-run
.PHONY: all

cargo-%: ; $(CARGO) $(*) $(CARGO_CMD_OPTS)

check: cargo-check cargo-test ;
.PHONY: check