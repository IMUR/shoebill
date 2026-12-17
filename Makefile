# shoebill build shortcuts. See README.md.

PI_TARGET := aarch64-unknown-linux-musl

.PHONY: ui build test pi clean

ui:            ## build the web UI into web/dist (embedded into the binary)
	cd web && npm ci && npm run build

build: ui      ## release binary for this machine
	cargo build --release

test:          ## unit tests
	cargo test

pi: ui         ## static aarch64 binary for the Raspberry Pi (needs cargo-zigbuild)
	cargo zigbuild --release --target $(PI_TARGET)
	@ls -lh target/$(PI_TARGET)/release/shoebill

clean:
	cargo clean
	rm -rf web/dist web/node_modules demo-data
