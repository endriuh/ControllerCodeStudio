"""Installs the tools for AVR chips in one folder: avr-gcc with avr-libc, AVRDUDE, clangd and Python packages.

ControllerCodeStudio runs this script in its console. Running it again repairs the installation: it only adds what is missing.
The lines "==> [step/steps]" move the progress bar (`EimProgress` in `idf.rs`).
"""

import hashlib
import json
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile

VERSION = "GCC 7.3.0"
PACKAGES = ["cmake==4.5.2", "ninja==1.13.2", "pyserial==3.5"]

# The compiler from Arduino also works on older systems, unlike newer builds.
GCC = "7.3.0-atmel3.6.1-arduino7"
GCC_URL = "https://downloads.arduino.cc/tools/avr-gcc-%s-%s"
AVRDUDE = "8.3"
AVRDUDE_URL = "https://github.com/avrdudes/avrdude/releases/download/v%s/%s"
CLANGD = "esp-21.1.3_20260408"
CLANGD_URL = "https://github.com/espressif/llvm-project/releases/download/%s/clangd-%s-%s.tar.xz"

# For every system: avr-gcc, AVRDUDE and clangd, each with its checksum.
FILES = {
    "linux-x86_64": [
        ("x86_64-pc-linux-gnu.tar.bz2", "bd8c37f6952a2130ac9ee32c53f6a660feb79bee8353c8e289eb60fdcefed91e"),
        ("avrdude_v8.3_Linux_64bit.tar.gz", "ef7461a5e09d666dcbeedb9bcb451cb21d0f1ce1c885a6700462bb6c9518fb46"),
        ("x86_64-linux-gnu", "7133e67db271ca96b30ec9f5c34c903eaf5fe10120cfe44f85eb88db7ddbe230"),
    ],
    "linux-aarch64": [
        ("aarch64-pc-linux-gnu.tar.bz2", "03d322b9df6da17289e9e7c6233c34a8535d9c645c19efc772ba19e56914f339"),
        ("avrdude_v8.3_Linux_ARM64.tar.gz", "3644f7e43b0e65697ae02ed118e0691bee10439993b6026c9e0072dd44fe2983"),
        ("aarch64-linux-gnu", "468e6fa03def6bcf0c0469d25b8d8b86212e5a94716d0b3db149f21b77791c54"),
    ],
    "darwin-x86_64": [
        ("x86_64-apple-darwin14.tar.bz2", "f6ed2346953fcf88df223469088633eb86de997fa27ece117fd1ef170d69c1f8"),
        ("avrdude_v8.3_macOS_64bit.tar.gz", "ad0268e2d24dd4ade1366c783a5c1f25386d0a737b4b07494246a1eedbdfc9eb"),
        ("x86_64-apple-darwin", "cb8ac31ea7f8e20da69cea9e1720500571c8f2bae335eb1721b676f7ef3950fe"),
    ],
    "windows-amd64": [
        ("i686-w64-mingw32.zip", "a54f64755fff4cb792a1495e5defdd789902a2a3503982e81b898299cf39800e"),
        ("avrdude-v8.3-windows-x64.zip", "8630c7d8bb9682a1685aaa9ad42550ae1131c9d13528f0d20975368ba615e9b0"),
        ("x86_64-w64-mingw32", "1a91c04bb570e0740eede529b20c98c2dd0be6750eb7d91a7226e19f3d88d490"),
    ],
}


def step(number, text):
    print("==> [%d/4] %s" % (number, text), flush=True)


def run(*command):
    subprocess.run(command, check=True)


def install(root, name, version, url, checksum):
    """Downloads and unpacks a tool, unless it is already there."""
    folder = os.path.join(root, "tools", name, version)
    if os.path.isdir(folder):
        print("already installed: " + folder, flush=True)
        return
    print(url, flush=True)
    archive = os.path.join(root, name + ".download")
    unpacked = folder + ".tmp"
    with urllib.request.urlopen(url, timeout=60) as response, open(archive, "wb") as f:
        shutil.copyfileobj(response, f)
    with open(archive, "rb") as f:
        if hashlib.sha256(f.read()).hexdigest() != checksum:
            sys.exit("error: wrong checksum of " + url)
    shutil.rmtree(unpacked, ignore_errors=True)
    if url.endswith(".zip"):
        with zipfile.ZipFile(archive) as z:
            z.extractall(unpacked)
    else:
        with tarfile.open(archive) as tar:
            if hasattr(tarfile, "data_filter"):
                tar.extractall(unpacked, filter="data")
            else:
                tar.extractall(unpacked)
    # Renamed at the end, so that an interrupted installation is not taken for a finished one.
    os.rename(unpacked, folder)
    os.remove(archive)


def main():
    root = os.path.abspath(sys.argv[1])
    system = ("%s-%s" % (platform.system(), platform.machine())).lower()
    # Macs with Apple chips run the programs for Intel.
    system = "darwin-x86_64" if system == "darwin-arm64" else system
    if system not in FILES:
        sys.exit("error: there are no AVR tools for this computer (%s)" % system)
    gcc, avrdude, clangd = FILES[system]
    os.makedirs(root, exist_ok=True)

    def status(text):
        with open(os.path.join(root, "ccs-install.json"), "w") as f:
            json.dump({"version": VERSION, "status": text}, f)

    status("in_progress")
    for name in ("PYTHONPATH", "PYTHONHOME"):
        os.environ.pop(name, None)

    step(1, "Downloading the compiler avr-gcc " + GCC)
    install(root, "avr-gcc", GCC, GCC_URL % (GCC, gcc[0]), gcc[1])
    step(2, "Downloading AVRDUDE " + AVRDUDE)
    install(root, "avrdude", AVRDUDE, AVRDUDE_URL % (AVRDUDE, avrdude[0]), avrdude[1])

    step(3, "Installing the Python packages")
    venv = os.path.join(root, "venv")
    run(sys.executable, "-m", "venv", "--clear", venv)
    python = os.path.join(venv, *(("Scripts", "python.exe") if os.name == "nt" else ("bin", "python")))
    run(python, "-m", "pip", "install", "--disable-pip-version-check", *PACKAGES)

    step(4, "Downloading clangd")
    install(root, "esp-clangd", CLANGD, CLANGD_URL % (CLANGD, CLANGD, clangd[0]), clangd[1])
    status("finished")
    print("The AVR SDK (%s, AVRDUDE %s) is ready: %s" % (VERSION, AVRDUDE, root), flush=True)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as e:
        sys.exit("error: the command failed with code %s: %s" % (e.returncode, " ".join(e.cmd)))
    except OSError as e:
        sys.exit("error: %s" % e)
