APP := target/thinkpol.app
export MACOSX_DEPLOYMENT_TARGET := 14.0

# A thinkpol-vpn checkout, for its thinkpol.exe.
VPN ?= ../thinkpol-vpn
WINDOWS := x86_64-pc-windows-gnullvm

.PHONY: app windows test lint lint-windows

app:
	cargo build --release
	cargo run --example icon -- target/thinkpol.iconset
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources
	iconutil -c icns -o $(APP)/Contents/Resources/thinkpol.icns target/thinkpol.iconset
	cp mac/Info.plist $(APP)/Contents/Info.plist
	cp target/release/thinkpol-tray $(APP)/Contents/MacOS/thinkpol
	codesign --force --sign - $(APP)

# With llvm-mingw's tools on the PATH, and Rust's target of $(WINDOWS).
windows:
	python3 windows/pack.py $(VPN)

test:
	cargo test --workspace

lint:
	cargo fmt --check
	cargo clippy --workspace --all-targets -- -D warnings

lint-windows:
	cargo clippy --workspace --lib --bins --tests --example standin --target $(WINDOWS) -- -D warnings
