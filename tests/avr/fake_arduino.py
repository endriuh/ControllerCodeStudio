"""An Arduino Uno with its bootloader, pretended on a pseudo-terminal. Prints the port, and for every write the number of bytes.

Like an old Arduino Nano it answers only at 57600 baud. After the program is written, it sends a text to the monitor.
"""
import os
import pty
import termios
import threading
import time
import tty

master, slave = pty.openpty()
tty.setraw(slave)
print(os.ttyname(slave), flush=True)
memory = bytearray(b"\xff" * 32768)
written = 0


def need(n):
    data = b""
    while len(data) < n:
        data += os.read(master, n - len(data))
    return data


def talk():
    while True:
        time.sleep(0.3)
        if written and termios.tcgetattr(master)[4] == termios.B9600:
            os.write(master, b"hello from the board\r\n")


threading.Thread(target=talk, daemon=True).start()
address = 0
while True:
    command = need(1)[0]
    if termios.tcgetattr(master)[4] != termios.B57600 or command == 0x20:
        continue
    size = {0x41: 1, 0x42: 20, 0x45: 5, 0x55: 2, 0x56: 4, 0x64: 3, 0x74: 3}.get(command, 0)
    args, answer = need(size), b""
    if command == 0x41:
        answer = b"\x03"
    elif command == 0x55:
        address = (args[0] | args[1] << 8) * 2
    elif command == 0x56:
        answer = b"\0"
    elif command == 0x64:
        data = need(args[0] << 8 | args[1])
        memory[address:address + len(data)] = data
        written += len(data)
    elif command == 0x74:
        answer = bytes(memory[address:address + (args[0] << 8 | args[1])])
    elif command == 0x75:
        answer = bytes.fromhex("1e950f")
    need(1)
    os.write(master, b"\x14" + answer + b"\x10")
