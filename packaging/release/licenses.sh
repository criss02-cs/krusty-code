#!/bin/sh
# Raccoglie in `licenses/` (ignorata da git) i testi da distribuire con l'app: i nostri, quelli di
# font e icone, e quelli delle librerie Rust (`cargo install cargo-about --features cli`).
# L'installer di Windows e cargo-bundle prendono la cartella, se c'è.
set -eu
cd "$(dirname "$0")/../.."
mkdir -p licenses
cp LICENSE-MIT LICENSE-APACHE licenses/
cp crates/app/assets/fonts/Inter-LICENSE.txt licenses/
cp crates/app/assets/fonts/JetBrainsMono-OFL.txt licenses/
cp crates/app/assets/icons/lucide-LICENSE.txt licenses/
cp crates/app/assets/icons/files/seti-LICENSE.txt licenses/
cargo about generate --fail -c packaging/release/about.toml \
  -m crates/app/Cargo.toml -o licenses/THIRD-PARTY-LICENSES.html packaging/release/about.hbs
