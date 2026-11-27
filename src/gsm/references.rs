// Bounded scalar, array and dictionary references. No host state is accessed.
#[derive(Clone, Debug)]
enum Access {
    Field(String),
    Indices(Vec<usize>),
}
fn lookup(values: &Values, name: &str, access: &[Access]) -> Result<Value, String> {
    let Some(mut v) = values.get(name) else {
        if access.is_empty() && !name.starts_with("glob_") && !name.starts_with("symb_") {
            return Ok(Value::Number(0.));
        }
        return Err(format!("GDL_UNKNOWN_VARIABLE: {name}"));
    };
    for part in access {
        v = match (part, v) {
            (Access::Field(name), Value::Dictionary(d)) => d
                .get(name)
                .ok_or_else(|| format!("GDL_DICT_MEMBER_MISSING: {name}"))?,
            (Access::Indices(i), Value::Array { dimensions, cells }) => {
                if dimensions.len() != i.len()
                    || dimensions.iter().zip(i).any(|(d, i)| *d > 0 && i > d)
                {
                    return Err("GDL_ARRAY_INDEX".into());
                }
                if let Some(v) = cells.get(i) {
                    v
                } else {
                    return Ok(if cells.values().any(|v| matches!(v, Value::Text(_))) {
                        Value::Text(String::new())
                    } else {
                        Value::Number(0.)
                    });
                }
            }
            _ => return Err("GDL_REFERENCE_TYPE".into()),
        };
    }
    Ok(v.clone())
}
pub(super) fn assign(values: &mut Values, s: &str, computed: Value) -> Result<(), String> {
    let mut p = Parser {
        tokens: tokens(s)?,
        pos: 0,
        values,
        depth: 0,
    };
    let Some(Token::Name(name)) = p.tokens.first().cloned() else {
        return Err("GDL_UNSUPPORTED_ASSIGNMENT".into());
    };
    p.pos = 1;
    let path = p.access()?;
    if p.tokens.get(p.pos) != Some(&Token::End) {
        return Err("GDL_UNSUPPORTED_ASSIGNMENT".into());
    }
    if path.is_empty() {
        values.insert(name, computed);
        return Ok(());
    }
    let root = values
        .get_mut(&name)
        .ok_or_else(|| format!("GDL_UNDECLARED_CONTAINER: {name}"))?;
    fn empty(next: Option<&Access>) -> Value {
        match next {
            Some(Access::Field(_)) => Value::Dictionary(BTreeMap::new()),
            Some(Access::Indices(i)) => Value::Array {
                dimensions: vec![0; i.len()],
                cells: BTreeMap::new(),
            },
            None => Value::Number(0.),
        }
    }
    fn put(v: &mut Value, path: &[Access], computed: Value) -> Result<(), String> {
        if path.is_empty() {
            *v = computed;
            return Ok(());
        }
        match (&path[0], v) {
            (Access::Field(key), Value::Dictionary(d)) => {
                if key.len() > 255 || d.len() >= 16384 && !d.contains_key(key) {
                    return Err("GDL_DICTIONARY_LIMIT".into());
                }
                let child = d.entry(key.clone()).or_insert_with(|| empty(path.get(1)));
                put(child, &path[1..], computed)
            }
            (Access::Indices(i), Value::Array { dimensions, cells }) => {
                if dimensions.len() != i.len()
                    || dimensions.iter().zip(i).any(|(d, i)| *d > 0 && i > d)
                {
                    return Err("GDL_ARRAY_INDEX".into());
                }
                if cells.len() >= 65536 && !cells.contains_key(i) {
                    return Err("GDL_ARRAY_BUDGET".into());
                }
                let child = cells.entry(i.clone()).or_insert_with(|| empty(path.get(1)));
                put(child, &path[1..], computed)
            }
            _ => Err("GDL_REFERENCE_TYPE".into()),
        }
    }
    put(root, &path, computed)
}
