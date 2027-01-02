#!/usr/bin/env bash
# Builds the .rpm package (Fedora, openSUSE) in target/release/rpm.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

RPM_IMAGE=localhost/controllercodestudio-rpm

build_program

dir=$CACHE/rpm
file=$NAME-$VERSION-$ARCH.rpm
rm -rf "$dir"
install_system "$dir/files"
chmod -R u=rwX,go=rX "$dir/files"
# The graphics and keyboard libraries are loaded while the program runs, so rpmbuild does not detect them.
# File names work on every distribution, because package names differ.
cat > "$dir/package.spec" <<SPEC
Name: controllercodestudio
Version: $PACKAGE_VERSION
Release: 1
Summary: IDE for ESP32 microcontrollers based on ESP-IDF
License: LicenseRef-ControllerCodeStudio
URL: https://github.com/endriuh/ControllerCodeStudio
Requires: libxkbcommon.so.0()(64bit)
Requires: libxkbcommon-x11.so.0()(64bit)
Requires: libGL.so.1()(64bit)
Requires: libEGL.so.1()(64bit)
Requires: libX11.so.6()(64bit)
Requires: libX11-xcb.so.1()(64bit)
Requires: libXcursor.so.1()(64bit)
Requires: libXi.so.6()(64bit)
Recommends: git
Recommends: cmake
Recommends: (ninja-build or ninja)
Recommends: python3

%description
ControllerCodeStudio creates, edits, builds, flashes and debugs programs
for microcontrollers from the ESP32 family.

%install
cp -a /work/files/. %{buildroot}/

%files
/usr/bin/$NAME
/usr/share/applications/$NAME.desktop
/usr/share/doc/$NAME
/usr/share/icons/hicolor/*/*/*
/usr/share/mime/packages/controllercodestudio.xml
SPEC

# Podman and docker keep the finished layer, so rpm-build is downloaded only once.
"$engine" build --tag "$RPM_IMAGE" - <<'DOCKERFILE'
FROM docker.io/library/fedora:45
RUN dnf install -y rpm-build && dnf clean all
DOCKERFILE

container --volume "$dir:/work" --env HOME=/tmp "$RPM_IMAGE" rpmbuild -bb --quiet \
    --define "_topdir /tmp/rpm" --define "_rpmdir /work" --define "_rpmfilename $file" \
    --define "debug_package %{nil}" --define "_build_id_links none" /work/package.spec
finish "$dir/$file" rpm
