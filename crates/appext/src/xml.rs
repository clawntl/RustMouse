//! The little XML the Ext files need: elements with attributes and either
//! text or children, UTF-8, no namespaces.

use std::fmt::Write;

/// An XML element.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Element>,
}

impl Element {
    /// An empty element.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// An element holding text.
    pub fn text(name: &str, text: &str) -> Self {
        Self {
            text: text.into(),
            ..Self::new(name)
        }
    }

    /// Adds an attribute.
    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.attributes.push((name.into(), value.into()));
        self
    }

    /// Adds a child element.
    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    /// The first child of that name.
    pub fn get(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// The first child of that name, to change.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.children.iter_mut().find(|c| c.name == name)
    }

    /// The text of the first child of that name.
    pub fn value(&self, name: &str) -> Option<&str> {
        self.get(name).map(|c| c.text.as_str())
    }

    /// The file content, byte for byte as boost's `write_xml` makes it
    /// through a Windows text stream (so line feeds become CR LF).
    pub fn to_file(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        self.write(&mut out);
        out.replace('\n', "\r\n")
    }

    fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (name, value) in &self.attributes {
            let _ = write!(out, " {name}=\"{}\"", escape(value));
        }
        if self.text.is_empty() && self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        out.push_str(&escape(&self.text));
        for c in &self.children {
            c.write(out);
        }
        let _ = write!(out, "</{}>", self.name);
    }

    /// Reads a document's root element. Text is trimmed and runs of white
    /// space become one space, as the stock reader does. `None` if it is not
    /// well-formed (for example only half written yet).
    pub fn parse(text: &str) -> Option<Self> {
        let mut p = Parser {
            rest: text.trim_start_matches('\u{feff}'),
        };
        p.misc()?;
        p.element(0)
    }
}

fn escape(s: &str) -> String {
    // A text of spaces alone would be lost on reading.
    if !s.is_empty() && s.bytes().all(|b| b == b' ') {
        return format!("&#32;{}", &s[1..]);
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Elements nested deeper than this are refused.
const MAX_DEPTH: usize = 100;

struct Parser<'a> {
    rest: &'a str,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, s: &str) -> bool {
        let found = self.rest.strip_prefix(s);
        self.rest = found.unwrap_or(self.rest);
        found.is_some()
    }

    fn space(&mut self) {
        self.rest = self.rest.trim_start();
    }

    /// Everything before `end`, which is skipped.
    fn until(&mut self, end: &str) -> Option<&'a str> {
        let (before, after) = self.rest.split_once(end)?;
        self.rest = after;
        Some(before)
    }

    fn name(&mut self) -> Option<&'a str> {
        let end = self
            .rest
            .find(|c: char| c.is_whitespace() || "/>=<\"'".contains(c))?;
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        (!name.is_empty()).then_some(name)
    }

    /// Skips the declaration, comments and a document type.
    fn misc(&mut self) -> Option<()> {
        loop {
            self.space();
            if self.eat("<?") {
                self.until("?>")?;
            } else if self.eat("<!--") {
                self.until("-->")?;
            } else if self.eat("<!") {
                self.until(">")?;
            } else {
                return Some(());
            }
        }
    }

    fn element(&mut self, depth: usize) -> Option<Element> {
        if depth > MAX_DEPTH || !self.eat("<") {
            return None;
        }
        let mut e = Element::new(self.name()?);
        loop {
            self.space();
            if self.eat("/>") {
                return Some(e);
            }
            if self.eat(">") {
                break;
            }
            let name = self.name()?;
            self.space();
            if !self.eat("=") {
                return None;
            }
            self.space();
            let quote = if self.eat("\"") {
                "\""
            } else if self.eat("'") {
                "'"
            } else {
                return None;
            };
            let value = unescape(self.until(quote)?)?;
            e.attributes.push((name.into(), value));
        }
        // Raw text, with character references still in place, so that an
        // escaped space survives the trimming.
        let mut raw = String::new();
        let mut literal = String::new();
        loop {
            let at = self.rest.find('<')?;
            let (text, rest) = self.rest.split_at(at);
            raw.push_str(text);
            self.rest = rest;
            if self.eat("</") {
                let name = self.until(">")?;
                if name.trim_end() != e.name {
                    return None;
                }
                let words: Vec<&str> = raw.split_whitespace().collect();
                e.text = unescape(&words.join(" "))? + &literal;
                return Some(e);
            } else if self.eat("<!--") {
                self.until("-->")?;
            } else if self.eat("<![CDATA[") {
                literal.push_str(self.until("]]>")?);
            } else if self.eat("<?") {
                self.until("?>")?;
            } else {
                e.children.push(self.element(depth + 1)?);
            }
        }
    }
}

fn unescape(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let (name, after) = after.split_once(';')?;
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let n = name.strip_prefix('#')?;
                let code = match n.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => n.parse(),
                };
                char::from_u32(code.ok()?)?
            }
        });
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let e = Element::new("a")
            .with("k", "1 \"2\" <3>")
            .child(Element::text("b", "x & 'y' é"))
            .child(Element::text("blank", "  "))
            .child(Element::new("c").child(Element::new("d")));
        let file = e.to_file();
        assert_eq!(
            file,
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<a k=\"1 &quot;2&quot; &lt;3&gt;\">\
             <b>x &amp; &apos;y&apos; é</b><blank>&#32; </blank><c><d/></c></a>"
        );
        let back = Element::parse(&file).unwrap();
        assert_eq!(back.get("b"), e.get("b"));
        assert_eq!(back.get("c"), e.get("c"));
        assert_eq!(back.attributes, e.attributes);
        assert_eq!(back.value("blank"), Some(" "));
    }

    #[test]
    fn reading() {
        let e = Element::parse(
            "\u{feff}<?xml version='1.0'?>\n<!-- c --><!DOCTYPE a>\n<a >\n <b x = 'y'>  one\r\n\t two </b >\
             <!-- <no> --><c><![CDATA[<raw>]]></c>&#x41;</a>",
        )
        .unwrap();
        assert_eq!(e.value("b"), Some("one two"));
        assert_eq!(e.children[0].attributes, [("x".into(), "y".into())]);
        assert_eq!(e.value("c"), Some("<raw>"));
        assert_eq!(e.text, "A");
        for bad in [
            "",
            "<a",
            "<a>",
            "<a></b>",
            "<a b></a>",
            "<a>&x;</a>",
            "a",
            "<a><b></a>",
        ] {
            assert_eq!(Element::parse(bad), None, "{bad:?}");
        }
        let deep = "<a>".repeat(100_000);
        assert_eq!(Element::parse(&deep), None);
    }
}
