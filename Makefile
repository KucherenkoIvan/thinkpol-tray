APP := target/thinkpol.app
export MACOSX_DEPLOYMENT_TARGET := 14.0

# A thinkpol-vpn checkout, for its thinkpol.
VPN ?= ../thinkpol-vpn
WINDOWS := x86_64-pc-windows-gnullvm

FILES := python3 -B $(VPN)/release/files.py
TRY := $(if $(filter command,$(origin VERSION)),$(VERSION))
NUMBER = $(shell $(FILES) number $(if $(TRY),--version '$(TRY)') . $(VPN))
export GOWORK := off

.PHONY: app windows release dist test lint lint-windows

# The service is signed first: the app's signature is over it too.
app: export THINKPOL_VERSION = $(firstword $(NUMBER))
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
	plutil -replace CFBundleShortVersionString -string "$${THINKPOL_VERSION%+*}" $(APP)/Contents/Info.plist
	plutil -replace CFBundleVersion -string $(lastword $(NUMBER)) $(APP)/Contents/Info.plist
	$(FILES) licences --text LICENSE --text $(VPN)/LICENSE --cargo . aarch64-apple-darwin --go $(VPN) ./cmd/thinkpol darwin/arm64 \
		> $(APP)/Contents/Resources/licences.txt
	codesign --force --sign - $(APP)/Contents/Helpers/thinkpol
	codesign --force --sign - $(APP)

# With llvm-mingw's tools on the PATH, and Rust's target of $(WINDOWS).
windows: export THINKPOL_VERSION = $(firstword $(NUMBER))
windows:
	python3 windows/pack.py $(VPN)

# The files of a version for its release page, into dist/. VERSION=v0.5.0-try makes them
# without a tag. After the build the checkouts are looked at again: nothing may have
# changed meanwhile.
RELEASE_VERSION = $(FILES) version $(if $(TRY),--try '$(TRY)') . $(VPN)

release:
	@version=$$($(RELEASE_VERSION)) && $(MAKE) --no-print-directory VERSION=$$version dist && $(RELEASE_VERSION)

# On a Mac, with what the builds for all three systems need.
dist: app windows
	linux/pack.sh $(VPN) $(VERSION)
	mkdir -p dist target/image
	cp target/windows/thinkpol-setup.exe target/linux/thinkpol.deb dist/
	ditto $(APP) target/image/thinkpol.app
	codesign --verify --deep --strict target/image/thinkpol.app
	ln -sfn /Applications target/image/Applications
	hdiutil create -quiet -ov -volname thinkpol -format UDZO -srcfolder target/image dist/thinkpol.dmg
	$(FILES) check dist $(VERSION) . $(VPN)

test:
	cargo test --workspace

lint:
	cargo fmt --check
	cargo clippy --workspace --all-targets -- -D warnings

lint-windows:
	cargo clippy --workspace --lib --bins --tests --example standin --target $(WINDOWS) -- -D warnings
