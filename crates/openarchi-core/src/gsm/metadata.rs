// Parameter constraints and drawing attributes are explicit VM results.
impl Vm<'_> {
    fn metadata(
        &mut self,
        caller: &Definition,
        op: &str,
        args: &str,
        kind: &str,
        v: &Values,
    ) -> Result<bool, String> {
        if ["HIDEPARAMETER", "LOCK", "VALUES"].contains(&op)
            && !matches!(kind, "Script_VL" | "Script_1D")
        {
            return Err("GDL_PARAMETER_COMMAND_CONTEXT".into());
        }
        if op == "LOCK" || op == "HIDEPARAMETER" {
            let all = args.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("all"))
                && args.as_bytes().get(3).is_none_or(u8::is_ascii_whitespace);
            if all {
                let tail = args[3..].trim();
                let except = if tail.is_empty() {
                    Vec::new()
                } else {
                    arguments(tail)?
                        .into_iter()
                        .map(|a| Ok(value(a, v)?.text()?.to_ascii_lowercase()))
                        .collect::<Result<Vec<_>, String>>()?
                };
                for p in &caller.parameters {
                    if !except.contains(&p.name.to_ascii_lowercase()) {
                        let r = self
                            .output
                            .parameter_rules
                            .entry(p.name.to_ascii_lowercase())
                            .or_default();
                        if op == "LOCK" {
                            r.locked = true;
                        } else {
                            r.hidden = true;
                        }
                    }
                }
                return Ok(true);
            }
            for arg in arguments(args)? {
                let name = value(arg, v)?.text()?.to_ascii_lowercase();
                let r = self.output.parameter_rules.entry(name).or_default();
                if op == "LOCK" {
                    r.locked = true;
                } else {
                    r.hidden = true;
                }
            }
            return Ok(true);
        }
        if op == "VALUES{2}" {
            let q = args
                .trim()
                .strip_prefix('"')
                .ok_or("GDL_VALUES_PARAMETER")?;
            let (name, tail) = q.split_once('"').ok_or("GDL_VALUES_PARAMETER")?;
            let mut vals = arguments(tail.trim().trim_start_matches(',').trim())?
                .into_iter()
                .map(|s| value(s, v))
                .collect::<Result<Vec<_>, _>>()?;
            if vals.len() == 2 {
                if let (Value::Array { cells, .. }, Value::Array { cells: labels, .. }) =
                    (&vals[0], &vals[1])
                {
                    if cells.len() != labels.len() {
                        return Err("GDL_VALUES_DESCRIPTION_COUNT".into());
                    }
                    let choices = cells
                        .values()
                        .map(|v| match v {
                            Value::Number(n) => Ok(serde_json::json!(n)),
                            Value::Text(s) => Ok(serde_json::json!(s)),
                            _ => Err("GDL_VALUES_TYPE".to_owned()),
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let rule = self
                        .output
                        .parameter_rules
                        .entry(name.to_ascii_lowercase())
                        .or_default();
                    rule.choice_labels = labels
                        .values()
                        .map(|v| v.text().map(str::to_owned))
                        .collect::<Result<Vec<_>, _>>()?;
                    rule.choices = choices;
                    return Ok(true);
                }
            }
            if vals.len() % 2 != 0 {
                return Err("GDL_VALUES_DESCRIPTION_COUNT".into());
            }
            let mut choices = Vec::new();
            let mut labels = Vec::new();
            for pair in vals.chunks_exact_mut(2) {
                labels.push(pair[1].text()?.to_owned());
                choices.push(match &pair[0] {
                    Value::Number(n) => serde_json::json!(n),
                    Value::Text(s) => serde_json::json!(s),
                    _ => return Err("GDL_VALUES_TYPE".into()),
                });
            }
            let rule = self
                .output
                .parameter_rules
                .entry(name.to_ascii_lowercase())
                .or_default();
            rule.choice_labels = labels;
            rule.choices = choices;
            return Ok(true);
        }
        if op == "VALUES" {
            let args = args.trim();
            let q = args.strip_prefix('"').ok_or("GDL_VALUES_PARAMETER")?;
            let (name, tail) = q.split_once('"').ok_or("GDL_VALUES_PARAMETER")?;
            let key = name.to_ascii_lowercase();
            let rest = tail.trim();
            if rest
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("range"))
            {
                let range = rest[5..].trim();
                let first = range.chars().next().ok_or("GDL_VALUES_RANGE")?;
                let last = range.chars().last().ok_or("GDL_VALUES_RANGE")?;
                if !['[', '('].contains(&first) || ![']', ')'].contains(&last) {
                    return Err("GDL_VALUES_RANGE".into());
                }
                let bounds = arguments(&range[1..range.len() - 1])?;
                if bounds.len() != 2 {
                    return Err("GDL_VALUES_RANGE".into());
                }
                let lo = if bounds[0].trim().is_empty() {
                    None
                } else {
                    Some(expression(bounds[0], v)?)
                };
                let hi = if bounds[1].trim().is_empty() {
                    None
                } else {
                    Some(expression(bounds[1], v)?)
                };
                let r = self.output.parameter_rules.entry(key).or_default();
                r.minimum = lo;
                r.maximum = hi;
                r.minimum_inclusive = first == '[';
                r.maximum_inclusive = last == ']';
            } else {
                let mut choices = Vec::new();
                for expr in arguments(rest)? {
                    if expr.eq_ignore_ascii_case("custom") {
                        self.output
                            .parameter_rules
                            .entry(key.clone())
                            .or_default()
                            .custom = true;
                        continue;
                    }
                    let lower = expr.trim().to_ascii_lowercase();
                    if lower.starts_with("get(") || lower.starts_with("use(") {
                        let vals = self.numeric_arguments(expr, v)?;
                        choices.extend(vals.into_iter().map(|n| serde_json::json!(n)));
                        continue;
                    }
                    let val = value(expr, v)?;
                    match val {
                        Value::Number(n) => choices.push(serde_json::json!(n)),
                        Value::Text(s) => choices.push(serde_json::json!(s)),
                        Value::Array { cells, .. } => {
                            for (_, val) in cells {
                                match val {
                                    Value::Text(s) => choices.push(serde_json::json!(s)),
                                    Value::Number(n) => choices.push(serde_json::json!(n)),
                                    _ => return Err("GDL_VALUES_ARRAY_TYPE".into()),
                                }
                            }
                        }
                        Value::Dictionary(_) => return Err("GDL_VALUES_DICTIONARY".into()),
                        Value::Group(_) => return Err("GDL_VALUES_GROUP".into()),
                    }
                }
                let rule = self.output.parameter_rules.entry(key).or_default();
                rule.choices = choices;
                rule.choice_labels.clear();
            }
            return Ok(true);
        }
        if op == "DRAWINDEX" {
            if kind != "Script_2D" {
                return Err("GDL_DRAWINDEX_CONTEXT".into());
            }
            let n = expression(args, v)?;
            if n <= 0. || n > 50. {
                return Err("GDL_DRAWINDEX_ARGUMENTS".into());
            }
            let warning = format!("GDL_DRAW_ORDER_BINDING_REQUIRED: {n}");
            if !self.output.warnings.contains(&warning) {
                self.output.warnings.push(warning);
            }
            return Ok(true);
        }
        if op == "SECT_FILL" || op == "SECT_ATTRS" || op == "SECT_ATTRS{2}" {
            let n = self.numeric_arguments(args, v)?;
            if (if op == "SECT_ATTRS{2}" {
                !(1..=2).contains(&n.len())
            } else {
                !(4..=5).contains(&n.len())
            }) || n.iter().any(|n| n.fract() != 0.)
            {
                return Err("GDL_SECTION_ATTRIBUTE_ARGUMENTS".into());
            }
            let warning = format!("GDL_SECTION_ATTRIBUTE_BINDING_REQUIRED: {args}");
            if !self.output.warnings.contains(&warning) {
                self.output.warnings.push(warning);
            }
            return Ok(true);
        }
        if op == "DEFINE" {
            let (word, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
            if word.eq_ignore_ascii_case("MATERIAL") {
                let rest = rest.trim();
                let quoted = rest.strip_prefix('"').ok_or("GDL_DEFINE_MATERIAL_NAME")?;
                let (name, tail) = quoted.split_once('"').ok_or("GDL_DEFINE_MATERIAL_NAME")?;
                let tail = tail.trim().trim_start_matches(',').trim();
                let fields = arguments(tail)?;
                if fields.len() < 4 {
                    return Err("GDL_DEFINE_MATERIAL_ARGUMENTS".into());
                }
                let mut numbers = Vec::with_capacity(5);
                for field in fields.iter().take(5) {
                    numbers.push(expression(field, v)?);
                }
                if !numbers[0].is_finite()
                    || numbers[0].fract() != 0.
                    || numbers[0] < 0.
                    || numbers[1..].iter().any(|n| !n.is_finite())
                {
                    return Err("GDL_DEFINE_MATERIAL_ARGUMENTS".into());
                }
                let color = [numbers[1], numbers[2], numbers[3]];
                let transparency = numbers.get(4).copied().unwrap_or(0.).clamp(0., 1.);
                self.define_material(name, numbers[0] as u32, color, transparency)?;
                return Ok(true);
            }
            return Ok(false);
        }
        if op == "MATERIAL" {
            match value(args, v)? {
                Value::Text(name) => {
                    let id = self
                        .local_materials
                        .get(&name.to_ascii_lowercase())
                        .copied()
                        .ok_or_else(|| format!("GDL_UNDEFINED_MATERIAL: {name}"))?;
                    self.current_material = Some(id);
                }
                Value::Number(n) => {
                    self.current_material = self.resolve_material(n)?;
                }
                _ => return Err("GDL_MATERIAL_ARGUMENT".into()),
            }
            return Ok(true);
        }
        if ["PEN", "MATERIAL", "FILL", "SHADOW", "LINE_TYPE"].contains(&op) {
            // Retain missing host-attribute binding as a visible limitation, rather
            // than pretending a library's project index is an OA surface identity.
            if op == "SHADOW" {
                if !args.eq_ignore_ascii_case("on") && !args.eq_ignore_ascii_case("off") {
                    return Err("GDL_SHADOW_ARGUMENT".into());
                }
            } else {
                let n = expression(args, v)?;
                if n.fract() != 0. || n < -32768. || n > 32767. {
                    return Err("GDL_ATTRIBUTE_INDEX".into());
                }
                let warning = format!("GDL_ATTRIBUTE_BINDING_REQUIRED: {op} {n}");
                if !self.output.warnings.contains(&warning) {
                    self.output.warnings.push(warning);
                }
            }
            return Ok(true);
        }
        Ok(false)
    }
}

