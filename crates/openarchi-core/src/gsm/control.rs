// Bounded execution of GDL control flow; included into the VM module.
fn set_variable(values: &mut Values, target: &str, computed: Value) -> Result<(), String> {
    super::expr::assign(values, target, computed)
}
impl Vm<'_> {
    fn script(
        &mut self,
        d: &Definition,
        kind: &str,
        v: &mut Values,
        stack: &mut Vec<DMat4>,
        depth: usize,
        plan: bool,
    ) -> Result<(), String> {
        if d.version != 46 {
            return Err(format!("GDL_UNSUPPORTED_MACRO_VERSION: {}", d.version));
        }
        if depth > 16 {
            return Err("GDL_MACRO_DEPTH_LIMIT".into());
        }
        v.insert(
            "glob_script_type".into(),
            Value::Number(f64::from(self.script_type)),
        );
        v.insert("symb_linetype".into(), Value::Number(1.));
        v.insert("glob_preview_mode".into(), Value::Number(0.));
        v.insert("glob_feedback_mode".into(), Value::Number(0.));
        v.insert("glob_ui_button_id".into(), Value::Number(0.));
        if self.script_type == 2 || self.script_type == 3 {
            v.insert(
                "glob_view_type".into(),
                Value::Number(f64::from(self.script_type)),
            );
            v.insert(
                "glob_context".into(),
                Value::Number(f64::from(self.script_type)),
            );
        }
        let source = d.scripts.get(kind).map(String::as_str).unwrap_or("");
        let p = Program::parse(source).map_err(|e| format!("{}:{kind}: {e}", d.name))?;
        let mut pc = 0;
        let mut returns = Vec::new();
        let mut loops: BTreeMap<usize, (String, f64, f64)> = BTreeMap::new();
        let mut active_group: Option<GroupCapture> = None;
        while pc < p.lines.len() {
            self.steps += 1;
            if self.steps > 100000 {
                return Err("GDL_STEP_LIMIT".into());
            }
            if std::time::Instant::now() >= self.deadline {
                return Err("GDL_TIME_BUDGET".into());
            }
            v.insert("nsp".into(), Value::Number(self.buffer.len() as f64));
            let line = &p.lines[pc];
            let (op, args) = parts(&line.text);
            let op = op.to_ascii_uppercase();
            let action = (|| -> Result<Option<usize>, String> {
                match op.as_str() {
                    "GROUP" => {
                        if plan || active_group.is_some() {
                            return Err("GDL_NESTED_GROUP_OR_CONTEXT".into());
                        }
                        active_group = Some(self.begin_group(args, p.pairs[&pc], v, stack)?);
                        return Ok(None);
                    }
                    "ENDGROUP" => {
                        let capture = active_group.take().ok_or("GDL_ENDGROUP_WITHOUT_GROUP")?;
                        if capture.end != pc || !args.is_empty() {
                            return Err("GDL_GROUP_CONTROL_FLOW".into());
                        }
                        self.end_group(capture, stack)?;
                        return Ok(None);
                    }
                    "IF" => {
                        let (then, jump_kind) = if let Some(i) = keyword(args, "then") {
                            (i, "then")
                        } else if let Some(i) = keyword(args, "goto") {
                            (i, "goto")
                        } else if let Some(i) = keyword(args, "gosub") {
                            (i, "gosub")
                        } else {
                            return Err("GDL_EXPECTED_THEN".into());
                        };
                        let test = expression(&args[..then], v)? != 0.;
                        let tail = args[then + jump_kind.len()..].trim();
                        if jump_kind != "then" {
                            if !test {
                                return Ok(None);
                            }
                            if jump_kind == "gosub" {
                                if returns.len() >= 64 {
                                    return Err("GDL_SUBROUTINE_DEPTH".into());
                                }
                                returns.push(pc + 1);
                            }
                            return Ok(Some(self.jump(&p, tail, v)?));
                        }
                        if tail.is_empty() {
                            return Ok(Some(if test {
                                pc + 1
                            } else {
                                p.otherwise.get(&pc).copied().unwrap_or(p.pairs[&pc]) + 1
                            }));
                        }
                        let alt = keyword(tail, "else");
                        let body = if test {
                            alt.map_or(tail, |i| tail[..i].trim())
                        } else {
                            alt.map(|i| tail[i + 4..].trim()).unwrap_or("")
                        };
                        if body.is_empty() {
                            return Ok(None);
                        }
                        let (branch, argument) = parts(body);
                        if branch.eq_ignore_ascii_case("gosub") {
                            if returns.len() >= 64 {
                                return Err("GDL_SUBROUTINE_DEPTH".into());
                            }
                            returns.push(pc + 1);
                            return Ok(Some(self.jump(&p, argument, v)?));
                        }
                        if branch.eq_ignore_ascii_case("goto") {
                            return Ok(Some(self.jump(&p, argument, v)?));
                        }
                        if body.parse::<f64>().is_ok() || body.starts_with('"') {
                            return Ok(Some(self.jump(&p, body, v)?));
                        }
                        if self.statement(d, body, kind, v, stack, depth, plan)? {
                            return Ok(Some(p.lines.len()));
                        }
                        return Ok(None);
                    }
                    "ELSE" => return Ok(Some(p.pairs[&pc] + 1)),
                    "ENDIF" => return Ok(None),
                    "FOR" => {
                        let (key, rhs) = args.split_once('=').ok_or("GDL_FOR_SYNTAX")?;
                        let to = keyword(rhs, "to").ok_or("GDL_FOR_SYNTAX")?;
                        let name = key.trim().to_ascii_lowercase();
                        let start = expression(&rhs[..to], v)?;
                        let end_step = rhs[to + 2..].trim();
                        let at = keyword(end_step, "step");
                        let end = expression(at.map_or(end_step, |i| &end_step[..i]), v)?;
                        let step = if let Some(i) = at {
                            expression(&end_step[i + 4..], v)?
                        } else {
                            1.
                        };
                        if step == 0. {
                            return Err("GDL_ZERO_LOOP_STEP".into());
                        }
                        set_variable(v, &name, Value::Number(start))?;
                        if (step > 0. && start > end) || (step < 0. && start < end) {
                            return Ok(Some(p.pairs[&pc] + 1));
                        }
                        loops.insert(pc, (name, end, step));
                        return Ok(None);
                    }
                    "NEXT" => {
                        let start = p.pairs[&pc];
                        let (name, end, step) = loops.get(&start).ok_or("GDL_LOOP_ENTRY")?.clone();
                        if !args.is_empty() && !args.eq_ignore_ascii_case(&name) {
                            return Err("GDL_NEXT_VARIABLE".into());
                        }
                        let next = expression(&name, v)? + step;
                        set_variable(v, &name, Value::Number(next))?;
                        if (step > 0. && next <= end) || (step < 0. && next >= end) {
                            return Ok(Some(start + 1));
                        }
                        loops.remove(&start);
                        return Ok(None);
                    }
                    "WHILE" if args.to_ascii_lowercase().ends_with(" do") => {
                        return Ok(Some(
                            if expression(args[..args.len() - 3].trim(), v)? != 0. {
                                pc + 1
                            } else {
                                p.pairs[&pc] + 1
                            },
                        ));
                    }
                    "ENDWHILE" => return Ok(Some(p.pairs[&pc])),
                    "REPEAT" | "DO" => return Ok(None),
                    "UNTIL" => {
                        return Ok(Some(if expression(args, v)? == 0. {
                            p.pairs[&pc] + 1
                        } else {
                            pc + 1
                        }));
                    }
                    "WHILE" => {
                        return Ok(Some(if expression(args, v)? != 0. {
                            p.pairs[&pc] + 1
                        } else {
                            pc + 1
                        }));
                    }
                    "GOTO" => return Ok(Some(self.jump(&p, args, v)?)),
                    "GOSUB" => {
                        if returns.len() >= 64 {
                            return Err("GDL_SUBROUTINE_DEPTH".into());
                        }
                        returns.push(pc + 1);
                        return Ok(Some(self.jump(&p, args, v)?));
                    }
                    "RETURN" if args.is_empty() => {
                        return Ok(Some(returns.pop().ok_or("GDL_RETURN_WITHOUT_GOSUB")?));
                    }
                    "DICT" => {
                        for name in arguments(args)? {
                            if name.is_empty()
                                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                            {
                                return Err("GDL_DICT_NAME".into());
                            }
                            v.insert(
                                name.to_ascii_lowercase(),
                                Value::Dictionary(BTreeMap::new()),
                            );
                        }
                        return Ok(None);
                    }
                    "DIM" => {
                        for spec in arguments(args)? {
                            let name = spec
                                .split('[')
                                .next()
                                .ok_or("GDL_ARRAY_DECLARATION")?
                                .trim()
                                .to_ascii_lowercase();
                            let mut dims = Vec::new();
                            let mut tail = spec[name.len()..].trim();
                            while let Some(rest) = tail.strip_prefix('[') {
                                let (expr, end) =
                                    rest.split_once(']').ok_or("GDL_ARRAY_DECLARATION")?;
                                let n = if expr.trim().is_empty() {
                                    0.
                                } else {
                                    expression(expr, v)?
                                };
                                if n < 0. || n.fract() != 0. || n > 65536. {
                                    return Err("GDL_ARRAY_BUDGET".into());
                                }
                                dims.push(n as usize);
                                tail = end.trim();
                            }
                            if dims.is_empty()
                                || dims.len() > 2
                                || !tail.is_empty()
                                || dims.iter().filter(|n| **n > 0).product::<usize>() > 65536
                            {
                                return Err("GDL_ARRAY_BUDGET".into());
                            }
                            v.insert(
                                name,
                                Value::Array {
                                    dimensions: dims,
                                    cells: BTreeMap::new(),
                                },
                            );
                        }
                        return Ok(None);
                    }
                    _ => {}
                }
                if self.statement(d, &line.text, kind, v, stack, depth, plan)? {
                    return Ok(Some(p.lines.len()));
                }
                Ok(None)
            })();
            match action {
                Ok(Some(next)) => pc = next,
                Ok(None) => pc += 1,
                Err(e) => return Err(format!("{}:{kind}:{}: {e}", d.name, line.number)),
            }
        }
        if active_group.is_some() {
            return Err("GDL_UNFINISHED_GROUP".into());
        }
        Ok(())
    }
    fn jump(&self, p: &Program, s: &str, v: &Values) -> Result<usize, String> {
        let value = value(s, v)?;
        let key = match value {
            Value::Number(n) => n.to_string(),
            Value::Text(s) => s,
            _ => return Err("GDL_LABEL_TYPE".into()),
        };
        p.labels
            .get(&key)
            .copied()
            .ok_or_else(|| format!("GDL_LABEL_MISSING: {key}"))
    }
}
