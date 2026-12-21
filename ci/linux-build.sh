#!/bin/sh
# Run inside the Linux CI image (ci/Dockerfile, see .gitlab-ci.yml) to build the release packages.
# The image already has the apt tools, cargo-deb and cargo-generate-rpm; the runner mounts a
# persistent Cargo target volume so unchanged dependencies are not rebuilt every pipeline.
set -eu
TARGET="${1:?usage: linux-build.sh TARGET}"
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
