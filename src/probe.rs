//! Connecting GDB to the board: OpenOCD over JTAG or GDB Stub over an ordinary serial port.
//!
//! GDB does not open the serial port itself: it would set the DTR and RTS lines, which hold the chip in reset, and the program's text
//! would get mixed up with the answers. The port is handled by a bridge that GDB connects to over TCP.

use crate::board;
use crate::idf::Env;
use crate::terminal::strip_ansi;
use serialport::SerialPort;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Event {
    /// Text from the program on the board or from OpenOCD.
    Text(String),
    /// The board is waiting for GDB on this TCP port.
    Ready(u16),
    Failed(String),
    Gdb(crate::mi::Record),
    GdbExited,
    /// The port and the probe are free now.
    Closed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Uart { port: String, baud: u32 },
    /// The probe settings file from the `OPENOCD_SCRIPTS` directory, e.g. `board/esp32c3-builtin.cfg`.
    Jtag(String),
}

/// Sends events and refreshes the window.
#[derive(Clone)]
pub struct Events {
    pub tx: Sender<Event>,
    pub repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Events {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        (self.repaint)();
    }
}

/// Keeps the connection until `stop` is set; runs in a separate thread. At the end the program on the board starts from the beginning.
pub fn run(link: &Link, reset: bool, env: &Env, stop: &AtomicBool, events: &Events) {
    let result = match link {
        Link::Uart { port, baud } => uart(port, *baud, reset, stop, events),
        Link::Jtag(board) => openocd(board, env, stop, events),
    };
    if let Err(e) = result {
        events.send(Event::Failed(e));
    }
    events.send(Event::Closed);
}

/// Without a console window on Windows.
pub fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

// ---------------------------------------------------------------- serial port

const INTERRUPT: u8 = 3;

/// Separates the data from the board into packets for GDB and the program's text.
#[derive(Default)]
struct Filter {
    /// The beginning of a packet whose end is not there yet.
    packet: Vec<u8>,
    text: Vec<u8>,
    /// GDB packets for which the board has not sent back `+` or `-` yet.
    unconfirmed: usize,
    running: bool,
    /// The program was stopped by Ctrl+C, and after resuming the stub then prints an unnecessary `OK`.
    interrupted: bool,
    /// How many characters of the unnecessary `OK` are still to be skipped.
    skip: &'static [u8],
}

impl Filter {
    /// Remembers what GDB has sent to the board.
    fn sent(&mut self, data: &[u8]) {
        for (i, _) in data.iter().enumerate().filter(|(_, c)| **c == b'$') {
            self.unconfirmed += 1;
            // A repeated question about `vCont?` support does not resume the program.
            let body = &data[i + 1..];
            if matches!(body.first(), Some(b'c' | b's' | b'C' | b'S')) || body.starts_with(b"vCont;") {
                self.running = true;
                self.skip = if std::mem::take(&mut self.interrupted) { b"OK" } else { b"" };
            }
        }
    }

    /// Returns the data for GDB; the program's text stays in `text`.
    fn feed(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        for &c in data {
            if !self.packet.is_empty() {
                self.collect(c, &mut out);
            } else if c == b'$' {
                self.packet.push(c);
            } else if matches!(c, b'+' | b'-') && self.unconfirmed > 0 {
                self.unconfirmed -= 1;
                out.push(c);
            } else {
                self.put(c);
            }
        }
        out
    }

    fn put(&mut self, c: u8) {
        if let Some((first, rest)) = self.skip.split_first() {
            self.skip = if *first == c { rest } else { b"" };
            if *first == c {
                return;
            }
        }
        // In a stopped program there is only garbage from the stub outside the packets.
        if self.running {
            self.text.push(c);
        }
    }

