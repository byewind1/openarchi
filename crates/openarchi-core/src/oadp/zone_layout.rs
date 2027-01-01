//! `oa_propose_zone_layout`: deterministic, read-only rule engine that turns a
//! ProgramGraph into 2-3 editable orthogonal Zone layout proposals.
//! No LLM, no model mutation, no random numbers; identical input yields identical output.

use crate::editor::Editor;
use crate::oadp::SteeringError;
use crate::program::{ProgramGraph, ProgramRelation, ProgramSpace, RelationKind, StoryScope};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const EPS: f64 = 1e-3;
const MAX_SPACES: usize = 64;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProposeZoneLayoutParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub story: Option<u32>,
    #[serde(default)]
    pub origin: Option<[f64; 2]>,
    #[serde(default)]
    pub max_candidates: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strategy {
    FlowAdjacency,
    OrientationBands,
    AreaBalanced,
}

impl Strategy {
    fn name(self) -> &'static str {
        match self {
            Self::FlowAdjacency => "flow_adjacency",
            Self::OrientationBands => "orientation_bands",
            Self::AreaBalanced => "area_balanced",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Rect {
    fn width(&self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }
    fn depth(&self) -> f64 {
        (self.y1 - self.y0).max(0.0)
    }
    fn area(&self) -> f64 {
        self.width() * self.depth()
    }
    fn outline(&self) -> Vec<[f64; 2]> {
        vec![
            [round3(self.x0), round3(self.y0)],
            [round3(self.x1), round3(self.y0)],
            [round3(self.x1), round3(self.y1)],
            [round3(self.x0), round3(self.y1)],
        ]
    }
    fn actual_area(&self, outline: &[[f64; 2]]) -> f64 {
        if outline.len() < 3 {
            return 0.0;
        }
        let mut sum = 0.0;
        for i in 0..outline.len() {
            let a = outline[i];
            let b = outline[(i + 1) % outline.len()];
            sum += a[0] * b[1] - b[0] * a[1];
        }
        (sum * 0.5).abs()
    }
    fn touches_edge(&self, side: char, board: Rect) -> bool {
        match side {
            'N' => (self.y1 - board.y1).abs() <= EPS,
            'S' => (self.y0 - board.y0).abs() <= EPS,
            'E' => (self.x1 - board.x1).abs() <= EPS,
            'W' => (self.x0 - board.x0).abs() <= EPS,
            _ => false,
        }
    }
}
fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}
fn rects_share_edge(a: &Rect, b: &Rect) -> bool {
    let x_overlap = (a.x1.min(b.x1) - a.x0.max(b.x0)).max(0.0);
    let y_overlap = (a.y1.min(b.y1) - a.y0.max(b.y0)).max(0.0);
    (a.x1 - b.x0).abs() <= EPS && y_overlap > EPS
        || (b.x1 - a.x0).abs() <= EPS && y_overlap > EPS
        || (a.y1 - b.y0).abs() <= EPS && x_overlap > EPS
        || (b.y1 - a.y0).abs() <= EPS && x_overlap > EPS
}

#[derive(Clone, Debug)]
struct SpaceInput {
    key: String,
    label: String,
    category: String,
    target_area: f64,
    tolerance_pct: f64,
    min_width: Option<f64>,
    max_aspect: Option<f64>,
    orientations: Vec<char>,
    height: f64,
}

fn normalize_orientation(raw: &str) -> Option<char> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "n" | "north" => Some('N'),
        "s" | "south" => Some('S'),
        "e" | "east" => Some('E'),
        "w" | "west" => Some('W'),
        _ => None,
    }
}

fn orientation_list(space: &ProgramSpace) -> Vec<char> {
    let mut out = Vec::new();
    for raw in &space.preferred_orientation {
        if let Some(side) = normalize_orientation(raw)
            && !out.contains(&side)
        {
            out.push(side);
        }
    }
    out
}

