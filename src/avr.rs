//! The AVR family: avr-gcc, avr-libc and AVRDUDE, without an SDK from the manufacturer.
//!
//! The program makes the missing SDK itself (`avr_sdk/`): `avr.py` has the same commands as `idf.py`, and `project.cmake` builds projects
//! with the same folders as in ESP-IDF. Thanks to that the rest of the program works the same way for every family.

use crate::esp8266::{STATE, own_root};
use crate::idf::{self, Env, Installation};
use crate::settings::write_atomic;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SDK: &str = "AVR_SDK";
pub const TARGET: &str = "atmega328p";
pub const DOCS: &str = "https://avrdudes.github.io/avr-libc/avr-libc-user-manual/";
/// The variable that `CMakeLists.txt` takes the SDK from.
pub const SDK_PATH: &str = "AVR_SDK_PATH";
pub const PYTHON_ENV: &str = "AVR_PYTHON_ENV_PATH";
pub const TOOL: &str = "tools/avr.py";

const VERSION: &str = "GCC 7.3.0";
const INSTALLER: &str = include_str!("avr_install.py");
const SCRIPT: &str = "avr_install.py";
/// The files of the SDK. They come with the program, so a new version of it also brings them up to date.
const FILES: [(&str, &str); 7] = [
    (TOOL, include_str!("avr_sdk/tools/avr.py")),
    ("tools/cmake/project.cmake", include_str!("avr_sdk/tools/cmake/project.cmake")),
    ("tools/cmake/cxx.cpp", include_str!("avr_sdk/tools/cmake/cxx.cpp")),
    ("examples/blink.c", include_str!("avr_sdk/examples/blink.c")),
    ("examples/button.c", include_str!("avr_sdk/examples/button.c")),
    ("examples/timer_interrupt.c", include_str!("avr_sdk/examples/timer_interrupt.c")),
    ("examples/uart_hello.c", include_str!("avr_sdk/examples/uart_hello.c")),
];

// ---------------------------------------------------------------- chips

#[derive(Debug, PartialEq)]
pub struct Chip {
    /// The name for avr-gcc and AVRDUDE.
    pub target: &'static str,
    pub name: &'static str,
    /// In bytes.
    pub flash: u32,
    pub ram: u32,
}

const fn chip(target: &'static str, name: &'static str, flash_kb: u32, ram: u32) -> Chip {
    Chip { target, name, flash: flash_kb * 1024, ram }
}

