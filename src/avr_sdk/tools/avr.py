"""Builds and flashes AVR projects: the counterpart of `idf.py`, made by ControllerCodeStudio.

Usage, in the project folder: avr.py [options] command [command...]
"""

import argparse
import glob
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request

BUILD = "build"

# Speeds of the Arduino bootloaders: new ones, those of older Nano boards, and the oldest ones.
BOOTLOADER_BAUDS = {"arduino": [115200, 57600, 19200], "wiring": [115200]}
# Programmers on a serial port; the others are found on USB.
SERIAL = ("arduino", "wiring", "arduino_as_isp", "stk500v2")
# USB programmers with their identifiers, to tell a missing programmer from missing rights.
USB = {
    "usbasp": ["16c0:05dc"],
    "usbtiny": ["1781:0c9f", "2341:0049"],
    "avrispmkII": ["03eb:2104"],
    "atmelice_isp": ["03eb:2141"],
    "pickit4_isp": ["03eb:2177", "03eb:2178", "03eb:2179"],
    "snap_isp": ["03eb:2180", "03eb:217f", "03eb:2181"],
    "xplainedmini": ["03eb:2145"],
    "micronucleus": ["16d0:0753"],
}
# Ready bootloaders from Arduino for a chip and its clock: the file, its checksum and the size of the boot section in bytes.
# Each one knows the signature of its chip, so e.g. the one for ATmega328P does not work in ATmega328PB.
BOOTLOADERS = {
    ("atmega8", 16000000): ("optiboot/optiboot_atmega8.hex", "52a7775d05a9b76a00e2409747f3be13d6b97cbcde835ba69f711f7bb19acad1", 512),
    ("atmega8a", 16000000): ("optiboot/optiboot_atmega8.hex", "52a7775d05a9b76a00e2409747f3be13d6b97cbcde835ba69f711f7bb19acad1", 512),
    ("atmega168", 16000000): ("optiboot/optiboot_atmega168.hex", "0ddfc5712f6b070520f86cca294ed6883e8bd463f3cc806f15de5e2deca8cd65", 512),
    ("atmega168a", 16000000): ("optiboot/optiboot_atmega168.hex", "0ddfc5712f6b070520f86cca294ed6883e8bd463f3cc806f15de5e2deca8cd65", 512),
    ("atmega328p", 16000000): ("optiboot/optiboot_atmega328.hex", "3fe5f1e25110ba20ca8ec7b520c1146417bcf864c80ebd960edeb16efa5b9a61", 512),
    ("atmega328p", 8000000): ("atmega/ATmegaBOOT_168_atmega328_pro_8MHz.hex", "93dc675cb8dbfe2c65a9034e81f41f4b2a85edbb8c3e9fbe4108d655af045a8b", 2048),
    ("atmega2560", 16000000): ("stk500v2/stk500boot_v2_mega2560.hex", "081bd53f385df747b03bdafe7e154c1f72589f490be8138f3c4cc5517c93253b", 8192),
}
BOOTLOADER_URL = "https://raw.githubusercontent.com/arduino/ArduinoCore-avr/1.8.6/bootloaders/"


def fail(text):
    sys.exit("\nerror: " + text)


def run(command, **options):
    print("$ " + " ".join(command), flush=True)
    return subprocess.run(command, **options).returncode


# ---------------------------------------------------------------- building


def cache():
    """Values remembered by CMake."""
    try:
        with open(os.path.join(BUILD, "CMakeCache.txt"), encoding="utf-8") as f:
            return dict(re.findall(r"^([A-Za-z_]+):[A-Z]+=(.*)$", f.read(), re.M))
    except OSError:
        return {}


def same_path(a, b):
    return os.path.normcase(os.path.realpath(a)) == os.path.normcase(os.path.realpath(b))


def configure(args, force):
    known = cache()
    wanted = {"AVR_MCU": args.mcu or known.get("AVR_MCU"), "AVR_F_CPU": args.f_cpu or known.get("AVR_F_CPU")}
    wanted = {k: str(v) for k, v in wanted.items() if v}
    compiler = shutil.which("avr-gcc")
    if not compiler:
        fail("avr-gcc not found. Repair the AVR SDK installation.")
    # CMake refuses a folder of a project that has been moved, and does not notice another compiler.
    if known and not (same_path(known.get("CMAKE_HOME_DIRECTORY", ""), ".") and same_path(known.get("CMAKE_C_COMPILER", ""), compiler)):
        clean_build()
        known = {}
    ready = os.path.isfile(os.path.join(BUILD, "build.ninja")) and all(known.get(k) == v for k, v in wanted.items())
    if ready and not force:
        return
    code = run(["cmake", "-G", "Ninja", "-S", ".", "-B", BUILD] + ["-D%s=%s" % i for i in sorted(wanted.items())])
    if code:
        sys.exit(code)


