//! Original, bounded GDL expressions; angles use degrees.
use std::{
    cell::Cell,
    collections::BTreeMap,
    ops::{Deref, DerefMut},
    rc::Rc,
};
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Value {
    Number(f64),
    Text(String),
    Group(u64),
    Dictionary(BTreeMap<String, Value>),
    Array {
        dimensions: Vec<usize>,
        cells: BTreeMap<Vec<usize>, Value>,
    },
}
impl Value {
    pub fn number(&self) -> Result<f64, String> {
        if let Self::Number(n) = self {
            Ok(*n)
        } else {
            Err("GDL_EXPECTED_NUMBER".into())
        }
    }
    pub fn text(&self) -> Result<&str, String> {
        if let Self::Text(s) = self {
            Ok(s)
        } else {
            Err("GDL_EXPECTED_STRING".into())
        }
    }
}
/// Variables and a shared, evaluation-local random stream. Cloning variables
/// does not restart their stream; a representation explicitly resets it.
#[derive(Clone, Debug)]
pub(super) struct Values {
    variables: BTreeMap<String, Value>,
    random: Rc<RandomSequence>,
}
#[derive(Debug, Default)]
struct RandomSequence {
    state: Cell<u64>,
    used: Cell<bool>,
}
impl Values {
    pub fn new() -> Self {
        Self {
            variables: BTreeMap::new(),
            random: Rc::new(RandomSequence::default()),
        }
    }
    pub fn reset_random(&mut self, seed: u64) {
        self.random = Rc::new(RandomSequence {
            state: Cell::new(seed),
            used: Cell::new(false),
        });
    }
    pub fn inherit_random(&mut self, parent: &Self) {
        self.random = Rc::clone(&parent.random);
    }
    pub fn random_used(&self) -> bool {
        self.random.used.get()
    }
    fn random_number(&self, upper: f64) -> Result<f64, String> {
        if !upper.is_finite() || upper <= 0. {
            return Err("GDL_RND_ARGUMENTS".into());
        }
        // SplitMix64: original local implementation of the published integer
        // transition. This is not Graphisoft's undocumented random sequence.
        let state = self.random.state.get().wrapping_add(0x9e3779b97f4a7c15);
        self.random.state.set(state);
        self.random.used.set(true);
        let mut bits = state;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
        bits ^= bits >> 31;
        let unit = ((bits >> 11) as f64) * (1. / 9007199254740992.);
        Ok(unit * upper)
    }
}
impl Default for Values {
    fn default() -> Self {
        Self::new()
    }
}
impl Deref for Values {
    type Target = BTreeMap<String, Value>;
    fn deref(&self) -> &Self::Target {
        &self.variables
    }
}
impl DerefMut for Values {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.variables
    }
}
impl IntoIterator for Values {
    type Item = (String, Value);
    type IntoIter = std::collections::btree_map::IntoIter<String, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.variables.into_iter()
    }
}
pub(super) fn expression(s: &str, v: &Values) -> Result<f64, String> {
    value(s, v)?.number()
}
pub(super) fn arguments(s: &str) -> Result<Vec<&str>, String> {
    split(s, ',')
}
pub(super) fn unit_quote(s: &str, i: usize) -> bool {
    s.as_bytes().get(i) == Some(&b'"') && i > 0 && s.as_bytes()[i - 1].is_ascii_digit()
}
pub(super) fn split(s: &str, separator: char) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '`' if !unit_quote(s, i) => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return Err("GDL_UNBALANCED_ARGUMENTS".into());
                }
            }
            _ if c == separator && depth == 0 => {
                out.push(s[start..i].trim());
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    if quote.is_some() || depth != 0 {
        return Err("GDL_UNBALANCED_ARGUMENTS".into());
    }
    out.push(s[start..].trim());
    Ok(out)
}
#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Op(String),
    End,
}
// Imperial constants are one numeric token (including feet plus fractional
// inches), rather than arithmetic involving a quote/string token.
fn inch_literal(s: &str, start: usize) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    let mut p = start;
    fn number(s: &str, p: &mut usize) -> Option<f64> {
        let begin = *p;
        while s
            .as_bytes()
            .get(*p)
            .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
        {
            *p += 1;
        }
        s.get(begin..*p)?.parse::<f64>().ok()
    }
    let mut n = number(s, &mut p)?;
    if b.get(p) == Some(&b'/') {
        p += 1;
        let denominator = number(s, &mut p)?;
        if denominator == 0. {
            return None;
        }
        n /= denominator;
    } else if b.get(p) == Some(&b' ') {
        let saved = p;
        while b.get(p) == Some(&b' ') {
            p += 1;
        }
        if let Some(top) = number(s, &mut p) {
            if b.get(p) == Some(&b'/') {
                p += 1;
                let denominator = number(s, &mut p)?;
                if denominator == 0. {
                    return None;
                }
                n += top / denominator;
            } else {
                p = saved;
            }
        } else {
            p = saved;
        }
    }
    (b.get(p) == Some(&b'"')).then_some((n, p + 1))
}
fn tokens(s: &str) -> Result<Vec<Token>, String> {
    if s.len() > 65536 {
        return Err("GDL_EXPRESSION_SIZE_LIMIT".into());
    }
    let b = s.as_bytes();
    let mut p = 0;
    let mut out = Vec::new();
    while p < b.len() {
        if b[p].is_ascii_whitespace() {
            p += 1;
            continue;
        }
        let start = p;
        if b[p] == b'"' || b[p] == b'`' {
            let q = b[p];
            p += 1;
            let mut text = String::new();
            let mut chunk = p;
            loop {
                if p >= b.len() {
                    return Err("GDL_UNTERMINATED_STRING".into());
                }
                if b[p] == q {
                    text.push_str(&s[chunk..p]);
                    p += 1;
                    if b.get(p) == Some(&q) {
                        text.push(q as char);
                        p += 1;
                        chunk = p;
                    } else {
                        break;
                    }
                } else if b[p] == b'\\' && b.get(p + 1) == Some(&q) {
                    text.push_str(&s[chunk..p]);
                    text.push(q as char);
                    p += 2;
                    chunk = p;
                } else {
                    p += 1;
                }
            }
            out.push(Token::Text(text));
            continue;
        }
        if b[p].is_ascii_digit() || (b[p] == b'.' && b.get(p + 1).is_some_and(u8::is_ascii_digit)) {
            p += 1;
            while b.get(p).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                p += 1;
            }
            if b.get(p).is_some_and(|c| *c == b'e' || *c == b'E') {
                p += 1;
                if b.get(p).is_some_and(|c| *c == b'+' || *c == b'-') {
                    p += 1;
                }
                while b.get(p).is_some_and(u8::is_ascii_digit) {
                    p += 1;
                }
            }
            let mut n = s[start..p]
                .parse::<f64>()
                .map_err(|_| "GDL_INVALID_NUMBER")?;
            if !n.is_finite() {
                return Err("GDL_NONFINITE_RESULT".into());
            }
            if b.get(p) == Some(&b'\'') {
                n *= 0.3048;
                p += 1;
                if b.get(p) == Some(&b'-') {
                    if let Some((inches, end)) = inch_literal(s, p + 1) {
                        n += inches * 0.0254;
                        p = end;
                    }
                }
            } else if let Some((inches, end)) = inch_literal(s, start) {
                n = inches * 0.0254;
                p = end;
            }
            out.push(Token::Number(n));
            continue;
        }
        if b[p].is_ascii_alphabetic() || b[p] == b'_' {
            p += 1;
            while b
                .get(p)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
            {
                p += 1;
            }
            let n = s[start..p].to_ascii_lowercase();
            out.push(
                if ["and", "or", "xor", "not", "mod"].contains(&n.as_str()) {
                    Token::Op(n)
                } else {
                    Token::Name(n)
                },
            );
            continue;
        }
        if !b[p].is_ascii() {
            return Err("GDL_INVALID_TOKEN".into());
        }
        p += 1;
        let mut op = s[start..p].to_owned();
        if ["<", ">", "*"].contains(&op.as_str())
            && b.get(p).is_some_and(|c| {
                *c == b'=' || (*c == b'>' && op == "<") || (*c == b'*' && op == "*")
            })
        {
            p += 1;
            op = s[start..p].into();
        }
        if ![
            "+", "-", "*", "/", "%", "^", "**", "=", "#", "<", ">", "<=", ">=", "<>", "&", "|",
            "(", ")", "[", "]", ",", ".",
        ]
        .contains(&op.as_str())
        {
            return Err(format!("GDL_UNSUPPORTED_EXPRESSION: {s}"));
        }
        out.push(Token::Op(if op == "%" { "mod".into() } else { op }));
    }
    out.push(Token::End);
    Ok(out)
}
struct Parser<'a> {
    tokens: Vec<Token>,
    pos: usize,
    values: &'a Values,
    depth: usize,
}
impl Parser<'_> {
    fn take(&mut self, op: &str) -> bool {
        if self.tokens.get(self.pos) == Some(&Token::Op(op.into())) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn parse(&mut self, min: u8) -> Result<Value, String> {
        if self.depth >= 64 {
            return Err("GDL_EXPRESSION_DEPTH_LIMIT".into());
        }
        self.depth += 1;
        let r = self.inner(min);
        self.depth -= 1;
        r
    }
    fn access(&mut self) -> Result<Vec<Access>, String> {
        let mut result = Vec::new();
        loop {
            if self.take(".") {
                let Some(Token::Name(name)) = self.tokens.get(self.pos).cloned() else {
                    return Err("GDL_DICT_MEMBER".into());
                };
                self.pos += 1;
                result.push(Access::Field(name));
            } else if self.take("[") {
                let mut indices = Vec::new();
                loop {
                    if !self.take("]") {
                        let n = self.parse(0)?.number()?;
                        if n < 1. || n.fract() != 0. || n > 65536. {
                            return Err("GDL_ARRAY_INDEX".into());
                        }
                        indices.push(n as usize);
                        if !self.take("]") {
                            return Err("GDL_ARRAY_INDEX".into());
                        }
                    }
                    if !self.take("[") {
                        break;
                    }
                }
                if !indices.is_empty() {
                    result.push(Access::Indices(indices));
                }
            } else {
                break;
            }
            if result.len() > 32 {
                return Err("GDL_DICT_DEPTH_LIMIT".into());
            }
        }
        Ok(result)
    }
    fn inner(&mut self, min: u8) -> Result<Value, String> {
        let mut a = if self.take("-") {
            Value::Number(-self.parse(6)?.number()?)
        } else if self.take("+") {
            Value::Number(self.parse(6)?.number()?)
        } else if self.take("not") {
            Value::Number(f64::from(self.parse(3)?.number()? == 0.))
        } else if self.take("(") {
            let v = self.parse(0)?;
            if !self.take(")") {
                return Err("GDL_EXPECTED_CLOSE_PAREN".into());
            }
            v
        } else {
            let t = self
                .tokens
                .get(self.pos)
                .cloned()
                .ok_or("GDL_INVALID_EXPRESSION")?;
            self.pos += 1;
            match t {
                Token::Number(n) => Value::Number(n),
                Token::Text(s) => Value::Text(s),
                Token::Name(name) => {
                    if self.take("(") {
                        let mut args = Vec::new();
                        if !self.take(")") {
                            loop {
                                args.push(self.parse(0)?);
                                if self.take(")") {
                                    break;
                                }
                                if !self.take(",") {
                                    return Err("GDL_FUNCTION_ARGUMENTS".into());
                                }
                            }
                        }
                        if name == "rnd" {
                            if args.len() != 1 {
                                return Err("GDL_FUNCTION_ARITY".into());
                            }
                            Value::Number(self.values.random_number(args[0].number()?)?)
                        } else {
                            function(&name, args)?
                        }
                    } else if name == "pi" {
                        Value::Number(std::f64::consts::PI)
                    } else {
                        let access = self.access()?;
                        lookup(self.values, &name, &access)?
                    }
                }
                _ => return Err("GDL_INVALID_EXPRESSION".into()),
            }
        };
        loop {
            let Some(Token::Op(op)) = self.tokens.get(self.pos) else {
                break;
            };
            let prec = match op.as_str() {
                "or" | "|" | "xor" => 1,
                "and" | "&" => 2,
                "=" | "#" | "<>" | "<" | ">" | "<=" | ">=" => 3,
                "+" | "-" => 4,
                "*" | "/" | "mod" => 5,
                "^" | "**" => 7,
                _ => break,
            };
            if prec < min {
                break;
            }
            let op = op.clone();
            self.pos += 1;
            let b = self.parse(if prec == 7 { prec } else { prec + 1 })?;
            a = binary(&op, a, b)?;
        }
        Ok(a)
    }
}
pub(super) fn value(s: &str, values: &Values) -> Result<Value, String> {
    let mut p = Parser {
        tokens: tokens(s)?,
        pos: 0,
        values,
        depth: 0,
    };
    let v = p.parse(0)?;
    if p.tokens.get(p.pos) != Some(&Token::End) {
        return Err(format!("GDL_UNSUPPORTED_EXPRESSION: {s}"));
    }
    if let Value::Number(n) = v {
        if !n.is_finite() {
            return Err("GDL_NONFINITE_RESULT".into());
        }
    }
    Ok(v)
}
fn binary(op: &str, a: Value, b: Value) -> Result<Value, String> {
    if op == "+" {
        if let (Value::Text(a), Value::Text(b)) = (&a, &b) {
            if a.len() + b.len() > 65536 {
                return Err("GDL_STRING_LIMIT".into());
            }
            return Ok(Value::Text(a.clone() + b));
        }
    }
    if ["=", "#", "<>", "<", ">", "<=", ">="].contains(&op) {
        let ord = match (&a, &b) {
            (Value::Number(a), Value::Number(b)) => a.partial_cmp(b),
            (Value::Text(a), Value::Text(b)) => Some(a.cmp(b)),
            _ => return Err("GDL_COMPARISON_TYPE".into()),
        }
        .ok_or("GDL_NONFINITE_RESULT")?;
        use std::cmp::Ordering::*;
        return Ok(Value::Number(f64::from(match op {
            "=" => ord == Equal,
            "#" | "<>" => ord != Equal,
            "<" => ord == Less,
            ">" => ord == Greater,
            "<=" => ord != Greater,
            ">=" => ord != Less,
            _ => unreachable!(),
        })));
    }
    let a = a.number()?;
    let b = b.number()?;
    let n = match op {
        "+" => a + b,
        "-" => a - b,
        "*" => a * b,
        "/" => {
            if b == 0. {
                return Err("GDL_DIVISION_BY_ZERO".into());
            }
            a / b
        }
        "mod" => {
            if b == 0. {
                return Err("GDL_DIVISION_BY_ZERO".into());
            }
            a % b
        }
        "^" | "**" => a.powf(b),
        "and" | "&" => f64::from(a != 0. && b != 0.),
        "or" | "|" => f64::from(a != 0. || b != 0.),
        "xor" => f64::from((a != 0.) != (b != 0.)),
        _ => return Err("GDL_UNKNOWN_OPERATOR".into()),
    };
    if !n.is_finite() {
        return Err("GDL_NONFINITE_RESULT".into());
    }
    Ok(Value::Number(n))
}
fn function(name: &str, a: Vec<Value>) -> Result<Value, String> {
    if name == "_" && a.len() == 1 {
        return Ok(Value::Text(a[0].text()?.into()));
    }
    if name == "vardim1" || name == "vardim2" {
        if a.len() != 1 {
            return Err("GDL_FUNCTION_ARITY".into());
        }
        let Value::Array { dimensions, cells } = &a[0] else {
            return Err("GDL_EXPECTED_ARRAY".into());
        };
        let dim = usize::from(name == "vardim2");
        let n = dimensions.get(dim).copied().unwrap_or(0).max(
            cells
                .keys()
                .filter_map(|i| i.get(dim))
                .copied()
                .max()
                .unwrap_or(0),
        );
        return Ok(Value::Number(n as f64));
    }
    if name == "strlen" && a.len() == 1 {
        return Ok(Value::Number(a[0].text()?.chars().count() as f64));
    }
    if ![
        "abs",
        "int",
        "ceil",
        "fra",
        "round_int",
        "sgn",
        "sqr",
        "sin",
        "cos",
        "tan",
        "asn",
        "acs",
        "atn",
        "exp",
        "log",
        "lgt",
        "not",
        "min",
        "max",
        "bittest",
        "bitset",
    ]
    .contains(&name)
    {
        return Err(format!("GDL_UNSUPPORTED_FUNCTION: {name}"));
    }
    let n = a.iter().map(Value::number).collect::<Result<Vec<_>, _>>()?;
    if n.is_empty() {
        return Err("GDL_FUNCTION_ARITY".into());
    }
    let one = |f: fn(f64) -> f64| -> Result<f64, String> {
        if n.len() != 1 {
            Err("GDL_FUNCTION_ARITY".into())
        } else {
            Ok(f(n[0]))
        }
    };
    let v = match name {
        "abs" => one(f64::abs)?,
        "int" => one(f64::floor)?,
        "ceil" => one(f64::ceil)?,
        "fra" => one(|n| n - n.floor())?,
        "round_int" => one(f64::round)?,
        "sgn" => one(|n| if n == 0. { 0. } else { n.signum() })?,
        "sqr" => one(f64::sqrt)?,
        "sin" => one(|n| n.to_radians().sin())?,
        "cos" => one(|n| n.to_radians().cos())?,
        "tan" => one(|n| n.to_radians().tan())?,
        "asn" => one(|n| n.asin().to_degrees())?,
        "acs" => one(|n| n.acos().to_degrees())?,
        "atn" => one(|n| n.atan().to_degrees())?,
        "exp" => one(f64::exp)?,
        "log" => one(f64::ln)?,
        "lgt" => one(f64::log10)?,
        "not" => one(|n| f64::from(n == 0.))?,
        "min" => n.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => n.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "bittest" if n.len() == 2 && n[1] >= 0. && n[1] <= 52. && n[1].fract() == 0. => {
            f64::from((n[0] as i64) & (1i64 << n[1] as u32) != 0)
        }
        "bitset"
            if (n.len() == 2 || n.len() == 3)
                && n[1] >= 0.
                && n[1] <= 52.
                && n[1].fract() == 0. =>
        {
            let bit = 1i64 << n[1] as u32;
            let x = n[0] as i64;
            if n.len() == 2 || n[2] != 0. {
                (x | bit) as f64
            } else {
                (x & !bit) as f64
            }
        }
        _ => return Err(format!("GDL_UNSUPPORTED_FUNCTION: {name}")),
    };
    if !v.is_finite() {
        return Err("GDL_NONFINITE_RESULT".into());
    }
    Ok(Value::Number(v))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gdl_expression_units_types_and_order() {
        let mut v = Values::new();
        v.insert("name".into(), Value::Text("Cube!".into()));
        assert_eq!(expression("abs(-2)^2+sin(90)*3", &v).unwrap(), 7.);
        assert_eq!(expression("name=`Cube!` & (3 mod 2=1)", &v).unwrap(), 1.);
        assert_eq!(expression("-2^2", &v).unwrap(), -4.);
        assert_eq!(
            value("_(`Angle-Length`)", &v).unwrap(),
            Value::Text("Angle-Length".into())
        );
        assert!(expression("sqr(-1)", &v).is_err());
        assert!(expression("1/0", &v).is_err());
        assert_eq!(expression("missing", &v).unwrap(), 0.);
        assert!(expression("glob_missing", &v).is_err());
    }

    #[test]
    fn rnd_nested_arithmetic_arrays_and_call_order_share_local_stream() {
        let mut variables = Values::new();
        variables.reset_random(117);
        let mut reference = Values::new();
        reference.reset_random(117);
        let first = expression("rnd(0.8)", &reference).unwrap();
        let second = expression("rnd(2)", &reference).unwrap();
        assert_eq!(
            expression("rnd(0.8) + 0.2 + rnd(2)", &variables).unwrap(),
            first + 0.2 + second
        );
        variables.insert(
            "waves".into(),
            Value::Array {
                dimensions: vec![0],
                cells: BTreeMap::new(),
            },
        );
        for index in 1..=3 {
            let computed = value("rnd(0.8) + 0.2", &variables).unwrap();
            assign(&mut variables, &format!("waves[{index}]"), computed).unwrap();
            assert_eq!(
                expression(&format!("waves[{index}]"), &variables).unwrap(),
                expression("rnd(0.8) + 0.2", &reference).unwrap()
            );
        }
        assert_ne!(
            expression("waves[1]", &variables).unwrap(),
            expression("waves[2]", &variables).unwrap()
        );
        let mut macro_variables = Values::new();
        macro_variables.inherit_random(&variables);
        assert_eq!(
            expression("rnd(1)", &macro_variables).unwrap(),
            expression("rnd(1)", &reference).unwrap()
        );
        assert_eq!(
            expression("rnd(1)", &variables).unwrap(),
            expression("rnd(1)", &reference).unwrap()
        );
        assert!(variables.random_used());
    }

    #[test]
    fn rnd_seed_replay_distribution_and_rejected_arguments_are_not_fake_constants() {
        fn sequence(seed: u64) -> Vec<f64> {
            let mut values = Values::new();
            values.reset_random(seed);
            (0..4096)
                .map(|_| expression("rnd(1)", &values).unwrap())
                .collect()
        }
        let zero = sequence(0);
        assert_eq!(
            zero[0], 0.8833108082136426,
            "published SplitMix64 transition, not an Archicad golden value"
        );
        assert_eq!(sequence(117), sequence(117));
        assert_ne!(sequence(117), sequence(118));
        let mut buckets = [0; 4];
        for number in zero {
            assert!(number >= 0. && number < 1.);
            buckets[(number * 4.) as usize] += 1;
        }
        assert!(
            buckets.iter().all(|n| (800..1200).contains(n)),
            "broad deterministic uniformity regression: {buckets:?}"
        );
        let mut values = Values::new();
        values.insert("nonfinite".into(), Value::Number(f64::INFINITY));
        for expression_source in [
            "rnd(0)",
            "rnd(-5)",
            "rnd(nonfinite)",
            "rnd()",
            "rnd(1, 2)",
            "rnd(`text`)",
            "unknown(1)",
        ] {
            assert!(
                value(expression_source, &values).is_err(),
                "{expression_source}"
            );
        }
        assert!(
            !values.random_used(),
            "invalid arguments cannot advance the stream"
        );
        assert_eq!(expression("rnd(1)", &values).unwrap(), 0.8833108082136426);
        assert!(
            value("unknown(rnd(1))", &values)
                .unwrap_err()
                .contains("GDL_UNSUPPORTED_FUNCTION: unknown")
        );
    }

    #[test]
    fn rnd_vm_loops_macros_and_representations_replay_the_explicit_instance_seed() {
        use crate::gsm::{
            eval::{evaluate, evaluate_with_seed},
            parse_xml,
        };
        let definition = |name: &str, master: &str, parameter: &str, model: &str, plan: &str| {
            parse_xml(name, &format!(r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000001"><ParamSection><Parameters/></ParamSection><Script_1D><![CDATA[{master}]]></Script_1D><Script_VL><![CDATA[{parameter}]]></Script_VL><Script_3D><![CDATA[{model}]]></Script_3D><Script_2D><![CDATA[{plan}]]></Script_2D></Symbol>"#)).unwrap()
        };
        let loop_script = "DIM waves[]\nFOR i=1 TO 3\nwaves[i]=rnd(0.8)+0.2\nNEXT i";
        let parent = definition(
            "Original random object",
            "",
            "discarded=rnd(1)",
            &format!(
                "{loop_script}\nBLOCK waves[1],waves[2],waves[3]\nCALL \"RandomChild\" PARAMETERS"
            ),
            &format!("{loop_script}\nRECT2 0,0,waves[1],waves[2]"),
        );
        let child = definition(
            "RandomChild",
            "scratch=rnd(1)",
            "",
            "ADD 2,0,0\nBLOCK rnd(0.8)+0.2,0.1,0.1",
            "",
        );
        let library = BTreeMap::from([("RandomChild".into(), child)]);
        let overrides = BTreeMap::new();
        let result = evaluate_with_seed(&library, &parent, &overrides, 117).unwrap();
        assert_eq!(
            result,
            evaluate_with_seed(&library, &parent, &overrides, 117).unwrap()
        );
        assert_ne!(
            result.triangles_m,
            evaluate_with_seed(&library, &parent, &overrides, 118)
                .unwrap()
                .triangles_m
        );
        assert_eq!(
            evaluate(&library, &parent, &overrides).unwrap(),
            evaluate_with_seed(&library, &parent, &overrides, 0).unwrap()
        );
        let mut expected = Values::new();
        expected.reset_random(117);
        let widths: Vec<_> = (0..5)
            .map(|_| expression("rnd(0.8)+0.2", &expected).unwrap())
            .collect();
        assert_eq!(result.triangles_m.len(), 24);
        for axis in 0..3 {
            let maximum = result.triangles_m[..12]
                .iter()
                .flatten()
                .map(|p| p[axis])
                .fold(f64::NEG_INFINITY, f64::max);
            assert_eq!(maximum, widths[axis]);
        }
        let child_maximum = result.triangles_m[12..]
            .iter()
            .flatten()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (child_maximum - 2. - widths[4]).abs() < 1e-12,
            "child master consumes the fourth draw and child geometry consumes the fifth"
        );
        for axis in 0..2 {
            let maximum = result
                .plan_lines_m
                .iter()
                .flatten()
                .map(|p| p[axis])
                .fold(f64::NEG_INFINITY, f64::max);
            assert_eq!(
                maximum, widths[axis],
                "2D restarts the same instance seed instead of inheriting the 3D cursor"
            );
        }
        assert_eq!(
            result
                .warnings
                .iter()
                .filter(|warning| warning.as_str() == "GDL_RANDOM_SEQUENCE_IMPLEMENTATION_DEFINED")
                .count(),
            1
        );
        let plain = definition("No random", "", "", "BLOCK 1,1,1", "RECT2 0,0,1,1");
        assert!(
            !evaluate_with_seed(&library, &plain, &overrides, 117)
                .unwrap()
                .warnings
                .iter()
                .any(|w| w == "GDL_RANDOM_SEQUENCE_IMPLEMENTATION_DEFINED")
        );
    }
}

include!("references.rs");
