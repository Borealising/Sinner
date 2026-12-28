//! Port of `tools/interpreter_ops.py`: builds `interpreted_ops.rs`, the instruction table of the fallback
//! interpreter, from the rules of the translator (`crates/ps2-emit/src/lib.rs`), so that interpreted and
//! translated code have the same effects. No game data is involved.

use crate::Error;

const FIRST: &str = "        match i.mnemonic {\n            // ------------------------------------------------------ arithmetique";
const LAST: &str = "            // ------------------------------------------------------------- fallback";

fn changed() -> Error {
    Error::new("crates/ps2-emit/src/lib.rs does not have the expected layout")
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Index after the bracket that closes `text[i]`, ignoring strings.
fn end(text: &str, mut i: usize) -> Result<usize, Error> {
    let bytes = text.as_bytes();
    let (mut depth, mut quoted) = (0i32, false);
    while i < bytes.len() {
        let c = bytes[i];
        if quoted {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                quoted = false;
            }
        } else if c == b'"' {
            quoted = true;
        } else if c == b'(' || c == b'{' {
            depth += 1;
        } else if c == b')' || c == b'}' {
            depth -= 1;
            if depth == 0 {
                return Ok(i + 1);
            }
        }
        i += 1;
    }
    Err(changed())
}

/// Removes the comment lines, with the blank lines just before them.
fn strip_comments(text: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if line.trim_start().starts_with("//") {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            lines.push("");
        } else {
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// The match arms: (patterns, position of the body). An arm starts a line with 12 spaces and a string.
fn arm_starts(t: &str) -> Vec<(&str, usize)> {
    let mut out = Vec::new();
    let mut after = 0;
    let mut line_start = 0;
    for line in t.split('\n') {
        let here = line_start;
        line_start += line.len() + 1;
        if here < after || !line.starts_with("            \"") {
            continue;
        }
        let quote = here + 12;
        for (at, arrow) in t[quote + 1..].match_indices("=>") {
            let at = quote + 1 + at;
            let names = t[quote..at].trim_end();
            if names.contains('\n') {
                break;
            }
            let body = t[at + arrow.len()..].trim_start();
            if body.starts_with("l!") || body.starts_with('{') {
                after = t.len() - body.len();
                out.push((names, after));
                break;
            }
        }
    }
    out
}

/// Content of the leading string literal (escapes kept) and what follows the optional comma.
fn literal(x: &str) -> Result<(&str, &str), Error> {
    let x = x.trim_start().strip_prefix('"').ok_or_else(changed)?;
    let mut chars = x.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == '"' {
            let rest = x[i + 1..].trim_start();
            return Ok((&x[..i], rest.strip_prefix(',').unwrap_or(rest)));
        }
    }
    Err(changed())
}

/// A format placeholder `(0x)?{(:spec)?}(i64|u64)?` at the start of `s`: (length, cast).
fn placeholder(s: &str) -> Option<(usize, Option<&str>)> {
    let prefix = if s.starts_with("0x{") { 2 } else { 0 };
    let inside = s[prefix..].strip_prefix('{')?;
    let spec = match inside.strip_prefix(':') {
        Some(rest) => {
            let n = rest.bytes().take_while(|b| b.is_ascii_digit() || b.is_ascii_lowercase()).count();
            if n == 0 {
                return None;
            }
            n + 1
        }
        None => 0,
    };
    let rest = inside[spec..].strip_prefix('}')?;
    let cast = ["i64", "u64"].into_iter().find(|&c| rest.starts_with(c));
    Some((prefix + spec + 2 + cast.map_or(0, str::len), cast))
}

fn fill(f: &str, args: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while let Some(c) = f[i..].chars().next() {
        if let Some((n, cast)) = placeholder(&f[i..]) {
            out += &match cast {
                Some(cast) => format!("(({args}) as {cast})"),
                None => format!("(({args}))"),
            };
            i += n;
        } else {
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// The text emitted by every `l!(...)` of an arm.
fn body(arm: &str) -> Result<String, Error> {
    let mut out = Vec::new();
    for (at, call) in arm.match_indices("l!(") {
        let open = at + call.len() - 1;
        let x = &arm[open + 1..end(arm, open)? - 1];
        let (f, rest) = literal(x)?;
        let trimmed = rest.trim();
        let mut args = trimmed.trim_end_matches(',').trim().to_string();
        let mut f = f
            .replace("{ea}", "(c.u32(rs).wrapping_add(i.imm as u32))")
            .replace("0x{imm:08x}", "(i.imm as u32)")
            .replace("{w:08x}", "");
        if f.contains("0x{:04x}") {
            args = format!("({args}) as u64");
        }
        if !args.is_empty() {
            f = fill(&f, &args);
        }
        for r in ["rs", "rt", "rd", "sa"] {
            f = f.replace(&format!("{{{r}}}"), r);
        }
        let f = f.replace("{{", "{").replace("}}", "}");
        if !f.starts_with("//") {
            out.push(f);
        }
    }
    Ok(out.join(" "))
}

/// Whether `word` stands alone in `text`; with `no_dot`, a field access does not count.
fn has_word(text: &str, word: &str, no_dot: bool) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        !before.is_some_and(|c| word_char(c) || (no_dot && c == '.'))
            && !text[at + word.len()..].chars().next().is_some_and(word_char)
    })
}

pub fn build(emitter: &str) -> Result<String, Error> {
    let a = emitter.find(FIRST).ok_or_else(changed)?;
    let b = a + emitter[a..].find(LAST).ok_or_else(changed)?;
    let t = strip_comments(&emitter[a..b]);
    let mut out: Vec<String> = [
        "// GENERATED by tools/generate.py from ps2-emit: do not edit by hand.",
        "use ps2_rt::Ctx;",
        "use r5900::{Class, Insn};",
        "pub type Op = fn(&mut Ctx, &Insn);",
        "",
        "#[allow(unused_variables, unused_parens, clippy::all)]",
        "pub fn operation(i: &Insn) -> Op {",
        "    match i.mnemonic {",
    ]
    .map(String::from)
    .to_vec();
    for (names, at) in arm_starts(&t) {
        let open = if t[at..].starts_with('l') { '(' } else { '{' };
        let j = at + t[at..].find(open).ok_or_else(changed)?;
        let c = body(&t[at..end(&t, j)?])?;
        let mut v = String::new();
        for r in ["rs", "rt", "rd"] {
            if has_word(&c, r, false) {
                v += &format!("let {r} = i.{r} as usize; ");
            }
        }
        if has_word(&c.replace("c.sa", ""), "sa", false) {
            v += "let sa = i.sa as usize; ";
        }
        if has_word(&c, "imm", true) {
            v += "let imm = i.imm as u32; ";
        }
        out.push(format!("        {} => |c, i| {{ {v}{c} }},", names.replace('\n', " ")));
    }
    out.extend(
        [
            "        m if m.starts_with(\"c.\") && i.class == Class::Fpu => |c, i| { c.fcmp_s(i.funct, i.rd as usize, i.rt as usize); },",
            "        _ => match i.class {",
            "            Class::Mmi => |c, i| c.mmi(i.word),",
            "            Class::VuMacro => |c, i| c.vu_macro(i.word),",
            "            _ => |c, i| c.unimplemented(i.word),",
            "        },",
            "    }",
            "}",
        ]
        .map(String::from),
    );
    Ok(out.join("\n") + "\n")
}
