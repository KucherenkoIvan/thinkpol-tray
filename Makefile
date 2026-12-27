APP := target/thinkpol.app
export MACOSX_DEPLOYMENT_TARGET := 14.0

.PHONY: app test lint

app:
	cargo build --release
	cargo run --example icon -- target/thinkpol.iconset
	rm -rf $(APP)
	mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources
	iconutil -c icns -o $(APP)/Contents/Resources/thinkpol.icns target/thinkpol.iconset
	cp mac/Info.plist $(APP)/Contents/Info.plist
	cp target/release/thinkpol-tray $(APP)/Contents/MacOS/thinkpol
	codesign --force --sign - $(APP)

test:
	cargo test

lint:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
