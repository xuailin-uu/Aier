#!/usr/bin/env bash
# Regenerate the Linux payload for embedding in both Windows and WSL hosts.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p ../target/remote-directory
rustc --edition=2024 --target=x86_64-unknown-linux-musl -C opt-level=z -C panic=abort \
  -C lto -C strip=symbols -o ../target/remote-directory/reader main.rs
gzip -n -9 -c ../target/remote-directory/reader > ../target/remote-directory/reader.gz
cp ../target/remote-directory/reader.gz reader-linux-x86_64.gz
