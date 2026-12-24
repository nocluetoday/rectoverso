//! The subset of CSS that matters for reading reflowed text.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len { Em(f32), Rem(f32), Pct(f32) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align { Left, Right, Center, Justify }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display { None, Block, Inline }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decl {
    Bold(bool), Italic(bool), Size(Len), SizeStep(f32), Mono(bool), Align(Align), Indent(Len),
    MarginTop(Len), MarginBottom(Len), MarginLeft(Len), MarginRight(Len),
    Underline(bool), Strike(bool), SmallCaps(bool), Upper(bool), Display(Display),
    BreakBefore(bool), BreakAfter(bool), Super, Sub, Baseline, Pre(bool), NoMarker(bool), Float(bool),
    Width(Len), Height(Len), Rtl(bool), Hidden,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Comb { Desc, Child, Adj }

#[derive(Default, Debug)]
struct Compound { tag: Option<String>, id: Option<String>, classes: Vec<String>, first_child: bool }

struct Rule { sel: Vec<(Comb, Compound)>, spec: u32, order: u32, decls: std::sync::Arc<[Decl]> }

#[derive(Default)]
pub struct Sheet { rules: Vec<Rule>, index: HashMap<String, Vec<u32>>, pub imports: Vec<String> }

/// What selector matching needs to know about an element.
#[derive(Clone, Default, Debug)]
pub struct Elem { pub tag: String, pub id: String, pub classes: Vec<String>, pub first: bool }

fn parse_len(v: &str) -> Option<Len> {
    let v = v.trim();
    let split = v.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))).unwrap_or(v.len());
    let n: f32 = v[..split].parse().ok()?;
    if !n.is_finite() { return None; }
    Some(match &v[split..].trim().to_ascii_lowercase()[..] {
        "em" => Len::Em(n),
        "ex" | "ch" => Len::Em(n * 0.5),
        "rem" => Len::Rem(n),
        "%" => Len::Pct(n / 100.0),
        "px" => Len::Rem(n / 16.0),
        "pt" => Len::Rem(n / 12.0),
        "pc" => Len::Rem(n),
        "in" => Len::Rem(n * 6.0),
        "cm" => Len::Rem(n * 6.0 / 2.54),
        "mm" => Len::Rem(n * 6.0 / 25.4),
        "vw" | "vh" => Len::Pct(n / 100.0),
        "" if n == 0.0 => Len::Rem(0.0),
        _ => return None,
    })
}

/// HTML width/height attributes: a bare number means pixels.
pub fn attr_len(v: &str) -> Option<Len> {
    parse_len(v).or_else(|| v.trim().parse::<f32>().ok().map(|n| Len::Rem(n / 16.0)))
}

fn font_size(v: &str) -> Option<Decl> {
    Some(match v {
        "xx-small" => Decl::Size(Len::Rem(0.6)),
        "x-small" => Decl::Size(Len::Rem(0.7)),
        "small" => Decl::Size(Len::Rem(0.85)),
        "medium" => Decl::Size(Len::Rem(1.0)),
        "large" => Decl::Size(Len::Rem(1.2)),
        "x-large" => Decl::Size(Len::Rem(1.5)),
        "xx-large" => Decl::Size(Len::Rem(2.0)),
        "smaller" => Decl::SizeStep(0.85),
        "larger" => Decl::SizeStep(1.2),
        _ => Decl::Size(parse_len(v)?),
    })
}

fn is_mono(v: &str) -> bool {
    ["mono", "courier", "consolas", "menlo"].iter().any(|m| v.contains(m))
}

