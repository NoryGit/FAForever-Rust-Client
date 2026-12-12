//! Compile the web client's TypeScript message catalogues into immutable lookups.
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

pub fn generate() {
    println!("cargo:rerun-if-changed=build/catalogs.rs");
    let mut output = String::from("static CATALOGS: [(&str, Catalog); 6] = [\n");
    for locale in ["en", "de", "es", "fr", "pl", "ru"] {
        let path = format!("../ui/src/i18n/catalog/{locale}.ts");
        println!("cargo:rerun-if-changed={path}");
        let source = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let entries = parse_strict(&source).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut map = phf_codegen::Map::new();
        for (key, value) in &entries {
            let code = match value {
                Message::Plain(text) => format!("Message::Plain({text:?})"),
                Message::Plural(forms) => format!(
                    "Message::Plural(&PluralMessage {{ one: {:?}, few: {:?}, many: {:?}, other: {:?} }})",
                    forms.one, forms.few, forms.many, forms.other
                ),
            };
            map.entry(key.as_str(), &code);
        }
        writeln!(output, "({locale:?}, {}),", map.build()).unwrap();
    }
    output.push_str("];\n");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by Cargo"));
    std::fs::write(out.join("catalogs.rs"), output).expect("write translation catalogues");
}

#[derive(Debug)]
enum Message {
    Plain(String),
    Plural(PluralMessage),
}

#[derive(Default, Debug)]
struct PluralMessage {
    one: Option<String>,
    few: Option<String>,
    many: Option<String>,
    other: String,
}

fn parse_strict(source: &str) -> Result<BTreeMap<String, Message>, String> {
    let mut entries = BTreeMap::new();
    let Some(export_pos) = source.find("export const ") else {
        return Err("missing `export const`".into());
    };
    let after_export = &source[export_pos..];
    let Some(eq_pos) = after_export.find('=') else {
        return Err("missing `=` after `export const`".into());
    };
    let mut parser = TsObjectParser::new(&after_export[eq_pos + 1..]);
    parser.skip_ws_and_comments();
    if !parser.eat_byte(b'{') {
        return Err("missing opening `{`".into());
    }
    loop {
        parser.skip_ws_and_comments();
        if parser.eat_byte(b'}') {
            return Ok(entries);
        }
        if parser.is_eof() {
            return Err("unexpected end of file before `}`".into());
        }
        let Some(key) = parser.parse_string() else {
            return Err(format!("expected string key at byte {}", parser.pos));
        };
        parser.skip_ws_and_comments();
        if !parser.eat_byte(b':') {
            return Err(format!("expected `:` after key `{key}`"));
        }
        parser.skip_ws_and_comments();
        match parser.peek_byte() {
            Some(b'"') => {
                let Some(value) = parser.parse_string() else {
                    return Err(format!("invalid string value for key `{key}`"));
                };
                entries.insert(key, Message::Plain(value));
            }
            Some(b'{') => {
                let Some(plural) = parser.parse_plural() else {
                    return Err(format!("invalid plural object for key `{key}`"));
                };
                entries.insert(key, Message::Plural(plural));
            }
            _ => {
                return Err(format!("unexpected value for key `{key}`"));
            }
        }
        parser.skip_ws_and_comments();
        parser.eat_byte(b',');
    }
}

struct TsObjectParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> TsObjectParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn eat_byte(&mut self, expected: u8) -> bool {
        if self.peek_byte() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while let Some(b) = self.peek_byte() {
                if b.is_ascii_whitespace() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.src[self.pos..].starts_with("//") {
                self.pos += 2;
                while let Some(b) = self.peek_byte() {
                    self.pos += 1;
                    if b == b'\n' {
                        break;
                    }
                }
            } else if self.src[self.pos..].starts_with("/*") {
                self.pos += 2;
                if let Some(end) = self.src[self.pos..].find("*/") {
                    self.pos += end + 2;
                } else {
                    self.pos = self.bytes.len();
                    break;
                }
            } else {
                break;
            }
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.eat_byte(b'"') {
            return None;
        }
        let start = self.pos - 1;
        while let Some(b) = self.peek_byte() {
            self.pos += 1;
            match b {
                b'\\' => {
                    if !self.is_eof() {
                        self.pos += 1;
                    }
                }
                b'"' => {
                    return serde_json::from_str::<String>(&self.src[start..self.pos]).ok();
                }
                _ => {}
            }
        }
        None
    }

    fn parse_property_name(&mut self) -> Option<String> {
        if self.peek_byte() == Some(b'"') {
            return self.parse_string();
        }
        let start = self.pos;
        while let Some(b) = self.peek_byte() {
            if b.is_ascii_alphanumeric() || b == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        (self.pos > start).then(|| self.src[start..self.pos].to_string())
    }

    fn parse_plural(&mut self) -> Option<PluralMessage> {
        if !self.eat_byte(b'{') {
            return None;
        }
        let mut plural = PluralMessage::default();
        let mut saw_other = false;
        loop {
            self.skip_ws_and_comments();
            if self.eat_byte(b'}') {
                break;
            }
            let field = self.parse_property_name()?;
            self.skip_ws_and_comments();
            if !self.eat_byte(b':') {
                return None;
            }
            self.skip_ws_and_comments();
            let value = self.parse_string()?;
            match field.as_str() {
                "one" => plural.one = Some(value),
                "few" => plural.few = Some(value),
                "many" => plural.many = Some(value),
                "other" => {
                    plural.other = value;
                    saw_other = true;
                }
                _ => {}
            }
            self.skip_ws_and_comments();
            self.eat_byte(b',');
        }
        saw_other.then_some(plural)
    }
}
