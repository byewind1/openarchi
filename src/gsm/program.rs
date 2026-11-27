//! Script structure only; no Project, rendering, file access, or host calls.
use std::collections::BTreeMap;
#[derive(Clone, Debug)]
pub(super) struct Line {
    pub number: usize,
    pub text: String,
}
pub(super) struct Program {
    pub lines: Vec<Line>,
    pub pairs: BTreeMap<usize, usize>,
    pub otherwise: BTreeMap<usize, usize>,
    pub labels: BTreeMap<String, usize>,
}
/// Match a keyword outside quoted strings, with word boundaries.
pub(super) fn keyword(s: &str, word: &str) -> Option<usize> {
    let b = s.as_bytes();
    let w = word.as_bytes();
    let mut quote = None;
    let mut level = 0i32;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if (c == b'"' || c == b'`') && !super::expr::unit_quote(s, i) {
            quote = Some(c);
            i += 1;
            continue;
        }
        if c == b'(' || c == b'[' {
            level += 1;
        }
        if c == b')' || c == b']' {
            level -= 1;
        }
        if level == 0
            && b.get(i..i + w.len())
                .is_some_and(|x| x.eq_ignore_ascii_case(w))
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric() && b[i - 1] != b'_')
            && b.get(i + w.len())
                .is_none_or(|c| !c.is_ascii_alphanumeric() && *c != b'_')
        {
            return Some(i);
        }
        i += 1;
    }
    None
}
pub(super) fn parts(s: &str) -> (&str, &str) {
    s.split_once(char::is_whitespace)
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((s, ""))
}
fn uncomment(s: &str) -> &str {
    let mut q = None;
    for (i, c) in s.char_indices() {
        if let Some(x) = q {
            if x == c {
                q = None;
            }
        } else if (c == '"' || c == '`') && !super::expr::unit_quote(s, i) {
            q = Some(c);
        } else if c == '!' {
            return &s[..i];
        }
    }
    s
}
impl Program {
    pub fn parse(source: &str) -> Result<Self, String> {
        let mut lines = Vec::new();
        let mut pending = String::new();
        let mut first = 0;
        let mut labels = BTreeMap::new();
        for (n, raw) in source.lines().enumerate() {
            let s = uncomment(raw).trim();
            if s.is_empty() {
                continue;
            }
            if pending.is_empty() {
                first = n + 1;
            }
            pending.push_str(s.trim_end_matches('\\'));
            pending.push(' ');
            if s.ends_with('\\') || s.ends_with(',') {
                continue;
            }
            let pieces = super::expr::split(pending.trim(), ':')?;
            for (i, piece) in pieces.iter().enumerate() {
                if piece.is_empty() {
                    continue;
                }
                if i == 0
                    && pieces.len() > 1
                    && (piece.parse::<f64>().is_ok() || piece.starts_with('"'))
                {
                    let key = piece.trim_matches('"').to_owned();
                    if labels.insert(key, lines.len()).is_some() {
                        return Err("GDL_DUPLICATE_LABEL".into());
                    }
                    continue;
                }
                let (op, args) = parts(piece);
                if op.eq_ignore_ascii_case("else") && !args.is_empty() {
                    lines.push(Line {
                        number: first,
                        text: "ELSE".into(),
                    });
                    lines.push(Line {
                        number: first,
                        text: args.into(),
                    });
                } else {
                    lines.push(Line {
                        number: first,
                        text: piece.to_string(),
                    });
                }
                if lines.len() > 100000 {
                    return Err("GDL_PROGRAM_LIMIT".into());
                }
            }
            pending.clear();
        }
        if !pending.trim().is_empty() {
            return Err("GDL_UNFINISHED_CONTINUATION".into());
        }
        let mut pairs = BTreeMap::new();
        let mut otherwise = BTreeMap::new();
        let mut blocks: Vec<(usize, String, Option<usize>)> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let (op, args) = parts(&line.text);
            let op = op.to_ascii_uppercase();
            let kind = match op.as_str() {
                "IF" if keyword(args, "then").is_some_and(|n| args[n + 4..].trim().is_empty()) => {
                    Some("IF")
                }
                "FOR" => Some("FOR"),
                "WHILE" if args.to_ascii_lowercase().ends_with(" do") => Some("WHILE"),
                "DO" if args.is_empty() => Some("DO"),
                "REPEAT" => Some("REPEAT"),
                "GROUP" => Some("GROUP"),
                _ => None,
            };
            if let Some(kind) = kind {
                blocks.push((i, kind.into(), None));
                if blocks.len() > 256 {
                    return Err("GDL_BLOCK_DEPTH_LIMIT".into());
                }
                continue;
            }
            if op == "ELSE" {
                let Some((_, kind, alt)) = blocks.last_mut() else {
                    return Err("GDL_UNMATCHED_ELSE".into());
                };
                if kind != "IF" || alt.is_some() {
                    return Err("GDL_UNMATCHED_ELSE".into());
                }
                *alt = Some(i);
                continue;
            }
            let close = match op.as_str() {
                "ENDIF" => Some("IF"),
                "NEXT" => Some("FOR"),
                "ENDWHILE" => Some("WHILE"),
                "UNTIL" => Some("REPEAT"),
                "WHILE" => Some("DO"),
                "ENDGROUP" => Some("GROUP"),
                _ => None,
            };
            if let Some(kind) = close {
                let Some((start, open, alt)) = blocks.pop() else {
                    return Err("GDL_UNMATCHED_BLOCK".into());
                };
                if open != kind {
                    return Err("GDL_UNMATCHED_BLOCK".into());
                }
                pairs.insert(start, i);
                pairs.insert(i, start);
                if let Some(alt) = alt {
                    otherwise.insert(start, alt);
                    pairs.insert(alt, i);
                }
            }
        }
        if !blocks.is_empty() {
            return Err("GDL_UNCLOSED_BLOCK".into());
        }
        Ok(Self {
            lines,
            pairs,
            otherwise,
            labels,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn continuation_strings_colons_and_nested_control() {
        let p = Program::parse(
            "if a then\n if b then x=1 : y=2\nelse\n line2 0,0,\n1,1\nendif\nend\n100:\nreturn",
        )
        .unwrap();
        assert_eq!(p.otherwise[&0], 3);
        assert_eq!(p.labels["100"], 7);
        assert!(Program::parse("if a then\nend").is_err());
        assert_eq!(
            Program::parse("x=\"hello!there\" : y=1 ! comment")
                .unwrap()
                .lines
                .len(),
            2
        );
    }
}
