# ControllerCodeStudio

A development environment (IDE) for microcontrollers, from the **ESP32**, **ESP8266** and **AVR** families,<br>
written in Rust and based on the official ESP-IDF and ESP8266_RTOS_SDK from Espressif, and on avr-gcc with AVRDUDE.

## Features

- **Projects** – a start screen with a list of recently opened projects; creating an empty C or C++ project or
  a project from any ESP-IDF example; opening existing ESP-IDF directories.
- **Import** – a project from CLion, Visual Studio Code, Eclipse or PlatformIO is copied to a new directory, without the build
  results and settings of that program. <br>Code from outside ESP-IDF goes to `main`, and the CMake files are created anew.
- **Renaming a project** – File → Rename project changes the name in the project files, the project folder and the paths to it. <br>The files
  with the name are listed first, so you can exclude some of them.
- **ESP-IDF** – downloading a chosen version through EIM (ESP-IDF Installation Manager) or pointing to your own
  `espressif` directory. The program sets the environment variables itself.
- **Chips** – the list comes from the chosen ESP-IDF version, so it covers the whole ESP32 family (S2, S3, C2, C3, C5, C6,
  C61, H2, P4…). New projects are set to 4 MB of flash, or 2 MB for chips that sometimes come with less (e.g. C2, H2).
- **Editor** – syntax highlighting (C/C++, CMake, Kconfig/sdkconfig, Python, JSON, YAML), automatic indentation,
  suggestions of names available in the given file (`CONFIG_…` macros after typing `CONFIG`, also headers in `#include`, e.g. `gpio` → `driver/gpio.h`), automatic closing of brackets and quotes, adding a missing `#include` with a button or Alt+Enter, suggesting variable names after typing a type (`Sensor` → `sensor`), symbol descriptions, formatting, find and replace, autosave.
- **Writing code** – after you type a parenthesis, the function parameters are shown with the current one highlighted. <br>Occurrences of the word under the cursor and the matching bracket are
  marked, and vertical lines show the indentation. <br>Lines can be duplicated, deleted, moved and joined.
- **Blocks and classes** – the `-` sign next to a line number folds the code in braces, and `+` or the ellipsis after the brace unfolds it. <br>Braces of successive levels
  have five repeating colors. <br>Class functions have marks next to the line numbers: a click switches between the declaration and the definition,
  and at `override` goes to the base class function. <br>A down arrow means a virtual function, and an up arrow an overriding one.
- **Live code analysis** – errors and warnings are underlined as you type (clangd from Espressif). <br>Code disabled by `#if`
  with the current `CONFIG_…` options is grayed out.
- **Quick fixes** – Alt+Enter or the light bulb next to the line number shows ready fixes for errors, e.g. a missing semicolon, a typo
  in a name, a wrong character in `printf` or a name that breaks the naming rules.
- **Code templates** – a shortcut at the beginning of a line and Tab insert ready code: `for`, `while`, `do`, `if`, `switch`, `struct`, `enum`, `log`,
  `delay`, `task`, `timer`, `isr` (GPIO interrupt), `i2c`, `nvs`, `wifi`. <br>Tab goes to the next place to fill in, Shift+Tab
  goes back, and Escape finishes. Missing `#include` lines are added automatically. <br>Outside a function `task` inserts a task function, and inside a function the code that starts it;
  `timer`, `isr`, `i2c`, `nvs` and `log` work similarly.
- **Navigation** – Ctrl+click on a type or function opens its definition; the “Symbols” panel shows what you are looking for:
  definitions, declarations, references or everything at once (“Find all”, the lists can be collapsed), also from ESP-IDF files.
  <br>On an `#include` line the “Go to file” command opens the header.
- **Quick switching** – a file opens by a part of its name, also directly at a line (`main.c:120`), and a single shortcut switches
  between a `.c`/`.cpp` file and its header. “File structure” is a list of the file's functions, types and variables with a search by name.
- **Renaming** a variable, function, class or type in the whole project, with a preview of the changes. <br>After a file or folder is renamed,
  the program itself corrects the `#include` lines and the paths in `CMakeLists.txt` (e.g. `SRCS`).
