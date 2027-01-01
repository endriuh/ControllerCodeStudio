#!/usr/bin/env bash
# Builds the .deb package (Debian, Ubuntu, Mint) in target/release/deb.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

build_program

case "$ARCH" in
    x86_64) deb_arch=amd64 ;;
    aarch64) deb_arch=arm64 ;;
esac
dir=$CACHE/deb
file=$NAME-$VERSION-$ARCH.deb
rm -rf "$dir"
install_system "$dir"
mkdir "$dir/DEBIAN"
# The graphics and keyboard libraries are loaded while the program runs, so no tool detects them.
cat > "$dir/DEBIAN/control" <<CONTROL
Package: controllercodestudio
Version: $PACKAGE_VERSION
Architecture: $deb_arch
Maintainer: endriuh <endriuh@users.noreply.github.com>
Homepage: https://github.com/endriuh/ControllerCodeStudio
Section: devel
Priority: optional
Installed-Size: $(du -sk "$dir/usr" | cut -f1)
Depends: libc6 (>= 2.30), libgcc-s1, libxkbcommon0, libxkbcommon-x11-0, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6
Recommends: git, cmake, ninja-build, python3, python3-venv
Description: IDE for ESP32 microcontrollers based on ESP-IDF
 ControllerCodeStudio creates, edits, builds, flashes and debugs programs
 for microcontrollers from the ESP32 family.
CONTROL
chmod -R u=rwX,go=rX "$dir"

container --volume "$CACHE:/work" --workdir /work "$IMAGE" dpkg-deb --root-owner-group -Zxz --build deb "$file"
finish "$CACHE/$file" deb
