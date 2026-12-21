// Independent, bounded implementation of documented polygon operations used by
// ordinary objects. No third-party GDL extension is loaded or executed.
#[derive(Default)]
struct PolygonChannel {
    containers: BTreeMap<String, BTreeMap<String, geo::Polygon>>,
    source: String,
    destination: String,
    offset: Option<(usize, f64)>,
    next_result: u64,
    operations: usize,
}
fn polygon_array(values: Vec<Value>) -> Value {
    Value::Array {
        dimensions: vec![0],
        cells: values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (vec![i + 1], v))
            .collect(),
    }
}
fn polygon_array_number(array: &Value, indices: &[usize]) -> Result<f64, String> {
    let Value::Array { dimensions, cells } = array else {
        return Err("GDL_POLYOPS_EXPECTED_ARRAY".into());
    };
    if dimensions.len() != indices.len() {
        return Err("GDL_POLYOPS_ARRAY_DIMENSION".into());
    }
    cells
        .get(indices)
        .map(Value::number)
        .transpose()
        .map(|v| v.unwrap_or(0.))
}
fn polygon_channel_id(source: &str, v: &Values) -> Result<u64, String> {
    let n = expression(source, v)?;
    if n < 1. || n.fract() != 0. || n > 1e9 {
        return Err("GDL_POLYOPS_CHANNEL".into());
    }
    Ok(n as u64)
}
impl Vm<'_> {
    fn polygon_statement(&mut self, op: &str, args: &str, v: &Values) -> Result<(), String> {
        let args = args
            .trim()
            .strip_prefix('(')
            .and_then(|s| s.strip_suffix(')'))
            .unwrap_or(args);
        let args = arguments(args)?;
        let id = polygon_channel_id(args.first().ok_or("GDL_POLYOPS_ARGUMENTS")?, v)?;
        if op == "CLOSEADDONSCOPE" {
            if args.len() != 1 || self.polygon_channels.remove(&id).is_none() {
                return Err("GDL_POLYOPS_CHANNEL".into());
            }
            return Ok(());
        }
        if args.len() < 3 {
            return Err("GDL_POLYOPS_ARGUMENTS".into());
        }
        let function = value(args[1], v)?.text()?.to_ascii_lowercase();
        let name = value(args[2], v)?.text()?.to_owned();
        let channel = self
            .polygon_channels
            .get_mut(&id)
            .ok_or("GDL_POLYOPS_CHANNEL")?;
        channel.operations += 1;
        if channel.operations > 1024 {
            return Err("GDL_POLYOPS_OPERATION_BUDGET".into());
        }
        match function.as_str() {
            "createcontainer"
            | "deletecontainer"
            | "emptycontainer"
            | "setsourcecontainer"
            | "setdestinationcontainer" => {
                if args.len() != 4 || !value(args[3], v)?.text()?.is_empty() || name.len() > 255 {
                    return Err("GDL_POLYOPS_ARGUMENTS".into());
                }
                match function.as_str() {
                    "createcontainer" => {
                        if channel.containers.len() >= 32 || channel.containers.contains_key(&name)
                        {
                            return Err("GDL_POLYOPS_CONTAINER_EXISTS_OR_LIMIT".into());
                        }
                        channel.containers.insert(name, BTreeMap::new());
                    }
                    "deletecontainer" => {
                        if channel.containers.remove(&name).is_none() {
                            return Err("GDL_POLYOPS_CONTAINER_MISSING".into());
                        }
                    }
                    "emptycontainer" => channel
                        .containers
                        .get_mut(&name)
                        .ok_or("GDL_POLYOPS_CONTAINER_MISSING")?
                        .clear(),
                    "setsourcecontainer" | "setdestinationcontainer" => {
                        if !channel.containers.contains_key(&name) {
                            return Err("GDL_POLYOPS_CONTAINER_MISSING".into());
                        }
                        if function == "setsourcecontainer" {
                            channel.source = name;
                        } else {
                            channel.destination = name;
                        }
                    }
                    _ => unreachable!(),
                }
            }
            "offsetparams" => {
                if args.len() != 5 || !name.is_empty() {
                    return Err("GDL_POLYOPS_ARGUMENTS".into());
                }
                let index = expression(args[3], v)?;
                let distance = expression(args[4], v)?;
                if index < 1. || index.fract() != 0. || index > 4096. || distance.abs() > 10000. {
                    return Err("GDL_POLYOPS_OFFSET".into());
                }
                channel.offset = Some((index as usize, distance));
            }
            "store" => {
                if args.len() != 7 && args.len() != 9 {
                    return Err("GDL_POLYOPS_STORE_ARGUMENTS".into());
                }
                let vertices = expression(args[3], v)?;
                let contours = expression(args[4], v)?;
                if vertices < 4.
                    || vertices > 65536.
                    || vertices.fract() != 0.
                    || contours < 1.
                    || contours > 4096.
                    || contours.fract() != 0.
                {
                    return Err("GDL_POLYOPS_STORE_SIZE".into());
                }
                let array = value(args[5], v)?;
                let ends = value(args[6], v)?;
                if args.len() == 9 {
                    if expression(args[7], v)? != 0. {
                        return Err("GDL_POLYOPS_EDGE_INFO_UNVERIFIED".into());
                    }
                    let infos = value(args[8], v)?;
                    for i in 1..=vertices as usize {
                        if polygon_array_number(&infos, &[i])? != 0. {
                            return Err("GDL_POLYOPS_EDGE_INFO_UNVERIFIED".into());
                        }
                    }
                }
                let mut rings = Vec::new();
                let mut begin = 1;
                for i in 1..=contours as usize {
                    let end = polygon_array_number(&ends, &[i])?;
                    if end.fract() != 0. || end < begin as f64 + 3. || end > vertices {
                        return Err("GDL_POLYOPS_CONTOUR_END".into());
                    }
                    let mut points = Vec::new();
                    for j in begin..=end as usize {
                        if polygon_array_number(&array, &[j, 3])? != 0. {
                            return Err("GDL_POLYOPS_CURVED_EDGE_UNVERIFIED".into());
                        }
                        points.push((
                            polygon_array_number(&array, &[j, 1])?,
                            polygon_array_number(&array, &[j, 2])?,
                        ));
                    }
                    if points.first() != points.last() {
                        return Err("GDL_POLYOPS_CONTOUR_NOT_CLOSED".into());
                    }
                    rings.push(geo::LineString::from(points));
                    begin = end as usize + 1;
                }
                if begin != vertices as usize + 1 {
                    return Err("GDL_POLYOPS_UNUSED_VERTICES".into());
                }
                let polygon = geo::Polygon::new(rings.remove(0), rings);
                use geo::Validation;
                if !polygon.is_valid() {
                    return Err("GDL_POLYOPS_INVALID_POLYGON".into());
                }
                let container = channel
                    .containers
                    .get_mut(&channel.source)
                    .ok_or("GDL_POLYOPS_SOURCE_MISSING")?;
                if container.len() >= 4096 || container.contains_key(&name) {
                    return Err("GDL_POLYOPS_POLYGON_EXISTS_OR_LIMIT".into());
                }
                container.insert(name, polygon);
            }
            _ => return Err(format!("GDL_POLYOPS_UNSUPPORTED_PREPARATION: {function}")),
        }
        self.polygon_memory_budget()
    }
    fn polygon_function(
        &mut self,
        name: &str,
        source: &str,
        v: &mut Values,
    ) -> Result<Value, String> {
        let start = source.find('(').ok_or("GDL_POLYOPS_ARGUMENTS")?;
        if !source.ends_with(')') {
            return Err("GDL_POLYOPS_ARGUMENTS".into());
        }
        let args = arguments(&source[start + 1..source.len() - 1])?;
        if name == "initaddonscope" {
            if args.len() != 3
                || value(args[0], v)?.text()? != "PolyOperations"
                || !value(args[1], v)?.text()?.is_empty()
                || !value(args[2], v)?.text()?.is_empty()
            {
                return Err("GDL_ADDON_EXTENSION_UNSUPPORTED".into());
            }
            if self.polygon_channels.len() >= 16 {
                return Err("GDL_POLYOPS_CHANNEL_BUDGET".into());
            }
            let id = self.next_polygon_channel;
            self.next_polygon_channel += 1;
            self.polygon_channels.insert(id, PolygonChannel::default());
            return Ok(Value::Number(id as f64));
        }
        if args.len() != 4 {
            return Err("GDL_POLYOPS_CALL_ARGUMENTS".into());
        }
        let id = polygon_channel_id(args[0], v)?;
        let function = value(args[1], v)?.text()?.to_ascii_lowercase();
        let parameter = value(args[2], v)?.text()?.to_owned();
        let channel = self
            .polygon_channels
            .get_mut(&id)
            .ok_or("GDL_POLYOPS_CHANNEL")?;
        channel.operations += 1;
        if channel.operations > 1024 {
            return Err("GDL_POLYOPS_OPERATION_BUDGET".into());
        }
        let result = match function.as_str() {
            "getsourcepolygons" | "getdestinationpolygons" => {
                if !parameter.is_empty() {
                    return Err("GDL_POLYOPS_ARGUMENTS".into());
                }
                let container = if function == "getsourcepolygons" {
                    &channel.source
                } else {
                    &channel.destination
                };
                channel
                    .containers
                    .get(container)
                    .ok_or("GDL_POLYOPS_CONTAINER_MISSING")?
                    .keys()
                    .cloned()
                    .map(Value::Text)
                    .collect::<Vec<_>>()
            }
            "resizecontour" | "copypolygon" => {
                let polygon = channel
                    .containers
                    .get(&channel.source)
                    .and_then(|c| c.get(&parameter))
                    .ok_or("GDL_POLYOPS_SOURCE_POLYGON_MISSING")?
                    .clone();
                let polygons = if function == "copypolygon" {
                    geo::MultiPolygon::new(vec![polygon])
                } else {
                    let (index, distance) = channel.offset.ok_or("GDL_POLYOPS_OFFSET_NOT_SET")?;
                    resize_polygon_contour(&polygon, index, distance)?
                };
                let destination = channel
                    .containers
                    .get_mut(&channel.destination)
                    .ok_or("GDL_POLYOPS_DESTINATION_MISSING")?;
                if destination.len() + polygons.0.len() > 4096 {
                    return Err("GDL_POLYOPS_POLYGON_BUDGET".into());
                }
                let mut names = Vec::new();
                for p in polygons {
                    channel.next_result += 1;
                    let name = format!("resPolygon{}", channel.next_result);
                    destination.insert(name.clone(), p);
                    names.push(Value::Text(name));
                }
                names
            }
            "getvertices" | "getcontourends" => {
                let polygon = channel
                    .containers
                    .get(&channel.destination)
                    .and_then(|c| c.get(&parameter))
                    .ok_or("GDL_POLYOPS_DESTINATION_POLYGON_MISSING")?;
                let mut result = Vec::new();
                let mut end = 0;
                for ring in std::iter::once(polygon.exterior()).chain(polygon.interiors()) {
                    if function == "getvertices" {
                        for p in &ring.0 {
                            result.extend([
                                Value::Number(p.x),
                                Value::Number(p.y),
                                Value::Number(0.),
                            ]);
                        }
                    } else {
                        end += ring.0.len();
                        result.push(Value::Number(end as f64));
                    }
                }
                result
            }
            _ => return Err(format!("GDL_POLYOPS_UNSUPPORTED_FUNCTION: {function}")),
        };
        if result.len() > 65536 {
            return Err("GDL_POLYOPS_ARRAY_BUDGET".into());
        }
        let count = result.len();
        set_variable(v, args[3], polygon_array(result))?;
        self.polygon_memory_budget()?;
        Ok(Value::Number(count as f64))
    }
    fn polygon_memory_budget(&self) -> Result<(), String> {
        let mut polygons = 0;
        let mut vertices = 0;
        for channel in self.polygon_channels.values() {
            for container in channel.containers.values() {
                for polygon in container.values() {
                    polygons += 1;
                    vertices += polygon.exterior().0.len()
                        + polygon.interiors().iter().map(|r| r.0.len()).sum::<usize>();
                }
            }
        }
        if polygons > 128 || vertices > 65536 {
            return Err("GDL_POLYOPS_MEMORY_BUDGET".into());
        }
        Ok(())
    }
}
fn resize_polygon_contour(
    polygon: &geo::Polygon,
    index: usize,
    distance: f64,
) -> Result<geo::MultiPolygon, String> {
    use geo::algorithm::buffer::{BufferStyle, LineJoin};
    use geo::{BooleanOps, Buffer, Validation};
    if index < 1 || index > polygon.interiors().len() + 1 {
        return Err("GDL_POLYOPS_CONTOUR_INDEX".into());
    }
    let buffer = |ring: &geo::LineString| {
        geo::Polygon::new(ring.clone(), Vec::new())
            .buffer_with_style(BufferStyle::new(distance).line_join(LineJoin::Miter(100.)))
    };
    let mut result = if index == 1 {
        buffer(polygon.exterior())
    } else {
        geo::MultiPolygon::new(vec![geo::Polygon::new(
            polygon.exterior().clone(),
            Vec::new(),
        )])
    };
    for (i, ring) in polygon.interiors().iter().enumerate() {
        let hole = if index == i + 2 {
            buffer(ring)
        } else {
            geo::MultiPolygon::new(vec![geo::Polygon::new(ring.clone(), Vec::new())])
        };
        result = result.difference(&hole);
    }
    if !result.is_valid() {
        return Err("GDL_POLYOPS_INVALID_RESULT".into());
    }
    Ok(result)
}
