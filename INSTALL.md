# Installing ControllerCodeStudio

The program is built from source. Choose your system:

- [Linux](#linux)
- [Windows](#windows)
- [macOS](#macos)

The program has been tested on Linux. Code for Windows and macOS exists, but neither the program nor the instructions below
have been tested on these systems.

## Requirements

- **To build the program:** Rust 1.95 or newer, a C compiler and `git`.
- **To work with ESP-IDF:** `git`, `cmake`, `ninja` and `python3`.

ESP-IDF itself does not have to be installed beforehand: the program downloads it after it is started (see [After installation](#after-installation)).

# Linux

### 1. Required programs

Debian, Ubuntu and derivatives:

```sh
sudo apt install build-essential curl git cmake ninja-build python3 python3-venv
```

Fedora:

```sh
sudo dnf install gcc gcc-c++ make curl git cmake ninja-build python3
```

Arch Linux:

```sh
sudo pacman -S --needed base-devel curl git cmake ninja python
```

Rust from [rustup.rs](https://rustup.rs) (the version in the system repository is sometimes too old):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

After the installation open a new terminal and check the version with `rustc --version`.

### 2. Building and running

```sh
git clone https://github.com/endriuh/ControllerCodeStudio.git
cd ControllerCodeStudio
cargo run --release
# directly with a project:
cargo run --release -- /path/to/project
```

The finished program is the file `target/release/ControllerCodeStudio`.

### 3. Access to the serial port

Flashing and the monitor usually require the `dialout` group:

```sh
sudo usermod -aG dialout $USER
```

On Arch Linux the group is called `uucp`. The change takes effect after you log in again.

### 4. Shortcut to the program

**Settings → General** has the buttons **Create desktop shortcut** and **Create start menu shortcut**.

- The program itself recognizes whether it runs as a regular file, AppImage or Flatpak.
- If a shortcut to the program is already there, even under another name, a second one is not created.
- After moving the program file, create the shortcut again.
- Flatpak adds itself to the menu, and without access to the desktop the program shows the command that grants it.

### 5. AppImage

If you received a ready `.AppImage` file, you do not have to build anything or install Rust.

```sh
chmod +x ControllerCodeStudio-*.AppImage
./ControllerCodeStudio-*.AppImage
```

- Working with ESP-IDF still requires the programs from [step 1](#1-required-programs) and [access to the serial port](#3-access-to-the-serial-port).
- If the system reports a problem with FUSE, install the `fuse3` package or add the `--appimage-extract-and-run` option.
- Building your own AppImage is described in [COMPILATION.md](COMPILATION.md#appimage-linux).

### 6. deb, rpm, Arch Linux and Flatpak packages

For now only the AppImage is published. If you built another package yourself, install it with one of these commands:

```sh
# Debian, Ubuntu and derivatives:
sudo apt install ./ControllerCodeStudio-*.deb
# Fedora:
sudo dnf install ./ControllerCodeStudio-*.rpm
# Arch Linux:
sudo pacman -U ./ControllerCodeStudio-*.pkg.tar.zst
# Flatpak:
flatpak install ./ControllerCodeStudio-*.flatpak
```

Flatpak also downloads `org.freedesktop.Sdk`, because it contains the programs needed by ESP-IDF.

### 7. Location of the settings

Every version of the program (built from source, AppImage, deb, rpm, Arch Linux package and Flatpak) keeps its settings in `~/.config/ControllerCodeStudio`,
so all of them share the same settings.

# Windows

Enter the commands in PowerShell.

### 1. Required programs

```powershell
winget install Rustlang.Rustup
winget install Git.Git
winget install Kitware.CMake
winget install Ninja-build.Ninja
winget install Python.Python.3.12
```

You also need **Visual Studio Build Tools** with the “Desktop development with C++” workload
([download](https://visualstudio.microsoft.com/visual-cpp-build-tools/)).

After the installation open a new PowerShell window and check the version with `rustc --version`.

### 2. Building and running

```powershell
git clone https://github.com/endriuh/ControllerCodeStudio.git
cd ControllerCodeStudio
cargo run --release
# directly with a project:
cargo run --release -- C:\path\to\project
```

The finished program is the file `target\release\ControllerCodeStudio.exe`.

### 3. Access to the serial port

No additional permissions are needed. If the board is not on the list of ports (`COM3`, `COM4`…), install the driver for its USB chip,
most often CP210x or CH340.

### 4. Shortcut to the program

**Settings → General** has the buttons **Create desktop shortcut** and **Create start menu shortcut**.
After moving the program file, create the shortcut again.

# macOS

### 1. Required programs

The C compiler from Apple:

```sh
xcode-select --install
```

The other programs through [Homebrew](https://brew.sh):

```sh
brew install git cmake ninja python
```

Rust from [rustup.rs](https://rustup.rs):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

After the installation open a new terminal and check the version with `rustc --version`.

### 2. Building and running

```sh
git clone https://github.com/endriuh/ControllerCodeStudio.git
cd ControllerCodeStudio
cargo run --release
# directly with a project:
cargo run --release -- /path/to/project
```

The finished program is the file `target/release/ControllerCodeStudio`.

### 3. Access to the serial port

No additional permissions are needed. If the board is not on the list of ports, install the driver for its USB chip,
most often CP210x or CH340.

### 4. Shortcut to the program

The program does not create shortcuts on macOS. While it is running, you can keep it in the Dock.

## After installation

At the first start open **Tools → ESP32** and download the chosen ESP-IDF version, or point to the `espressif` directory if you already have it
on disk. Default installation location:

| System | Directory |
|---|---|
| Linux, macOS | `~/.espressif/esp32` |
| Windows | `C:\Espressif\esp32` |

If ESP-IDF is already installed directly in `~/.espressif` (`C:\Espressif`), the program stays with that directory. <br>The tools are always in `~/.espressif/tools`, because all versions of ESP-IDF share them.

### AI assistants

The “AI” tab needs at least one of these programs, and each of them asks you to log in when it is first started:

```sh
# Claude Code
curl -fsSL https://claude.ai/install.sh | bash
# ChatGPT (Codex), requires Node.js
npm install -g @openai/codex
# Gemini, requires Node.js
npm install -g @google/gemini-cli
```

If the program is installed in an unusual place, enter its path in Settings → AI.

### ESP8266 (D1, D1 mini, NodeMCU)

Open **Tools → ESP8266** and click **Install**. <br>The program downloads ESP8266_RTOS_SDK, its compiler, the Python packages and clangd, about 500 MB in total,
to the `~/.espressif/esp8266` directory (`C:\Espressif\esp8266` on Windows). <br>The **Repair/Reinstall** button next to the version downloads the missing parts again.

- Espressif provides this compiler only for x86-64 computers.
- On Linux and macOS MenuConfig for the ESP8266 is compiled at the first start, which requires additional programs:

```sh
# Debian, Ubuntu and derivatives
sudo apt install build-essential flex bison gperf libncurses-dev
# Fedora
sudo dnf install gcc make flex bison gperf ncurses-devel
# Arch Linux
sudo pacman -S --needed base-devel gperf ncurses
# macOS
brew install flex bison gperf ncurses
```

The next steps are described in [README.md](README.md#getting-started).

### AVR (ATmega, ATtiny, Arduino)

Open **Tools → AVR** and click **Install**. <br>The program downloads the avr-gcc compiler, AVRDUDE, the Python packages and clangd, about 400 MB in total,
to the `~/.avr` directory (`C:\avr` on Windows). <br>The **Repair/Reinstall** button next to the version downloads the missing parts again.

- On Linux the installation requires `python3` with the `venv` module (see [Required programs](#1-required-programs)).
- Arduino boards and programmers on a serial port need [access to the serial port](#3-access-to-the-serial-port).
- On Linux USB programmers also need permissions. <br>For USBasp, USBtinyISP and Digispark run these commands and connect the device again:

```sh
sudo tee /etc/udev/rules.d/60-avr.rules <<'EOF'
SUBSYSTEM=="usb", ATTR{idVendor}=="16c0", ATTR{idProduct}=="05dc", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="1781", ATTR{idProduct}=="0c9f", MODE="0660", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="16d0", ATTR{idProduct}=="0753", MODE="0660", TAG+="uaccess"
EOF
sudo udevadm control --reload
```

For other programmers the console shows the right commands when permissions are missing.
