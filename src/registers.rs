//! The chip register view in the debugger: a description from an Espressif `.svd` file and the values read.

use crate::idf;
use crate::memory::Region;
use roxmltree::{Document, Node};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Descriptions of all chips; ESP-IDF does not contain them.
const SOURCE: &str = "https://raw.githubusercontent.com/espressif/svd/main/svd";
/// The largest block in the Espressif descriptions has 396 registers.
const MAX_DIM: u32 = 4096;

pub struct Chip {
    pub peripherals: Vec<Peripheral>,
}

pub struct Peripheral {
    pub name: String,
    pub about: String,
    pub base: u64,
    /// Identical peripherals, e.g. UART0 and UART1, share a description.
    pub registers: Arc<[Register]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    WriteOnly,
    /// Reading alone changes the chip state, e.g. takes a byte from a queue.
    Destructive,
}

#[derive(Debug)]
pub struct Register {
    pub name: String,
    pub about: String,
    pub offset: u64,
    pub access: Access,
    pub fields: Vec<Field>,
}

#[derive(Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub about: String,
    pub bit: u32,
    pub width: u32,
}

impl Field {
    pub fn value(&self, register: u32) -> u32 {
        (register >> self.bit) & (u32::MAX >> (32 - self.width))
    }

    /// A bit range written as in the chip documentation, e.g. `7:4`.
    pub fn bits(&self) -> String {
        if self.width == 1 { self.bit.to_string() } else { format!("{}:{}", self.bit + self.width - 1, self.bit) }
    }
}

impl Peripheral {
    /// Address ranges to read, without the gaps between registers and the registers that must not be read.
    pub fn ranges(&self) -> Vec<Region> {
        let mut out: Vec<Region> = vec![];
        for r in self.registers.iter().filter(|r| r.access == Access::Read) {
            let start = self.base + r.offset;
            match out.last_mut() {
                Some(last) if start < last.1 => {}
                Some(last) if start == last.1 => last.1 += 4,
                _ => out.push((start, start + 4)),
            }
        }
        out
    }
}

// ---------------------------------------------------------------- chip description

fn child<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.children().find(|c| c.has_tag_name(name))?.text().map(str::trim)
}

