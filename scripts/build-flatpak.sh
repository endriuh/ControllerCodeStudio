#!/usr/bin/env bash
# Builds the Flatpak bundle in target/release/flatpak.
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

ID=io.github.endriuh.ControllerCodeStudio
RUNTIME_VERSION=26.08
START=controllercodestudio-start

command -v flatpak >/dev/null || die "flatpak is required"

build_program

dir=$CACHE/flatpak
app=$dir/app
share=$app/files/share
file=$NAME-$VERSION-$ARCH.flatpak
rm -rf "$dir"
mkdir -p "$app/var/tmp"
install_files "$app/files" "$ID"
# Flatpak points XDG_CONFIG_HOME at ~/.var/app. The settings are shared with the other versions of the program, so they stay in ~/.config.
cat > "$app/files/bin/$START" <<START
#!/bin/sh
export XDG_CONFIG_HOME="\${HOST_XDG_CONFIG_HOME:-\$HOME/.config}"
exec /app/bin/$NAME "\$@"
START
chmod 755 "$app/files/bin/$START"
# Flatpak passes to the system only files named after the application.
install -D -m 644 "$ROOT/assets/project.svg" "$share/icons/hicolor/scalable/mimetypes/$ID-project.svg"
mkdir -p "$share/mime/packages" "$share/applications"
sed "s/icon name=\"[^\"]*\"/icon name=\"$ID-project\"/" "$ROOT/assets/mime.xml" > "$share/mime/packages/$ID.xml"
desktop_entry "$START" "$ID" > "$share/applications/$ID.desktop"

# The Sdk is also the runtime, because ESP-IDF needs git, cmake, ninja and python3 inside the sandbox.
cat > "$app/metadata" <<METADATA
[Application]
name=$ID
runtime=org.freedesktop.Sdk/$ARCH/$RUNTIME_VERSION
sdk=org.freedesktop.Sdk/$ARCH/$RUNTIME_VERSION
METADATA

# Access to all devices is needed for the serial port.
flatpak build-finish "$app" --command="$START" --share=network --share=ipc --socket=wayland --socket=fallback-x11 \
    --device=all --filesystem=home
flatpak build-export --arch="$ARCH" "$dir/repo" "$app" stable
flatpak build-bundle --arch="$ARCH" --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
    "$dir/repo" "$dir/$file" "$ID" stable
finish "$dir/$file" flatpak
