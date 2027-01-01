//! The chip memory view in the debugger: allowed ranges, the fragment read and its rows.

use serde_json::Value;
use std::path::Path;

/// How many bytes we read at once; over a 115200 b/s serial port this takes about 0.1 s.
pub const SIZE: u32 = 512;

/// An address range: the start and the first address after the end.
pub type Region = (u64, u64);

const ALL: Region = (0, 1 << 32);

/// The view settings; they stay after the session ends.
#[derive(Clone, Debug)]
pub struct View {
    /// The address or expression typed by the user.
    pub text: String,
    /// How many bytes one value has: 1, 2 or 4.
    pub unit: usize,
}

impl Default for View {
    fn default() -> Self {
        Self { text: String::new(), unit: 1 }
    }
}

#[derive(Default)]
pub struct Memory {
    pub expression: String,
    /// The beginning of the fragment. The expression is evaluated once, so after a step the same place is visible.
    pub start: Option<u64>,
    /// `None` means a byte that could not be read.
    pub bytes: Vec<Option<u8>>,
    /// Bytes changed since the previous stop.
    pub changed: Vec<bool>,
    pub error: Option<String>,
    /// The program has been running since the last read.
    pub stale: bool,
    /// The number of the read we are waiting for; late answers of previous ones are skipped.
    pub pending: Option<u64>,
    /// Ranges that may be read; empty means all of them.
    pub regions: Vec<Region>,
}

impl Memory {
    /// The range an address belongs to.
    fn region(&self, address: u64) -> Option<Region> {
        let inside = |r: &&Region| (r.0..r.1).contains(&address);
        if self.regions.is_empty() { Some(ALL).filter(|r| inside(&r)) } else { self.regions.iter().find(inside).copied() }
    }

    /// Sets the beginning of the fragment at a full word. `false` when this address must not be read.
    pub fn go(&mut self, address: u64) -> bool {
        let Some((low, _)) = self.region(address) else { return false };
        let start = (address & !3).max(low);
        if self.start != Some(start) {
            self.start = Some(start);
            self.bytes.clear();
            self.changed.clear();
        }
        true
    }

    /// The beginning of the previous or next fragment in the same range.
    pub fn page(&self, next: bool) -> Option<u64> {
        let start = self.start?;
        let (low, high) = self.region(start)?;
        let size = u64::from(SIZE);
        if next { Some(start + size).filter(|a| *a < high) } else { Some(start.saturating_sub(size).max(low)).filter(|a| *a < start) }
    }

    /// The beginning and length of a read that does not leave the range.
    pub fn window(&self) -> Option<(u64, u64)> {
        let start = self.start?;
        Some((start, u64::from(SIZE).min(self.region(start)?.1 - start)))
    }

    /// Accepts an answer to `-data-read-memory-bytes`, which skips unreadable places.
    pub fn read(&mut self, data: &Value) {
        let Some((start, len)) = self.window() else { return };
        let bytes = bytes(data, start, len as usize);
        // In a new place there is nothing to compare with.
        self.changed = bytes.iter().enumerate().map(|(i, b)| self.bytes.get(i).is_some_and(|old| old != b)).collect();
        self.bytes = bytes;
        self.error = None;
    }

    /// The values of one row, each with the information whether it has changed. ESP32 chips store the low byte first.
    pub fn values(&self, row: usize, width: usize, unit: usize) -> Vec<(String, bool)> {
        let range = row * width..((row + 1) * width).min(self.bytes.len());
        let (bytes, changed) = (&self.bytes[range.clone()], &self.changed[range]);
        let value = |b: &[Option<u8>]| b.iter().rev().map(|b| b.map_or("??".into(), |b| format!("{b:02x}"))).collect();
        bytes.chunks(unit).zip(changed.chunks(unit)).map(|(b, c)| (value(b), c.contains(&true))).collect()
    }

    /// The bytes of a row as ASCII characters.
    pub fn ascii(&self, row: usize, width: usize) -> String {
        let bytes = self.bytes.iter().skip(row * width).take(width);
        bytes.map(|b| b.filter(|b| (0x20..0x7f).contains(b)).map_or('.', char::from)).collect()
    }
}