fn number(n: Node, name: &str) -> Option<u32> {
    let text = child(n, name)?;
    match text.strip_prefix("0x").or(text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// A single-line description.
fn about(n: Node) -> String {
    child(n, "description").unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn list<'a, 'b>(n: Node<'a, 'b>, group: &'a str, item: &'a str) -> impl Iterator<Item = Node<'a, 'b>> {
    n.children().filter(move |c| c.has_tag_name(group)).flat_map(|g| g.children()).filter(move |c| c.has_tag_name(item))
}

/// The name and the offset; an entry with `dim` describes several identical registers or fields.
fn expand(n: Node) -> Vec<(String, u32)> {
    let Some(name) = child(n, "name") else { return vec![] };
    let Some(count) = number(n, "dim") else { return vec![(name.into(), 0)] };
    let step = number(n, "dimIncrement").unwrap_or(0);
    let index = child(n, "dimIndex").unwrap_or_default();
    let first = index.split_once('-').and_then(|(a, _)| a.parse::<u32>().ok()).unwrap_or(0);
    let names: Vec<_> = index.split(',').map(str::trim).collect();
    let at = |i: u32| names.get(i as usize).filter(|_| names.len() > 1).map_or_else(|| first.saturating_add(i).to_string(), |n| (*n).to_owned());
    (0..count.min(MAX_DIM)).filter_map(|i| Some((name.replace("%s", &at(i)), step.checked_mul(i)?))).collect()
}

/// The `.svd` files do not mark such registers, so the list comes from the chip documentation.
fn destructive(peripheral: &str, register: &str) -> bool {
    let is = |names: &[&str]| names.contains(&register);
    is(&["FIFO", "BUFFIFO", "EP1", "GRXSTSP"])
        || (peripheral.contains("I2C") || peripheral == "RMT") && register.ends_with("DATA")
        || peripheral.starts_with("TWAI") && is(&["INT_RAW", "INTERRUPT", "ARB_LOST_CAP", "ERR_CODE_CAP"])
        || peripheral.starts_with("EMAC") && is(&["DMAMISSEDFR", "PMT_CSR", "EMACLPI_CRS"])
        || peripheral.starts_with("I3C") && (register.ends_with("_PORT") || register == "IBI_STATUS_BUF")
}

fn registers(peripheral: &str, node: Node) -> Vec<Register> {
    let mut out = vec![];
    for r in list(node, "registers", "register") {
        let Some(offset) = number(r, "addressOffset").filter(|o| o % 4 == 0) else { continue };
        // All ESP32 registers have 32 bits; we cannot read others.
        if number(r, "size").is_some_and(|s| s != 32) {
            continue;
        }
        let write_only = |n: Node| child(n, "access") == Some("write-only");
        let nodes: Vec<_> = list(r, "fields", "field").collect();
        let closed = write_only(r) || !nodes.is_empty() && nodes.iter().all(|f| write_only(*f));
        for (name, step) in expand(r) {
            let mut fields = vec![];
            for f in &nodes {
                let (Some(bit), Some(width)) = (number(*f, "bitOffset"), number(*f, "bitWidth")) else { continue };
                for (name, step) in expand(*f) {
                    let bit = bit.saturating_add(step);
                    if width > 0 && bit.checked_add(width).is_some_and(|end| end <= 32) {
                        fields.push(Field { name, about: about(*f), bit, width });
                    }
                }
            }
            fields.sort_by_key(|f| f.bit);
            let access = match () {
                () if closed => Access::WriteOnly,
                () if destructive(peripheral, &name) => Access::Destructive,
                () => Access::Read,
            };
            out.push(Register { name, about: about(r), offset: u64::from(offset) + u64::from(step), access, fields });
        }
    }
    out.sort_by_key(|r| r.offset);
    out
}

pub fn parse(text: &str) -> Result<Chip, String> {
    let doc = Document::parse(text).map_err(|e| e.to_string())?;
    let nodes: Vec<_> = list(doc.root_element(), "peripherals", "peripheral").collect();
    let mut shared = BTreeMap::<&str, Arc<[Register]>>::new();
    for n in &nodes {
        let Some(name) = child(*n, "name") else { continue };
        let own = registers(name, *n);
        if !own.is_empty() {
            shared.insert(name, own.into());
        }
    }
    let mut peripherals = vec![];
    for n in nodes {
        let (Some(name), Some(base)) = (child(n, "name"), number(n, "baseAddress")) else { continue };
        let source = n.attribute("derivedFrom");
        let Some(registers) = shared.get(name).or_else(|| shared.get(source?)).cloned() else { continue };
        let text = Some(about(n)).filter(|t| !t.is_empty());
        let text = text.or_else(|| list(doc.root_element(), "peripherals", "peripheral").find(|p| child(*p, "name") == source).map(about));
        peripherals.push(Peripheral { name: name.into(), about: text.unwrap_or_default(), base: base.into(), registers });
    }
    if peripherals.is_empty() {
        return Err("SVD".into());
    }
    peripherals.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Chip { peripherals })
}

fn file(settings_dir: &Path, target: &str) -> PathBuf {
    settings_dir.join("svd").join(format!("{target}.svd"))
}

/// A description downloaded earlier. A damaged file is treated as a missing one, so it can be downloaded again.
pub fn load(settings_dir: &Path, target: &str) -> Option<Chip> {
    parse(&std::fs::read_to_string(file(settings_dir, target)).ok()?).ok()
}

pub fn download(settings_dir: &Path, target: &str) -> Result<Chip, String> {
    let what = tr!("registers.download_failed");
    let text = idf::http()
        .get(format!("{SOURCE}/{target}.svd"))
        .call()
        .and_then(|mut r| r.body_mut().with_config().limit(50 << 20).read_to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(404) => tr!("registers.unsupported", target),
            e => idf::http_error(what, &e),
        })?;
    let chip = parse(&text).map_err(|e| format!("{what}: {e}"))?;
    let path = file(settings_dir, target);
    std::fs::create_dir_all(settings_dir.join("svd"))
        .and_then(|()| crate::settings::write_atomic(&path, text.as_bytes()))
        .map_err(|error| tr!("file.save_failed", file = path.display(), error))?;
    Ok(chip)
}

// ---------------------------------------------------------------- view and values

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lookup {
    #[default]
    Unknown,
    Busy,
    /// The description is not on disk.
    Missing,
}

/// The view settings; they stay after the session ends.
pub struct View {
    /// The chip that `chip` concerns.
    pub target: String,
    pub chip: Option<Chip>,
    pub lookup: Lookup,
    pub error: Option<String>,
    pub peripheral: String,
    pub filter: String,
    /// Addresses of the expanded registers.
    pub open: HashSet<u64>,
}

impl Default for View {
    fn default() -> Self {
        Self {
            target: String::new(), chip: None, lookup: Lookup::Unknown, error: None, peripheral: "GPIO".into(), filter: String::new(), open: HashSet::new(),
        }
    }
}

/// Register values of a single peripheral.
#[derive(Default)]
pub struct Values {
    /// The address of the peripheral; `None` when none has been selected yet.
    pub base: Option<u64>,
    pub ranges: Vec<Region>,
    pub words: BTreeMap<u64, u32>,
    /// Registers changed since the previous read.
    pub changed: HashSet<u64>,
    pub error: Option<String>,
    pub stale: bool,
    /// How many answers are still missing.
    pub waiting: usize,
    next: BTreeMap<u64, u32>,
}

impl Values {
    pub fn new(base: u64, ranges: Vec<Region>) -> Self {
        Self { base: Some(base), ranges, stale: true, ..Default::default() }
    }

    /// Starts a new read.
    pub fn begin(&mut self) {
        self.stale = false;
        self.waiting = self.ranges.len();
        self.next.clear();
        self.error = None;
    }

    /// Accepts the answer for one range; after the last one shows the new values.
    pub fn read(&mut self, (start, end): Region, data: Result<&Value, String>) {
        match data {
            Ok(data) => {
                let bytes = crate::memory::bytes(data, start, (end - start) as usize);
                for (address, word) in (start..).step_by(4).zip(bytes.as_chunks::<4>().0) {
                    if let [Some(a), Some(b), Some(c), Some(d)] = *word {
                        self.next.insert(address, u32::from_le_bytes([a, b, c, d]));
                    }
                }
            }
            Err(e) => self.error = Some(e),
        }
        self.waiting = self.waiting.saturating_sub(1);
        if self.waiting == 0 {
            let new = std::mem::take(&mut self.next);
            self.changed = new.iter().filter(|(a, v)| self.words.get(a).is_some_and(|old| old != *v)).map(|(a, _)| *a).collect();
            self.words = new;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) const SVD: &str = r#"<?xml version="1.0"?>
<device><peripherals>
  <peripheral><name>UART0</name><description>UART
     controller</description><baseAddress>0x3FF40000</baseAddress><registers>
    <register><name>FIFO</name><addressOffset>0x0</addressOffset><size>0x20</size></register>
    <register><name>INT_CLR</name><addressOffset>0x8</addressOffset><size>0x20</size><fields>
      <field><name>A</name><bitOffset>0</bitOffset><bitWidth>1</bitWidth><access>write-only</access></field></fields></register>
    <register><name>CONF</name><description>Setup &amp; mode</description><addressOffset>0x4</addressOffset><size>0x20</size><fields>
      <field><name>MODE</name><bitOffset>4</bitOffset><bitWidth>3</bitWidth><access>read-write</access></field>
      <field><dim>2</dim><dimIncrement>0x2</dimIncrement><dimIndex>0-1</dimIndex><name>CH%s_EN</name><bitOffset>0</bitOffset><bitWidth>1</bitWidth></field>
      <field><name>BAD</name><bitOffset>31</bitOffset><bitWidth>2</bitWidth></field></fields></register>
    <register><dim>2</dim><dimIncrement>0x4</dimIncrement><name>KEY[%s]</name><addressOffset>0x10</addressOffset><size>0x20</size></register>
    <register><dim>2</dim><dimIncrement>0x4</dimIncrement><dimIndex>4-5</dimIndex><name>T%s</name><addressOffset>0x18</addressOffset></register>
    <register><dim>2</dim><dimIncrement>0x4</dimIncrement><dimIndex>A,B</dimIndex><name>P%s</name><addressOffset>0x30</addressOffset></register>
  </registers></peripheral>
  <peripheral derivedFrom="UART0"><name>UART1</name><baseAddress>0x3FF50000</baseAddress></peripheral>
  <peripheral><name>EMPTY</name><baseAddress>0x0</baseAddress></peripheral>
</peripherals></device>"#;

    #[test]
    fn description_of_a_chip() {
        let chip = parse(SVD).unwrap();
        let names: Vec<_> = chip.peripherals.iter().map(|p| (p.name.as_str(), p.about.as_str(), p.base)).collect();
        assert_eq!(names, [("UART0", "UART controller", 0x3ff4_0000), ("UART1", "UART controller", 0x3ff5_0000)]);
        let p = &chip.peripherals[1];
        let all: Vec<_> = p.registers.iter().map(|r| (r.name.as_str(), r.offset, r.access)).collect();
        use Access::*;
        assert_eq!(all, [
            ("FIFO", 0, Destructive), ("CONF", 4, Read), ("INT_CLR", 8, WriteOnly), ("KEY[0]", 16, Read), ("KEY[1]", 20, Read),
            ("T4", 24, Read), ("T5", 28, Read), ("PA", 48, Read), ("PB", 52, Read),
        ]);
        assert_eq!(p.ranges(), [(0x3ff5_0004, 0x3ff5_0008), (0x3ff5_0010, 0x3ff5_0020), (0x3ff5_0030, 0x3ff5_0038)]);
        let conf = &p.registers[1];
        assert_eq!(conf.about, "Setup & mode");
        let fields: Vec<_> = conf.fields.iter().map(|f| (f.name.as_str(), f.bits(), f.value(0x54))).collect();
        assert_eq!(fields, [("CH0_EN", "0".into(), 0), ("CH1_EN", "2".into(), 1), ("MODE", "6:4".into(), 5)]);
        assert_eq!(Field { name: String::new(), about: String::new(), bit: 0, width: 32 }.value(u32::MAX), u32::MAX);
        for bad in ["", "<html></html>", "<device>", "404: Not Found"] {
            assert!(parse(bad).is_err());
        }
    }

    #[test]
    fn reads_that_change_the_chip_are_skipped() {
        for (p, r) in [("UART0", "FIFO"), ("I2C0", "DATA"), ("RMT", "CH0DATA"), ("TWAI0", "INT_RAW"), ("USB_DEVICE", "EP1"), ("SDHOST", "BUFFIFO"), ("I3C_MST_MEM", "RX_DATA_PORT")] {
            assert!(destructive(p, r), "{p} {r}");
        }
        for (p, r) in [("UART0", "INT_RAW"), ("SPI2", "DATA"), ("GPIO", "OUT"), ("I2C0", "FIFO_CONF"), ("RMT", "CH0CONF0")] {
            assert!(!destructive(p, r), "{p} {r}");
        }
    }

    #[test]
    fn saved_description() {
        let t = tempfile::tempdir().unwrap();
        assert!(load(t.path(), "esp32").is_none());
        std::fs::create_dir(t.path().join("svd")).unwrap();
        std::fs::write(file(t.path(), "esp32"), SVD).unwrap();
        assert!(load(t.path(), "esp32").is_some());
        std::fs::write(file(t.path(), "esp32"), &SVD[..500]).unwrap();
        assert!(load(t.path(), "esp32").is_none());
    }

    #[test]
    fn values_and_changes() {
        let block = |begin: &str, contents: &str| json!({"memory": [{"begin": begin, "contents": contents}]});
        let (a, b) = ((0x10, 0x18), (0x20, 0x24));
        let mut v = Values::new(0x10, vec![a, b]);
        v.begin();
        v.read(a, Ok(&block("0x10", "0100000002000000")));
        // The values appear together, after the last answer.
        assert!(v.words.is_empty());
        v.read(b, Ok(&block("0x20", "78563412")));
        assert_eq!(v.words, [(0x10, 1), (0x14, 2), (0x20, 0x1234_5678)].into());
        assert!(v.changed.is_empty());
        v.begin();
        v.read(a, Ok(&block("0x10", "0100000003000000")));
        v.read(b, Err("x".into()));
        assert_eq!((v.changed.clone(), v.error.as_deref(), v.words.len()), ([0x14].into(), Some("x"), 2));
    }
}