fn validate_program(
    project: &crate::model::Project,
    graph: &ProgramGraph,
    story: u32,
) -> Result<Vec<SpaceInput>, SteeringError> {
    graph
        .validate_consistency(project.stories.len(), None)
        .map_err(|err| {
            SteeringError::new(err.code, err.message, err.suggested_fix)
                .with_constraint(err.constraint)
                .with_entities(err.entities)
                .with_measure(err.measured, err.limit)
        })?;
    if !project.stories.iter().any(|s| s.id == story) {
        return Err(SteeringError::new(
            "STORY_NOT_FOUND",
            format!("Story {story} does not exist in project"),
            "Pass a valid story id from oa_inspect_design_context",
        ));
    }
    let mut spaces = Vec::new();
    for space in &graph.spaces {
        let in_story = match space.story {
            StoryScope::Story(id) => id == story,
            StoryScope::All => true,
        };
        if !in_story {
            continue;
        }
        if space.label.trim().is_empty() || space.category.trim().is_empty() {
            return Err(SteeringError::new(
                "PROGRAM_SPACE_EMPTY_LABEL",
                format!(
                    "Program space {:?} needs a non-empty label and category",
                    space.key
                ),
                "Define label and category for every ProgramSpace before proposing zones",
            )
            .with_entities(vec![space.key.clone()]));
        }
        spaces.push(SpaceInput {
            key: space.key.clone(),
            label: space.label.clone(),
            category: space.category.clone(),
            target_area: space.area_target_m2,
            tolerance_pct: space.area_tolerance_pct,
            min_width: space.min_width_m,
            max_aspect: space.max_aspect_ratio,
            orientations: orientation_list(space),
            height: space.ceiling_min_m.unwrap_or(3.0).clamp(0.01, 100.0),
        });
    }
    if spaces.is_empty() {
        return Err(SteeringError::new(
            "NO_PROGRAM_SPACES",
            format!("ProgramGraph has no spaces on story {story}"),
            "Define ProgramGraph spaces for this story with oa_define_program_graph first",
        ));
    }
    if spaces.len() > MAX_SPACES {
        return Err(SteeringError::new(
            "PROGRAM_GRAPH_TOO_LARGE",
            format!(
                "{} spaces on story {story} exceed deterministic proposal limit {MAX_SPACES}",
                spaces.len()
            ),
            "Group small rooms or split the program into fewer spaces",
        ));
    }
    spaces.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(spaces)
}

fn flow_order(spaces: &[SpaceInput], relations: &[ProgramRelation]) -> Vec<String> {
    let keys: BTreeSet<String> = spaces.iter().map(|s| s.key.clone()).collect();
    let mut edges: BTreeMap<String, Vec<(u8, String)>> = BTreeMap::new();
    for rel in relations {
        if !keys.contains(&rel.from) || !keys.contains(&rel.to) || rel.from == rel.to {
            continue;
        }
        let rank = match rel.kind {
            RelationKind::Flow => 0u8,
            RelationKind::Adjacent => 1u8,
            RelationKind::Separated => 3u8,
        };
        edges
            .entry(rel.from.clone())
            .or_default()
            .push((rank, rel.to.clone()));
        edges
            .entry(rel.to.clone())
            .or_default()
            .push((rank, rel.from.clone()));
    }
    for list in edges.values_mut() {
        list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        list.dedup();
    }
    let mut start = spaces
        .iter()
        .filter(|s| {
            let c = s.category.to_ascii_lowercase();
            c == "public" || c == "entry" || c == "circulation" || c == "lobby"
        })
        .map(|s| s.key.clone())
        .min()
        .or_else(|| spaces.first().map(|s| s.key.clone()))
        .unwrap_or_default();
    let mut order = Vec::new();
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(start.clone());
    visited.insert(start.clone());
    while let Some(key) = queue.pop_front() {
        order.push(key.clone());
        if let Some(neighbors) = edges.get(&key) {
            for (_, next) in neighbors {
                if visited.insert(next.clone()) {
                    queue.push_back(next.clone());
                }
            }
        }
    }
    for key in keys {
        if visited.insert(key.clone()) {
            order.push(key);
        }
    }
    if let Some(pos) = order.iter().position(|k| k == &start) {
        let _ = pos;
    }
    start.clear();
    order
}

