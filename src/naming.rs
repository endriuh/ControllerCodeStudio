//! Analyzer warnings: what clangd is to report and judging the names in the code.
//!
//! clang-tidy considers `isenabled` a correct name, because it does not know words. So it gets a rule that no name satisfies, and
//! therefore reports all declarations, and only the program judges them.

use serde::{Deserialize, Serialize};

/// The clang-tidy rule that reports names.
pub const RULE: &str = "readability-identifier-naming";

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Case {
    #[default]
    Any,
    Camel,
    Snake,
    Pascal,
}

impl Case {
    pub const ALL: [Case; 4] = [Self::Any, Self::Camel, Self::Snake, Self::Pascal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => tr!("warnings.any_case"),
            Self::Camel => "camelCase",
            Self::Snake => "snake_case",
            Self::Pascal => "PascalCase",
        }
    }

    fn fits(self, name: &str) -> bool {
        let first = name.chars().next().unwrap_or('a');
        match self {
            Self::Any => true,
            Self::Camel => !first.is_ascii_uppercase() && !name.contains('_'),
            Self::Snake => !name.bytes().any(|b| b.is_ascii_uppercase()),
            Self::Pascal => !first.is_ascii_lowercase() && !name.contains('_'),
        }
    }

    fn join(self, words: &[String]) -> String {
        if self == Self::Snake {
            return words.join("_");
        }
        // The first letter may be longer than one byte.
        let capital = |w: &String| {
            let mut w = w.chars();
            w.next().into_iter().flat_map(char::to_uppercase).chain(w).collect::<String>()
        };
        words.iter().enumerate().map(|(i, w)| if i == 0 && self != Self::Pascal { w.clone() } else { capital(w) }).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Warnings {
    /// Turning it off leaves only the errors.
    pub enabled: bool,
    /// Joined words: `isenabled` → `isEnabled`.
    pub joined_words: bool,
    pub variables: Case,
    pub functions: Case,
    pub types: Case,
    pub unused: bool,
    pub uninitialized: bool,
    pub shadow: bool,
    pub conversion: bool,
    pub format: bool,
    pub assignment: bool,
    pub fallthrough: bool,
    pub deprecated: bool,
    pub likely_bugs: bool,
    pub performance: bool,
    pub modern: bool,
    pub magic_numbers: bool,
    pub missing_braces: bool,
}

impl Default for Warnings {
    fn default() -> Self {
        Self {
            enabled: true,
            joined_words: true,
            variables: Case::Any,
            functions: Case::Any,
            types: Case::Any,
            unused: true,
            uninitialized: true,
            shadow: false,
            conversion: false,
            format: true,
            assignment: true,
            fallthrough: true,
            deprecated: true,
            likely_bugs: true,
            performance: false,
            modern: false,
            magic_numbers: false,
            missing_braces: false,
        }
    }
}

impl Warnings {
    pub fn names(&self) -> bool {
        self.enabled && (self.joined_words || [self.variables, self.functions, self.types].iter().any(|c| *c != Case::Any))
    }

    /// The clangd configuration. `own_tidy`: the project has its own `.clang-tidy`, and `own_names` also its own naming rules.
    pub fn clangd_config(&self, own_tidy: bool, own_names: bool) -> String {
        let mut flags = vec![];
        for (on, list) in [
            (self.unused, &["unused"][..]),
            (self.uninitialized, &["uninitialized"]),
            (self.shadow, &["shadow"]),
            (self.conversion, &["conversion"]),
            (self.format, &["format"]),
            (self.assignment, &["parentheses"]),
            (self.fallthrough, &["implicit-fallthrough"]),
            (self.deprecated, &["deprecated-declarations"]),
        ] {
            flags.extend(list.iter().map(|w| if on { format!("-W{w}") } else { format!("-Wno-{w}") }));
        }
        // The part of `-Wconversion` that reports almost every operation on numbers in code for microcontrollers.
        flags.push("-Wno-sign-conversion".into());
        let mut checks = vec![];
        for (on, list) in [
            // Rules that clangd turns on itself when it does not get its own list.
            (self.likely_bugs, &[
                "bugprone-integer-division", "bugprone-sizeof-expression", "bugprone-string-literal-with-embedded-nul",
                "bugprone-suspicious-memory-comparison", "bugprone-suspicious-missing-comma", "bugprone-unused-raii",
                "bugprone-unused-return-value", "bugprone-use-after-move", "bugprone-infinite-loop", "readability-misleading-indentation",
                "readability-deleted-default", "misc-unused-using-decls", "misc-unused-alias-decls", "misc-definitions-in-headers",
            ][..]),
            (self.assignment, &["bugprone-assignment-in-if-condition"]),
            (self.performance, &["performance-*"]),
            (self.modern, &["modernize-use-nullptr", "modernize-use-override", "modernize-loop-convert", "modernize-use-using"]),
            (self.magic_numbers, &["readability-magic-numbers"]),
            (self.missing_braces, &["readability-braces-around-statements"]),
        ] {
            if on && self.enabled {
                checks.extend(list);
            }
        }
        let names = self.names() && !own_names;
        if names {
            checks.push(RULE);
        }
        let mut s = format!("CompileFlags:\n  Add: [{}]\nDiagnostics:\n  ClangTidy:\n    FastCheckFilter: None\n", flags.join(", "));
        if !checks.is_empty() {
            s += &format!("    Add: ['{}']\n", checks.join("', '"));
        } else if !own_tidy {
            // An empty list would mean the default rules for clangd.
            s += "    Remove: ['*']\n";
        }
        s += "    CheckOptions:\n      readability-magic-numbers.IgnorePowersOf2IntegerValues: true\n";
        if names {
            for kind in ["Variable", "Parameter", "Member", "Function", "Method", "Class", "Struct", "Union", "Enum", "Typedef", "TypeAlias"] {
                s += &format!("      {RULE}.{kind}Prefix: ccs_name_\n");
            }
        }
        s
    }

    /// Judges the name from the report `Invalid case style for variable 'x'`; returns the name and a better suggestion.
    pub fn check<'a>(&self, message: &'a str) -> Option<(&'a str, String)> {
        let (kind, rest) = message.split_once(" for ")?.1.split_once(" '")?;
        let name = rest.split('\'').next()?;
        Some((name, self.better(kind, name)?))
    }

    fn better(&self, kind: &str, name: &str) -> Option<String> {
        if matches!(name, "app_main" | "main") {
            return None;
        }
        let function = kind.ends_with("function") || kind.ends_with("method");
        let types = ["class", "struct", "union", "enum", "typedef", "type alias"].iter().any(|k| kind.ends_with(k));
        let case = if function { self.functions } else if types { self.types } else { self.variables };
        // Constants written in capital letters.
        if !name.bytes().any(|b| b.is_ascii_lowercase()) {
            return None;
        }
        // The prefixes `_`, `m_`, `s_`, `g_` and the endings `_`, `_t` have their own meaning.
        let mut core = name.trim_start_matches('_');
        for p in ["m_", "s_", "g_", "p_"] {
            if let Some(c) = core.strip_prefix(p).filter(|c| !c.is_empty()) {
                core = c;
                break;
            }
        }
        let start = name.len() - core.len();
        let mut core = core.trim_end_matches('_');
        if types {
            core = core.strip_suffix("_t").unwrap_or(core);
        }
        if core.is_empty() {
            return None;
        }
        let (mut joined, mut words) = (false, vec![]);
        for w in split(core) {
            match self.joined_words.then(|| parts(&w)).flatten() {
                Some(p) => {
                    joined = true;
                    words.extend(p.into_iter().map(str::to_owned));
                }
                None => words.push(w),
            }
        }
        if !joined && case.fits(core) {
            return None;
        }
        let target = match case {
            Case::Any if core.contains('_') => Case::Snake,
            Case::Any if core.starts_with(|c: char| c.is_ascii_uppercase()) => Case::Pascal,
            Case::Any => Case::Camel,
            c => c,
        };
        let new = format!("{}{}{}", &name[..start], target.join(&words), &name[start + core.len()..]);
        (new != name).then_some(new)
    }
}

