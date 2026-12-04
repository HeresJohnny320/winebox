#!/usr/bin/env bash
# Build winebox into ./dist
#   ./build.sh            Linux + Windows
#   ./build.sh linux      just Linux
#   ./build.sh windows    just Windows (cross-compiled with cargo-zigbuild, no Windows PC needed)
# Windows gets two exes from the same code: winebox.exe (double-click: window) and
# winebox-cli.exe (for a terminal: commands + `winebox-cli tui`).
set -euo pipefail
cd "$(dirname "$0")"

NAME=winebox
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
WANT=${1:-all}
mkdir -p dist

say() { printf '\n\033[1;35m==> %s\033[0m\n' "$*"; }
ok()  { printf '\033[1;32m    ✔ %s\033[0m\n' "$*"; }

package() { # package <folder> <files...>
  local dir="dist/$1"; shift
  rm -rf "$dir" "$dir.zip"; mkdir -p "$dir"
  cp "$@" README.md "$dir/"
  (cd dist && zip -qr "$(basename "$dir").zip" "$(basename "$dir")")
  ok "$dir.zip"
}

build_linux() {
  say "Linux x86_64"
  cargo build --release
  package "$NAME-$VERSION-linux-x86_64" target/release/$NAME
}

build_windows() {
  say "Windows x86_64"
  local T=x86_64-pc-windows-gnu
  rustup target list --installed | grep -qx $T || rustup target add $T
  if ! command -v zig >/dev/null && ! python3 -m ziglang version >/dev/null 2>&1; then
    say "installing zig (pip --user ziglang)"; python3 -m pip install --user --quiet ziglang
  fi
  command -v cargo-zigbuild >/dev/null || cargo install --locked cargo-zigbuild
  cargo zigbuild --release --target $T
  cp target/$T/release/$NAME.exe target/$T/release/$NAME-gui.exe
  cargo zigbuild --release --target $T --features console --target-dir target/console
  cp target/console/$T/release/$NAME.exe target/$T/release/$NAME-cli.exe
  package "$NAME-$VERSION-windows-x86_64" target/$T/release/$NAME-gui.exe target/$T/release/$NAME-cli.exe
  mv "dist/$NAME-$VERSION-windows-x86_64/$NAME-gui.exe" "dist/$NAME-$VERSION-windows-x86_64/$NAME.exe"
  (cd dist && rm -f "$NAME-$VERSION-windows-x86_64.zip" && zip -qr "$NAME-$VERSION-windows-x86_64.zip" "$NAME-$VERSION-windows-x86_64")
}

case $WANT in
  linux) build_linux ;;
  windows|win) build_windows ;;
  all) build_linux; build_windows ;;
  *) echo "usage: $0 [all|linux|windows]"; exit 1 ;;
esac

say "done → $(pwd)/dist"
ls -lh dist/*.zip
