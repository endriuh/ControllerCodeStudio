//! Resetting the board with the RTS and DTR lines of the serial port, the way `esptool` does it.

use serialport::SerialPort;
use std::time::Duration;

/// Characters after which the ESP-IDF monitor resets the board itself: Ctrl+T, Ctrl+R.
pub const MONITOR_RESET: &[u8] = b"\x14\x12";

/// Starts the program on the board from the beginning. It takes a fraction of a second, so it runs in a thread.
pub fn reset(port: &str) -> Result<(), String> {
    const TRIES: usize = 3;
    let mut error = String::new();
    for i in 0..TRIES {
        // A chip with built-in USB disappears from the system for a moment during a reset, so we try again.
        if i > 0 {
            std::thread::sleep(Duration::from_millis(500));
        }
        let mut p = match serialport::new(port, 115_200).timeout(Duration::from_millis(100)).open() {
            Ok(p) => p,
            Err(e) if i == 0 => return Err(e.to_string()),
            Err(e) => {
                error = e.to_string();
                continue;
            }
        };
        match pulse(&mut *p) {
            Ok(()) => return Ok(()),
            Err(e) => error = e.to_string(),
        }
    }
    Err(error)
}

/// Starts the program on an Arduino board: a capacitor turns the switched-on DTR line into a short reset.
pub fn reset_arduino(port: &str) -> Result<(), String> {
    let run = || {
        let mut p = serialport::new(port, 115_200).timeout(Duration::from_millis(100)).open()?;
        p.write_data_terminal_ready(false)?;
        p.write_request_to_send(false)?;
        std::thread::sleep(Duration::from_millis(100));
        p.write_data_terminal_ready(true)?;
        p.write_request_to_send(true)?;
        std::thread::sleep(Duration::from_millis(50));
        Ok(())
    };
    run().map_err(|e: serialport::Error| e.to_string())
}

pub(crate) fn pulse(p: &mut dyn SerialPort) -> serialport::Result<()> {
    // DTR selects the download mode, so it is off during the whole reset.
    p.write_data_terminal_ready(false)?;
    for on in [true, false] {
        p.write_request_to_send(on)?;
        // Some Windows drivers send the RTS state only after DTR is written.
        p.write_data_terminal_ready(false)?;
        // Built-in USB needs 0.2 s, and a longer reset does no harm to ordinary adapters.
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}