fn slice_rect(rect: Rect, areas: &[f64]) -> Vec<Rect> {
    if areas.is_empty() {
        return Vec::new();
    }
    let total: f64 = areas.iter().sum();
    if total <= 0.0 {
        return vec![rect; areas.len()];
    }
    let mut out = Vec::with_capacity(areas.len());
    let mut remaining = rect;
    let mut remaining_area = total;
    for (index, area) in areas.iter().enumerate() {
        if index + 1 == areas.len() || remaining_area <= 1e-9 {
            out.push(remaining);
            break;
        }
        let fraction = (area / remaining_area).clamp(0.0, 1.0);
        if remaining.width() >= remaining.depth() {
            let cut = remaining.x0 + remaining.width() * fraction;
            out.push(Rect {
                x0: remaining.x0,
                y0: remaining.y0,
                x1: cut,
                y1: remaining.y1,
            });
            remaining.x0 = cut;
        } else {
            let cut = remaining.y0 + remaining.depth() * fraction;
            out.push(Rect {
                x0: remaining.x0,
                y0: remaining.y0,
                x1: remaining.x1,
                y1: cut,
            });
            remaining.y0 = cut;
        }
        remaining_area -= area;
    }
    out
}

fn layout_flow(
    spaces: &[SpaceInput],
    relations: &[ProgramRelation],
    board: Rect,
) -> Vec<(String, Rect)> {
    let order = flow_order(spaces, relations);
    let by_key: BTreeMap<&str, &SpaceInput> = spaces.iter().map(|s| (s.key.as_str(), s)).collect();
    // Sequential strips along the longer remaining side keep consecutive flow spaces adjacent.
    let mut rects = Vec::new();
    let mut remaining = board;
    let mut remaining_area: f64 = spaces.iter().map(|s| s.target_area).sum();
    for (index, key) in order.iter().enumerate() {
        let Some(space) = by_key.get(key.as_str()) else {
            continue;
        };
        let rect = if index + 1 == order.len() || remaining_area <= 1e-9 {
            remaining
        } else {
            let fraction = (space.target_area / remaining_area).clamp(0.0, 1.0);
            if remaining.width() >= remaining.depth() {
                let cut = remaining.x0 + remaining.width() * fraction;
                let strip = Rect {
                    x0: remaining.x0,
                    y0: remaining.y0,
                    x1: cut,
                    y1: remaining.y1,
                };
                remaining.x0 = cut;
                strip
            } else {
                let cut = remaining.y0 + remaining.depth() * fraction;
                let strip = Rect {
                    x0: remaining.x0,
                    y0: remaining.y0,
                    x1: remaining.x1,
                    y1: cut,
                };
                remaining.y0 = cut;
                strip
            }
        };
        remaining_area -= space.target_area;
        rects.push((key.clone(), rect));
    }
    rects
}

