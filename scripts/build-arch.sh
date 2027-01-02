#!/usr/bin/env bash
# Builds the .pkg.tar.zst package (Arch Linux, Manjaro, EndeavourOS) in target/release/arch.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

ARCH_IMAGE=docker.io/library/archlinux:base-devel

[ "$ARCH" = x86_64 ] || die "Arch Linux supports only x86_64"

build_program

dir=$CACHE/arch
# pacman does not allow “-” in a version, and treats letters right after the number as an earlier version: 1.0.0rc1 < 1.0.0.
pkgver=${VERSION//-/}
file=$NAME-$VERSION-$ARCH.pkg.tar.zst
rm -rf "$dir"
install_system "$dir/files"
chmod -R u=rwX,go=rX "$dir/files"
# The graphics and keyboard libraries are loaded while the program runs, so no tool detects them.
cat > "$dir/PKGBUILD" <<PKGBUILD
pkgname=controllercodestudio
pkgver=$pkgver
pkgrel=1
pkgdesc="IDE for ESP32 microcontrollers based on ESP-IDF"
arch=('$ARCH')
url="https://github.com/endriuh/ControllerCodeStudio"
license=('LicenseRef-ControllerCodeStudio')
depends=('glibc' 'libgcc' 'libxkbcommon' 'libxkbcommon-x11' 'libglvnd' 'libx11' 'libxcursor' 'libxi')
optdepends=('git: downloading ESP-IDF and version control'
            'cmake: building ESP-IDF projects'
            'ninja: building ESP-IDF projects'
            'python: ESP-IDF tools')
# The program is already stripped, and a separate package with debug symbols is not needed.
options=('!strip' '!debug')

package() {
    cp -a /work/files/. "\$pkgdir/"
}
PKGBUILD

# The dependencies are needed only to run the program, so makepkg does not check them (--nodeps).
container --volume "$dir:/work" --workdir /work --env HOME=/tmp --env BUILDDIR=/tmp/build --env PKGDEST=/work \
    --env PKGEXT=.pkg.tar.zst --env PACKAGER="endriuh <endriuh@users.noreply.github.com>" \
    "$ARCH_IMAGE" makepkg --nodeps --force
mv "$dir/controllercodestudio-$pkgver-1-$ARCH.pkg.tar.zst" "$dir/$file"
finish "$dir/$file" arch