pub const CHIPS: [Chip; 58] = [
    chip("atmega8", "ATmega8", 8, 1024),
    chip("atmega8a", "ATmega8A", 8, 1024),
    chip("atmega16", "ATmega16", 16, 1024),
    chip("atmega16a", "ATmega16A", 16, 1024),
    chip("atmega32", "ATmega32", 32, 2048),
    chip("atmega32a", "ATmega32A", 32, 2048),
    chip("atmega64", "ATmega64", 64, 4096),
    chip("atmega64a", "ATmega64A", 64, 4096),
    chip("atmega128", "ATmega128", 128, 4096),
    chip("atmega128a", "ATmega128A", 128, 4096),
    chip("atmega48", "ATmega48", 4, 512),
    chip("atmega48a", "ATmega48A", 4, 512),
    chip("atmega48p", "ATmega48P", 4, 512),
    chip("atmega48pa", "ATmega48PA", 4, 512),
    chip("atmega88", "ATmega88", 8, 1024),
    chip("atmega88a", "ATmega88A", 8, 1024),
    chip("atmega88p", "ATmega88P", 8, 1024),
    chip("atmega88pa", "ATmega88PA", 8, 1024),
    chip("atmega168", "ATmega168", 16, 1024),
    chip("atmega168a", "ATmega168A", 16, 1024),
    chip("atmega168p", "ATmega168P", 16, 1024),
    chip("atmega168pa", "ATmega168PA", 16, 1024),
    chip("atmega328", "ATmega328", 32, 2048),
    chip("atmega328p", "ATmega328P", 32, 2048),
    chip("atmega328pb", "ATmega328PB", 32, 2048),
    chip("atmega162", "ATmega162", 16, 1024),
    chip("atmega164p", "ATmega164P", 16, 1024),
    chip("atmega164pa", "ATmega164PA", 16, 1024),
    chip("atmega324p", "ATmega324P", 32, 2048),
    chip("atmega324pa", "ATmega324PA", 32, 2048),
    chip("atmega644", "ATmega644", 64, 4096),
    chip("atmega644p", "ATmega644P", 64, 4096),
    chip("atmega644pa", "ATmega644PA", 64, 4096),
    chip("atmega1284", "ATmega1284", 128, 16_384),
    chip("atmega1284p", "ATmega1284P", 128, 16_384),
    chip("atmega640", "ATmega640", 64, 8192),
    chip("atmega1280", "ATmega1280", 128, 8192),
    chip("atmega2560", "ATmega2560", 256, 8192),
    chip("attiny13", "ATtiny13", 1, 64),
    chip("attiny13a", "ATtiny13A", 1, 64),
    chip("attiny24", "ATtiny24", 2, 128),
    chip("attiny24a", "ATtiny24A", 2, 128),
    chip("attiny44", "ATtiny44", 4, 256),
    chip("attiny44a", "ATtiny44A", 4, 256),
    chip("attiny84", "ATtiny84", 8, 512),
    chip("attiny84a", "ATtiny84A", 8, 512),
    chip("attiny25", "ATtiny25", 2, 128),
    chip("attiny45", "ATtiny45", 4, 256),
    chip("attiny85", "ATtiny85", 8, 512),
    chip("attiny261a", "ATtiny261A", 2, 128),
    chip("attiny461a", "ATtiny461A", 4, 256),
    chip("attiny861a", "ATtiny861A", 8, 512),
    chip("attiny2313", "ATtiny2313", 2, 128),
    chip("attiny2313a", "ATtiny2313A", 2, 128),
    chip("attiny4313", "ATtiny4313", 4, 256),
    chip("attiny48", "ATtiny48", 4, 256),
    chip("attiny88", "ATtiny88", 8, 512),
    chip("attiny1634", "ATtiny1634", 16, 1024),
];

impl Chip {
    /// The clock of a new chip: the internal oscillator divided by 8.
    pub fn factory_clock(&self) -> u32 {
        if self.target.starts_with("attiny13") { 1_200_000 } else { 1_000_000 }
    }

    /// Chips without a UART have nothing to send to the monitor.
    pub fn has_uart(&self) -> bool {
        self.target.starts_with("atmega") || matches!(self.target, "attiny2313" | "attiny2313a" | "attiny4313" | "attiny1634")
    }
}

pub fn find_chip(target: &str) -> Option<&'static Chip> {
    CHIPS.iter().find(|c| c.target == target)
}

pub fn is_target(target: &str) -> bool {
    ["atmega", "attiny"].iter().any(|p| target.starts_with(p))
}

/// The longest chip name that is in the text, e.g. in a board name.
pub fn chip_in(text: &str) -> Option<&'static Chip> {
    let text = text.to_lowercase();
    CHIPS.iter().filter(|c| text.contains(c.target)).max_by_key(|c| c.target.len())
}

// ---------------------------------------------------------------- programmers and boards

/// How the program gets to the chip.
#[derive(Debug, PartialEq)]
pub struct Programmer {
    /// The name in AVRDUDE.
    pub id: &'static str,
    /// The names of devices are the same in every language.
    pub name: &'static str,
    /// Whether it is connected to a serial port. The others are found on USB without a choice.
    pub port: bool,
    /// Whether it is a program on the chip itself, and not a separate device.
    pub bootloader: bool,
}

const fn programmer(id: &'static str, name: &'static str, port: bool, bootloader: bool) -> Programmer {
    Programmer { id, name, port, bootloader }
}