    fn collect(&mut self, c: u8, out: &mut Vec<u8>) {
        if c == b'$' {
            self.give_up();
            self.packet.push(c);
            return;
        }
        self.packet.push(c);
        // A running program sends only the reason of a stop and text, and it can also print `$` itself.
        let foreign = self.running && self.packet.len() == 2 && !b"TSWXO".contains(&c);
        if foreign || self.packet.len() > 16 * 1024 {
            return self.give_up();
        }
        let n = self.packet.len();
        if n < 4 || self.packet[n - 3] != b'#' {
            return;
        }
        let sum = self.packet[1..n - 3].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        let given = std::str::from_utf8(&self.packet[n - 2..]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
        if given != Some(sum) {
            return self.give_up();
        }
        if matches!(self.packet[1], b'T' | b'S') {
            self.running = false;
            self.interrupted = self.packet[2..].starts_with(b"0b");
        }
        if self.packet[1] == b'O' && self.running && self.packet[2].is_ascii_hexdigit() {
            // After a packet with text the stub adds a newline.
            self.skip = b"\n";
        }
        out.append(&mut self.packet);
    }

    /// The collected characters are not a packet, so this is ordinary text.
    fn give_up(&mut self) {
        for c in std::mem::take(&mut self.packet) {
            self.put(c);
        }
    }

    /// Complete lines, and with `all` also the unfinished one.
    fn take_text(&mut self, all: bool) -> Option<String> {
        let end = if all { self.text.len() } else { self.text.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1) };
        (end > 0).then(|| strip_ansi(&self.text.drain(..end).collect::<Vec<_>>()).replace('\r', ""))
    }
}

fn uart(name: &str, baud: u32, reset: bool, stop: &AtomicBool, events: &Events) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| tr!("debug.port_failed", port = name, error = e);
    let start = Instant::now();
    let mut port = loop {
        match serialport::new(name, baud).timeout(Duration::from_millis(10)).open() {
            Ok(p) => break p,
            // The port may not have been released by the previous task yet.
            Err(_) if start.elapsed() < Duration::from_secs(2) && !stop.load(Ordering::Relaxed) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(failed(&e)),
        }
    };
    // In this order, because RTS alone resets the chip.
    port.write_request_to_send(false).and_then(|()| port.write_data_terminal_ready(false)).map_err(|e| failed(&e))?;
    if reset {
        board::pulse(&mut *port).map_err(|e| failed(&e))?;
    }
    let filter = Mutex::new(Filter { running: true, ..Default::default() });
    let result = catch(&mut *port, &filter, reset, stop, events).and_then(|()| bridge(&mut *port, &filter, stop, events)).map_err(|e| match e {
        Lost::Port(e) => failed(&e),
        Lost::Silent => tr!("debug.stub_silent", port = name, baud),
    });
    // A stopped program has its watchdogs disabled and would not start again by itself.
    let _ = board::pulse(&mut *port);
    result
}

enum Lost {
    Port(std::io::Error),
    /// The program does not respond to Ctrl+C.
    Silent,
}

fn read(port: &mut dyn SerialPort, buf: &mut [u8]) -> Result<usize, Lost> {
    match port.read(buf) {
        Ok(n) => Ok(n),
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::WouldBlock) => Ok(0),
        Err(e) => Err(Lost::Port(e)),
    }
}

/// Stops the program with the Ctrl+C character. Before FreeRTOS starts this would break the program, so after a reset we wait for its
/// message, and when the logs are disabled, for the time to pass.
fn catch(port: &mut dyn SerialPort, filter: &Mutex<Filter>, reset: bool, stop: &AtomicBool, events: &Events) -> Result<(), Lost> {
    const STARTED: &[u8] = b"Calling app_main()";
    const NO_LOGS: Duration = Duration::from_millis(2500);
    const AGAIN: Duration = Duration::from_millis(500);
    const LIMIT: Duration = Duration::from_secs(8);
    let begin = Instant::now();
    let mut buf = [0; 1024];
    let mut seen: Vec<u8> = vec![];
    let mut asked: Option<Instant> = None;
    while !stop.load(Ordering::Relaxed) {
        let n = read(port, &mut buf)?;
        seen.extend(&buf[..n]);
        let started = !reset || begin.elapsed() > NO_LOGS || seen.windows(STARTED.len()).any(|w| w == STARTED);
        if started && asked.is_none_or(|t| t.elapsed() > AGAIN) {
            port.write_all(&[INTERRUPT]).map_err(Lost::Port)?;
            asked = Some(Instant::now());
        }
        let (stopped, text) = {
            let mut f = filter.lock().unwrap();
            f.feed(&buf[..n]);
            (!f.running, f.take_text(false))
        };
        if let Some(t) = text {
            events.send(Event::Text(t));
        }
        if stopped {
            return Ok(());
        }
        if begin.elapsed() > LIMIT {
            return Err(Lost::Silent);
        }
    }
    Ok(())
}

