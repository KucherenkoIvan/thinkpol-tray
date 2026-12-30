#!/bin/sh
# Runs a command in the image of `Dockerfile`, with cargo's files in a volume:
#   linux/build.sh cargo build --release
exec docker run --rm -i --name thinkpol-tray-build-$$ -v "$(cd "$(dirname "$0")/.." && pwd)":/src:ro -v thinkpol-tray-build:/target \
    -e CARGO_TARGET_DIR=/target -e CARGO_HOME=/target/cargo -e CARGO_BUILD_JOBS="${JOBS:-2}" -e THINKPOL_VERSION -w /src \
    "${IMAGE:-thinkpol-tray-build}" "$@"