pub const PROGRAMMERS: [Programmer; 12] = [
    programmer("arduino", "Arduino (USB)", true, true),
    programmer("wiring", "Arduino Mega (USB)", true, true),
    programmer("micronucleus", "Digispark (USB)", false, true),
    programmer("usbasp", "USBasp", false, false),
    programmer("usbtiny", "USBtinyISP", false, false),
    programmer("arduino_as_isp", "Arduino as ISP", true, false),
    programmer("avrispmkII", "AVRISP mkII", false, false),
    programmer("stk500v2", "STK500 v2", true, false),
    programmer("atmelice_isp", "Atmel-ICE", false, false),
    programmer("pickit4_isp", "PICkit 4", false, false),
    programmer("snap_isp", "MPLAB Snap", false, false),
    programmer("xplainedmini", "Xplained Mini", false, false),
];

impl Programmer {
    /// The space taken by the bootloader in the chip; zero when it does not work with this chip.
    fn bootloader_size(&self, chip: &Chip, clock: u32) -> u32 {
        match (self.id, chip.target) {
            // Boards with this clock have an older and larger bootloader.
            ("arduino", "atmega328p") if clock == 8_000_000 => 2048,
            ("arduino", "atmega8" | "atmega8a") => 1024,
            ("arduino", t) if t.starts_with("atmega168") || t.starts_with("atmega328") => 512,
            ("wiring", "atmega2560") => 8192,
            ("micronucleus", "attiny85") => 2180,
            _ => 0,
        }
    }

    /// Whether the chip can be programmed this way.
    pub fn suits(&self, chip: &Chip) -> bool {
        !self.bootloader || self.bootloader_size(chip, 0) > 0
    }
}

/// Chips and clocks with a ready bootloader, the same as `BOOTLOADERS` in `avr.py`.
const BOOTLOADERS: [(&str, u32); 7] = [
    ("atmega8", 16_000_000),
    ("atmega8a", 16_000_000),
    ("atmega168", 16_000_000),
    ("atmega168a", 16_000_000),
    ("atmega328p", 16_000_000),
    ("atmega328p", 8_000_000),
    ("atmega2560", 16_000_000),
];

/// The clocks for which there is a bootloader for this chip; empty when there is none.
pub fn bootloader_clocks(target: &str) -> Vec<u32> {
    BOOTLOADERS.iter().filter(|(t, _)| *t == target).map(|(_, clock)| *clock).collect()
}

#[derive(Debug, PartialEq)]
pub struct Board {
    pub name: &'static str,
    pub target: &'static str,
    clock: u32,
    programmer: &'static str,
}

const fn board(name: &'static str, target: &'static str, clock: u32, programmer: &'static str) -> Board {
    Board { name, target, clock, programmer }
}

/// Boards from the list in the new project window; besides them there is a chip without a board.
pub const BOARDS: [Board; 6] = [
    board("Arduino Uno", "atmega328p", 16_000_000, "arduino"),
    board("Arduino Nano", "atmega328p", 16_000_000, "arduino"),
    board("Arduino Pro Mini (5 V)", "atmega328p", 16_000_000, "arduino"),
    board("Arduino Pro Mini (3.3 V)", "atmega328p", 8_000_000, "arduino"),
    board("Arduino Mega 2560", "atmega2560", 16_000_000, "wiring"),
    board("Digispark", "attiny85", 16_500_000, "micronucleus"),
];

impl Board {
    pub fn options(&self) -> Options {
        Options { programmer: self.programmer.into(), clock: self.clock }
    }
}

/// The identifiers of boards from `platformio.ini`.
pub fn platformio_board(id: &str) -> Option<&'static Board> {
    let name = match id {
        "uno" => "Arduino Uno",
        "nanoatmega328" | "nanoatmega328new" => "Arduino Nano",
        "pro16MHzatmega328" => "Arduino Pro Mini (5 V)",
        "pro8MHzatmega328" => "Arduino Pro Mini (3.3 V)",
        "megaatmega2560" => "Arduino Mega 2560",
        "digispark-tiny" => "Digispark",
        _ => return None,
    };
    BOARDS.iter().find(|b| b.name == name)
}