fn bridge(port: &mut dyn SerialPort, filter: &Mutex<Filter>, stop: &AtomicBool, events: &Events) -> Result<(), Lost> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(Lost::Port)?;
    listener.set_nonblocking(true).map_err(Lost::Port)?;
    events.send(Event::Ready(listener.local_addr().map_err(Lost::Port)?.port()));
    let mut gdb = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(_) if stop.load(Ordering::Relaxed) => return Ok(()),
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(Lost::Port(e)),
        }
    };
    gdb.set_nonblocking(false).and_then(|()| gdb.set_nodelay(true)).map_err(Lost::Port)?;
    let mut up = gdb.try_clone().map_err(Lost::Port)?;
    let mut out = port.try_clone().map_err(|e| Lost::Port(e.into()))?;
    std::thread::scope(|s| {
        s.spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n @ 1..) = up.read(&mut buf) {
                filter.lock().unwrap().sent(&buf[..n]);
                if out.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        });
        let mut buf = [0; 4096];
        let mut quiet_since = Instant::now();
        let result = loop {
            if stop.load(Ordering::Relaxed) {
                break Ok(());
            }
            let n = match read(port, &mut buf) {
                Ok(n) => n,
                Err(e) => break Err(e),
            };
            if n > 0 {
                quiet_since = Instant::now();
            }
            let idle = quiet_since.elapsed() > Duration::from_millis(100);
            let (packets, text) = {
                let mut f = filter.lock().unwrap();
                let packets = f.feed(&buf[..n]);
                // A `$` at the end of printed text does not announce a packet.
                if idle && f.running {
                    f.give_up();
                }
                let idle = idle || !f.running;
                (packets, f.take_text(idle))
            };
            if let Some(t) = text {
                events.send(Event::Text(t));
            }
            if !packets.is_empty() && gdb.write_all(&packets).is_err() {
                break Ok(());
            }
        };
        // Also ends the thread that reads GDB commands.
        let _ = gdb.shutdown(Shutdown::Both);
        result
    })
}

// ---------------------------------------------------------------- OpenOCD

/// Probe settings files for the chip, with the built-in USB first.
pub fn boards(env: &Env, target: &str) -> Vec<String> {
    let Some(dir) = scripts(env) else { return vec![] };
    let mut names: Vec<String> = std::fs::read_dir(dir.join("board"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".cfg") && !n.contains("lpcore") && board_target(n) == target)
        .collect();
    names.sort_by_key(|n| (!n.ends_with("-builtin.cfg"), n.clone()));
    names.into_iter().map(|n| format!("board/{n}")).collect()
}

fn board_target(file: &str) -> &str {
    if file == "esp-wroom-32.cfg" { "esp32" } else { file.trim_end_matches(".cfg").split('-').next().unwrap_or_default() }
}

fn scripts(env: &Env) -> Option<PathBuf> {
    env.vars.iter().find(|(k, _)| k == "OPENOCD_SCRIPTS").map(|(_, v)| v.into())
}

fn free_port() -> std::io::Result<u16> {
    TcpListener::bind(("127.0.0.1", 0))?.local_addr().map(|a| a.port())
}

