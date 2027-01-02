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
  Downloaded and compiled files are kept in `target/packages`, which can be safely deleted.
- The package is built for the architecture of your computer (`x86_64` or `aarch64`).

## Other packages (Linux)

For now only the AppImage is published, but the scripts for other packages are ready:

| Script | Result | Additional requirements |
|---|---|---|
| `scripts/build-deb.sh` | `target/release/deb/` (Debian, Ubuntu, Mint) | none |
| `scripts/build-rpm.sh` | `target/release/rpm/` (Fedora, openSUSE) | none |
| `scripts/build-arch.sh` | `target/release/arch/` (Arch Linux, Manjaro), only `x86_64` | none |
| `scripts/build-flatpak.sh` | `target/release/flatpak/` | `flatpak` |

To build all packages one after another, including the AppImage, run:

```sh
scripts/build-all-for-linux.sh
```

If one package fails, the script still builds the next ones and lists the failed ones at the end.

All scripts compile the program in the same container and share the files in `target/packages`.<br>
Installing these packages is described in [INSTALL.md](INSTALL.md#6-deb-rpm-arch-linux-and-flatpak-packages).

## Fonts

The finished fonts are in `assets/fonts` and are built into the program, so compiling it does not need this step.<br>
To make them again from the original fonts, run:

```sh
pip install fonttools
scripts/build-fonts.py <folder with the original fonts>
```

- The script lists the original files and checks that they are the expected versions.
- `Ubuntu-Light.ttf`, `Hack-Regular.ttf`, `NotoEmoji-Regular.ttf` and `emoji-icon-font.ttf` are in the `epaint_default_fonts` 0.38.1 package from crates.io.
- `Ubuntu-R.ttf`, `DejaVuSansMono.ttf` and `JetBrainsMonoNL-Light.ttf` are in the `assets` folder of commit `fc00618`.

## Version number

The version is stored only in `version.txt`, e.g. `1.0.0`.<br>
The program shows it on the start screen and with `--version`, and the scripts use it in the names of the packages.<br>
After changing it, build the program again.