- **`CMakeLists.txt` fills itself in** – a new source file or class is added to `SRCS`, and a new folder in a component to `INCLUDE_DIRS`,
  if they are not there yet. <br>Files and folders deleted in the tree disappear from these lists.
  The three-dot menu above the tree reloads CMake or creates `main/CMakeLists.txt` anew from the files in `main` and its subfolders.
  The result of reloading is in the “CMake” tab next to “Console”.
- **Console** – building, flashing, the port monitor, `menuconfig` and a regular terminal with the ESP-IDF environment ready.
  Compiler errors go to the clickable “Problems” list, which “Save log” writes to a file. The “Clear” button clears the console, the terminal, “Problems”, “Symbols” and “Search”.
  `menuconfig` opens in a separate window that is moved by its top bar; ✖ closes it and asks about saving if there are unsaved changes.
- **AI** – the “AI” tab (hidden at first, turned on in the “View” menu) runs Claude Code, ChatGPT (Codex) or Gemini in the project folder. <br>“Start” opens the chat and “Stop” ends it.
  The “Permissions” list goes from the weakest to the strongest, which asks about nothing. <br>A change is remembered and works at once: the program starts again and resumes the same conversation.
  The program, model, arguments and the AI used in the tab are chosen in Settings → AI.
  Settings → Terminal changes the font, its size, the text color and the background (from light gray to black) of the “Terminal” and “AI” tabs.
- **File tree** – next to the project folder it shows the `esp-idf` folder of the version in use, for viewing components and examples
  (read-only files). <br>The “New” menu under the right mouse button creates classes, C/C++ files, HTML, `CMakeLists.txt` and folders.
- **ESP-IDF commands** – the “Project” menu also builds and flashes only parts of the program, shows its size by
  components and files, creates a single `.bin` or UF2 file and reads the chip diagnostics.
  The Debug or Release mode is chosen in the project settings.
- **Output file** – “Project → Show output file” opens the folder with the built `.bin` file. <br>“Flash output file” writes any `.bin` file to the board
  without building, also together with the port monitor. <br>The program recognizes what is in the file (the program, the bootloader, the partition table or the whole flash image)
  and sets the right address itself. <br>The “Advanced” option allows entering a different one. <br>A file that was not recognized can be flashed only with this option. <br>It also checks for which chip the file was built and does not flash a file for a different chip than the one in the project.
- **Board reset** – the “Reset” button starts the program on the board from the beginning, without flashing. <br>It also works while the monitor is open.
- **Debugger** – clicking a line number adds a breakpoint, and F6 (or the “Debug” button) builds, flashes and starts the program under GDB. <br>The “Debug” tab shows the call stack, variables with structure fields, your own expressions and the program output; F10, F11 and Shift+F11 step through the program.
  The “Memory” switch shows the chip memory at a given address or expression as 8, 16 or 32-bit values and characters, and highlights with color the values changed
  since the previous stop. <br>The memory of a variable can also be opened from its right-click menu.
  “Registers” shows the registers and bit fields of a chosen peripheral (GPIO, UART, SPI…) with a description and a filter. <br>The register description is downloaded
  once with a button in this view. <br>The debugger does not read registers whose mere reading changes the state of the chip.
  Chips with built-in USB (e.g. S3, C3, C6) and JTAG probes work through OpenOCD, and boards with only a serial port, e.g. the plain ESP32,
  through GDB Stub: the program itself offers to enable it. <br>Such a chip has only a few breakpoints (two on the ESP32), the program then does not receive text
  from the port, and the very beginning of `app_main` may run before the connection is made.
- **Port monitor** – the bar above the log turns on the time at every line and filters the log by level (I, W, E, D, V) and tag (e.g. `wifi, main`),
  also for earlier lines. “Save log” saves the whole log with the date and time to a file, without the filter, and appends further lines until the recording ends. <br>The “Stop” button next to “Clear” ends the monitor and frees the port. <br>“Resume” then appears in its place and starts the monitor again, without flashing and with the earlier text kept.
