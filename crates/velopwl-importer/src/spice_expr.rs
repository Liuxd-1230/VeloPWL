//! SPICE `.param` / `{expression}` evaluation used by the importer.

use crate::si::parse_spice_number;
use std::collections::BTreeMap;

/// Evaluate a SPICE numeric token or `{expression}` against collected parameters.
///
/// Accepts plain SI numbers (`47u`, `1e-6`), `$Name` / `{Name}` references, and
/// arithmetic expressions such as `{2*Vin}`, `{L/2}`, `{Vin+1}`.
pub fn eval_spice_value(tok: &str, params: &BTreeMap<String, f64>) -> Result<f64, String> {
    let raw = tok.trim();
    if raw.is_empty() {
        return Err("empty numeric value".into());
    }
    if has_unmatched_braces(raw) {
        return Err(format!("unmatched braces in '{raw}'"));
    }
    if let Some(v) = parse_spice_number(raw) {
        return finite(v, raw);
    }
    if let Some(name) = raw.strip_prefix('$') {
        return lookup_param(name, params);
    }
    let inner = unwrap_braces(raw);
    if inner != raw {
        return eval_expr(inner, params);
    }
    if is_ident(raw) {
        return lookup_param(raw, params);
    }
    eval_expr(raw, params)
}

pub fn has_unmatched_braces(s: &str) -> bool {
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    depth != 0
}

/// Split a SPICE fragment on whitespace, keeping `{...}`, `(...)`, and quoted spans intact.
pub fn tokenize_spice(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut brace = 0i32;
    let mut paren = 0i32;
    let mut quote: Option<char> = None;
    for c in s.chars() {
        if let Some(q) = quote {
            cur.push(c);
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                quote = Some(c);
                cur.push(c);
            }
            '{' => {
                brace += 1;
                cur.push(c);
            }
            '}' => {
                brace -= 1;
                cur.push(c);
            }
            '(' => {
                paren += 1;
                cur.push(c);
            }
            ')' => {
                paren -= 1;
                cur.push(c);
            }
            c if c.is_whitespace() && brace <= 0 && paren <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn unwrap_braces(s: &str) -> &str {
    let t = s.trim();
    if t.starts_with('{') && t.ends_with('}') && t.len() >= 2 {
        t[1..t.len() - 1].trim()
    } else {
        t
    }
}

fn finite(v: f64, raw: &str) -> Result<f64, String> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(format!("non-finite value '{raw}'"))
    }
}

fn lookup_param(name: &str, params: &BTreeMap<String, f64>) -> Result<f64, String> {
    let key = name.trim().trim_start_matches('$');
    if key.is_empty() {
        return Err("empty parameter name".into());
    }
    if let Some(v) = params.get(key) {
        return finite(*v, key);
    }
    params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| finite(*v, key))
        .unwrap_or_else(|| Err(format!("undefined parameter '{key}'")))
}

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        }
        _ => false,
    }
}

fn eval_expr(src: &str, params: &BTreeMap<String, f64>) -> Result<f64, String> {
    let mut p = Parser {
        src: src.as_bytes(),
        i: 0,
        params,
        text: src,
    };
    let v = p.parse_expr()?;
    p.skip_ws();
    if p.i != p.src.len() {
        return Err(format!("unexpected trailing text in expression '{src}'"));
    }
    finite(v, src)
}

