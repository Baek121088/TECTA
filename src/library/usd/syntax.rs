//! Small, single-layer USDA reader. Keep array values as borrowed token
//! ranges so large point arrays do not allocate a syntax tree per sample.
use super::Read;
use std::collections::HashMap;

pub(super) type Value<'a> = &'a [&'a str];

#[derive(Default)]
pub(super) struct Fields<'a> {
    values: HashMap<&'a str, Value<'a>>,
    pub interpolation: HashMap<&'a str, &'a str>,
}

impl<'a> Fields<'a> {
    pub fn get(&self, key: &str) -> Option<Value<'a>> {
        self.values.get(key).copied()
    }

    pub fn require(&self, key: &str) -> Read<Value<'a>> {
        self.get(key).ok_or_else(|| format!("Missing {key}"))
    }

    pub fn text(&self, key: &str) -> Read<Option<&'a str>> {
        self.get(key).map(atom).transpose()
    }

    pub fn has_suffix(&self, suffix: &str) -> bool {
        self.values.keys().any(|key| key.ends_with(suffix))
    }

    pub fn transforms_only(&self) -> bool {
        self.values
            .keys()
            .all(|key| *key == "xformOpOrder" || key.starts_with("xformOp:"))
    }
}

pub(super) struct Prim<'a> {
    pub path: String,
    pub kind: &'a str,
    pub parent: Option<usize>,
    pub fields: Fields<'a>,
    pub meta: Fields<'a>,
}

pub(super) fn lex(source: &str) -> Read<Vec<&str>> {
    let source = source.trim_start_matches('\u{feff}');
    let (header, mut s) = source
        .split_once('\n')
        .ok_or("Missing USDA header or stage")?;
    if header.trim() != "#usda 1.0" {
        return Err("Expected a #usda 1.0 header".into());
    }
    let mut tokens = Vec::new();
    while let Some(c) = s.trim_start().chars().next() {
        s = s.trim_start();
        if c == '#' || s.starts_with("//") {
            s = s.split_once('\n').map_or("", |(_, rest)| rest);
            continue;
        }
        if let Some(comment) = s.strip_prefix("/*") {
            s = comment.split_once("*/").ok_or("Unclosed comment")?.1;
            continue;
        }
        let len = match c {
            '{' | '}' | '[' | ']' | '(' | ')' | '=' | ',' | ';' => 1,
            '<' | '@' | '"' | '\'' => {
                let end = if c == '<' {
                    ">"
                } else if s.starts_with("\"\"\"") {
                    "\"\"\""
                } else if s.starts_with("'''") {
                    "'''"
                } else {
                    &s[..1]
                };
                let mut at = end.len();
                loop {
                    at += s[at..]
                        .find(end)
                        .ok_or("Unterminated USDA string or path")?;
                    let escaped =
                        s[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
                    at += end.len();
                    if !escaped {
                        break;
                    }
                }
                at
            }
            _ => s
                .find(|c: char| c.is_whitespace() || "{}[]()=,;<>@\"'#".contains(c))
                .unwrap_or(s.len()),
        };
        if len == 0 {
            return Err(format!("Unexpected USDA character {c}"));
        }
        tokens.push(&s[..len]);
        s = &s[len..];
    }
    Ok(tokens)
}

pub(super) fn atom<'a>(v: Value<'a>) -> Read<&'a str> {
    match v {
        [s] if s.starts_with(['"', '\'', '<', '@']) => Ok(&s[1..s.len() - 1]),
        [s] => Ok(s),
        _ => Err("Expected a single value".into()),
    }
}

struct Cursor<'a>(Value<'a>);