/// Clocks to choose from: the internal oscillators and popular crystals.
pub const CLOCKS: [u32; 13] = [
    1_000_000, 1_200_000, 2_000_000, 4_000_000, 8_000_000, 9_600_000, 11_059_200, 12_000_000, 14_745_600, 16_000_000, 16_500_000,
    18_432_000, 20_000_000,
];

pub fn clock_label(hz: u32) -> String {
    format!("{} MHz", f64::from(hz) / 1e6)
}

/// The part of the project settings that only AVR chips have.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Options {
    /// The name from [`PROGRAMMERS`].
    pub programmer: String,
    /// The clock of the chip in hertz.
    pub clock: u32,
}

impl Options {
    /// A new chip without a board: it has no bootloader, so it needs a programmer.
    pub fn for_target(target: &str) -> Self {
        Self { programmer: "usbasp".into(), clock: find_chip(target).map_or(1_000_000, Chip::factory_clock) }
    }

    /// An unknown name from the project file is used like a separate USB device.
    pub fn programmer(&self) -> &'static Programmer {
        PROGRAMMERS.iter().find(|p| p.id == self.programmer).unwrap_or(&PROGRAMMERS[3])
    }

    /// The program is still able to use the serial port after flashing and has something to send there.
    pub fn monitor_after_flash(&self, target: &str, port: bool) -> bool {
        let p = self.programmer();
        match (p.bootloader, p.port) {
            (true, serial) => serial,
            // The port belongs to the programmer and not to the chip.
            (false, true) => false,
            (false, false) => port && find_chip(target).is_some_and(Chip::has_uart),
        }
    }

    /// Arguments for `avr.py`.
    pub fn args(&self, target: &str) -> Vec<String> {
        let mut args = vec!["--mcu".into(), target.into(), "--f-cpu".into(), self.clock.to_string(), "--programmer".into(), self.programmer().id.into()];
        if let Some(c) = find_chip(target) {
            args.extend(["--max-flash".into(), self.flash(c).to_string(), "--max-ram".into(), c.ram.to_string()]);
        }
        args
    }

    /// The space for the program.
    pub fn flash(&self, chip: &Chip) -> u32 {
        chip.flash - self.programmer().bootloader_size(chip, self.clock)
    }
}

// ---------------------------------------------------------------- installation

/// Not in the “espressif” directory, because these chips do not come from Espressif.
pub fn default_root() -> PathBuf {
    if cfg!(windows) { PathBuf::from("C:\\avr") } else { dirs::home_dir().unwrap_or_default().join(".avr") }
}

pub fn is_sdk(dir: &Path) -> bool {
    dir.join(TOOL).is_file()
}

/// The folder with the compiler and its headers, next to the SDK.
pub fn compiler_dir(sdk: &Path) -> Option<PathBuf> {
    is_sdk(sdk).then(|| sdk.parent().map(|root| root.join("tools/avr-gcc"))).flatten().filter(|d| d.is_dir())
}

pub fn version(sdk: &Path) -> Option<String> {
    std::fs::read_to_string(sdk.join("version.txt")).ok().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty())
}

/// Writes the files of the SDK that are missing or come from another version of the program.
fn write_sdk(sdk: &Path) -> Result<(), String> {
    for (file, text) in FILES.into_iter().chain([("version.txt", VERSION)]) {
        let path = sdk.join(file);
        if std::fs::read(&path).is_ok_and(|old| old == text.as_bytes()) {
            continue;
        }
        std::fs::create_dir_all(path.parent().unwrap_or(sdk))
            .and_then(|()| write_atomic(&path, text.as_bytes()))
            .map_err(|error| tr!("file.save_failed", file = path.display(), error))?;
    }
    Ok(())
}

