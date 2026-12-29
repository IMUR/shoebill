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

# ---- Birdcall satellite microphone firmware (ESP32-C5 + ESP-IDF v6.1) ----
# cargo build / make pi never touch these targets or need ESP-IDF.

BIRDCALL_DIR := birdcall
BIRDCALL_IDF_PATH ?= $(HOME)/esp/esp-idf
BIRDCALL_IDF_TOOLS_PATH ?= $(HOME)/.espressif
BIRDCALL_SIGN_KEY ?= $(HOME)/.shoebill-keys/birdcall-signing-rsa3072.pem
BIRDCALL_HOST_CXX ?= g++
BIRDCALL_HOST_FLAGS := -std=c++17 -O2 -fno-exceptions -fno-rtti -Wall -Wextra -Werror -I$(BIRDCALL_DIR)
BIRDCALL_HOST_BUILD := $(BIRDCALL_DIR)/.host-build
BIRDCALL_IDF_RUN := IDF_PATH="$(BIRDCALL_IDF_PATH)" IDF_TOOLS_PATH="$(BIRDCALL_IDF_TOOLS_PATH)" BIRDCALL_DIR="$(abspath $(BIRDCALL_DIR))" bash -c '. "$$IDF_PATH/export.sh" >/dev/null 2>&1 && cd "$$BIRDCALL_DIR" && exec "$$@"' --

.PHONY: birdcall birdcall-test birdcall-release

birdcall-test: ## host desktop tests for PDM filter, framing, PCM gain, and link protocol
	mkdir -p $(BIRDCALL_HOST_BUILD)
	$(BIRDCALL_HOST_CXX) $(BIRDCALL_HOST_FLAGS) $(BIRDCALL_DIR)/tests/pdm_filter_test.cpp -o $(BIRDCALL_HOST_BUILD)/pdm_filter_test
	$(BIRDCALL_HOST_CXX) $(BIRDCALL_HOST_FLAGS) $(BIRDCALL_DIR)/tests/pdm_framer_test.cpp -o $(BIRDCALL_HOST_BUILD)/pdm_framer_test
	$(BIRDCALL_HOST_CXX) $(BIRDCALL_HOST_FLAGS) $(BIRDCALL_DIR)/tests/link_proto_test.cpp $(BIRDCALL_DIR)/proto/link_proto.cpp $(BIRDCALL_DIR)/proto/sha256.cpp -o $(BIRDCALL_HOST_BUILD)/link_proto_test
	$(BIRDCALL_HOST_BUILD)/pdm_filter_test
	$(BIRDCALL_HOST_BUILD)/pdm_framer_test
	$(BIRDCALL_HOST_BUILD)/link_proto_test

birdcall: ## build signed ESP32-C5 firmware with ESP-IDF (key from BIRDCALL_SIGN_KEY, never committed)
	@test -f "$(BIRDCALL_SIGN_KEY)" || { echo "missing signing key: $(BIRDCALL_SIGN_KEY) (see birdcall/README.md)"; exit 1; }
	@printf 'CONFIG_SECURE_BOOT_SIGNING_KEY="%s"\n' "$(abspath $(BIRDCALL_SIGN_KEY))" > $(BIRDCALL_DIR)/sdkconfig.key
	@# Remove generated sdkconfig so sdkconfig.defaults edits always apply reproducibly.
	@rm -f $(BIRDCALL_DIR)/sdkconfig
	@mkdir -p $(abspath $(BIRDCALL_DIR))/build/.tmp
	TMPDIR="$(abspath $(BIRDCALL_DIR))/build/.tmp" $(BIRDCALL_IDF_RUN) idf.py -D "SDKCONFIG_DEFAULTS=sdkconfig.defaults;sdkconfig.key;sdkconfig.development" build

birdcall-release: ## build signed production image without USB bench code; write versioned binary + manifest JSON
	@test -f "$(BIRDCALL_SIGN_KEY)" || { echo "missing signing key: $(BIRDCALL_SIGN_KEY) (see birdcall/README.md)"; exit 1; }
	@printf 'CONFIG_SECURE_BOOT_SIGNING_KEY="%s"\n' "$(abspath $(BIRDCALL_SIGN_KEY))" > $(BIRDCALL_DIR)/sdkconfig.key
	@rm -f $(BIRDCALL_DIR)/sdkconfig.release-out
	@mkdir -p $(abspath $(BIRDCALL_DIR))/build-release/.tmp $(BIRDCALL_DIR)/dist
	TMPDIR="$(abspath $(BIRDCALL_DIR))/build-release/.tmp" $(BIRDCALL_IDF_RUN) idf.py -B build-release -D "SDKCONFIG=sdkconfig.release-out" -D "SDKCONFIG_DEFAULTS=sdkconfig.defaults;sdkconfig.key;sdkconfig.release" build
	$(BIRDCALL_IDF_RUN) python3 $(abspath $(BIRDCALL_DIR))/tools/pack_release.py "$(abspath $(BIRDCALL_SIGN_KEY))" "$(abspath $(BIRDCALL_DIR))/build-release/birdcall.bin" "$(abspath $(BIRDCALL_DIR))/dist"