impl Vm<'_> {
    fn define_material(
        &mut self,
        name: &str,
        kind: u32,
        color: [f64; 3],
        transparency: f64,
    ) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.len() > 256 {
            return Err("GDL_DEFINE_MATERIAL_NAME".into());
        }
        let key = trimmed.to_ascii_lowercase();
        if let Some(id) = self.local_materials.get(&key).copied() {
            if let Some(existing) = self
                .output
                .custom_materials
                .iter_mut()
                .find(|m| m.surface == id)
            {
                existing.kind = kind;
                existing.color = color;
                existing.transparency = transparency;
            }
            return Ok(());
        }
        let index = self.output.custom_materials.len();
        if index >= 4096 {
            return Err("GDL_MATERIAL_BUDGET".into());
        }
        let surface =
            crate::surfaces::SurfaceId(crate::gsm::instance::CUSTOM_SURFACE_BASE + index as u32);
        self.local_materials.insert(key, surface);
        self.output
            .custom_materials
            .push(crate::gsm::instance::CustomMaterial {
                surface,
                name: trimmed.to_owned(),
                kind,
                color,
                transparency,
            });
        Ok(())
    }

    fn resolve_material(&mut self, n: f64) -> Result<Option<crate::surfaces::SurfaceId>, String> {
        if !n.is_finite() || n.fract() != 0. {
            return Err("GDL_ATTRIBUTE_INDEX".into());
        }
        if let Some(id) = self.material_indices.get(&(n as i64)) {
            return Ok(Some(*id));
        }
        if !(-32768. ..=32767.).contains(&n) {
            return Err("GDL_ATTRIBUTE_INDEX".into());
        }
        if n != 0. {
            let warning = format!("GDL_ATTRIBUTE_BINDING_REQUIRED: MATERIAL {n}");
            if !self.output.warnings.contains(&warning) {
                self.output.warnings.push(warning);
            }
        }
        Ok(None)
    }
}
