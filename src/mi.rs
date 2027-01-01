//! Reading GDB answers in the MI format (`--interpreter=mi3`).

use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    /// The answer to the command with the given number: `done`, `running`, `connected`, `error`, `exit`.
    Result { token: u64, class: String, data: Value },
    /// A change of the program state: `stopped` or `running`.
    Exec { class: String, data: Value },
    /// Text printed by the program on the board.
    Target(String),
    /// GDB messages and errors.
    Log(String),
    /// The rest: the prompt, notifications, plain text of the GDB console.
    Other,
}

pub fn parse(line: &str) -> Record {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let (token, rest) = line.split_at(digits);
    let Some(kind) = rest.chars().next() else { return Record::Other };
    let body = &rest[kind.len_utf8()..];
    let text = || Reader { s: body.as_bytes(), at: 0 }.string().unwrap_or_default();
    match kind {
        '@' => Record::Target(text()),
        '&' => Record::Log(text()),
        '^' | '*' => {
            let (class, fields) = body.split_once(',').unwrap_or((body, ""));
            let class = class.trim().to_owned();
            let data = Value::Object(Reader { s: fields.as_bytes(), at: 0 }.fields(None));
            if kind == '*' { Record::Exec { class, data } } else { Record::Result { token: token.parse().unwrap_or(0), class, data } }
        }
        _ => Record::Other,
    }
}

/// Text as an argument of an MI command.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out + "\""
}

struct Reader<'a> {
    s: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        let hit = self.peek() == Some(c);
        self.at += usize::from(hit);
        hit
    }

    /// `name=value` fields separated by commas, until the character `end` or the end of the text.
    fn fields(&mut self, end: Option<u8>) -> Map<String, Value> {
        let mut out = Map::new();
        while self.peek().is_some() {
            if end.is_some_and(|e| self.eat(e)) {
                break;
            }
            let Some((name, value)) = self.field() else { break };
            out.insert(name, value);
            self.eat(b',');
        }
        out
    }

    fn field(&mut self) -> Option<(String, Value)> {
        let len = self.s[self.at..].iter().position(|c| *c == b'=')?;
        let name = String::from_utf8_lossy(&self.s[self.at..self.at + len]).into_owned();
        self.at += len + 1;
        Some((name, self.value()?))
    }

    fn value(&mut self) -> Option<Value> {
        match self.peek()? {
            b'"' => self.string().map(Value::String),
            b'{' => {
                self.at += 1;
                Some(Value::Object(self.fields(Some(b'}'))))
            }
            b'[' => {
                self.at += 1;
                let mut out = vec![];
                while !self.eat(b']') {
                    // A list contains just values or fields with a repeated name that adds nothing.
                    out.push(match self.peek()? {
                        b'"' | b'{' | b'[' => self.value()?,
                        _ => self.field()?.1,
                    });
                    self.eat(b',');
                }
                Some(Value::Array(out))
            }
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = vec![];
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                b'"' => return Some(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    out.push(match e {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        b'e' => 0x1b,
                        // Bytes outside ASCII are written in octal.
                        b'0'..=b'7' => {
                            let mut n = u32::from(e - b'0');
                            for _ in 0..2 {
                                let Some(d @ b'0'..=b'7') = self.peek() else { break };
                                n = n * 8 + u32::from(d - b'0');
                                self.at += 1;
                            }
                            n as u8
                        }
                        e => e,
                    });
                }
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn records_from_real_gdb() {
        let r = parse(r#"5^done,stack=[frame={level="0",func="add",line="11"},frame={level="1",func="app_main",line="22"}]"#);
        let stack = json!([{"level": "0", "func": "add", "line": "11"}, {"level": "1", "func": "app_main", "line": "22"}]);
        assert_eq!(r, Record::Result { token: 5, class: "done".into(), data: json!({"stack": stack}) });
        let r = parse(r#"*stopped,reason="breakpoint-hit",bkptno="1",frame={args=[{name="p",value="0x3ffb4b20 \"a\""}],line="11"},thread-id="1""#);
        let Record::Exec { class, data } = r else { panic!() };
        assert_eq!((class.as_str(), &data["frame"]["args"][0]["value"], &data["thread-id"]), ("stopped", &json!("0x3ffb4b20 \"a\""), &json!("1")));
        assert_eq!(parse(r#"9^running"#), Record::Result { token: 9, class: "running".into(), data: json!({}) });
        assert_eq!(parse(r#"@"za\305\274\303\263\305\202\304\207\n""#), Record::Target("zażółć\n".into()));
        assert_eq!(parse(r#"&"Cannot insert breakpoint 4.\n""#), Record::Log("Cannot insert breakpoint 4.\n".into()));
        for other in ["(gdb) ", "", "=thread-created,id=\"1\"", "~\"Reading symbols\\n\""] {
            assert_eq!(parse(other), Record::Other, "{other}");
        }
        // Cut off and empty answers do not crash the program.
        for bad in ["1^done,a=", "1^done,a=[", "1^done,a={b=\"x", "1^done,x", "^", "*", "@", "1^done,a=[],b={}"] {
            parse(bad);
        }
    }

    #[test]
    fn arguments_are_quoted() {
        assert_eq!(quote(r#"C:\a b\"x".c"#), r#""C:\\a b\\\"x\".c""#);
    }
}
