#!/bin/sh
# Run inside a Linux rust container (see .gitlab-ci.yml) to build the release packages.
set -eu
TARGET="${1:?usage: linux-build.sh TARGET}"
apt-get update
apt-get install -y --no-install-recommends pkg-config libssl-dev ncurses-bin
cargo install --locked cargo-deb cargo-generate-rpm
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cargo test --release
cargo build --release
rm -rf out
mkdir -p out "litty-$VERSION-$TARGET"
d="litty-$VERSION-$TARGET"
cp target/release/litty README.md LICENSE packaging/litty.desktop packaging/litty.png packaging/litty.terminfo "$d/"
tar -czf "out/$d.tar.gz" "$d"
tic -x -o target/terminfo packaging/litty.terminfo
cargo deb --no-build --output out/
cargo generate-rpm --output out/
