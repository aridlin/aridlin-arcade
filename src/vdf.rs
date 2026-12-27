//! Steam's text KeyValues and the subset of appinfo needed for the offline catalog.
use std::{collections::HashMap, fs, path::Path};

#[derive(Default, Debug)]
pub struct Node {
    pub fields: Vec<(String, Node)>,
    pub value: String,
}
impl Node {
    pub fn get(&self, key: &str) -> Option<&Self> {
        self.fields
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, n)| n)
    }
    pub fn val(&self, k: &str) -> &str {
        self.get(k).map_or("", |x| x.value.as_str())
    }
    pub fn num(&self, k: &str) -> u64 {
        self.val(k).parse().unwrap_or_default()
    }
    pub fn at(&self, path: &[&str]) -> Option<&Self> {
        path.iter().try_fold(self, |n, k| n.get(k))
    }
}

struct Tokens<'a>(&'a str);
impl Tokens<'_> {
    fn token(&mut self) -> Option<String> {
        loop {
            self.0 = self.0.trim_start();
            if !self.0.starts_with("//") {
                break;
            }
            self.0 = self.0.split_once('\n')?.1;
        }
        let mut chars = self.0.chars();
        let c = chars.next()?;
        if c == '"' {
            let mut s = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '"' => {
                        self.0 = chars.as_str();
                        return Some(s);
                    }
                    '\\' => match chars.next()? {
                        e @ ('"' | '\\') => s.push(e),
                        e => {
                            s.push('\\');
                            s.push(e)
                        }
                    },
                    _ => s.push(c),
                }
            }
            return None;
        }
        let n = if matches!(c, '{' | '}') {
            1
        } else {
            self.0
                .find(|c: char| c.is_whitespace() || matches!(c, '{' | '}'))
                .unwrap_or(self.0.len())
        };
        let (s, r) = self.0.split_at(n);
        self.0 = r;
        Some(s.to_owned())
    }
    fn parse(&mut self, depth: u32) -> Option<Node> {
        if depth > 64 {
            return None;
        }
        let mut node = Node::default();
        loop {
            if depth == 0 && self.0.trim().is_empty() {
                return Some(node);
            }
            let key = self.token()?;
            if key == "}" {
                return (depth > 0).then_some(node);
            }
            let value = self.token()?;
            let sub = if value == "{" {
                self.parse(depth + 1)?
            } else {
                Node {
                    value,
                    ..Default::default()
                }
            };
            node.fields.push((key, sub));
        }
    }
}
pub fn read(path: &Path) -> Node {
    fs::read(path)
        .ok()
        .and_then(|b| Tokens(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}')).parse(0))
        .unwrap_or_default()
}

#[derive(Default, Debug)]
pub struct Info {
    pub name: String,
    pub kind: String,
    pub os: String,
    pub developer: String,
}
fn word(bytes: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(p..p + 4)?.try_into().ok()?) as usize)
}
fn take_string<'a>(d: &mut &'a [u8]) -> Option<&'a str> {
    let n = d.iter().position(|&b| b == 0)?;
    let v = std::str::from_utf8(&d[..n]).unwrap_or("");
    *d = &d[n + 1..];
    Some(v)
}
fn app(data: &[u8], keys: &[&str]) -> Option<Info> {
    let mut d = data;
    let mut depth = 0u32;
    let mut common = false;
    let mut result = Info::default();
    while let Some((&t, rest)) = d.split_first() {
        d = rest;
        if t == 8 {
            if common && depth == 2 {
                break;
            }
            depth = depth.checked_sub(1)?;
            continue;
        }
        let key = *keys.get(word(d, 0)?)?;
        d = d.get(4..)?;
        match t {
            0 => {
                if depth == 1 {
                    common = key == "common"
                }
                depth += 1;
            }
            1 => {
                let v = take_string(&mut d)?;
                if common {
                    match (depth, key) {
                        (2, "name") => result.name = v.into(),
                        (2, "type") => result.kind = v.to_ascii_lowercase(),
                        (2, "oslist") => result.os = v.into(),
                        (4, "name") if result.developer.is_empty() => result.developer = v.into(),
                        _ => (),
                    }
                }
            }
            2..=4 | 6 => d = d.get(4..)?,
            7 | 10 => d = d.get(8..)?,
            _ => return None,
        }
    }
    (!result.name.is_empty()).then_some(result)
}
fn decode(b: &[u8], out: &mut HashMap<u32, Info>) -> Option<()> {
    match word(b, 0)? {
        0x0756442a => {
            let count = word(b, 16)?;
            let table = 44 + word(b, 20)?;
            let end = table + word(b, 28)?;
            let keys: Vec<_> = b
                .get(table..end)?
                .split(|&v| v == 0)
                .map(|s| std::str::from_utf8(s).unwrap_or(""))
                .collect();
            // Each record starts with a 20-byte checksum.
            for i in 0..count {
                let p = 44 + 80 * i;
                let id = word(b, p)? as u32;
                let start = end + 20 + word(b, p + 4)?;
                if let Some(a) = b
                    .get(start..(start - 20) + word(b, p + 8)?)
                    .and_then(|d| app(d, &keys))
                {
                    out.insert(id, a);
                }
            }
        }
        0x07564429 => {
            let pos = u64::from_le_bytes(b.get(8..16)?.try_into().ok()?) as usize;
            let keys: Vec<_> = b
                .get(pos.checked_add(4)?..)?
                .split(|&v| v == 0)
                .map(|s| std::str::from_utf8(s).unwrap_or(""))
                .collect();
            let mut i = 16;
            while i < pos {
                let id = word(b, i)? as u32;
                if id == 0 {
                    break;
                }
                let next = i + 8 + word(b, i + 4)?;
                if let Some(a) = b.get(i + 68..next).and_then(|d| app(d, &keys)) {
                    out.insert(id, a);
                }
                i = next;
            }
        }
        _ => return None,
    }
    Some(())
}
pub fn catalog(root: &Path) -> HashMap<u32, Info> {
    let mut out = HashMap::new();
    for f in fs::read_dir(root.join("appcache/appinfo"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if f.file_name().to_string_lossy().starts_with("appinfo_")
            && let Ok(b) = fs::read(f.path())
        {
            decode(&b, &mut out);
        }
    }
    if out.is_empty()
        && let Ok(data) = fs::read(root.join("appcache/appinfo.vdf"))
    {
        decode(&data, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_and_comments() {
        let n = Tokens(
            r#"// test
        "AppState" { "Path" "D:\\Games" "name" "test \"here\"" "size" "129" }"#,
        )
        .parse(0)
        .unwrap();
        let a = n.get("appstate").unwrap();
        assert_eq!(a.num("SIZE"), 129);
        assert_eq!(a.val("path"), r"D:\Games");
        assert_eq!(a.val("name"), "test \"here\"");
    }
    #[test]
    fn incomplete() {
        assert!(Tokens("key { name").parse(0).is_none());
        assert!(decode(&[42, 68, 86, 7], &mut HashMap::new()).is_none());
    }
}