/// Prepares the SDK in the folder `root` and returns the command that downloads or repairs its tools.
pub fn installer(root: &Path) -> Result<Vec<String>, String> {
    let argv = idf::python_installer(root, SCRIPT, INSTALLER)?;
    let state = root.join(STATE);
    if !state.is_file() {
        // Until the tools are downloaded, the SDK is not ready.
        write_atomic(&state, br#"{"status": "in_progress"}"#).map_err(|error| tr!("file.save_failed", file = state.display(), error))?;
    }
    write_sdk(&root.join(SDK))?;
    Ok(argv)
}

/// The environment of the SDK. Unlike the others it has no script, because the program always makes it itself.
pub fn env(inst: &Installation) -> Result<Env, String> {
    let sdk = &inst.path;
    let root = sdk.parent().unwrap_or(sdk);
    if own_root(sdk).is_some() {
        write_sdk(sdk)?;
    }
    let venv = root.join("venv");
    // The archives for various systems have different folders inside.
    let tool = |name: &str, program: &str| {
        let mut level = vec![root.join("tools").join(name)];
        for _ in 0..5 {
            level.sort();
            if let Some(d) = level.iter().rfind(|d| d.join(format!("{program}{}", idf::EXE)).is_file()) {
                return Some(d.clone());
            }
            let inside = level.iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()));
            level = inside.filter(|p| p.is_dir() && p.extension().is_none_or(|e| e != "tmp")).collect();
        }
        None
    };
    let own = [
        Some(venv.join(if cfg!(windows) { "Scripts" } else { "bin" })),
        tool("avr-gcc", "avr-gcc"),
        tool("avrdude", "avrdude"),
        tool("esp-clangd", "clangd"),
        Some(sdk.join("tools")),
    ];
    let system = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(own.into_iter().flatten().chain(std::env::split_paths(&system))).map_err(|e| e.to_string())?;
    let vars = [
        ("PATH", path.to_string_lossy().into_owned()),
        (SDK_PATH, sdk.to_string_lossy().into_owned()),
        (PYTHON_ENV, venv.to_string_lossy().into_owned()),
    ];
    Ok(Env { vars: vars.map(|(k, v)| (k.to_owned(), v)).into(), idf: sdk.clone() })
}

// ---------------------------------------------------------------- project

/// The name of a command in `avr.py`; `None` for commands that only ESP chips have.
pub fn command(name: &str) -> Option<&str> {
    const COMMANDS: [&str; 13] = [
        "build", "flash", "monitor", "reconfigure", "clean", "fullclean", "size", "size-files", "eeprom-flash", "bootloader-flash", "erase-flash",
        "fuses", "reset",
    ];
    COMMANDS.contains(&name).then_some(name)
}

/// Commands that need a separate programmer: a bootloader cannot do that.
pub fn needs_programmer(command: &str) -> bool {
    matches!(command, "eeprom-flash" | "bootloader-flash" | "erase-flash" | "fuses" | "reset")
}

/// Whether the command uses the serial port with this programmer.
pub fn needs_port(command: &str, programmer: &Programmer) -> bool {
    command == "monitor" || programmer.port && (command == "flash" || needs_programmer(command))
}

/// Changes the CMake text of an ESP-IDF project into one for the AVR SDK.
pub fn cmake(text: &str) -> String {
    text.replace("idf_component_register", "avr_component_register")
        .replace("$ENV{IDF_PATH}", &format!("$ENV{{{SDK_PATH}}}"))
        .replace(&format!("# {}\nset(REQUIRES\n)\n\n", crate::import::REQUIRES_HINT), "")
        .replace("\n                    REQUIRES ${REQUIRES})", ")")
}

/// Whether this is the main `CMakeLists.txt` of an AVR project.
pub fn is_project(cmake: &str) -> bool {
    cmake.contains(SDK_PATH)
}

/// The names of the examples in the SDK.
pub fn list_examples(sdk: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(sdk.join("examples")).into_iter().flatten().flatten();
    let mut out: Vec<_> = files.map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "c")).filter_map(|p| Some(p.file_stem()?.into())).collect();
    out.sort();
    out
}

pub fn example(sdk: &Path, name: &Path) -> PathBuf {
    sdk.join("examples").join(name).with_extension("c")
}