impl<'a> Cursor<'a> {
    fn take(&mut self) -> Read<&'a str> {
        let (word, rest) = self.0.split_first().ok_or("Unexpected end of USDA input")?;
        self.0 = rest;
        Ok(word)
    }

    fn eat(&mut self, token: &str) -> bool {
        if self.0.first() == Some(&token) {
            self.0 = &self.0[1..];
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: &str) -> Read<()> {
        if self.eat(token) {
            Ok(())
        } else {
            Err(format!("Expected {token}"))
        }
    }

    fn value(&mut self, depth: usize) -> Read<Value<'a>> {
        if depth > 32 {
            return Err("USDA value nesting too deep".into());
        }
        let start = self.0;
        let end = match self.take()? {
            "(" => ")",
            "[" => "]",
            "{" => "}",
            ")" | "]" | "}" | "," | ";" | "=" => return Err("Missing or malformed value".into()),
            _ => return Ok(&start[..1]),
        };
        while !self.eat(end) {
            if !self.eat(",") && !self.eat(";") && !self.eat("=") {
                self.value(depth + 1)?;
            }
        }
        Ok(&start[..start.len() - self.0.len()])
    }

    fn metadata(&mut self) -> Read<Fields<'a>> {
        let mut fields = Fields::default();
        if self.eat("(") {
            while !self.eat(")") {
                let mut key = self.take()?;
                if matches!(key, "prepend" | "append" | "add" | "delete" | "reorder") {
                    key = self.take()?;
                }
                if key.starts_with(['"', '\'']) {
                    continue;
                }
                self.expect("=")?;
                let val = self.value(0)?;
                let internal = key == "references" && matches!(val,[s] if s.starts_with("</"));
                if !internal
                    && matches!(
                        key,
                        "payload"
                            | "references"
                            | "subLayers"
                            | "inherits"
                            | "specializes"
                            | "variants"
                            | "variantSets"
                    )
                {
                    return Err(format!(
                        "Unsupported USD composition ({key}). Flatten the stage to USDA before importing."
                    ));
                }
                fields.values.insert(key, val);
                self.eat(";");
            }
        }
        Ok(fields)
    }

    fn prim(&mut self, parent: Option<usize>, prims: &mut Vec<Prim<'a>>, depth: usize) -> Read<()> {
        if depth > 96 {
            return Err("USDA hierarchy too deep".into());
        }
        self.expect("def")?;
        let first = self.take()?;
        let (kind, name) = if first.starts_with(['"', '\'']) {
            ("", first)
        } else {
            (first, self.take()?)
        };
        if !name.starts_with(['"', '\'']) {
            return Err("Expected a quoted prim name".into());
        }
        let name = &name[1..name.len() - 1];
        if name.is_empty()
            || name.starts_with(|c: char| c.is_numeric())
            || !name.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            return Err(format!("Invalid USD prim name '{name}'"));
        }
        let base = parent.map_or("", |i| prims[i].path.as_str());
        let path = format!("{base}/{name}");
        let meta = self.metadata()?;
        self.expect("{")?;
        let index = prims.len();
        prims.push(Prim {
            kind,
            path,
            parent,
            meta,
            fields: Fields::default(),
        });
        while !self.eat("}") {
            if self.0.first() == Some(&"def") {
                self.prim(Some(index), prims, depth + 1)?;
            } else {
                let mut ty = self.take()?;
                while matches!(
                    ty,
                    "custom" | "uniform" | "varying" | "config" | "prepend" | "append"
                ) {
                    ty = self.take()?;
                }
                if matches!(ty, "over" | "class" | "variantSet") {
                    return Err(format!(
                        "Unsupported {ty}. Flatten the stage to USDA before importing."
                    ));
                }
                if self.eat("[") {
                    self.expect("]")?;
                }
                let name = self.take()?;
                if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                    return Err(format!("Malformed property on {}", prims[index].path));
                }
                let fields = &mut prims[index].fields;
                if self.eat("=") {
                    let value = self.value(0)?;
                    if fields.values.insert(name, value).is_some() {
                        return Err(format!("Duplicate property {name}"));
                    }
                }
                if let Some(mode) = self.metadata()?.text("interpolation")? {
                    fields.interpolation.insert(name, mode);
                }
            }
            self.eat(";");
        }
        Ok(())
    }
}

pub(super) fn parse<'a>(tokens: Value<'a>) -> Read<(Fields<'a>, Vec<Prim<'a>>)> {
    let mut cursor = Cursor(tokens);
    let meta = cursor.metadata()?;
    let mut prims = Vec::new();
    while !cursor.0.is_empty() {
        cursor.prim(None, &mut prims, 0)?;
        cursor.eat(";");
    }
    Ok((meta, prims))
}

pub(super) fn list<'a, T>(raw: Value<'a>, parse: impl Fn(Value<'a>) -> Read<T>) -> Read<Vec<T>> {
    let mut cursor = Cursor(raw);
    cursor.expect("[")?;
    let mut result = Vec::new();
    while !cursor.eat("]") {
        result.push(parse(cursor.value(0)?)?);
        if !cursor.eat(",") {
            cursor.expect("]")?;
            break;
        }
    }
    Ok(result)
}

pub(super) fn number(raw: Value<'_>) -> Read<f32> {
    super::super::float(Some(atom(raw)?))
}

pub(super) fn tuple<const N: usize>(raw: Value<'_>) -> Read<[f32; N]> {
    let mut result = [0.; N];
    let mut cursor = Cursor(raw);
    cursor.expect("(")?;
    for (i, out) in result.iter_mut().enumerate() {
        if i > 0 {
            cursor.expect(",")?;
        }
        *out = number(cursor.value(0)?)?;
    }
    cursor.eat(",");
    cursor.expect(")")?;
    Ok(result)
}

pub(super) fn matrix(raw: Value<'_>) -> Read<[[f32; 4]; 4]> {
    let mut result = [[0.; 4]; 4];
    let mut cursor = Cursor(raw);
    cursor.expect("(")?;
    for (i, row) in result.iter_mut().enumerate() {
        if i > 0 {
            cursor.expect(",")?;
        }
        *row = tuple(cursor.value(0)?)?;
    }
    cursor.eat(",");
    cursor.expect(")")?;
    Ok(result)
}