/// Bytes from the address `start` from the answer to `-data-read-memory-bytes`; `None` means an unreadable place.
pub fn bytes(data: &Value, start: u64, len: usize) -> Vec<Option<u8>> {
    let mut bytes = vec![None; len];
    for block in data["memory"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(begin) = block["begin"].as_str().and_then(number).and_then(|b| b.checked_sub(start)) else { continue };
        let digits = block["contents"].as_str().unwrap_or_default().as_bytes();
        for (to, pair) in bytes.iter_mut().skip(begin as usize).zip(digits.as_chunks::<2>().0) {
            *to = std::str::from_utf8(pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok());
        }
    }
    bytes
}

/// How many bytes per row fit in the given number of characters.
pub fn row_width(chars: usize, unit: usize) -> usize {
    [16, 8].into_iter().find(|w| row_chars(*w, unit) <= chars).unwrap_or(4)
}

/// The row length: address, values and characters, separated by two spaces.
fn row_chars(width: usize, unit: usize) -> usize {
    8 + 1 + width / unit * (2 * unit + 1) + 2 + width
}

/// A number from a GDB answer, decimal or hexadecimal.
pub fn number(text: &str) -> Option<u64> {
    text.strip_prefix("0x").map_or_else(|| text.parse().ok(), |h| u64::from_str_radix(h, 16).ok())
}

/// Ranges safe for GDB Stub. The stub itself hardly checks the address, and reading a place without memory hangs the chip, so we read
/// flash only where the program lies. We skip the registers, because reading alone can change them: a separate view shows them
/// (`registers.rs`).
pub fn stub_regions(idf: &Path, target: &str, elf: &Path, sdkconfig: &str) -> Vec<Region> {
    let soc = idf.join("components/soc").join(target).join("include/soc/soc.h");
    let mut out = ram(&std::fs::read_to_string(soc).unwrap_or_default(), sdkconfig.lines().any(|l| l == "CONFIG_SPIRAM=y"));
    out.extend(std::fs::read(elf).ok().and_then(|f| segments(&f)).unwrap_or_default());
    out
}

fn ram(soc: &str, external: bool) -> Vec<Region> {
    let find = |name: &str| {
        soc.lines().find_map(|l| {
            let mut words = l.split_whitespace();
            (words.next() == Some("#define") && words.next() == Some(name)).then(|| number(&words.next()?.to_lowercase())).flatten()
        })
    };
    let mut names = vec!["DRAM", "IRAM", "IROM_MASK", "DROM_MASK", "RTC_DRAM", "RTC_IRAM", "RTC_DATA"];
    if external {
        names.extend(["EXTRAM_DATA", "EXTRAM"]);
    }
    names.iter().filter_map(|n| Some((find(&format!("SOC_{n}_LOW"))?, find(&format!("SOC_{n}_HIGH"))?))).collect()
}

