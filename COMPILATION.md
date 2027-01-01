# Compiling ControllerCodeStudio

Building the program for your own computer is described in [INSTALL.md](INSTALL.md).<br>
This file describes building packages for other computers.

## AppImage (Linux)

An AppImage is a single file that runs on many Linux distributions without installation.

```sh
scripts/build-appimage.sh
```

The finished file is `target/release/AppImage/ControllerCodeStudio-<version>-<architecture>.AppImage`, e.g. `ControllerCodeStudio-1.0.0-x86_64.AppImage`.

- The script needs `podman` or `docker`, `curl` and an internet connection for the first build.
- The program is compiled in a Debian 11 container, so it also starts on older distributions (glibc 2.31 or newer).
- The first build takes more than 10 minutes, and the next ones are faster.<br>
  Downloaded and compiled files are kept in `target/appimage`, which can be safely deleted.
- The package is built for the architecture of your computer (`x86_64` or `aarch64`).

## Version number

The version is stored only in `version.txt`, e.g. `1.0.0`.<br>
The program shows it on the start screen and with `--version`, and the script uses it in the name of the AppImage.<br>
After changing it, build the program again.
