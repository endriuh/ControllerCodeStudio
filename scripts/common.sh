# Common part of the scripts that build packages; it is not started on its own.
# shellcheck shell=bash
set -euo pipefail

NAME=ControllerCodeStudio
# Debian 11, glibc 2.31: a program built on a new system does not start on older distributions.
IMAGE=docker.io/library/rust:1.98.0-slim-bullseye

die() {
    echo "error: $*" >&2
    exit 1
}

[ $# -eq 0 ] || die "this script takes no arguments"

ARCH=$(uname -m)
case "$ARCH" in
    x86_64 | aarch64) ;;
    *) die "unsupported architecture: $ARCH" ;;
esac

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
CACHE=$ROOT/target/packages
PROGRAM=$CACHE/build/release/$NAME
VERSION=$(tr -d '[:space:]' < "$ROOT/version.txt")
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]] || die "wrong version in version.txt: '$VERSION'"
# In .deb and .rpm “-” separates the package revision, and “~” marks a version earlier than the final one.
PACKAGE_VERSION=${VERSION//-/\~}
mkdir -p "$CACHE/cargo" "$CACHE/build"

if command -v podman >/dev/null; then
    engine=podman
elif command -v docker >/dev/null; then
    engine=docker
else
    die "podman or docker is required"
fi

# container <options and command>: files created inside belong to the current user.
container() {
    local user=(--user "$(id -u):$(id -g)")
    [ "$engine" = docker ] || user+=(--userns=keep-id)
    "$engine" run --rm "${user[@]}" --security-opt label=disable "$@"
}

build_program() {
    container --volume "$ROOT:/src:ro" --volume "$CACHE/build:/build" --volume "$CACHE/cargo:/cargo" --workdir /src \
        --env CARGO_HOME=/cargo --env CARGO_TARGET_DIR=/build --env CARGO_PROFILE_RELEASE_STRIP=true \
        "$IMAGE" cargo build --release --locked
}

# desktop_entry <program> <icon>: the same short name as in src/launcher.rs.
desktop_entry() {
    cat <<DESKTOP
[Desktop Entry]
Type=Application
Version=1.0
Name=CCStudio
Comment=Development environment for microcontrollers
Comment[pl]=Środowisko programistyczne dla mikrokontrolerów
Exec=$1 %f
Icon=$2
Terminal=false
Categories=Development;IDE;
MimeType=application/x-ccsproj;
Keywords=$NAME;
StartupWMClass=$NAME
DESKTOP
}

# install_files <prefix> <icon>: the program, its icons, its license and the font licenses.
install_files() {
    install -D -m 755 "$PROGRAM" "$1/bin/$NAME"
    install -D -m 644 "$ROOT/assets/icon.png" "$1/share/icons/hicolor/256x256/apps/$2.png"
    install -D -m 644 "$ROOT/assets/icon.svg" "$1/share/icons/hicolor/scalable/apps/$2.svg"
    install -D -m 644 -t "$1/share/doc/$NAME" "$ROOT/LICENSE.md" "$ROOT"/assets/*-OFL.txt "$ROOT"/assets/*-UFL.txt "$ROOT"/assets/*-LICENSE.txt
}

# install_system <root>: files of a package installed in /usr. The system itself registers the file type and the menu entry.
install_system() {
    install_files "$1/usr" "$NAME"
    install -D -m 644 "$ROOT/assets/mime.xml" "$1/usr/share/mime/packages/controllercodestudio.xml"
    install -D -m 644 "$ROOT/assets/project.svg" "$1/usr/share/icons/hicolor/scalable/mimetypes/application-x-ccsproj.svg"
    mkdir -p "$1/usr/share/applications"
    desktop_entry "/usr/bin/$NAME" "$NAME" > "$1/usr/share/applications/$NAME.desktop"
}

# finish <file> <folder in target/release>
finish() {
    local out=$ROOT/target/release/$2
    mkdir -p "$out"
    mv -f "$1" "$out/"
    echo
    echo "Ready: $out/$(basename "$1") ($(du -h "$out/$(basename "$1")" | cut -f1))"
}
