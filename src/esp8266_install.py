"""Installs ESP8266_RTOS_SDK with its compiler, Python packages and clangd in one folder.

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

URL = "https://github.com/espressif/ESP8266_RTOS_SDK.git"
# The SDK is no longer developed, so this is the version the program was tested with: v3.4 with later fixes.
COMMIT = "858c7c2eb9004691f2c736c64a23715f6ea900c4"
VERSION = "v3.4-858c7c2"

# The SDK imports `pkg_resources`, which setuptools 81 and later no longer contain.
SETUPTOOLS = "setuptools<81"

CLANGD = "esp-21.1.3_20260408"
CLANGD_URL = "https://github.com/espressif/llvm-project/releases/download/%s/clangd-%s-%s.tar.xz"
CLANGD_FILES = {
    "linux-x86_64": ("x86_64-linux-gnu", "7133e67db271ca96b30ec9f5c34c903eaf5fe10120cfe44f85eb88db7ddbe230"),
    "darwin-x86_64": ("x86_64-apple-darwin", "cb8ac31ea7f8e20da69cea9e1720500571c8f2bae335eb1721b676f7ef3950fe"),
    "windows-amd64": ("x86_64-w64-mingw32", "1a91c04bb570e0740eede529b20c98c2dd0be6750eb7d91a7226e19f3d88d490"),
}


def step(number, text):
    print("==> [%d/5] %s" % (number, text), flush=True)


def run(*command, **options):
    subprocess.run([str(c) for c in command], check=True, **options)


def git(sdk, *args):
    run("git", "-C", sdk, *args)


def download_sdk(sdk):
    if not os.path.isdir(os.path.join(sdk, ".git")):
        os.makedirs(sdk, exist_ok=True)
        git(sdk, "init", "-q")
        git(sdk, "remote", "add", "origin", URL)
    head = subprocess.run(["git", "-C", sdk, "rev-parse", "-q", "--verify", "HEAD"], stdout=subprocess.PIPE, text=True)
    if head.stdout.strip() != COMMIT:
        git(sdk, "fetch", "--progress", "--depth", "1", "origin", COMMIT)
        git(sdk, "-c", "advice.detachedHead=false", "checkout", "-q", "FETCH_HEAD")
    # Brings back missing files and leaves the changed ones.
    missing = subprocess.run(["git", "-C", sdk, "ls-files", "-d", "-z"], stdout=subprocess.PIPE, check=True).stdout
    subprocess.run(["git", "-C", sdk, "checkout-index", "-q", "-z", "--stdin"], input=missing, check=True)
    with open(os.path.join(sdk, "version.txt"), "w") as f:
        f.write(VERSION + "\n")


def fix_esptool(sdk):
    """Lets small programs be built.

    The check comes from the ESP32. It compares only the beginnings of the segments, so it rejects a program with less than 64 KB of code,
    although on the ESP8266 the flash is mapped as a whole and in larger programs the same segments also share a page.
    """
    path = os.path.join(sdk, "components", "esptool_py", "esptool", "esptool.py")
    with open(path, encoding="utf-8", newline="") as f:
        text = f.read()
    check = "if segment.addr // IROM_ALIGN == last_addr // IROM_ALIGN:"
    at = text.find(check, text.find("class ESP8266V3FirmwareImage"))
    if 0 <= at < text.find("class ESP32FirmwareImage"):
        text = text[:at] + "if False:  # Disabled by ControllerCodeStudio, not needed on the ESP8266." + text[at + len(check):]
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)


def install_clangd(root):
    folder = os.path.join(root, "tools", "esp-clangd", CLANGD)
    if os.path.isdir(folder):
        return
    name, checksum = CLANGD_FILES[("%s-%s" % (platform.system(), platform.machine())).lower()]
    url = CLANGD_URL % (CLANGD, CLANGD, name)
    print(url, flush=True)
    archive = os.path.join(root, "clangd.tar.xz")
    unpacked = folder + ".tmp"
    with urllib.request.urlopen(url, timeout=60) as response, open(archive, "wb") as f:
        shutil.copyfileobj(response, f)
    with open(archive, "rb") as f:
        if hashlib.sha256(f.read()).hexdigest() != checksum:
            sys.exit("error: wrong checksum of " + url)
    shutil.rmtree(unpacked, ignore_errors=True)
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
    sdk = os.path.join(root, "ESP8266_RTOS_SDK")
    system = ("%s-%s" % (platform.system(), platform.machine())).lower()
    if system not in CLANGD_FILES:
        sys.exit("error: Espressif does not provide the ESP8266 compiler for this computer (%s)" % system)
    os.makedirs(root, exist_ok=True)

    def status(text):
        with open(os.path.join(root, "ccs-install.json"), "w") as f:
            json.dump({"version": VERSION, "status": text}, f)

    status("in_progress")
    # Variables of another ESP-IDF must not get mixed up with this installation.
    for name in [n for n in os.environ if n.startswith(("IDF_", "ESP_IDF"))] + ["PYTHONPATH", "PYTHONHOME"]:
        os.environ.pop(name, None)
    os.environ.update(IDF_PATH=sdk, IDF_TOOLS_PATH=root)

    step(1, "Downloading ESP8266_RTOS_SDK " + VERSION)
    download_sdk(sdk)
    step(2, "Downloading the SDK libraries")
    git(sdk, "submodule", "update", "--init", "--recursive", "--depth", "1")

    fix_esptool(sdk)

    step(3, "Downloading the compiler")
    tools = ["xtensa-lx106-elf"] + (["mconf"] if os.name == "nt" else [])
    run(sys.executable, os.path.join(sdk, "tools", "idf_tools.py"), "install", *tools)

    step(4, "Installing the Python packages")
    venv = os.path.join(root, "venv")
    run(sys.executable, "-m", "venv", "--clear", venv)
    python = os.path.join(venv, *(("Scripts", "python.exe") if os.name == "nt" else ("bin", "python")))
    run(python, "-m", "pip", "install", "--disable-pip-version-check", "-r", os.path.join(sdk, "requirements.txt"), SETUPTOOLS)
    run(python, "-W", "ignore", os.path.join(sdk, "tools", "check_python_dependencies.py"))

    step(5, "Downloading clangd")
    install_clangd(root)
    # The archives have already been unpacked.
    shutil.rmtree(os.path.join(root, "dist"), ignore_errors=True)
    status("finished")
    print("ESP8266_RTOS_SDK %s is ready: %s" % (VERSION, sdk), flush=True)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as e:
        sys.exit("error: the command failed with code %s: %s" % (e.returncode, " ".join(e.cmd)))
    except OSError as e:
        sys.exit("error: %s" % e)