fn layout_orientation(spaces: &[SpaceInput], board: Rect) -> Vec<(String, Rect)> {
    let mut groups: BTreeMap<char, Vec<&SpaceInput>> = BTreeMap::new();
    let mut center: Vec<&SpaceInput> = Vec::new();
    for space in spaces {
        if let Some(side) = space.orientations.first().copied() {
            groups.entry(side).or_default().push(space);
        } else {
            center.push(space);
        }
    }
    for list in groups.values_mut() {
        list.sort_by(|a, b| a.key.cmp(&b.key));
    }
    center.sort_by(|a, b| a.key.cmp(&b.key));
    let mut remaining = board;
    let mut out = Vec::new();
    for side in ['N', 'S', 'E', 'W'] {
        let Some(list) = groups.get(&side) else {
            continue;
        };
        if list.is_empty() {
            continue;
        }
        let group_area: f64 = list.iter().map(|s| s.target_area).sum();
        if group_area <= 0.0 || remaining.width() <= EPS || remaining.depth() <= EPS {
            continue;
        }
        let strip = match side {
            'N' => {
                let depth = (group_area / remaining.width().max(EPS)).clamp(0.0, remaining.depth());
                let strip = Rect {
                    x0: remaining.x0,
                    y0: remaining.y1 - depth,
                    x1: remaining.x1,
                    y1: remaining.y1,
                };
                remaining.y1 -= depth;
                strip
            }
            'S' => {
                let depth = (group_area / remaining.width().max(EPS)).clamp(0.0, remaining.depth());
                let strip = Rect {
                    x0: remaining.x0,
                    y0: remaining.y0,
                    x1: remaining.x1,
                    y1: remaining.y0 + depth,
                };
                remaining.y0 += depth;
                strip
            }
            'E' => {
                let width = (group_area / remaining.depth().max(EPS)).clamp(0.0, remaining.width());
                let strip = Rect {
                    x0: remaining.x1 - width,
                    y0: remaining.y0,
                    x1: remaining.x1,
                    y1: remaining.y1,
                };
                remaining.x1 -= width;
                strip
            }
            _ => {
                let width = (group_area / remaining.depth().max(EPS)).clamp(0.0, remaining.width());
                let strip = Rect {
                    x0: remaining.x0,
                    y0: remaining.y0,
                    x1: remaining.x0 + width,
                    y1: remaining.y1,
                };
                remaining.x0 += width;
                strip
            }
        };
        let areas: Vec<f64> = list.iter().map(|s| s.target_area).collect();
        for ((space, rect)) in list.iter().zip(slice_rect(strip, &areas)) {
            out.push((space.key.clone(), rect));
        }
    }
    if !center.is_empty() {
        let areas: Vec<f64> = center.iter().map(|s| s.target_area).collect();
        for (space, rect) in center.iter().zip(slice_rect(remaining, &areas)) {
            out.push((space.key.clone(), rect));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn split_balanced(list: &[&SpaceInput], rect: Rect) -> Vec<(String, Rect)> {
    if list.is_empty() {
        return Vec::new();
    }
    if list.len() == 1 {
        return vec![(list[0].key.clone(), rect)];
    }
    let total: f64 = list.iter().map(|s| s.target_area).sum();
    let mut split = 1usize;
    let mut best = f64::INFINITY;
    let mut prefix = list[0].target_area;
    for index in 1..list.len() {
        let diff = (prefix - (total - prefix)).abs();
        if diff < best {
            best = diff;
            split = index;
        }
        prefix += list[index].target_area;
    }
    let left_area: f64 = list[..split].iter().map(|s| s.target_area).sum();
    let fraction = if total > 0.0 {
        (left_area / total).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let (left_rect, right_rect) = if rect.width() >= rect.depth() {
        let cut = rect.x0 + rect.width() * fraction;
        (
            Rect {
                x0: rect.x0,
                y0: rect.y0,
                x1: cut,
                y1: rect.y1,
            },
            Rect {
                x0: cut,
                y0: rect.y0,
                x1: rect.x1,
                y1: rect.y1,
            },
        )
    } else {
        let cut = rect.y0 + rect.depth() * fraction;
        (
            Rect {
                x0: rect.x0,
                y0: rect.y0,
                x1: rect.x1,
                y1: cut,
            },
            Rect {
                x0: rect.x0,
                y0: cut,
                x1: rect.x1,
                y1: rect.y1,
            },
        )
    };
    let mut out = split_balanced(&list[..split], left_rect);
    out.extend(split_balanced(&list[split..], right_rect));
    out
}

fn layout_balanced(spaces: &[SpaceInput], board: Rect) -> Vec<(String, Rect)> {
    let mut sorted: Vec<&SpaceInput> = spaces.iter().collect();
    sorted.sort_by(|a, b| {
        b.target_area
            .total_cmp(&a.target_area)
            .then_with(|| a.key.cmp(&b.key))
    });
    let mut out = split_balanced(&sorted, board);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn propose_candidate(
    spaces: &[SpaceInput],
    relations: &[ProgramRelation],
    story: u32,
    strategy: Strategy,
    aspect: f64,
    origin: [f64; 2],
) -> Value {
    let total_area: f64 = spaces.iter().map(|s| s.target_area).sum();
    let width = (total_area * aspect).sqrt();
    let depth = total_area / width;
    let board = Rect {
        x0: origin[0],
        y0: origin[1],
        x1: origin[0] + width,
        y1: origin[1] + depth,
    };
    let layout = match strategy {
        Strategy::FlowAdjacency => layout_flow(spaces, relations, board),
        Strategy::OrientationBands => layout_orientation(spaces, board),
        Strategy::AreaBalanced => layout_balanced(spaces, board),
    };
    let rect_by_key: BTreeMap<&str, Rect> = layout.iter().map(|(k, r)| (k.as_str(), *r)).collect();
    let input_by_key: BTreeMap<&str, &SpaceInput> =
        spaces.iter().map(|s| (s.key.as_str(), s)).collect();
    let mut zones = Vec::new();
    let mut within_count = 0usize;
    let mut constraint_pass = 0usize;
    let mut orientation_satisfied = 0usize;
    let mut violations = Vec::new();
    for (key, rect) in &layout {
        let Some(space) = input_by_key.get(key.as_str()) else {
            continue;
        };
        let outline = rect.outline();
        let area = rect.actual_area(&outline);
        let delta = area - space.target_area;
        let tolerance_ok = if space.target_area > 0.0 {
            (delta.abs() / space.target_area * 100.0) <= space.tolerance_pct + 1e-6
        } else {
            false
        };
        if tolerance_ok {
            within_count += 1;
        } else {
            violations.push(format!("area_out_of_tolerance:{key}"));
        }
        let min_width_ok = space
            .min_width
            .is_none_or(|w| rect.width().min(rect.depth()) + EPS >= w);
        let max_aspect_ok = space.max_aspect.is_none_or(|m| {
            let ratio = if rect.width().min(rect.depth()) > EPS {
                rect.width().max(rect.depth()) / rect.width().min(rect.depth())
            } else {
                f64::INFINITY
            };
            ratio <= m + EPS
        });
        if min_width_ok && max_aspect_ok {
            constraint_pass += 1;
        } else if !min_width_ok {
            violations.push(format!("min_width_violation:{key}"));
        } else {
            violations.push(format!("max_aspect_violation:{key}"));
        }
        let orientation_ok = space
            .orientations
            .iter()
            .all(|side| rect.touches_edge(*side, board));
        if orientation_ok && !space.orientations.is_empty() {
            orientation_satisfied += 1;
        } else if !orientation_ok {
            violations.push(format!("orientation_preference_missed:{key}"));
        }
        zones.push(json!({
            "key": space.key,
            "label": space.label,
            "category": space.category,
            "purpose": space.category,
            "story": story,
            "outline": outline,
            "area_m2": round3(area),
            "target_area_m2": space.target_area,
            "area_delta_m2": round3(delta),
            "area_within_tolerance": tolerance_ok,
            "height_m": space.height,
            "min_width_ok": min_width_ok,
            "max_aspect_ok": max_aspect_ok,
            "orientation_satisfied": orientation_ok,
        }));
    }
    let selected_relations: Vec<&ProgramRelation> = relations
        .iter()
        .filter(|r| {
            rect_by_key.contains_key(r.from.as_str()) && rect_by_key.contains_key(r.to.as_str())
        })
        .collect();
    let mut required_total = 0usize;
    let mut required_ok = 0usize;
    let mut separated_total = 0usize;
    let mut separated_ok = 0usize;
    for rel in selected_relations {
        let Some(a) = rect_by_key.get(rel.from.as_str()) else {
            continue;
        };
        let Some(b) = rect_by_key.get(rel.to.as_str()) else {
            continue;
        };
        let shares = rects_share_edge(a, b);
        match rel.kind {
            RelationKind::Flow | RelationKind::Adjacent => {
                if rel.required {
                    required_total += 1;
                    if shares {
                        required_ok += 1;
                    } else {
                        violations.push(format!(
                            "required_{}_not_adjacent:{}->{}",
                            if rel.kind == RelationKind::Flow {
                                "flow"
                            } else {
                                "adjacent"
                            },
                            rel.from,
                            rel.to
                        ));
                    }
                }
            }
            RelationKind::Separated => {
                if rel.required {
                    separated_total += 1;
                    if !shares {
                        separated_ok += 1;
                    } else {
                        violations
                            .push(format!("required_separated_touch:{}->{}", rel.from, rel.to));
                    }
                }
            }
        }
    }
    let n = spaces.len().max(1) as f64;
    let area_score = 35.0 * (within_count as f64 / n);
    let constraint_score = 15.0 * (constraint_pass as f64 / n);
    let oriented_spaces = spaces.iter().filter(|s| !s.orientations.is_empty()).count();
    let orientation_score = if oriented_spaces == 0 {
        20.0
    } else {
        20.0 * (orientation_satisfied as f64 / oriented_spaces as f64)
    };
    let adjacency_score = if required_total == 0 {
        20.0
    } else {
        20.0 * (required_ok as f64 / required_total as f64)
    };
    let separated_score = if separated_total == 0 {
        10.0
    } else {
        10.0 * (separated_ok as f64 / separated_total as f64)
    };
    let score =
        (area_score + constraint_score + orientation_score + adjacency_score + separated_score)
            .round()
            .clamp(0.0, 100.0) as u32;
    json!({
        "candidate_id": format!("candidate_{}_{}", match strategy { Strategy::FlowAdjacency => 1, Strategy::OrientationBands => 2, Strategy::AreaBalanced => 3 }, strategy.name()),
        "strategy": strategy.name(),
        "score": score,
        "board": {"origin": origin, "width_m": round3(width), "depth_m": round3(depth), "area_m2": round3(board.area())},
        "zone_count": zones.len(),
        "area_tolerance_pass_all": within_count == spaces.len(),
        "required_adjacency_satisfied": required_ok,
        "required_adjacency_total": required_total,
        "required_separated_satisfied": separated_ok,
        "required_separated_total": separated_total,
        "orientation_preferences_satisfied": orientation_satisfied,
        "orientation_preference_count": oriented_spaces,
        "violations": violations,
        "zones": zones,
    })
}

pub fn propose_zone_layout(
    editor: &Editor,
    params: &ProposeZoneLayoutParams,
) -> Result<Value, SteeringError> {
    let graph = &editor.project.program_graph;
    if graph.spaces.is_empty() {
        return Err(SteeringError::new(
            "PROGRAM_GRAPH_EMPTY",
            "ProgramGraph has no spaces to lay out",
            "Define ProgramGraph spaces with oa_define_program_graph first",
        ));
    }
    let story = params
        .story
        .or_else(|| {
            graph.spaces.first().and_then(|s| match s.story {
                StoryScope::Story(id) => Some(id),
                StoryScope::All => None,
            })
        })
        .unwrap_or_else(|| editor.project.stories.first().map_or(0, |s| s.id));
    let origin = params.origin.unwrap_or([0.0, 0.0]);
    if origin.iter().any(|v| !v.is_finite() || v.abs() > 100_000.0) {
        return Err(SteeringError::new(
            "INVALID_LAYOUT_ORIGIN",
            format!("origin {origin:?} must be finite and within +/-100000 m"),
            "Pass an explicit finite [x,y] origin in project metres, or omit it",
        ));
    }
    let spaces = validate_program(&editor.project, graph, story)?;
    let max_candidates = params.max_candidates.unwrap_or(3).clamp(2, 3);
    let strategies = [
        (Strategy::FlowAdjacency, 1.4),
        (Strategy::OrientationBands, 1.1),
        (Strategy::AreaBalanced, 0.85),
    ];
    let candidates: Vec<Value> = strategies
        .iter()
        .take(max_candidates)
        .map(|(strategy, aspect)| {
            propose_candidate(&spaces, &graph.relations, story, *strategy, *aspect, origin)
        })
        .collect();
    Ok(json!({
        "status": "proposed",
        "revision": editor.revision,
        "story": story,
        "deterministic": true,
        "llm_used": false,
        "candidate_count": candidates.len(),
        "space_count": spaces.len(),
        "target_area_sum_m2": round3(spaces.iter().map(|s| s.target_area).sum()),
        "candidates": candidates,
        "notice": "Deterministic orthogonal proposals only; not an approved layout, code compliance verdict or automatic model write. Apply a chosen candidate as editable Zones through a normal model change.",
    }))
}