def output(key):
    """A file made by the last build. Without one the script ends."""
    try:
        with open(os.path.join(BUILD, "project_description.json"), encoding="utf-8") as f:
            return os.path.join(BUILD, json.load(f)[key])
    except (OSError, ValueError, KeyError):
        fail("the project has not been built yet")


def sizes():
    """The used flash and RAM."""
    out = subprocess.run(["avr-size", "-A", output("app_elf")], stdout=subprocess.PIPE, check=True).stdout.decode()
    parts = {w[0]: int(w[1]) for w in map(str.split, out.splitlines()) if len(w) == 3 and w[1].isdigit()}
    total = lambda *names: sum(parts.get(n, 0) for n in names)
    return total(".text", ".data"), total(".data", ".bss", ".noinit")


def show_size(args):
    """Prints the usage and stops when the program does not fit: the linker does not know the exact limits."""
    too_large = []
    for name, used, limit in zip(("Flash", "RAM"), sizes(), (args.max_flash, args.max_ram)):
        print("%-6s %6d B" % (name + ":", used) + (" of %d B (%.1f%%)" % (limit, 100 * used / limit) if limit else ""))
        if limit and used > limit:
            too_large.append("%s by %d B" % (name, used - limit))
    sys.stdout.flush()
    if too_large:
        fail("the program does not fit in the chip: too much " + " and ".join(too_large))


def build(args):
    configure(args, False)
    code = run(["cmake", "--build", BUILD])
    if code:
        sys.exit(code)
    show_size(args)


def size_files(_):
    output("app_elf")
    files = sorted(glob.glob(os.path.join(BUILD, "parts", "**", "*.obj"), recursive=True))
    sys.exit(subprocess.call(["avr-size"] + files) if files else 0)


def clean(_):
    if os.path.isfile(os.path.join(BUILD, "build.ninja")):
        code = run(["cmake", "--build", BUILD, "--target", "clean"])
        if code:
            sys.exit(code)


def clean_build():
    # A folder of this name may also be the user's own.
    if os.path.isdir(BUILD) and not os.path.isfile(os.path.join(BUILD, "CMakeCache.txt")):
        fail("the folder `build` was not made by CMake, so it stays. Delete it by hand if it is not needed.")
    shutil.rmtree(BUILD, ignore_errors=True)


# ---------------------------------------------------------------- flashing