- **Partition table** – the “Project” menu opens a table instead of writing `partitions.csv` by hand: a bar shows the flash usage, and errors
  (e.g. overlapping partitions) are visible right away. <br>Saving also enables the custom table and the chosen flash size in `sdkconfig`.
- **Program size** – after every build the status bar shows the flash and RAM usage and the change since the previous build.
  A click opens a chart with all memory regions.
- **Git** – the **Pull**, **Commit** and **Push** buttons on the toolbar, the “Git” menu and the “Git” submenu under the right mouse button in the file tree:
  branches, merge, rebase, tags, reset, stash, patches, history, comparing versions, blame, reverting changes, remote repositories and cloning. <br>The Git history shows the commits, the files of the chosen commit and their differences next to each other, and the lines between these parts can be dragged. <br>“Show Diff” shows changes that are not committed yet in the same way. <br>The “Commit” window shows the changed files, the message and both versions of a file side by side,
  and the “Push” window shows the commits and their files. <br>The parts of both windows are resized by dragging the lines between them. <br>New files have to be selected by hand. <br>The line between both versions of a file can be dragged too. <br>The color of a file name tells what happened to it: blue – modified, green – new and added to Git, purple – deleted, orange – new and not tracked yet, red – conflict, white – unchanged.
  <br>The file tree and the tabs of open files use the same colors until the files are committed, and a collapsed folder with such files is blue.
  <br>Pull, Push, Fetch and Clone run in the “Git” tab
  of the bottom panel, where you can type a password. <br>The current branch is on the status bar, and a click opens the list of branches. <br>For files in a submodule the commands apply to the submodule. Requires the `git` program.
- **Changes and conflicts in the editor** – a bar next to the line number marks lines added (green) and changed (blue) since the last commit,
  and a purple triangle marks the places of deleted ones. <br>A Git conflict is resolved with the “Accept mine”, “Accept theirs” and “Accept both” buttons
  in its first line; “mine” always means your changes, also during a rebase.
- **Local history** – the program itself keeps previous versions of project files, also without Git. <br>The “Local history” window (Ctrl+Shift+H, the “File” menu
  or the right mouse button in the tree) shows the differences from the current text and restores the chosen version, and “Deleted files” recovers
  deleted files. Saves from the same minute are merged into one version. Up to 100 versions of a file from the last 30 days are kept, and files larger than 1 MB are skipped.
- **Collapsible panels** – the bottom panel and the file tree are collapsed with the arrow in their corner; a hidden bottom panel is opened with the arrow on the status bar. <br>The program remembers the state and sizes of the panels. <br>The tabs of the bottom panel other than “Console” can be closed and restored in the “View” menu;
  “Search” appears when you search, and clicking a result opens the file and selects the found phrase.

## Installation

Instructions for Linux, Windows and macOS are in [INSTALL.md](INSTALL.md).<br>
Building an AppImage for other Linux computers is described in [COMPILATION.md](COMPILATION.md).

## Getting started