pub fn parse_decls(body: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    for d in body.split(';') {
        let Some((k, v)) = d.split_once(':') else { continue };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim().to_ascii_lowercase();
        let v = v.trim_end_matches("!important").trim();
        match &k[..] {
            "font-weight" => match v {
                "bold" | "bolder" => out.push(Decl::Bold(true)),
                "normal" | "lighter" => out.push(Decl::Bold(false)),
                _ => if let Ok(n) = v.parse::<f32>() { out.push(Decl::Bold(n >= 600.0)) },
            },
            "font-style" => out.push(Decl::Italic(v.starts_with("italic") || v.starts_with("oblique"))),
            "font-size" => out.extend(font_size(v)),
            "font-family" => out.push(Decl::Mono(is_mono(v))),
            "font" => {
                for w in v.split_whitespace() {
                    match w {
                        "bold" | "700" => out.push(Decl::Bold(true)),
                        "italic" | "oblique" => out.push(Decl::Italic(true)),
                        _ => if let Some(l) = parse_len(w.split('/').next().unwrap_or(w)) {
                            out.push(Decl::Size(l));
                            break;
                        },
                    }
                }
                out.push(Decl::Mono(is_mono(v)));
            }
            "font-variant" | "font-variant-caps" => out.push(Decl::SmallCaps(v.contains("small-caps"))),
            "text-transform" => out.push(Decl::Upper(v == "uppercase")),
            "text-align" => out.extend(match v {
                "left" | "start" => Some(Decl::Align(Align::Left)),
                "right" | "end" => Some(Decl::Align(Align::Right)),
                "center" | "-webkit-center" => Some(Decl::Align(Align::Center)),
                "justify" => Some(Decl::Align(Align::Justify)),
                _ => None,
            }),
            "text-indent" => out.extend(parse_len(v).map(Decl::Indent)),
            "margin-top" | "padding-top" => out.extend(parse_len(v).map(Decl::MarginTop)),
            "margin-bottom" | "padding-bottom" => out.extend(parse_len(v).map(Decl::MarginBottom)),
            "margin-left" => out.extend(parse_len(v).map(Decl::MarginLeft)),
            "margin-right" => out.extend(parse_len(v).map(Decl::MarginRight)),
            "margin" => {
                let p: Vec<_> = v.split_whitespace().map(|x| parse_len(x).unwrap_or(Len::Rem(0.0))).collect();
                let (t, r, b, l) = match p[..] {
                    [a] => (a, a, a, a),
                    [a, b] => (a, b, a, b),
                    [a, b, c] => (a, b, c, b),
                    [a, b, c, d, ..] => (a, b, c, d),
                    [] => continue,
                };
                out.extend([Decl::MarginTop(t), Decl::MarginRight(r), Decl::MarginBottom(b), Decl::MarginLeft(l)]);
            }
            "text-decoration" | "text-decoration-line" => {
                out.push(Decl::Underline(v.contains("underline")));
                out.push(Decl::Strike(v.contains("line-through")));
            }
            "display" => out.push(Decl::Display(match v {
                "none" => Display::None,
                "inline" | "inline-block" | "ruby" | "ruby-text" | "inline-flex" | "contents" => Display::Inline,
                _ if v.starts_with("table") => continue,
                _ => Display::Block,
            })),
            "visibility" if v == "hidden" => out.push(Decl::Hidden),
            "page-break-before" | "break-before" =>
                out.push(Decl::BreakBefore(matches!(v, "always" | "page" | "left" | "right" | "recto"))),
            "page-break-after" | "break-after" =>
                out.push(Decl::BreakAfter(matches!(v, "always" | "page" | "left" | "right"))),
            "vertical-align" => match v {
                "super" | "text-top" | "top" => out.push(Decl::Super),
                "sub" => out.push(Decl::Sub),
                "baseline" => out.push(Decl::Baseline),
                _ => {}
            },
            "white-space" => out.push(Decl::Pre(v.starts_with("pre") && v != "pre-line")),
            "list-style" | "list-style-type" => out.push(Decl::NoMarker(v.contains("none"))),
            "float" => out.push(Decl::Float(v == "left" || v == "right")),
            "width" => out.extend(parse_len(v).map(Decl::Width)),
            "height" => out.extend(parse_len(v).map(Decl::Height)),
            "direction" => out.push(Decl::Rtl(v == "rtl")),
            _ => {}
        }
    }
    out
}

fn parse_selector(s: &str) -> Option<(Vec<(Comb, Compound)>, u32)> {
    let mut parts: Vec<(Comb, Compound)> = Vec::new();
    let mut comb = Comb::Desc;
    let mut spec = 0;
    let spaced = s.replace('>', " > ").replace('+', " + ");
    for tok in spaced.split_whitespace() {
        match tok { ">" => { comb = Comb::Child; continue } "+" => { comb = Comb::Adj; continue } _ => {} }
        let mut c = Compound::default();
        let mut rest = tok;
        while !rest.is_empty() {
            let kind = rest.chars().next()?;
            let body = if matches!(kind, '.' | '#' | ':') { &rest[1..] } else { rest };
            let end = body.find(['.', '#', ':', '[']).unwrap_or(body.len());
            let name = &body[..end];
            match kind {
                '.' => { c.classes.push(name.to_string()); spec += 10 }
                '#' => { c.id = Some(name.to_string()); spec += 100 }
                ':' if name == "first-child" => { c.first_child = true; spec += 10 }
                ':' if name == "link" => {}
                ':' | '[' | '~' => return None,
                _ => if name != "*" {
                    // Drop namespace prefixes such as `svg|a`.
                    let name = name.rsplit('|').next().unwrap_or(name);
                    c.tag = Some(name.to_ascii_lowercase());
                    spec += 1
                },
            }
            rest = &body[end..];
        }
        parts.push((comb, c));
        comb = Comb::Desc;
    }
    (!parts.is_empty()).then_some((parts, spec))
}

