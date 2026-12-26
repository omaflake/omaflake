// SPDX-License-Identifier: AGPL-3.0-or-later
//! An https URL taken apart and percent-encoding, as far as recipe sources need them (Swift: `URL`).

/// An absolute URL taken apart: `<scheme>://<authority><path><suffix>` (suffix = `?query#fragment`)
pub struct UrlParts<'a> {
    pub scheme: &'a str,
    pub authority: &'a str,
    pub host: &'a str,
    pub path: &'a str,
    pub suffix: &'a str,
}

impl<'a> UrlParts<'a> {
    pub fn parse(s: &'a str) -> Option<UrlParts<'a>> {
        let (scheme, rest) = s.split_once("://")?;
        let mut sc = scheme.chars();
        if !sc.next().is_some_and(|c| c.is_ascii_alphabetic())
            || !sc.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            return None;
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, after) = rest.split_at(end);
        let pend = after.find(['?', '#']).unwrap_or(after.len());
        let (path, suffix) = after.split_at(pend);
        let hostport = authority.rsplit_once('@').map(|x| x.1).unwrap_or(authority);
        let host = if hostport.starts_with('[') {
            hostport.split_inclusive(']').next().unwrap_or(hostport)
        } else {
            hostport.split(':').next().unwrap_or("")
        };
        Some(UrlParts { scheme, authority, host, path, suffix })
    }
}

/// Swift `deletingLastPathComponent().path`: "/a/b/catalog.json" → "/a/b", "/catalog.json" → "/"
pub fn parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    let parent = match trimmed.rfind('/') {
        Some(i) => &trimmed[..i],
        None => "",
    };
    if parent.is_empty() { "/".into() } else { parent.to_string() }
}

/// "%20" → " " (invalid sequences stay as they are)
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let digit = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (digit(b[i + 1]), digit(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Swift `addingPercentEncoding(withAllowedCharacters: .urlPathAllowed)` for one path segment
pub fn percent_encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || "!$&'()*+,-.:;=@_~".contains(c) {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