/// Splits a name into lowercase words: `ledCount_max` → led, count, max; `HTTPServer` → http, server.
fn split(name: &str) -> Vec<String> {
    let b = name.as_bytes();
    let mut words = vec![String::new()];
    for (i, c) in name.char_indices() {
        let hump = c.is_ascii_uppercase()
            && i > 0
            && (b[i - 1].is_ascii_lowercase() || b[i - 1].is_ascii_digit() || b[i - 1].is_ascii_uppercase() && b.get(i + 1).is_some_and(u8::is_ascii_lowercase));
        if c == '_' || hump {
            words.push(String::new());
        }
        if c != '_'
            && let Some(w) = words.last_mut()
        {
            w.push(c.to_ascii_lowercase());
        }
    }
    words.retain(|w| !w.is_empty());
    words
}

/// Words only at the beginning of a name: in the middle they are usually a part of another word.
const FIRST: &[&str] = &["is", "has", "can", "should", "was", "will", "on", "get", "set", "do", "to", "no", "my", "use"];

const WORDS: &[&str] = &[
    "active", "address", "alarm", "allowed", "angle", "array", "available", "average", "battery", "blink", "blue", "brightness", "buffer",
    "busy", "button", "buttons", "calculate", "callback", "change", "changed", "channel", "check", "clear", "client", "clock", "close",
    "closed", "color", "command", "config", "configure", "connect", "connected", "connection", "control", "controller", "count", "counter",
    "create", "current", "data", "date", "delay", "delete", "device", "direction", "disable", "disabled", "display", "distance", "done",
    "driver", "duration", "duty", "empty", "enable", "enabled", "error", "event", "failed", "file", "filter", "finished", "first", "flag",
    "found", "frequency", "full", "green", "handle", "handler", "height", "high", "humidity", "index", "init", "initialized", "input",
    "interval", "key", "last", "led", "leds", "length", "level", "light", "limit", "list", "loop", "low", "manager", "max", "maximum", "memory",
    "message", "min", "minimum", "mode", "motor", "name", "network", "new", "next", "number", "offset", "old", "open", "opened", "output",
    "packet", "password", "paused", "period", "pin", "port", "position", "power", "pressed", "pressure", "previous", "process", "pulse",
    "queue", "read", "ready", "receive", "received", "red", "register", "relay", "request", "reset", "response", "result", "running", "sample",
    "screen", "send", "sensor", "server", "settings", "signal", "size", "sleep", "speed", "start", "started", "state", "status", "step", "stop",
    "stopped", "string", "switch", "task", "temperature", "test", "text", "threshold", "time", "timeout", "timer", "toggle", "total", "type",
    "update", "updated", "user", "valid", "value", "values", "version", "visible", "voltage", "volume", "wait", "width", "wifi", "window", "write",
];