struct Parser<'a> {
    src: &'a [u8],
    i: usize,
    params: &'a BTreeMap<String, f64>,
    text: &'a str,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.i < self.src.len() && self.src[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.src.get(self.i).copied()
    }

    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn parse_expr(&mut self) -> Result<f64, String> {
        let mut v = self.parse_term()?;
        loop {
            if self.eat(b'+') {
                v += self.parse_term()?;
            } else if self.eat(b'-') {
                v -= self.parse_term()?;
            } else {
                break;
            }
        }
        Ok(v)
    }

    fn parse_term(&mut self) -> Result<f64, String> {
        let mut v = self.parse_power()?;
        loop {
            if self.eat(b'*') {
                v *= self.parse_power()?;
            } else if self.eat(b'/') {
                let d = self.parse_power()?;
                if d == 0.0 {
                    return Err(format!("division by zero in '{}'", self.text));
                }
                v /= d;
            } else {
                break;
            }
        }
        Ok(v)
    }

    fn parse_power(&mut self) -> Result<f64, String> {
        let base = self.parse_unary()?;
        if self.eat(b'^') {
            let exp = self.parse_unary()?;
            return Ok(base.powf(exp));
        }
        if self.peek() == Some(b'*') && self.src.get(self.i + 1) == Some(&b'*') {
            self.i += 2;
            let exp = self.parse_unary()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        if self.eat(b'+') {
            return self.parse_unary();
        }
        if self.eat(b'-') {
            return Ok(-self.parse_unary()?);
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        self.skip_ws();
        if self.eat(b'(') {
            let v = self.parse_expr()?;
            if !self.eat(b')') {
                return Err(format!("missing ')' in expression '{}'", self.text));
            }
            return Ok(v);
        }
        if self.eat(b'{') {
            let v = self.parse_expr()?;
            if !self.eat(b'}') {
                return Err(format!("missing '}}' in expression '{}'", self.text));
            }
            return Ok(v);
        }
        if self.i >= self.src.len() {
            return Err(format!("unexpected end of expression '{}'", self.text));
        }
        let start = self.i;
        let c = self.src[self.i];
        if c.is_ascii_digit() || c == b'.' {
            return self.parse_number();
        }
        if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
            if c == b'$' {
                self.i += 1;
            }
            let name_start = self.i;
            while self.i < self.src.len()
                && (self.src[self.i].is_ascii_alphanumeric() || self.src[self.i] == b'_')
            {
                self.i += 1;
            }
            if self.i == name_start {
                return Err(format!("invalid identifier in '{}'", self.text));
            }
            let name = std::str::from_utf8(&self.src[name_start..self.i]).unwrap_or("");
            return lookup_param(name, self.params);
        }
        Err(format!(
            "unexpected character '{}' in expression '{}'",
            self.src[start] as char, self.text
        ))
    }

    fn parse_number(&mut self) -> Result<f64, String> {
        let start = self.i;
        while self.i < self.src.len() {
            let c = self.src[self.i];
            if c.is_ascii_alphanumeric() || c == b'.' || c == b'+' || c == b'-' {
                // Keep scanning SI suffix / scientific notation, but stop before a binary operator
                // that is not part of an exponent.
                if (c == b'+' || c == b'-') && self.i > start && !matches!(self.src[self.i - 1], b'e' | b'E')
                {
                    break;
                }
                self.i += 1;
            } else {
                break;
            }
        }
        let tok = std::str::from_utf8(&self.src[start..self.i]).unwrap_or("");
        parse_spice_number(tok).ok_or_else(|| format!("invalid number '{tok}' in '{}'", self.text))
    }
}

/// Split a `.param` tail into `(name, raw_value)` pairs, keeping `{...}` groups intact.
pub fn split_param_assignments(rest: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let name_start = i;
        while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            if !name.is_empty() {
                out.push((name, String::new()));
            }
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        let mut brace = 0i32;
        while i < chars.len() {
            let c = chars[i];
            if c == '{' {
                brace += 1;
                val.push(c);
                i += 1;
                continue;
            }
            if c == '}' {
                brace -= 1;
                val.push(c);
                i += 1;
                continue;
            }
            if brace == 0 && c.is_whitespace() {
                break;
            }
            val.push(c);
            i += 1;
        }
        if !name.is_empty() {
            out.push((name, val));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> BTreeMap<String, f64> {
        let mut p = BTreeMap::new();
        p.insert("Vin".into(), 12.0);
        p.insert("L".into(), 47e-6);
        p.insert("Rload".into(), 5.0);
        p
    }

    #[test]
    fn resolves_braced_params_and_arithmetic() {
        let p = params();
        assert!((eval_spice_value("{Vin}", &p).unwrap() - 12.0).abs() < 1e-12);
        assert!((eval_spice_value("$Vin", &p).unwrap() - 12.0).abs() < 1e-12);
        assert!((eval_spice_value("{2*Vin}", &p).unwrap() - 24.0).abs() < 1e-12);
        assert!((eval_spice_value("{L/2}", &p).unwrap() - 23.5e-6).abs() < 1e-18);
        assert!((eval_spice_value("{Vin+Rload}", &p).unwrap() - 17.0).abs() < 1e-12);
        assert!((eval_spice_value("47u", &p).unwrap() - 47e-6).abs() < 1e-18);
    }

    #[test]
    fn undefined_and_nonfinite_are_errors() {
        let p = params();
        assert!(eval_spice_value("{MissingParam}", &p).is_err());
        assert!(eval_spice_value("NaN", &p).is_err());
        assert!(eval_spice_value("{1/0}", &p).is_err());
        assert!(eval_spice_value("{2", &p).is_err());
        let mut p2 = p.clone();
        p2.insert("R0".into(), 10.0);
        assert!((eval_spice_value("{2 * R0}", &p2).unwrap() - 20.0).abs() < 1e-12);
    }

    #[test]
    fn tokenizer_keeps_spaced_braced_expressions() {
        let toks = tokenize_spice("a 0 {2 * R0} ic=1");
        assert_eq!(toks, vec!["a", "0", "{2 * R0}", "ic=1"]);
    }

    #[test]
    fn splits_param_assignments_with_braces() {
        let got = split_param_assignments("Vin=12 L={47u} X={2 * Vin}");
        assert_eq!(got[0], ("Vin".into(), "12".into()));
        assert_eq!(got[1], ("L".into(), "{47u}".into()));
        assert_eq!(got[2], ("X".into(), "{2 * Vin}".into()));
    }
}
