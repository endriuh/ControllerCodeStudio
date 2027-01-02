"""An “Arduino as ISP” programmer with an ATmega328P, pretended on a pseudo-terminal. Prints the port.

Arguments: the file for the state of the chip, and the starting low, high and extended fuses. After every connection the file has
the fuses, all the fuses ever written and the used ranges of the flash.
"""
import json
import os
import pty
import sys
import tty

master, slave = pty.openpty()
tty.setraw(slave)
memory = bytearray(b"\xff" * 32768)
# A bootloader that was there before.
memory[0x7E00:0x8000] = b"\x11" * 512
fuses = dict(zip("lhe", (int(f, 16) for f in sys.argv[2:5])))
changed = []


def need(n):
    data = b""
    while len(data) < n:
        data += os.read(master, n - len(data))
    return data


def save():
    used = [i // 128 * 128 for i in range(0, len(memory), 128) if memory[i:i + 128] != b"\xff" * 128]
    with open(sys.argv[1] + ".tmp", "w") as f:
        json.dump({"fuses": fuses, "changed": changed, "first": min(used, default=-1), "last": max(used, default=-1)}, f)
    os.replace(sys.argv[1] + ".tmp", sys.argv[1])


def isp(a, b, c, d):
    """A command in the language of the chip itself."""
    global memory
    if (a, b) == (0xAC, 0x80):
        memory = bytearray(b"\xff" * 32768)
    elif a == 0xAC and b in (0xA0, 0xA8, 0xA4):
        name = {0xA0: "l", 0xA8: "h", 0xA4: "e"}[b]
        fuses[name] = d
        changed.append(name)
    elif a == 0x30:
        return (0x1E, 0x95, 0x0F)[c & 3]
    elif (a, b) in ((0x50, 0), (0x58, 8), (0x50, 8)):
        return fuses[{(0x50, 0): "l", (0x58, 8): "h", (0x50, 8): "e"}[a, b]]
    elif (a, b) == (0x58, 0):
        return 0xFF
    return 0


save()
print(os.ttyname(slave), flush=True)
address = 0
while True:
    command = need(1)[0]
    if command == 0x20:
        continue
    size = {0x41: 1, 0x42: 20, 0x45: 5, 0x55: 2, 0x56: 4, 0x64: 3, 0x74: 3}.get(command, 0)
    args, answer = need(size), b""
    if command == 0x41:
        answer = b"\x03"
    elif command == 0x51:
        save()
    elif command == 0x55:
        address = (args[0] | args[1] << 8) * 2
    elif command == 0x56:
        answer = bytes([isp(*args)])
    elif command == 0x64:
        data = need(args[0] << 8 | args[1])
        if args[2] == 0x46:
            memory[address:address + len(data)] = data
    elif command == 0x74:
        answer = bytes(memory[address:address + (args[0] << 8 | args[1])])
    elif command == 0x75:
        answer = bytes.fromhex("1e950f")
    need(1)
    os.write(master, b"\x14" + answer + b"\x10")