fn openocd(board: &str, env: &Env, stop: &AtomicBool, events: &Events) -> Result<(), String> {
    let program = env.find("openocd").ok_or(tr!("debug.no_openocd"))?;
    let failed = |e: std::io::Error| tr!("debug.openocd_failed", error = e);
    let (gdb, tcl) = (free_port().map_err(failed)?, free_port().map_err(failed)?);
    let mut cmd = Command::new(program);
    cmd.args(["-c", &format!("gdb_port {gdb}"), "-c", &format!("tcl_port {tcl}"), "-c", "telnet_port disabled", "-f", board]);
    cmd.envs(env.vars.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = quiet(&mut cmd).spawn().map_err(failed)?;
    let ready = Arc::new(AtomicBool::new(false));
    let errors = Arc::new(Mutex::new(vec![]));
    let reader = child.stderr.take().map(|err| {
        let (ready, errors, events) = (ready.clone(), errors.clone(), events.clone());
        let listening = format!("Listening on port {gdb} for gdb");
        std::thread::spawn(move || {
            for line in BufReader::new(err).split(b'\n').map_while(Result::ok) {
                let line = strip_ansi(&line).replace('\r', "");
                if line.contains(&listening) && !ready.swap(true, Ordering::Relaxed) {
                    events.send(Event::Ready(gdb));
                }
                if let Some(e) = line.strip_prefix("Error: ") {
                    errors.lock().unwrap().push(e.to_owned());
                }
                events.send(Event::Text(line + "\n"));
            }
        })
    });
    let start = Instant::now();
    let result = loop {
        if stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        if let Ok(Some(_)) = child.try_wait() {
            // The last lines may still be on their way.
            if let Some(r) = reader {
                let _ = r.join();
            }
            return Err(explain(&errors.lock().unwrap()));
        }
        if !ready.load(Ordering::Relaxed) && start.elapsed() > Duration::from_secs(20) {
            break Err(explain(&errors.lock().unwrap()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if ready.load(Ordering::Relaxed) {
        let _ = finish(tcl);
        let end = Instant::now();
        while end.elapsed() < Duration::from_secs(1) && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Starts the program on the board from the beginning and closes OpenOCD.
fn finish(tcl: u16) -> std::io::Result<()> {
    let mut s = TcpStream::connect(("127.0.0.1", tcl))?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.write_all(b"reset run\x1a")?;
    // Every answer ends with the character 0x1a.
    let mut c = [0];
    while s.read(&mut c)? == 1 && c[0] != 0x1a {}
    s.write_all(b"shutdown\x1a")
}

/// The cause of an OpenOCD error, and for the most common ones also advice.
fn explain(errors: &[String]) -> String {
    let any = |texts: &[&str]| errors.iter().any(|e| texts.iter().any(|t| e.contains(t)));
    let first = errors.first().map_or("OpenOCD", String::as_str);
    if any(&["LIBUSB_ERROR_ACCESS"]) {
        tr!("debug.probe_access", error = first)
    } else if any(&["unable to open ftdi device", "could not find or open device", "No device", "LIBUSB_ERROR_NOT_FOUND"]) {
        tr!("debug.no_probe", error = first)
    } else {
        tr!("debug.openocd_failed", error = first)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> Filter {
        Filter { running: true, ..Default::default() }
    }

    fn text(f: &mut Filter) -> String {
        f.take_text(true).unwrap_or_default()
    }

    #[test]
    fn packets_are_separated_from_program_text() {
        // The order of events from a real board.
        let mut f = running();
        assert_eq!(f.feed(b"Hello 8 17\r\n$T0b"), b"");
        assert_eq!(f.feed(b"#e6"), b"$T0b#e6");
        assert_eq!((text(&mut f).as_str(), f.running), ("Hello 8 17\n", false));
        f.sent(b"+$m3ffb4b54,4#2d");
        assert_eq!(f.feed(b"+$904bfb3f#60"), b"+$904bfb3f#60");
        // After resuming, the stub adds an `OK` that the program did not print.
        f.sent(b"+$c#63");
        assert_eq!(f.feed(b"+OKHello 9 19\r\n"), b"+");
        assert_eq!((text(&mut f).as_str(), f.running), ("Hello 9 19\n", true));
        // After a breakpoint `OK` already belongs to the program.
        assert_eq!(f.feed(b"$T05#b9"), b"$T05#b9");
        f.sent(b"$c#63");
        assert_eq!(f.feed(b"+OK\r\n"), b"+");
        assert_eq!(text(&mut f), "OK\n");
    }

    #[test]
    fn dollar_and_plus_in_program_text_stay_text() {
        let mut f = running();
        assert_eq!(f.feed(b"a+b = $5, $Test#zz -1\n"), b"");
        assert_eq!(text(&mut f), "a+b = $5, $Test#zz -1\n");
        // An unfinished packet becomes text only after a moment of silence.
        assert_eq!(f.feed(b"price $"), b"");
        assert_eq!(text(&mut f), "price ");
        f.give_up();
        assert_eq!(text(&mut f), "$");
        assert_eq!(f.feed(b"$$T05#b9"), b"$T05#b9");
    }

    #[test]
    fn board_files_match_only_their_chip() {
        for (file, target) in [("esp32-bridge.cfg", "esp32"), ("esp-wroom-32.cfg", "esp32"), ("esp32c3-builtin.cfg", "esp32c3"), ("esp32c61-ftdi.cfg", "esp32c61")] {
            assert_eq!(board_target(file), target);
        }
    }

    #[test]
    fn common_openocd_errors_have_advice() {
        let e = |s: &str| explain(&[s.to_owned()]);
        let none = e("unable to open ftdi device with description '*'");
        assert!(none.contains("ftdi") && none != tr!("debug.openocd_failed", error = "unable to open ftdi device with description '*'"));
        assert_ne!(e("libusb_open() failed with LIBUSB_ERROR_ACCESS"), tr!("debug.openocd_failed", error = "libusb_open() failed with LIBUSB_ERROR_ACCESS"));
        assert!(!explain(&[]).is_empty());
    }
}
