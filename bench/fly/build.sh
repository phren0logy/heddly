#!/usr/bin/env bash
# Rebuild the actual Fly extension from a pinned, disposable checkout on Linux.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p build
src=build/cr-sqlite
rev=8e32195704ccaea8508f7d378e11dc2dc0bb3d2e
if [[ ! -d "$src" ]]; then
    git clone --no-checkout https://github.com/superfly/cr-sqlite.git "$src"
    git -C "$src" checkout --detach "$rev"
fi
test "$(git -C "$src" rev-parse HEAD)" = "$rev"
git -C "$src" -c url."https://github.com/".insteadOf=git@github.com: submodule update --init --recursive
# Tooling only. concat_idents is unused and was removed from rustc.
# The pinned bindgen 0.68.1 generates opaque SQLite structures on Clang 23.
capi="$src/core/rs/sqlite-rs-embedded/sqlite3_capi"
sed -i '/^#!\[feature(concat_idents)\]/d' "$capi/src/lib.rs"
sed -i 's/^bindgen = "0.68.1"/bindgen = "=0.72.1"/' "$capi/Cargo.toml"
sed -i 's/bindgen::CargoCallbacks)/bindgen::CargoCallbacks::new())/' "$capi/build.rs"
# Use system rustc/cargo on Arch. The extension needs unstable features.
unset CARGO_TARGET_DIR
RUSTC_BOOTSTRAP=1 CARGO_BUILD_JOBS=5 make -C "$src/core" loadable
cp "$src/core/dist/crsqlite.so" build/
"${CXX:-g++}" -O3 -Wall -Wextra -std=c++20 bench.cpp -lsqlite3 -o build/bench
"${CXX:-g++}" -O3 -Wall -Wextra -std=c++20 partition.cpp -lsqlite3 -o build/partition
