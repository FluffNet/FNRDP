CMAKE ?= cmake
BUILD_DIR ?= build
PREFIX ?= /usr
DESTDIR ?=
JOBS ?= $(shell nproc)

ifneq ($(shell uname -s),Linux)
$(error FNRDP can only be built on Fluff Linux/Arch Linux)
endif

.PHONY: all build check fakeroot install

all: build

build:
	$(CMAKE) -S . -B "$(BUILD_DIR)" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$(PREFIX)"
	$(CMAKE) --build "$(BUILD_DIR)" --parallel "$(JOBS)"

check: build
	ctest --test-dir "$(BUILD_DIR)" --output-on-failure

fakeroot: build
	sh scripts/prepare-fakeroot.sh "$(abspath $(BUILD_DIR))" "$(CMAKE)"

install: build
	DESTDIR="$(DESTDIR)" $(CMAKE) --install "$(BUILD_DIR)" --prefix "$(PREFIX)"