class Avrdude:
    """A connection with the chip that has been checked before anything is written."""

    def __init__(self, args):
        if not args.mcu or not args.programmer:
            fail("give the chip and the programmer: --mcu, --programmer")
        self.args = args
        self.name = args.programmer
        self.options = ["avrdude", "-c", self.name, "-p", args.mcu]
        if self.name in SERIAL:
            if not args.port:
                fail("give the serial port: -p")
            self.options += ["-P", args.port]
        if self.name == "micronucleus":
            # The bootloader works only for a few seconds after the board is connected.
            print("\n>>> Unplug the board and plug it in again now. Waiting 60 seconds...\n", flush=True)
            self.options += ["-x", "wait=60"]
            return
        self.connect()

    def attempts(self):
        """Settings to try, starting with the most likely one."""
        if self.name in BOOTLOADER_BAUDS:
            # The speed that worked last time comes first.
            bauds = sorted(BOOTLOADER_BAUDS[self.name], key=lambda b: b != last_baud())
            bauds = [self.args.baud] if self.args.baud else bauds
            return [["-b", str(b)] + (["-x", "attempts=3"] if self.name == "arduino" else []) for b in bauds]
        if self.name in SERIAL:
            return [["-b", str(self.args.baud)] if self.args.baud else []]
        # The programming clock must be slower than a quarter of the chip clock, and new chips run at 1 MHz.
        fast = (self.args.f_cpu or 0) >= 8000000
        return [["-B", c] for c in (["1MHz", "125kHz"] if fast else ["125kHz", "10kHz"])]

    def connect(self):
        text = ""
        for options in self.attempts():
            print("Connecting: %s %s" % (self.name, " ".join(options)), flush=True)
            done = subprocess.run(self.options + options, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            text = done.stdout.decode(errors="replace")
            if done.returncode == 0:
                self.options += options
                if self.name in BOOTLOADER_BAUDS:
                    last_baud(int(options[1]))
                return
            # Another speed will not help when the chip has already answered or there is nothing to connect to.
            if "signature" in text and "expected" in text.lower() or self.missing(text):
                break
        print(text.strip(), flush=True)
        fail(self.hint(text))

    def missing(self, text):
        text = text.lower()
        return any(t in text for t in ("cannot open", "can't open", "cannot find", "no such file", "permission denied", "not find"))

    def hint(self, text):
        text = text.lower()
        if "signature" in text and "expected" in text:
            return "another chip is connected than the one chosen in the project."
        if self.name in SERIAL:
            if os.path.exists(self.args.port) and not os.access(self.args.port, os.R_OK | os.W_OK):
                return "no rights to %s. Add yourself to its group: sudo usermod -aG dialout $USER, then log in again." % self.args.port
            return "the chip does not answer. Check the port, the cable and the programmer chosen in the project."
        ids = USB.get(self.name, [])
        found = usb_devices(ids)
        if found is not None:
            if not found:
                return "the programmer %s is not connected to USB." % self.name
            if not any(os.access(f, os.W_OK) for f in found):
                rules = "".join(
                    '\n  echo \'SUBSYSTEM=="usb", ATTR{idVendor}=="%s", ATTR{idProduct}=="%s", MODE="0666"\' | '
                    "sudo tee -a /etc/udev/rules.d/60-avr.rules" % tuple(i.split(":")) for i in ids)
                return "no rights to the programmer. Run these commands in a terminal and connect it again:%s\n  sudo udevadm control --reload" % rules
        return "the chip does not answer. Check the wires between the programmer and the chip, its power supply and its clock."

    def write(self, *options):
        code = run(self.options + list(options))
        if code:
            fail(self.hint("") if self.name == "micronucleus" else "avrdude ended with code %d" % code)

    def settings(self):
        """The fuse bits under their names in AVRDUDE; empty when they cannot be read."""
        done = subprocess.run(self.options + ["-qq", "-T", "config"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        text = done.stdout.decode(errors="replace")
        if done.returncode:
            print(text.strip(), flush=True)
            return {}
        return dict(re.findall(r"^config (\w+)=(\S+)", text, re.M))

    def set_boot(self, **wanted):
        """Changes where the chip starts. These are the only fuse bits that the program writes: unlike the others they cannot lock the chip."""
        assert set(wanted) <= {"bootrst", "bootsz"}
        now = self.settings()
        changes = ["%s=%s" % (k, v) for k, v in wanted.items() if now.get(k) != v]
        if not changes:
            return
        self.write(*[a for c in changes for a in ("-T", "config " + c)])
        now = self.settings()
        # Pretended writing remembers nothing.
        if self.name != "dryrun" and any(now.get(k) != v for k, v in wanted.items()):
            fail("the memory was written, but the chip did not accept the fuse bits: " + ", ".join(changes))


def last_baud(new=None):
    """The bootloader speed that worked last time in this project, or its change."""
    path = os.path.join(BUILD, ".ccs", "bootloader_baud")
    try:
        if new:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                f.write(str(new))
        with open(path) as f:
            return int(f.read())
    except (OSError, ValueError):
        return None


def usb_devices(ids):
    """Device files of connected USB devices; None when the system does not show them."""
    root = "/sys/bus/usb/devices"
    if not os.path.isdir(root):
        return None
    out = []
    for dev in os.listdir(root):
        def read(name):
            try:
                with open(os.path.join(root, dev, name)) as f:
                    return f.read().strip()
            except OSError:
                return ""
        if "%s:%s" % (read("idVendor"), read("idProduct")) in ids:
            out.append("/dev/bus/usb/%03d/%03d" % (int(read("busnum")), int(read("devnum"))))
    return out


def bootloader(args):
    return args.programmer in BOOTLOADER_BAUDS or args.programmer == "micronucleus"


def only_isp(args):
    if bootloader(args):
        fail("this needs a programmer connected to the chip, e.g. USBasp. The bootloader cannot do it.")


def flash(args):
    if args.file:
        file = args.file
        if not os.path.isfile(file):
            fail("no such file: " + file)
    else:
        build(args)
        file = output("app_bin")
    chip = Avrdude(args)
    # Arduino bootloaders erase the memory page by page while writing, and do not know the command that erases it all.
    chip.write(*(["-D"] if args.programmer in BOOTLOADER_BAUDS else []), "-U", "flash:w:%s:a" % file)
    if not bootloader(args):
        without_bootloader(chip, args)


def without_bootloader(chip, args):
    """A programmer has erased the bootloader, so the chip must start from the program."""
    now = chip.settings()
    if now.get("bootrst") != "boot_section":
        return
    size = re.match(r"bs_(\d+)w$", now.get("bootsz", ""))
    # The user's own file may contain a bootloader.
    if args.file and not (size and args.max_flash):
        return
    if args.file and has_bootloader(args.file, args.max_flash - 2 * int(size.group(1))):
        print("\nThe file contains a bootloader, so the chip still starts from it.", flush=True)
        return
    print("\nThe program is without a bootloader, so the chip will start directly from it.", flush=True)
    chip.set_boot(bootrst="application")


def has_bootloader(file, start):
    """Whether something separate from the program begins at the start of the boot section."""
    kind = os.path.splitext(file)[1].lower()
    if kind == ".bin":
        with open(file, "rb") as f:
            data = f.read()
        return data[start:start + 2] not in (b"", b"\xff\xff") and data[start - 2:start] == b"\xff\xff"
    with tempfile.TemporaryDirectory() as folder:
        if kind == ".elf":
            hex_file = os.path.join(folder, "program.hex")
            subprocess.run(["avr-objcopy", "-O", "ihex", "-j", ".text", "-j", ".data", file, hex_file], check=True)
            file = hex_file
        with open(file) as f:
            records = [bytes.fromhex(line.strip()[1:]) for line in f if line.startswith(":")]
    used, base = set(), 0
    for r in records:
        if r[3] == 0:
            at = base + (r[1] << 8 | r[2])
            used.update(range(at, at + r[0]))
        elif r[3] in (2, 4):
            base = (r[4] << 8 | r[5]) << (4 if r[3] == 2 else 16)
    return start in used and start - 1 not in used


def bootloader_file(name, checksum):
    """Downloads a bootloader once and keeps it in the SDK."""
    folder = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "bootloaders")
    path = os.path.join(folder, os.path.basename(name))
    good = lambda data: hashlib.sha256(data).hexdigest() == checksum
    try:
        with open(path, "rb") as f:
            if good(f.read()):
                return path
    except OSError:
        pass
    print("Downloading " + BOOTLOADER_URL + name, flush=True)
    try:
        with urllib.request.urlopen(BOOTLOADER_URL + name, timeout=30) as response:
            data = response.read()
        if not good(data):
            fail("the downloaded bootloader has a wrong checksum")
        os.makedirs(folder, exist_ok=True)
        with open(path + ".tmp", "wb") as f:
            f.write(data)
        os.replace(path + ".tmp", path)
    except OSError as e:
        fail("cannot download the bootloader: %s" % e)
    return path


def bootloader_flash(args):
    only_isp(args)
    known = BOOTLOADERS.get((args.mcu, args.f_cpu))
    if not known:
        fail("there is no ready bootloader for this chip with this clock.")
    name, checksum, size = known
    file = bootloader_file(name, checksum)
    chip = Avrdude(args)
    now = chip.settings()
    if not now:
        fail("cannot read the fuse bits, so nothing has been written.")
    # With another clock the bootloader would use a wrong speed of the serial port. Checked before the chip is erased.
    source, mhz = now.get("sut_cksel", ""), args.f_cpu // 1000000
    slow = now.get("ckdiv8") == "by_8" or re.match("extlofxtal|extrcosc", source) or "_0mhz" in source
    internal = source.startswith("intrcosc") and not (mhz == 8 and "_8mhz" in source)
    if slow or internal:
        fail("the fuse bits of the chip set another clock (%s%s) than %d MHz, which this bootloader needs, so nothing has been written. "
             "The program does not change the clock, because without a crystal the chip would stop answering."
             % (source, ", divided by 8" if now.get("ckdiv8") == "by_8" else "", mhz))
    chip.write("-U", "flash:w:%s:i" % file)
    chip.set_boot(bootsz="bs_%dw" % (size // 2), bootrst="boot_section")
    print("\nThe bootloader is ready. To flash programs with it, connect the serial port and choose the programmer %s."
          % ("Arduino Mega (USB)" if args.mcu == "atmega2560" else "Arduino (USB)"), flush=True)


def eeprom_flash(args):
    only_isp(args)
    build(args)
    file = output("app_bin")[:-len(".hex")] + ".eep"
    with open(file) as f:
        # Without data there is only the end-of-file record.
        if sum(1 for line in f if line.strip()) < 2:
            fail("the program has no EEPROM data: no variable is marked with EEMEM.")
    # Without `-D` the program would be erased.
    Avrdude(args).write("-D", "-U", "eeprom:w:%s:i" % file)


def erase_flash(args):
    only_isp(args)
    Avrdude(args).write("-e")


def fuses(args):
    only_isp(args)
    Avrdude(args).write("-T", "config")
    if args.f_cpu:
        print("\nThe project assumes a clock of %g MHz." % (args.f_cpu / 1e6), flush=True)


def reset(args):
    """The programmer holds the chip in reset while it is connected, so a connection alone starts the program again."""
    only_isp(args)
    Avrdude(args)


# ---------------------------------------------------------------- serial monitor


class Keys:
    """Keys from the terminal, without waiting for Enter."""

    def __init__(self):
        self.old = None
        if os.name != "nt" and sys.stdin.isatty():
            import termios
            fd = sys.stdin.fileno()
            self.old = termios.tcgetattr(fd)
            new = termios.tcgetattr(fd)
            new[0] &= ~(termios.ICRNL | termios.IXON)
            new[3] &= ~(termios.ICANON | termios.ECHO | termios.ISIG | termios.IEXTEN)
            termios.tcsetattr(fd, termios.TCSANOW, new)

    def read(self):
        if os.name == "nt":
            import msvcrt
            out = b""
            while msvcrt.kbhit():
                out += msvcrt.getwch().encode()
            return out
        import select
        fd = sys.stdin.fileno()
        return os.read(fd, 1024) if select.select([fd], [], [], 0)[0] else b""

    def restore(self):
        if self.old:
            import termios
            termios.tcsetattr(sys.stdin.fileno(), termios.TCSANOW, self.old)


def note(text):
    print("\n--- %s" % text, flush=True)


def monitor(args):
    import serial

    baud = args.monitor_baud or 9600
    if not args.port:
        fail("give the serial port: -p")
    try:
        # On Arduino boards opening the port resets the chip, so the output starts from the beginning of the program.
        port = serial.Serial(args.port, baud, timeout=0.05)
    except serial.SerialException as e:
        fail(str(e))
    note("%s, %d baud. Quit: Ctrl+], reset: Ctrl+T Ctrl+R" % (args.port, baud))
    keys, command = Keys(), False
    try:
        while True:
            try:
                data = port.read(max(1, port.in_waiting)) if port.is_open else time.sleep(0.5)
                if data:
                    sys.stdout.buffer.write(data)
                    sys.stdout.buffer.flush()
                if not port.is_open:
                    port.open()
                    note("connected again")
                send = b""
                for key in keys.read():
                    if key == 0x1D:
                        return
                    if command and key == 0x12:
                        port.dtr = port.rts = False
                        time.sleep(0.1)
                        port.dtr = port.rts = True
                    elif key != 0x14:
                        send += b"\n" if key == 0x0D else bytes([key])
                    command = key == 0x14
                if send:
                    port.write(send)
            except (serial.SerialException, OSError):
                if port.is_open:
                    port.close()
                    note("the port has been disconnected, waiting for it")
    finally:
        keys.restore()


COMMANDS = {
    "build": build,
    "reconfigure": lambda args: configure(args, True),
    "flash": flash,
    "eeprom-flash": eeprom_flash,
    "bootloader-flash": bootloader_flash,
    "erase-flash": erase_flash,
    "fuses": fuses,
    "reset": reset,
    "monitor": monitor,
    "size": build,
    "size-files": size_files,
    "clean": clean,
    "fullclean": lambda _: clean_build() if os.path.isdir(BUILD) else None,
}


def main():
    p = argparse.ArgumentParser(prog="avr.py", description="Builds and flashes AVR projects.")
    p.add_argument("-p", "--port", help="serial port")
    p.add_argument("-b", "--baud", type=int, help="flashing speed; by default chosen automatically")
    p.add_argument("--mcu", help="chip, e.g. atmega328p")
    p.add_argument("--f-cpu", type=int, help="clock of the chip in hertz")
    p.add_argument("--programmer", help="programmer name from avrdude, e.g. arduino or usbasp")
    p.add_argument("--max-flash", type=int, help="space for the program in bytes")
    p.add_argument("--max-ram", type=int, help="RAM of the chip in bytes")
    p.add_argument("--monitor-baud", type=int, help="speed of the serial monitor, by default 9600")
    p.add_argument("--file", help="flash this file without building the project")
    p.add_argument("commands", nargs="+", choices=COMMANDS, metavar="command", help=", ".join(COMMANDS))
    args = p.parse_args()
    for name in args.commands:
        print("Executing action: " + name, flush=True)
        COMMANDS[name](args)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except FileNotFoundError as e:
        sys.exit("error: program not found: %s. Repair the AVR SDK installation." % e.filename)