impl Compound {
    fn matches(&self, e: &Elem) -> bool {
        self.tag.as_ref().is_none_or(|t| *t == e.tag)
            && self.id.as_ref().is_none_or(|i| *i == e.id)
            && (!self.first_child || e.first)
            && self.classes.iter().all(|c| e.classes.iter().any(|x| x == c))
    }
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..].find("*/").map_or("", |j| &rest[i + 2 + j + 2..]);
    }
    out.push_str(rest);
    out.replace("<!--", "").replace("-->", "")
}

/// Index just past the `}` that closes the `{` before `s`.
fn block_end(s: &str) -> usize {
    let mut depth = 1;
    for (i, b) in s.bytes().enumerate() {
        match b { b'{' => depth += 1, b'}' => { depth -= 1; if depth == 0 { return i } } _ => {} }
    }
    s.len()
}

impl Sheet {
    pub fn parse(src: &str) -> Sheet {
        let mut sh = Sheet::default();
        sh.add(&strip_comments(src));
        sh
    }

    fn add(&mut self, mut s: &str) {
        loop {
            s = s.trim_start();
            if s.is_empty() { return }
            if s.starts_with('@') {
                let semi = s.find(';').unwrap_or(s.len());
                let brace = s.find('{').unwrap_or(s.len());
                if semi < brace || brace == s.len() {
                    if let Some(r) = s[..semi].strip_prefix("@import") {
                        let r = r.trim().trim_start_matches("url(");
                        let name: String = r.trim_start_matches(['"', '\''])
                            .chars().take_while(|c| !matches!(c, '"' | '\'' | ')')).collect();
                        self.imports.push(name);
                    }
                    s = s.get(semi + 1..).unwrap_or("");
                } else {
                    let head = s[..brace].to_ascii_lowercase();
                    let body = &s[brace + 1..];
                    let end = block_end(body);
                    if head.starts_with("@media") && !head.contains("print") && !head.contains("amzn-mobi")
                        && !head.contains("prefers-color-scheme") && !head.contains("width") {
                        self.add(&body[..end]);
                    }
                    s = body.get(end + 1..).unwrap_or("");
                }
                continue;
            }
            let Some(b) = s.find('{') else { return };
            let body = &s[b + 1..];
            let e = body.find('}').unwrap_or(body.len());
            let decls = parse_decls(&body[..e]);
            if !decls.is_empty() {
                let decls: std::sync::Arc<[Decl]> = decls.into();
                for sel in s[..b].split(',') {
                    let Some((parts, spec)) = parse_selector(sel) else { continue };
                    let last = &parts.last().unwrap().1;
                    let key = if let Some(i) = &last.id { format!("#{i}") }
                        else if let Some(c) = last.classes.first() { format!(".{c}") }
                        else { last.tag.clone().unwrap_or("*".into()) };
                    let n = self.rules.len() as u32;
                    self.rules.push(Rule { sel: parts, spec, order: n, decls: decls.clone() });
                    self.index.entry(key).or_default().push(n);
                }
            }
            s = body.get(e + 1..).unwrap_or("");
        }
    }

    /// Appends matching (specificity, source order, declarations) for `e`.
    pub fn matching<'a>(&'a self, e: &Elem, ancestors: &[&Elem], prev: Option<&Elem>, sheet_no: u32,
                        out: &mut Vec<(u32, u32, &'a [Decl])>) {
        let mut try_key = |k: &str| for &r in self.index.get(k).into_iter().flatten() {
            let r = &self.rules[r as usize];
            if rule_matches(&r.sel, e, ancestors, prev) { out.push((r.spec, (sheet_no << 20) + r.order, &r.decls)) }
        };
        try_key("*");
        try_key(&e.tag);
        let mut key = String::new();
        for c in &e.classes { key.clear(); key.push('.'); key.push_str(c); try_key(&key) }
        if !e.id.is_empty() { key.clear(); key.push('#'); key.push_str(&e.id); try_key(&key) }
    }
}

fn rule_matches(sel: &[(Comb, Compound)], e: &Elem, anc: &[&Elem], prev: Option<&Elem>) -> bool {
    let Some(((comb, last), rest)) = sel.split_last() else { return true };
    if !last.matches(e) { return false }
    if rest.is_empty() { return true }
    match comb {
        Comb::Adj => prev.is_some_and(|p| rule_matches(rest, p, anc, None)),
        Comb::Child => anc.split_last().is_some_and(|(p, up)| rule_matches(rest, p, up, None)),
        Comb::Desc => (0..anc.len()).rev().any(|i| rule_matches(rest, anc[i], &anc[..i], None)),
    }
}
