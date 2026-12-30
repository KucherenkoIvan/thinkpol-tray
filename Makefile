APP := target/thinkpol.app
export MACOSX_DEPLOYMENT_TARGET := 14.0

# A thinkpol-vpn checkout, for its thinkpol.
VPN ?= ../thinkpol-vpn
WINDOWS := x86_64-pc-windows-gnullvm

.PHONY: app windows test lint lint-windows

# The service is signed first: the app's signature is over it too.
app:
	GOOS=darwin GOARCH=arm64 $(MAKE) -C $(VPN) build
	cargo build --release
	cargo run --example icon -- target/thinkpol.iconset
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Helpers $(APP)/Contents/Resources
	iconutil -c icns -o $(APP)/Contents/Resources/thinkpol.icns target/thinkpol.iconset
	cp mac/Info.plist $(APP)/Contents/Info.plist
	cp target/release/thinkpol-tray $(APP)/Contents/MacOS/thinkpol
	cp $(VPN)/bin/thinkpol $(APP)/Contents/Helpers/thinkpol
	plutil -insert ThinkpolServiceVersion -string "$$($(APP)/Contents/Helpers/thinkpol version | cut -d ' ' -f 2)" $(APP)/Contents/Info.plist
	python3 licences.py $(VPN) aarch64-apple-darwin darwin $(APP)/Contents/Resources/licences.txt
	codesign --force --sign - $(APP)/Contents/Helpers/thinkpol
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