/// The code of a new project: a text for the monitor. It touches no other pins, because on the user's own board anything may be there.
/// Only chips without a UART blink an LED instead, because they have no other way to show that the program works.
pub fn start_code(target: &str) -> String {
    if !find_chip(target).is_some_and(Chip::has_uart) {
        return START_LED.into();
    }
    let text = START_UART.to_owned();
    // Older chips have the same registers without the number.
    match target {
        "atmega8" | "atmega8a" | "atmega16" | "atmega16a" | "atmega32" | "atmega32a" | "attiny2313" | "attiny2313a" | "attiny4313" => {
            ["UCSR0A", "UCSR0B", "UBRR0H", "UBRR0L", "UDRE0", "UDR0", "TXEN0", "U2X0"]
                .iter()
                .fold(text, |t, name| t.replace(name, &name.replace('0', "")))
        }
        _ => text,
    }
}

const START_LED: &str = r"#include <avr/io.h>
#include <util/delay.h>

// The pin with the LED. Change it if your board has it elsewhere.
#define LED PB1

int main(void)
{
    DDRB |= _BV(LED);
    while (1) {
        PORTB ^= _BV(LED);
        _delay_ms(500);
    }
}
";

const START_UART: &str = r#"#include <avr/io.h>
#include <stdio.h>

#define BAUD 9600
#include <util/setbaud.h>

// printf() sends every character with this function.
static int uart_put(char c, FILE *stream)
{
    loop_until_bit_is_set(UCSR0A, UDRE0);
    UDR0 = c;
    return 0;
}

static void uart_init(void)
{
    UBRR0H = UBRRH_VALUE;
    UBRR0L = UBRRL_VALUE;
    UCSR0A = USE_2X ? _BV(U2X0) : 0;
    UCSR0B = _BV(TXEN0);
    fdevopen(uart_put, NULL);
}

int main(void)
{
    uart_init();
    printf("\tHelloWorld\n");
    while (1) {
    }
}
"#;

/// The `.hex` file from the last build, also when it has been deleted since.
pub fn built_app(project: &Path) -> Option<PathBuf> {
    let build = project.join("build");
    let about: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(build.join("project_description.json")).ok()?).ok()?;
    about["app_bin"].as_str().filter(|f| f.ends_with(".hex")).map(|f| build.join(f))
}

