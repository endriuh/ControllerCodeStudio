#!/usr/bin/env bash
# Builds the AppImage of ControllerCodeStudio in target/release/AppImage.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

TOOL_URL=https://github.com/AppImage/appimagetool/releases/download/1.9.1
RUNTIME_URL=https://github.com/AppImage/type2-runtime/releases/download/20251108

case "$ARCH" in
    x86_64)
        tool_sum=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
        runtime_sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
        ;;
    aarch64)
        tool_sum=f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158
        runtime_sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
        ;;
esac

APPDIR=$CACHE/$NAME.AppDir
mkdir -p "$CACHE/tools"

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

build_program

rm -rf "$APPDIR"
install_files "$APPDIR/usr" "$NAME"
cp "$ROOT/assets/icon.png" "$APPDIR/$NAME.png"
ln -s "$NAME.png" "$APPDIR/.DirIcon"
desktop_entry "$NAME" "$NAME" > "$APPDIR/$NAME.desktop"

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
finish "$CACHE/$file" AppImage
