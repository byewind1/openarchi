// Documented failure results for unavailable host queries. A failed request
// does not fabricate output variables or claim an Archicad host environment.
impl Vm<'_> {
    fn runtime_value(&mut self, source: &str, v: &mut Values) -> Result<Value, String> {
        let source = source.trim();
        let name = source
            .split('(')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if name == "initaddonscope" || name == "callfunction" {
            return self.polygon_function(&name, source, v);
        }
        if [
            "addgroup",
            "subgroup",
            "isectgroup",
            "addgroup{2}",
            "addgroup{3}",
            "subgroup{2}",
            "subgroup{3}",
            "isectgroup{2}",
            "isectgroup{3}",
        ]
        .contains(&name.as_str())
        {
            return self.group_value(source, v, 0);
        }
        if (name == "get" || name == "use") && source.ends_with(')') {
            let at = source.find('(').ok_or("GDL_BUFFER_ARGUMENTS")?;
            let count = expression(&source[at + 1..source.len() - 1], v)?;
            if count != 1. {
                return Err("GDL_BUFFER_SCALAR_COUNT".into());
            }
            let first = *self.buffer.first().ok_or("GDL_BUFFER_UNDERFLOW")?;
            if name == "get" {
                self.buffer.remove(0);
            }
            return Ok(Value::Number(first));
        }
        if ["libraryglobal", "request", "application_query", "req"].contains(&name.as_str())
            && source.ends_with(')')
        {
            let start = source.find('(').ok_or("GDL_REQUEST_ARGUMENTS")?;
            let a = arguments(&source[start + 1..source.len() - 1])?;
            match name.as_str() {
                "libraryglobal" => {
                    if a.len() != 3 {
                        return Err("GDL_REQUEST_ARGUMENTS".into());
                    }
                    let object = value(a[0], v)?.text()?.to_owned();
                    let param = value(a[1], v)?.text()?.to_owned();
                    let note = format!("GDL_HOST_GLOBAL_UNBOUND: {object}.{param}");
                    if !self.output.warnings.contains(&note) {
                        self.output.warnings.push(note);
                    }
                    return Ok(Value::Number(0.));
                }
                "req" => {
                    if a.len() != 1 {
                        return Err("GDL_REQUEST_ARGUMENTS".into());
                    }
                    value(a[0], v)?.text()?;
                    return Ok(Value::Number(-1.));
                }
                _ => {
                    if a.len() < 3 {
                        return Err("GDL_REQUEST_ARGUMENTS".into());
                    }
                    let question = value(a[0], v)?.text()?.to_owned();
                    let note = format!("GDL_HOST_REQUEST_UNAVAILABLE: {question}");
                    if !self.output.warnings.contains(&note) {
                        self.output.warnings.push(note);
                    }
                    return Ok(Value::Number(0.));
                }
            }
        }
        value(source, v)
    }
}