/// The used flash and RAM from the output of `avr-size -A`.
pub fn parse_size(text: &str) -> Option<(u64, u64)> {
    let part = |name: &str| {
        text.lines().find_map(|l| {
            let mut words = l.split_whitespace();
            (words.next() == Some(name)).then(|| words.next()?.parse::<u64>().ok()).flatten()
        })
    };
    let sum = |names: [&str; 3]| names.iter().filter_map(|n| part(n)).sum();
    part(".text")?;
    Some((sum([".text", ".data", ""]), sum([".data", ".bss", ".noinit"])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boards_and_chips_are_consistent() {
        for b in &BOARDS {
            let (chip, o) = (find_chip(b.target).unwrap(), b.options());
            assert!(o.programmer().id == b.programmer && o.programmer().suits(chip) && CLOCKS.contains(&o.clock), "{b:?}");
            assert!(o.flash(chip) < chip.flash, "{b:?}");
        }
        for c in &CHIPS {
            assert!(c.name.to_lowercase() == c.target && is_target(c.target) && chip_in(c.name) == Some(c));
            let o = Options::for_target(c.target);
            assert!(o.programmer().id == "usbasp" && CLOCKS.contains(&o.clock) && o.flash(c) == c.flash);
        }
        assert!(!is_target("esp32") && !is_target("esp8266"));
        let uart: Vec<_> = CHIPS.iter().filter(|c| c.target.starts_with("attiny") && c.has_uart()).map(|c| c.target).collect();
        assert_eq!(uart, ["attiny2313", "attiny2313a", "attiny4313", "attiny1634"]);
        assert_eq!(chip_in("ATmega328P-PU").unwrap().target, "atmega328p");
        assert_eq!([1_000_000, 16_500_000].map(clock_label), ["1 MHz", "16.5 MHz"]);
    }

    #[test]
    fn bootloaders_match_the_script() {
        for (target, clock) in BOOTLOADERS {
            let size = FILES[0].1.lines().find(|l| l.contains(&format!("(\"{target}\", {clock}): (\"")));
            let size: u32 = size.and_then(|l| l.trim_end_matches("),").rsplit(' ').next()).unwrap().parse().unwrap();
            let chip = find_chip(target).unwrap();
            let id = if target == "atmega2560" { "wiring" } else { "arduino" };
            // A program for the bootloader must never reach into it.
            assert!(Options { programmer: id.into(), clock }.flash(chip) <= chip.flash - size, "{target}");
        }
        assert_eq!(FILES[0].1.matches("000000): (\"").count(), BOOTLOADERS.len());
        assert_eq!(bootloader_clocks("atmega328p"), [16_000_000, 8_000_000]);
        assert!(bootloader_clocks("atmega328pb").is_empty() && bootloader_clocks("attiny85").is_empty());
    }

    #[test]
    fn monitor_needs_a_free_port() {
        let after = |programmer: &str, target: &str, port| Options { programmer: programmer.into(), clock: 1 }.monitor_after_flash(target, port);
        assert!(after("arduino", "atmega328p", false) && after("usbasp", "atmega8a", true));
        assert!(!after("usbasp", "atmega8a", false) && !after("usbasp", "attiny85", true));
        assert!(!after("arduino_as_isp", "atmega8a", true) && !after("micronucleus", "attiny85", true));
        let of = |id: &str| PROGRAMMERS.iter().find(|p| p.id == id).unwrap();
        assert!(needs_port("flash", of("arduino")) && !needs_port("flash", of("usbasp")) && needs_port("monitor", of("usbasp")));
        assert!(needs_port("fuses", of("stk500v2")) && !needs_port("build", of("arduino")));
    }

    #[test]
    fn cmake_is_made_for_avr() {
        let text = cmake(&crate::import::component_cmake(&["main.c".into()]));
        assert_eq!(text, "set(SRCS\n    \"main.c\"\n)\n\navr_component_register(SRCS ${SRCS}\n                    INCLUDE_DIRS \".\")\n");
        let root = cmake(&crate::project::root_cmake("led"));
        assert!(is_project(&root) && !root.contains("IDF") && root.contains("project(led)"));
    }

    #[test]
    fn sdk_is_ready_after_the_installer() {
        let t = tempfile::tempdir().unwrap();
        let command = installer(t.path()).unwrap();
        assert!(command[1] == "-I" && command[2].ends_with(SCRIPT));
        let sdk = t.path().join(SDK);
        let found = idf::scan_root(t.path());
        assert_eq!(found.len(), 1);
        assert!(found[0].family() == idf::Family::Avr && found[0].name == VERSION && !found[0].is_finished());
        assert_eq!(list_examples(&sdk), ["blink", "button", "timer_interrupt", "uart_hello"].map(PathBuf::from));
        assert!(idf::targets(&sdk).contains(&("attiny85".into(), false)));

        std::fs::write(t.path().join(STATE), r#"{"status": "finished"}"#).unwrap();
        for file in ["tools/avr-gcc/7/avr/bin/avr-gcc", "tools/avrdude/8/x/bin/avrdude", "venv/bin/python"] {
            let file = t.path().join(format!("{file}{}", idf::EXE));
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        // A file from another version of the program.
        std::fs::write(sdk.join(TOOL), "old").unwrap();
        let inst = &idf::scan_root(t.path())[0];
        let env = idf::load_env(inst).unwrap();
        assert!(inst.is_finished() && env.has_toolchain("atmega8a") && std::fs::read_to_string(sdk.join(TOOL)).unwrap() != "old");
        #[cfg(unix)]
        assert!(env.has_python() && env.idf_py().unwrap()[1].ends_with(TOOL));
    }

    #[test]
    fn size_is_read() {
        let text = "demo.elf  :\nsection   size  addr\n.data  10  8388864\n.text  890  0\n.bss  12  1\n.debug_info  999  0\nTotal  1911\n";
        assert_eq!(parse_size(text), Some((900, 22)));
        assert_eq!(parse_size("error"), None);
    }
}
