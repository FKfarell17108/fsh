#!/bin/bash
# Builds fsh and installs the binary the login-shell wrapper runs.
#   ./install.sh
set -e
cd "$(dirname "$0")"
cargo build --release
sudo install -m 755 target/release/fsh /usr/local/bin/fsh-rust
/usr/local/bin/fsh-rust --version