1. Install the tools for your chips. <br>It is enough to do it once, and only for the families you use:
   - **Tools → ESP32** – choose the ESP-IDF version and the chips, and click **Install**, or point to an `espressif` directory you already have. <br>Installations in `~/.espressif` are detected automatically. <br>If EIM, the installer from Espressif, is missing, the program downloads it to `~/.eim`.
   - **Tools → ESP8266** (D1, D1 mini, NodeMCU) – click **Install**. <br>The program downloads ESP8266_RTOS_SDK with its compiler to `~/.espressif/esp8266` (about 500 MB). <br>On Linux and macOS MenuConfig needs a few [additional programs](INSTALL.md#esp8266-d1-d1-mini-nodemcu).
   - **Tools → AVR** (ATmega, ATtiny, Arduino, Digispark) – click **Install**. <br>The program downloads the avr-gcc compiler and AVRDUDE to `~/.avr` (about 400 MB). <br>On Linux USB programmers, e.g. USBasp, and Digispark also need [permissions](INSTALL.md#avr-atmega-attiny-arduino).

   With a project open, the same is in **File → Settings**, on the **ESP32**, **ESP8266** and **AVR** pages. <br>The directories on Windows are given in [INSTALL.md](INSTALL.md#after-installation).
2. **New project → ESP32**, **ESP8266** or **AVR** – enter the name, the chip and the kind of project.<br> The configuration starts automatically.
3. **Run** (F5) – builds, flashes the program and opens the monitor. <br>Ctrl+] ends the monitor.

## ESP32: ESP32, S2, S3, C2, C3, C5, C6, C61, H2, P4

Programs for the ESP32 family use ESP-IDF, the official SDK from Espressif. <br>The program installs the chosen version by itself through EIM (several GB).
Projects can be written in C or C++, from an empty project or from any ESP-IDF example.

The list of chips comes from the installed ESP-IDF version. <br>The chip can be changed later with the **Chip** list on the toolbar.

| Chips | Cores | Flash size in a new project | Debugger connection |
|---|---|---|---|
| ESP32 | Xtensa | 4 MB | JTAG probe or serial port |
| ESP32-S2 | Xtensa | 4 MB | JTAG probe or serial port |
| ESP32-S3 | Xtensa | 4 MB | built-in USB, JTAG probe or serial port |
| ESP32-C3, C5, C6, C61, P4 | RISC-V | 4 MB | built-in USB, JTAG probe or serial port |
| ESP32-H2 | RISC-V | 2 MB | built-in USB, JTAG probe or serial port |
| ESP32-C2 | RISC-V | 2 MB | JTAG probe or serial port |

- If the board has more flash, change its size in the **Partition table** window or in MenuConfig.
- The code uses GPIO numbers. <br>Boards differ in their pins and the LED, so check them in the documentation of the board.
- Only this family has all the functions of the program: the debugger, the register view and all the commands in the **Project** menu.
- Arduino code has to be rewritten, because ESP-IDF does not contain the Arduino libraries.
- Debugging through the serial port has limits described in [Features](#features). <br>The connection through JTAG has not been tested on real hardware yet.

## ESP8266: D1, D1 mini, NodeMCU

Programs for the ESP8266 use ESP8266_RTOS_SDK from Espressif. <br>It is no longer developed, but it still works, and the program installs it by itself (about 500 MB).
Projects can be written in C or C++, as for the ESP32.

The new project window has a list of boards, which sets the flash size.
The code uses GPIO numbers, not the descriptions from the board. <br>On the D1 mini, D1 R2 and NodeMCU these are:

| Board | D0 | D1 | D2 | D3 | D4 | D5 | D6 | D7 | D8 |
|---|---|---|---|---|---|---|---|---|---|
| GPIO | 16 | 5 | 4 | 0 | 2 (LED) | 14 | 12 | 13 | 15 |

The older D1 R1 has other numbers next to its pins, check them in its documentation.

Differences from the ESP32:

- There is no debugger, because the chip has no JTAG, and the GDB Stub from this SDK works only after a crash.
- The menu shows only the commands this SDK has, e.g. it has no `merge-bin` and `efuse-summary`.
- Arduino code has to be rewritten, because the SDK does not contain the Arduino libraries.
- After leaving MenuConfig a question about saving may appear also without changes.

A project can be moved between the families with the **Chip** list on the toolbar: the previous `sdkconfig` stays as `sdkconfig.old`.

## AVR: ATmega, ATtiny, Arduino Uno, Nano, Mega, Digispark

Programs for AVR chips use the avr-gcc compiler with the avr-libc library and AVRDUDE for flashing. <br>The program installs them by itself (about 400 MB).

The new project window has a list of boards, which sets the chip, its clock and the way of flashing. <br>For a chip without a board, e.g. ATmega328P, ATmega8A or ATtiny85,
choose the last item of the list, the **Chip** and the **Programmer** you have. <br>With a board these settings are under **Advanced**. <br>The list of chips has a search field, e.g. type `328p` and press Enter.

| Programmer | When |
|---|---|
| Arduino, Arduino Mega | a board connected with a USB cable |
| Digispark | the board is connected only after the program asks for it |
| USBasp, USBtinyISP, AVRISP mkII, Atmel-ICE, PICkit 4, MPLAB Snap, Xplained Mini | a separate programmer connected with a USB cable |
| Arduino as ISP, STK500 v2 | a separate programmer on a serial port |

- **Clock** must be the frequency at which the chip really runs, otherwise delays and the serial port speed are wrong. <br>A new chip without a board runs at 1 MHz.
- With a separate programmer the **Project** menu also has writing the EEPROM, reading the fuse bits and erasing the flash.
- A separate programmer writes the program without a bootloader, so the program can take the whole flash. <br>If the chip had a bootloader, it is erased and the chip is set to start directly from the program.
- **Project → Flash part → Bootloader** writes the Arduino bootloader with a separate programmer. <br>Then choose the programmer **Arduino (USB)** or **Arduino Mega (USB)** and flash programs through the serial port.

| Bootloader for | Clock |
|---|---|
| ATmega328P | 16 MHz or 8 MHz |
| ATmega8, ATmega8A, ATmega168, ATmega168A, ATmega2560 | 16 MHz |

The bootloader comes from the Arduino project and is downloaded the first time. <br>The chip must already run with this clock: if its fuse bits set another one, nothing is written.
- **Run** opens the monitor only when the chip can use a serial port that is connected.

Differences from the ESP32:

- There is no debugger, MenuConfig or partition table.
- Of the fuse bits the program changes only BOOTRST and BOOTSZ, which turn the bootloader on and off. <br>It does not change the others, e.g. the clock, because a wrong value can lock the chip.
- Arduino code has to be rewritten, because the SDK does not contain the Arduino libraries.
- Newer chips programmed through UPDI (e.g. ATtiny1614, ATmega4809) are not supported.
- Flashing, the monitor and the reset have been tested on an Arduino Nano. <br>Other boards and separate programmers have not been tested on real hardware yet.

## Program language

The default is English, and the language is changed in **Settings**. <br>The languages available now:

- English
- Polish (Polski)

At startup the program copies the built-in languages to `~/.config/ControllerCodeStudio/lang/`. <br>You can edit them there: the program does not overwrite
changed files. <br>It restores a deleted file at the next start, and until then uses the built-in texts.

To add your own language, copy `en.ccsl` (JSON), e.g. as `de.ccsl`, change `language.name` and translate the texts. <br>Do not change the placeholders for
values, e.g. `{file}`. Missing texts are shown in English. <br>A finished file is added with the **Import** button in the settings:
it first checks that the file is correct, and keeps the replaced translation as `.bak`.

If you want me to add a new language, write about it in [Issues](https://github.com/endriuh/ControllerCodeStudio/issues).

## Editor settings

With a project open, the **Editor** button in the settings expands a list of pages:

- **Colors** – syntax colors, separately for the light and dark theme, including variables, code disabled by `#if` and braces of five
  levels. Brace coloring is on by default.
- **Code style** – brace placement, indentation, line length and other formatting rules, and also the constructor and destructor
  in new classes. If the project has its own `.clang-format` file, formatting uses it.
- **Warnings** – what the analyzer reports, including names: joined words (`isenabled` → `isEnabled`, only common English
  words) and the required notation (`camelCase`, `snake_case`, `PascalCase`). If the project has its own naming rules in `.clang-tidy`,
  the program uses them instead of its own. The choice works on Linux; on Windows and macOS clangd may not read it.

## `.ccsproj` files

At startup the program checks whether `.ccsproj` files are associated with it, and associates them if needed (Linux; Windows
not tested). <br>If you assign another program to them, your choice is kept. <br>It also checks whether the files have their own icon assigned (`assets/project.svg`).

Only one copy of the program runs at a time. <br>A second attempt to start it shows the open window, and the given project opens in it.

## Keyboard shortcuts

These are the defaults. You can change them in **Settings → Shortcuts** with a project open.

| Shortcut | Action |
|---|---|
| F5 / F7 | Build, flash and monitor / build only |
| F8 / F9 | Flash only / monitor only |
| Shift+F9 | Reset the board |
| F6 / Shift+F6 / Ctrl+F6 | Debug or continue / pause / stop debugging |
| F10 / F11 / Shift+F11 | Step to the next line / into the function / out of the function |
| Ctrl+F8 / Ctrl+F10 | Breakpoint in the line with the cursor / run to cursor |
| Ctrl+click, F12 | Definition, or on an `#include` line go to the file |
| Ctrl+F12 / Shift+F12 | Declaration / references |
| Ctrl+Shift+F12 | Find all: definitions, declarations and references |
| Alt+← | Back to the previous place |
| Ctrl+P / Ctrl+G | Open a file by name / go to line |
| Ctrl+Shift+O | File structure |
| Alt+O | Switch between the `.c`/`.cpp` and `.h` file |
| F2 | Rename in project |
| Ctrl+Space / Ctrl+Shift+Space | Suggestions / function parameters |
| Ctrl+F | Find and replace in the file |
| Ctrl+Shift+F / Ctrl+Alt+F | List of results from the project / from the open file |
| Alt+Enter | Quick fixes in the line with the cursor, also a missing `#include` |
| Tab / Ctrl+J | Expand a code template / list of templates |
| Ctrl+Shift+I | Format the file |
| Ctrl+/ | Comment the selected lines |
| Ctrl+D / Ctrl+Shift+D | Duplicate / delete the line |
| Alt+↑ / Alt+↓ | Move the line up / down |
| Ctrl+Shift+J | Join lines |
| Ctrl+S / Ctrl+W | Save all / close the tab |
| Ctrl+Shift+H | Local history of the open file |
| Ctrl+K / Ctrl+Shift+K | Git: Commit / Push |
| Ctrl+T / Ctrl+Shift+` | Git: update the project / branches |
| Alt+` | Git: list of operations |
| Ctrl+Alt+A / Ctrl+Alt+Z | Git: add the open file / revert the changes in it |

## Program files

- `<name>.ccsproj` in the project directory – project data in JSON format: the chip, ESP-IDF version, port, speeds,
  additional `idf.py` options and breakpoints.
- `~/.config/ControllerCodeStudio/settings.json` (Linux) – settings and the list of recent projects.
- `~/.config/ControllerCodeStudio/projects/` (Linux) – a file with the open tabs for every project, so that opening a file does not change the project file.
- `~/.config/ControllerCodeStudio/history/` (Linux) – local history of files; after this directory is deleted, older versions cannot be restored.
- `build/.ccs/` in the project directory – auxiliary data of the code analysis; it can be safely deleted.

## Help menu

**Help** is in the menu bar and, without an open project, in the corner of the start screen. <br>It has the user guide, a page for reporting problems, the license, information about
the program and, with a project open, the keyboard shortcuts. <br>The user guide
and problem reports open in the browser. <br>**About → Copy version details** copies the program version and the system, which is useful in a report.

## Limitations

- Code analysis starts after the first configuration of the project. <br>Indexing ESP-IDF then takes a few minutes in the background.
- Files from outside the project (e.g. ESP-IDF headers) open as read-only.
- Ctrl+Z does not undo a rename in files that were not open, but their previous versions are in the local history.
- The program has been tested on Linux. Code for Windows and macOS exists but has not been tested.

## License

The program and its source code are available under the [PolyForm Strict License 1.0.0 with an additional permission for commercial use](LICENSE.md).

- You may download, compile and use the original program for free.
- Companies and their employees may use the original program for free to create their own programs, including commercial ones.
- The programs you create are yours, including the code from templates and examples that the program inserts in your projects.
- You may not change the program or publish changed versions of it.
- You may not sell the program or distribute copies of it, share a link to this repository instead.

This is only a summary, the text in [LICENSE.md](LICENSE.md) is binding. <br>The libraries used by the program have their own licenses.

The fonts built into the program (CCS Sans, CCS Code, CCS Mono, CCS Emoji and CCS Symbols) are modified versions of free fonts. <br>They keep the licenses of the originals, which are in [assets/fonts](assets/fonts) together with information about the original authors.
