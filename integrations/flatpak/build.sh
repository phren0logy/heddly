#!/usr/bin/env bash
# Package the locked native release. No SDK, system install or host service required.
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ $(uname -sm) == "Linux x86_64" ]]
id=io.github.phren0logy.Heddly
runtime=org.freedesktop.Platform
branch=25.08
target=x86_64-unknown-linux-gnu
# Keep build-machine paths out of the public executable.
export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=/src -Cstrip=symbols"
cargo build --locked --release --target "$target"
binary="target/$target/release/heddly"
version=$("$binary" --version | cut -d' ' -f2)
out="$PWD/target/flatpak"
mkdir -p "$out"
work=$(mktemp -d "$out/build.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
app="$work/app"
flatpak build-init "$app" "$id" "$runtime" "$runtime" "$branch"
install -Dm755 "$binary" "$app/files/bin/heddly"
install -Dm755 integrations/flatpak/launcher "$app/files/bin/heddly-launch"
install -Dm644 "integrations/flatpak/$id.desktop" "$app/files/share/applications/$id.desktop"
install -Dm644 "integrations/flatpak/$id.metainfo.xml" "$app/files/share/metainfo/$id.metainfo.xml"
install -Dm644 assets/heddly.svg "$app/files/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 assets/heddly.png "$app/files/share/icons/hicolor/256x256/apps/$id.png"
install -Dm644 LICENSE "$app/files/share/licenses/$id/LICENSE"
python3 integrations/flatpak/notices.py > "$app/files/share/licenses/$id/THIRD-PARTY.txt"
flatpak build-finish --command=heddly-launch --filesystem=xdg-documents:ro "$app"
flatpak build-export "$work/repo" "$app" stable
bundle="Heddly-$version-x86_64.flatpak"
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    "$work/repo" "$work/$bundle" "$id" stable
mv -f "$work/$bundle" "$out/"
cd "$out"
sha256sum "$bundle" > "$bundle.sha256"
cat "$bundle.sha256"
