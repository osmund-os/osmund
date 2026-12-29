BLOOD ?= $(shell command -v blood 2>/dev/null || echo $(HOME)/.local/opt/blood-0.0.26/blood)
CC ?= clang
WAYLAND_PROTOCOLS ?= /usr/share/wayland-protocols
XDG_SHELL_XML ?= $(WAYLAND_PROTOCOLS)/stable/xdg-shell/xdg-shell.xml

GEN_DIR := csrc/gen
BUILD_DIR := build
BIN := $(BUILD_DIR)/osmund-wm-blood
BIN_OPTZ := $(BUILD_DIR)/osmund-wm-blood-optz
CLIENT_BIN := $(BUILD_DIR)/wl-bench-client

.PHONY: all proto check lint test build build-optz client bench clean

all: build client

proto: $(GEN_DIR)/xdg-shell-server-protocol.h $(GEN_DIR)/xdg-shell-client-protocol.h $(GEN_DIR)/xdg-shell-protocol.c

$(GEN_DIR)/xdg-shell-server-protocol.h: $(XDG_SHELL_XML)
	@mkdir -p $(GEN_DIR)
	wayland-scanner server-header $< $@

$(GEN_DIR)/xdg-shell-client-protocol.h: $(XDG_SHELL_XML)
	@mkdir -p $(GEN_DIR)
	wayland-scanner client-header $< $@

$(GEN_DIR)/xdg-shell-protocol.c: $(XDG_SHELL_XML)
	@mkdir -p $(GEN_DIR)
	wayland-scanner private-code $< $@

check: proto
	$(BLOOD) check

lint: proto
	$(BLOOD) lint

test: proto
	$(BLOOD) test

build: proto
	@mkdir -p $(BUILD_DIR)
	$(BLOOD) build --release --opt 3 -o $(BIN)

build-optz: proto
	@mkdir -p $(BUILD_DIR)
	$(BLOOD) build --release --opt z -o $(BIN_OPTZ)

client: proto
	@mkdir -p $(BUILD_DIR)
	$(CC) -O2 -Wall -Wextra -I$(GEN_DIR) bench/wl_bench_client.c $(GEN_DIR)/xdg-shell-protocol.c -o $(CLIENT_BIN) -lwayland-client

bench: build build-optz client
	python3 bench/run_benchmark.py

clean:
	rm -rf $(BUILD_DIR)