/// The address ranges the program is loaded at (32-bit ELF, little-endian).
fn segments(elf: &[u8]) -> Option<Vec<Region>> {
    let half = |at: usize| Some(usize::from(u16::from_le_bytes(elf.get(at..at + 2)?.try_into().ok()?)));
    let word = |at: usize| Some(u64::from(u32::from_le_bytes(elf.get(at..at + 4)?.try_into().ok()?)));
    if elf.get(..6)? != b"\x7fELF\x01\x01" {
        return None;
    }
    let (table, size, count) = (word(28)? as usize, half(42)?, half(44)?);
    let mut out = vec![];
    for i in 0..count {
        let at = table.checked_add(i * size)?;
        let (kind, address, len) = (word(at)?, word(at + 8)?, word(at + 20)?);
        if kind == 1 && len > 0 {
            out.push((address, address + len));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn block(begin: &str, contents: &str) -> Value {
        json!({"begin": begin, "offset": "0x0", "end": "0x0", "contents": contents})
    }

    #[test]
    fn bytes_gaps_and_changes() {
        let mut m = Memory { regions: vec![(0x3ffb_0000, 0x3ffb_000c)], ..Default::default() };
        assert!(!m.go(0x3ffb_000c) && m.start.is_none());
        assert!(m.go(0x3ffb_0002));
        assert_eq!(m.window(), Some((0x3ffb_0000, 12)));
        m.read(&json!({"memory": [block("0x3ffb0000", "48692100ff"), block("0x3ffb0008", "01000000")]}));
        assert!(!m.changed.contains(&true));
        assert_eq!(m.values(0, 8, 4), [("00216948".into(), false), ("??????ff".into(), false)]);
        // The last row is sometimes shorter.
        assert_eq!(m.values(1, 8, 2), [("0001".into(), false), ("0000".into(), false)]);
        assert_eq!((m.ascii(0, 8).as_str(), m.ascii(1, 8).as_str()), ("Hi!.....", "...."));
        m.read(&json!({"memory": [block("0x3ffb0000", "48692100ff"), block("0x3ffb0008", "02000000")]}));
        assert_eq!(m.values(1, 8, 1)[..2], [("02".into(), true), ("00".into(), false)]);
        // After moving to another place nothing is a change.
        assert!(m.go(0x3ffb_0008));
        m.read(&json!({"memory": [block("0x3ffb0008", "03000000")]}));
        assert_eq!((m.bytes.len(), m.changed.contains(&true)), (4, false));
        // Answers we do not understand do not crash the program.
        m.read(&json!({"memory": [{"begin": "x"}, block("0x0", "00"), block("0x3ffb0008", "zz"), block("0xffffffff", "00")]}));
        assert_eq!(m.bytes, [None; 4]);
    }

    #[test]
    fn pages_stay_in_the_region() {
        let mut m = Memory { regions: vec![(0x1000, 0x1500)], ..Default::default() };
        assert!(m.go(0x1100));
        assert_eq!((m.page(false), m.page(true)), (Some(0x1000), Some(0x1300)));
        m.go(0x1300);
        assert_eq!((m.page(true), m.window()), (None, Some((0x1300, 0x200))));
        m.go(0x1000);
        assert_eq!(m.page(false), None);
        // Without limits only the end of the 32-bit address space stops it.
        let mut m = Memory::default();
        assert!(!m.go(1 << 32) && m.go(0xffff_fff0));
        assert_eq!((m.window(), m.page(true)), (Some((0xffff_fff0, 16)), None));
    }

    #[test]
    fn width_of_rows() {
        assert_eq!([(75, 1), (74, 1), (43, 1), (42, 1), (0, 1), (63, 4)].map(|(c, u)| row_width(c, u)), [16, 8, 8, 4, 4, 16]);
    }

    #[test]
    fn regions_from_idf_and_the_program() {
        let soc = "#define SOC_DROM_LOW            0x3F400000\n#define SOC_DROM_HIGH 0x3F800000\n#define SOC_DRAM_LOW  0x3FFAE000\n#define SOC_DRAM_HIGH 0x40000000 // x\n\
                   #define SOC_EXTRAM_DATA_LOW 0x3F800000\n#define SOC_EXTRAM_DATA_HIGH 0x3FC00000\n#define SOC_IRAM_LOW X\n";
        assert_eq!(ram(soc, false), [(0x3ffa_e000, 0x4000_0000)]);
        assert_eq!(ram(soc, true), [(0x3ffa_e000, 0x4000_0000), (0x3f80_0000, 0x3fc0_0000)]);
        let mut elf = vec![0; 52 + 64];
        elf[..6].copy_from_slice(b"\x7fELF\x01\x01");
        (elf[28], elf[42], elf[44]) = (52, 32, 2);
        elf[52] = 1;
        elf[60..64].copy_from_slice(&0x3f40_0020u32.to_le_bytes());
        elf[72..76].copy_from_slice(&0x100u32.to_le_bytes());
        assert_eq!(segments(&elf), Some(vec![(0x3f40_0020, 0x3f40_0120)]));
        for bad in [&elf[..100], b"\x7fELF", b""] {
            assert_eq!(segments(bad), None);
        }
    }
}