/// Compounds that are a single word.
const SINGLE: &[&str] = &[
    "backlight", "bandwidth", "baseline", "bitmap", "breakpoint", "callback", "checkpoint", "checksum", "clockwise", "codename", "controlled", "countdown",
    "daylight", "database", "deadline", "endpoint", "filename", "flashlight", "handshake", "highlight", "hightest", "hostname", "keyboard", "keypad", "keyword",
    "lifetime", "mainloop", "newline", "nickname", "nullptr", "offset", "onset", "password", "pathname", "pinout", "powerup", "readout", "realtime",
    "runtime", "setpoint", "setup", "signalled", "spotlight", "startup", "stopwatch", "subtype", "timeout", "timer", "timestamp", "typename", "uptime",
    "username", "namespace", "datetime", "datatype", "filesize", "filetype", "datasize", "lookup", "textfile", "todo", "minmax", "sizetype",
];

/// Splits a joined word into the smallest number of known words; `None` when it is impossible or it is a single word.
fn parts(word: &str) -> Option<Vec<&str>> {
    if word.len() < 5 || WORDS.contains(&word) || SINGLE.contains(&word) {
        return None;
    }
    // Digits at the end belong to the last word: `ledcount2`.
    let text = word.trim_end_matches(|c: char| c.is_ascii_digit());
    if !text.bytes().all(|b| b.is_ascii_lowercase()) || WORDS.contains(&text) || SINGLE.contains(&text) {
        return None;
    }
    let mut best: Vec<Option<Vec<&str>>> = vec![None; text.len() + 1];
    best[0] = Some(vec![]);
    for end in 1..=text.len() {
        for start in 0..end {
            let part = &text[start..end];
            let known = WORDS.contains(&part) || SINGLE.contains(&part) || start == 0 && FIRST.contains(&part);
            if known
                && let Some(before) = &best[start]
                && best[end].as_ref().is_none_or(|b| b.len() > before.len() + 1)
            {
                let mut v = before.clone();
                v.push(part);
                best[end] = Some(v);
            }
        }
    }
    let mut found = best.pop().flatten().filter(|p| (2..=4).contains(&p.len()))?;
    if let Some(last) = found.last_mut() {
        *last = &word[text.len() - last.len()..];
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn better(w: &Warnings, kind: &str, name: &str) -> Option<String> {
        w.check(&format!("Invalid case style for {kind} '{name}' (fix available)")).map(|b| b.1)
    }

    #[test]
    fn joined_words_are_found() {
        let w = Warnings::default();
        for (name, new) in [
            ("isenabled", "isEnabled"), ("m_isenabled", "m_isEnabled"), ("ledcount2", "ledCount2"), ("is_ledenabled", "is_led_enabled"),
            ("Isenabled", "IsEnabled"), ("maxtemperaturevalue", "maxTemperatureValue"), ("_sensorvalue", "_sensorValue"), ("isEnabledled", "isEnabledLed"),
        ] {
            assert_eq!(better(&w, "variable", name).as_deref(), Some(new), "{name}");
        }
        assert_eq!(better(&w, "typedef", "ledstate_t").as_deref(), Some("ledState_t"));
        for name in [
            "isEnabled", "is_enabled", "timeout", "island", "button", "settings", "hostname", "x", "i", "_", "counter", "readings", "MAX_VALUE",
            "MAXVALUE", "handler", "highlight", "controlled", "island2", "format", "notify", "online", "canvas", "hash", "history", "issue", "żółw", "temp", "buf", "timestamp",
        ] {
            assert_eq!(better(&w, "variable", name), None, "{name}");
        }
        let off = Warnings { joined_words: false, ..w };
        assert!(better(&off, "variable", "isenabled").is_none() && !off.names());
    }

    #[test]
    fn case_is_checked_when_chosen() {
        let w = Warnings { variables: Case::Camel, functions: Case::Snake, types: Case::Pascal, ..Default::default() };
        for (kind, name, new) in [
            ("variable", "led_count", Some("ledCount")), ("member", "LedCount", Some("ledCount")), ("parameter", "isenabled", Some("isEnabled")),
            ("variable", "ledCount", None), ("variable", "MAX_LED", None), ("variable", "s_led", None), ("variable", "url", None),
            ("variable", "led_żółw", Some("ledŻółw")),
            ("function", "ledOn", Some("led_on")), ("method", "set_led", None), ("function", "app_main", None),
            ("class", "led_driver", Some("LedDriver")), ("struct", "led_t", Some("Led_t")), ("class", "HTTPServer", None),
        ] {
            assert_eq!(better(&w, kind, name).as_deref(), new, "{kind} {name}");
        }
        assert!(w.check("Use nullptr").is_none());
    }

    #[test]
    fn config_follows_settings() {
        let w = Warnings::default();
        let c = w.clangd_config(false, false);
        assert!(c.contains("-Wunused,") && c.contains("-Wno-shadow") && c.contains(RULE) && !c.contains("Remove"));
        assert!(!w.clangd_config(true, true).contains(RULE));
        let off = Warnings { enabled: false, ..w };
        assert!(off.clangd_config(false, false).contains("Remove: ['*']") && !off.clangd_config(true, true).contains("Remove"));
    }
}
