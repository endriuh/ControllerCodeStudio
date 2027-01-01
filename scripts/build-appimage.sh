#!/usr/bin/env bash
# Builds the AppImage of ControllerCodeStudio in target/release/AppImage.
#
# The program is compiled in a container with an old glibc, because a program built directly on a new system
# does not start on older distributions.
set -euo pipefail

NAME=ControllerCodeStudio
# Debian 11, glibc 2.31.
IMAGE=docker.io/library/rust:1.98.0-slim-bullseye
TOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108

die() {
    echo "error: $*" >&2
    exit 1
}

[ $# -eq 0 ] || die "this script takes no arguments"

ARCH=$(uname -m)
case "$ARCH" in
    x86_64)
        tool_sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
        runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        ;;
    aarch64)
        tool_sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
        runtime_sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        ;;
    *) die "unsupported architecture: $ARCH" ;;
esac

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
CACHE=$ROOT/target/appimage
OUT=$ROOT/target/release/AppImage
APPDIR=$CACHE/$NAME.AppDir
VERSION=$(tr -d '[:space:]' < "$ROOT/version.txt")
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] || die "wrong version in version.txt: '$VERSION'"
mkdir -p "$CACHE/tools" "$CACHE/cargo" "$CACHE/build" "$OUT"

# download <url> <file> <sha256>
download() {
    if ! echo "$3  $2" | sha256sum --check --status 2>/dev/null; then
        echo "Downloading $1"
        curl --fail --location --silent --show-error --output "$2.part" "$1"
        echo "$3  $2.part" | sha256sum --check --status || die "wrong checksum: $1"
        mv "$2.part" "$2"
    fi
    chmod +x "$2"
}

tool=$CACHE/tools/appimagetool-$ARCH-$tool_sum
runtime=$CACHE/tools/runtime-$ARCH-$runtime_sum
download "$TOOL_URL/appimagetool-$ARCH.AppImage" "$tool" "$tool_sum"
download "$RUNTIME_URL/runtime-$ARCH" "$runtime" "$runtime_sum"

# Files created in the container must belong to the current user.
if command -v podman >/dev/null; then
    engine=(podman run --userns=keep-id)
elif command -v docker >/dev/null; then
    engine=(docker run)
else
    die "podman or docker is required"
fi
"${engine[@]}" --rm --user "$(id -u):$(id -g)" --security-opt label=disable \
    --volume "$ROOT:/src:ro" --volume "$CACHE/build:/build" --volume "$CACHE/cargo:/cargo" --workdir /src \
    --env CARGO_HOME=/cargo --env CARGO_TARGET_DIR=/build --env CARGO_PROFILE_RELEASE_STRIP=true \
    "$IMAGE" cargo build --release --locked
program=$CACHE/build/release/$NAME

rm -rf "$APPDIR"
install -D -m 755 "$program" "$APPDIR/usr/bin/$NAME"
install -D -m 644 "$ROOT/assets/icon.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/$NAME.png"
install -D -m 644 "$ROOT/assets/icon.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/$NAME.svg"
install -D -m 644 -t "$APPDIR/usr/share/doc/$NAME" "$ROOT"/assets/*-OFL.txt "$ROOT"/assets/*-UFL.txt
cp "$ROOT/assets/icon.png" "$APPDIR/$NAME.png"
ln -s "$NAME.png" "$APPDIR/.DirIcon"

cat > "$APPDIR/$NAME.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Version=1.0
Name=$NAME
Comment=Development environment for microcontrollers
Comment[pl]=Środowisko programistyczne dla mikrokontrolerów
Exec=$NAME %f
Icon=$NAME
Terminal=false
Categories=Development;IDE;
StartupWMClass=$NAME
DESKTOP

# ARGV0 comes from the AppImage runtime. Zsh in the built-in terminal would pass it to every command as its name.
cat > "$APPDIR/AppRun" <<APPRUN
#!/bin/sh
unset ARGV0
exec "\$APPDIR/usr/bin/$NAME" "\$@"
APPRUN
chmod 755 "$APPDIR/AppRun"

# The tools are AppImages too, and without FUSE they must unpack themselves.
file=$NAME-$VERSION-$ARCH.AppImage
ARCH=$ARCH "$tool" --appimage-extract-and-run --no-appstream --runtime-file "$runtime" "$APPDIR" "$CACHE/$file"

started=$("$CACHE/$file" --appimage-extract-and-run --version) || die "the finished AppImage does not start"
[ "$started" = "$NAME $VERSION" ] || die "unexpected version: $started"
mv -f "$CACHE/$file" "$OUT/$file"

echo
echo "Ready: $OUT/$file ($(du -h "$OUT/$file" | cut -f1))"
if command -v objdump >/dev/null; then
    echo "Requires glibc $(objdump -T "$program" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -n 1) or newer"
fi
