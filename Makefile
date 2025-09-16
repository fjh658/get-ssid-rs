# -----------------------------------------------------------------------------
# Makefile — macOS-only Rust builds: arm64, x86_64, and universal (lipo)
#
# This Makefile intentionally strips all non-macOS logic.
# It does NOT use `.cargo/config.toml`; flags are passed via env vars.
# -----------------------------------------------------------------------------

# -----------------------------------------------------------------------------
# Configurable Binary Name
# -----------------------------------------------------------------------------
BIN_NAME ?= get-ssid-rust

# -----------------------------------------------------------------------------
# Tooling
# -----------------------------------------------------------------------------
CARGO ?= cargo
LIPO  ?= lipo
STRIP ?= strip
RUSTUP ?= rustup

# -----------------------------------------------------------------------------
# Target Triples
# -----------------------------------------------------------------------------
MAC_ARM64  := aarch64-apple-darwin
MAC_X86_64 := x86_64-apple-darwin

# -----------------------------------------------------------------------------
# Output Paths
# -----------------------------------------------------------------------------
MAC_ARM_BIN       := target/$(MAC_ARM64)/release/$(BIN_NAME)
MAC_X86_BIN       := target/$(MAC_X86_64)/release/$(BIN_NAME)
MAC_UNIVERSAL_BIN := target/universal-macos/$(BIN_NAME)

# -----------------------------------------------------------------------------
# macOS deployment target
# -----------------------------------------------------------------------------
MACOS_DEPLOY_TARGET ?= 11.0
MAC_BUILD_ENV := RUSTFLAGS="-C link-arg=-mmacosx-version-min=$(MACOS_DEPLOY_TARGET)" MACOSX_DEPLOYMENT_TARGET=$(MACOS_DEPLOY_TARGET)

# -----------------------------------------------------------------------------
# Phony Targets
# -----------------------------------------------------------------------------
.PHONY: all clean mac universal prereqs-mac

# -----------------------------------------------------------------------------
# Default: build everything (mac slices + universal)
# -----------------------------------------------------------------------------
all: mac universal

# -----------------------------------------------------------------------------
# macOS prerequisites
# -----------------------------------------------------------------------------
prereqs-mac:
	@echo "▶ Checking macOS prerequisites…"
	@which $(CARGO) >/dev/null || (echo "❌ cargo not found"; exit 1)
	@which $(RUSTUP) >/dev/null || (echo "❌ rustup not found"; exit 1)
	@$(RUSTUP) target list | grep -q "^$(MAC_ARM64) (installed)"  || { echo "📦 Installing $(MAC_ARM64)…";  $(RUSTUP) target add $(MAC_ARM64); }
	@$(RUSTUP) target list | grep -q "^$(MAC_X86_64) (installed)" || { echo "📦 Installing $(MAC_X86_64)…"; $(RUSTUP) target add $(MAC_X86_64); }

# -----------------------------------------------------------------------------
# macOS builds
# -----------------------------------------------------------------------------
mac: prereqs-mac
	@echo "🔨 Building macOS ARM64 slice (≥$(MACOS_DEPLOY_TARGET))…"
	@$(MAC_BUILD_ENV) $(CARGO) build --release --target $(MAC_ARM64)
	@echo "    → $(MAC_ARM_BIN)"
	@echo "🔨 Building macOS x86_64 slice (≥$(MACOS_DEPLOY_TARGET))…"
	@$(MAC_BUILD_ENV) $(CARGO) build --release --target $(MAC_X86_64)
	@echo "    → $(MAC_X86_BIN)"

universal: mac
	@mkdir -p $(dir $(MAC_UNIVERSAL_BIN))
	@echo "📦 Merging into universal macOS binary ‘$(MAC_UNIVERSAL_BIN)’…"
	@$(LIPO) -create $(MAC_ARM_BIN) $(MAC_X86_BIN) -output $(MAC_UNIVERSAL_BIN)
	@echo "🚫 Stripping symbols…"
	@$(STRIP) -rSTx $(MAC_UNIVERSAL_BIN) || true
	@chmod +x $(MAC_UNIVERSAL_BIN)
	@echo "✅ macOS universal binary ready: $(MAC_UNIVERSAL_BIN)"

# -----------------------------------------------------------------------------
# Cleanup
# -----------------------------------------------------------------------------
clean:
	@echo "🧹 Cleaning all build artifacts…"
	@$(CARGO) clean
	@rm -f $(MAC_UNIVERSAL_BIN)
	@echo "→ Clean complete"
