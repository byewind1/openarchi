//! Live model schedule tables rendered as 1:1 paper-millimetre vector scenes.
//! Every quantity is recomputed from the same derived geometry sources as
//! `query_schedule`; nothing is cached into a second editable model.
use super::*;
use crate::model::Project;
use crate::schedule::{ScheduleDefinition, ScheduleTable};

/// 1 model metre maps to 1000 paper millimetres at `scale = 1`.
pub const SCALE: u32 = 1;
/// Printable A3 landscape area (400 × 277 mm) expressed in model metres.
pub const CROP_M: [f64; 4] = [0.0, 0.0, 0.400, 0.277];
/// Fixed rows per page: pagination is explicit, never a silent truncation.
pub const ROWS_PER_PAGE: usize = 40;

const SHEET_W_MM: f64 = 400.0;
const SHEET_H_MM: f64 = 277.0;
/// Column widths in paper millimetres (sum = 400 mm printable width):
/// kind 55 / story 45 / name 110 / length 60 / area 65 / volume 65.
const COLUMN_WIDTHS_MM: [f64; 6] = [55.0, 45.0, 110.0, 60.0, 65.0, 65.0];
const HEADERS: [&str; 6] = ["类型", "楼层", "名称", "长度 (m)", "面积 (m²)", "体积 (m³)"];

const TITLE_Y_MM: f64 = 4.0;
const TITLE_H_MM: f64 = 7.0;
const HEADER_Y_MM: f64 = 11.0;
const HEADER_H_MM: f64 = 6.5;
const ROWS_Y_MM: f64 = 17.5;
const ROW_H_MM: f64 = 5.8;
const TOTALS_H_MM: f64 = 6.5;
const CELL_PAD_MM: f64 = 3.0;

const TITLE_FONT_MM: f64 = 3.4;
const HEADER_FONT_MM: f64 = 2.8;
const CELL_FONT_MM: f64 = 2.6;
const TOTALS_FONT_MM: f64 = 2.7;
const HINT_FONT_MM: f64 = 2.5;

const HEADER_FILL_RGB: [u8; 3] = [232, 232, 232];
const TITLE_FILL_RGB: [u8; 3] = [248, 248, 248];
const ZEBRA_FILL_RGB: [u8; 3] = [246, 246, 246];
const TOTALS_FILL_RGB: [u8; 3] = [240, 240, 240];
const GRID_RGB: [u8; 3] = [150, 150, 150];
const GRID_WIDTH_MM: f64 = 0.12;
const STRONG_RGB: [u8; 3] = [60, 60, 60];
const STRONG_WIDTH_MM: f64 = 0.30;
const TEXT_RGB: [u8; 3] = [25, 25, 25];
const HEADER_TEXT_RGB: [u8; 3] = [30, 30, 30];
const HINT_RGB: [u8; 3] = [150, 45, 20];

/// Paper millimetres (origin at the printable top-left, Y down) to scene metres.
fn mm_point(x_mm: f64, y_top_mm: f64) -> [f64; 2] {
    [x_mm * 0.001, (SHEET_H_MM - y_top_mm) * 0.001]
}

fn font_height_m(font_mm: f64) -> f64 {
    font_mm * 0.001
}

/// Approximate baseline offset below a cell's vertical centre for LeftBottom /
/// RightBottom anchors; centred cells use the bundled font's real glyph bounds.
fn baseline_y(center_y_mm: f64, font_mm: f64) -> f64 {
    center_y_mm + font_mm * 0.36
}

fn text_left(x_mm: f64, baseline_mm: f64, text: String, font_mm: f64, color: [u8; 3]) -> Primitive {
    Primitive::Text {
        position_m: mm_point(x_mm, baseline_mm),
        text,
        height_m: font_height_m(font_mm),
        angle_degrees: 0.,
        width_factor: 1.,
        anchor: crate::annotation::TextAnchor::LeftBottom,
        color,
        clip_polygon_m: None,
    }
}

fn text_center(
    center_x_mm: f64,
    center_y_mm: f64,
    text: String,
    font_mm: f64,
    color: [u8; 3],
) -> Primitive {
    Primitive::Text {
        position_m: mm_point(center_x_mm, center_y_mm),
        text,
        height_m: font_height_m(font_mm),
        angle_degrees: 0.,
        width_factor: 1.,
        anchor: crate::annotation::TextAnchor::Center,
        color,
        clip_polygon_m: None,
    }
}

fn text_right(
    right_x_mm: f64,
    baseline_mm: f64,
    text: String,
    font_mm: f64,
    color: [u8; 3],
) -> Primitive {
    Primitive::Text {
        position_m: mm_point(right_x_mm, baseline_mm),
        text,
        height_m: font_height_m(font_mm),
        angle_degrees: 0.,
        width_factor: 1.,
        anchor: crate::annotation::TextAnchor::RightBottom,
        color,
        clip_polygon_m: None,
    }
}

fn fill_rect(x0: f64, y0: f64, x1: f64, y1: f64, rgb: [u8; 3]) -> Primitive {
    Primitive::Path {
        rings: vec![vec![
            mm_point(x0, y0),
            mm_point(x1, y0),
            mm_point(x1, y1),
            mm_point(x0, y1),
        ]],
        closed: true,
        line_rgb: rgb,
        line_width_mm: 0.0,
        fill_rgb: Some(rgb),
        clip_polygon_m: None,
    }
}

fn line_group(rings: Vec<Vec<[f64; 2]>>, rgb: [u8; 3], width_mm: f64) -> Option<Primitive> {
    (!rings.is_empty()).then_some(Primitive::Path {
        rings,
        closed: false,
        line_rgb: rgb,
        line_width_mm: width_mm,
        fill_rgb: None,
        clip_polygon_m: None,
    })
}

fn column_bounds() -> [f64; 7] {
    let mut bounds = [0.0; 7];
    for (index, width) in COLUMN_WIDTHS_MM.iter().enumerate() {
        bounds[index + 1] = bounds[index] + width;
    }
    bounds
}

/// Conservative display width in paper millimetres for truncation decisions.
fn text_width_mm(text: &str, font_mm: f64) -> f64 {
    text.chars()
        .map(|c| match c {
            ' ' => 0.33,
            c if c.is_ascii() => 0.62,
            _ => 1.0,
        })
        .sum::<f64>()
        * font_mm
}

/// Fit one cell string into a column; an explicit ellipsis marks any cut so
/// the table never silently loses characters.
fn fit_text(text: &str, max_mm: f64, font_mm: f64) -> (String, bool) {
    if text_width_mm(text, font_mm) <= max_mm {
        return (text.to_owned(), false);
    }
    let mut fitted = String::new();
    let mut width = text_width_mm("…", font_mm);
    for ch in text.chars() {
        let glyph = ch.to_string();
        let glyph_width = text_width_mm(&glyph, font_mm);
        if width + glyph_width > max_mm {
            break;
        }
        fitted.push(ch);
        width += glyph_width;
    }
    fitted.push('…');
    (fitted, true)
}

/// Chinese display labels for canonical element kinds; unknown kinds stay as-is.
fn kind_label(kind: &str) -> &str {
    match kind {
        "GSM object" => "GSM对象",
        "Concept mass" => "概念体量",
        "Wall" => "墙",
        "Slab" => "楼板",
        "Column" => "柱",
        "Beam" => "梁",
        "Railing" => "栏杆",
        "Morph" => "形体",
        "Lamp" => "灯具",
        "Curtain Wall" => "幕墙",
        "Void Opening" => "空洞口",
        "Wall End" => "墙端",
        "Corner-Window" => "转角窗",
        "Skylight" => "天窗",
        "Mesh" => "网格地形",
        "Shell" => "壳体",
        "Spline" => "样条",
        "Grid Element" => "轴网",
        "Dimension" => "尺寸标注",
        "Level Dimension" => "标高标注",
        "Radial Dimension" => "半径标注",
        "Angle Dimension" => "角度标注",
        "Label" => "标签",
        "Roof" => "屋顶",
        "Stair" => "楼梯",
        "Ramp" => "坡道",
        "Polyline" => "多段线",
        "Drafting primitive" => "绘图图元",
        "Zone" => "区域",
        "Door" => "门",
        "Window" => "窗",
        other => other,
    }
}

fn format_quantity(value: Option<f64>) -> String {
    match value {
        Some(value) if value.is_finite() => {
            if value.abs() < 0.0005 {
                "0.000".into()
            } else {
                format!("{value:.3}")
            }
        }
        _ => "-".into(),
    }
}

fn page_count(table: &ScheduleTable) -> usize {
    table.rows.len().div_ceil(ROWS_PER_PAGE).max(1)
}

fn story_names(project: &Project) -> std::collections::BTreeMap<u32, String> {
    project
        .stories
        .iter()
        .map(|story| (story.id, story.name.clone()))
        .collect()
}

fn scene_fingerprint(
    definition: &ScheduleDefinition,
    table: &ScheduleTable,
    page: u32,
    stories: &std::collections::BTreeMap<u32, String>,
) -> Result<String, String> {
    hash(&json!({
        "schedule_capture_version": 1,
        "definition": definition,
        "table": table,
        "stories": stories,
        "page_index": page,
    }))
}

fn definition_and_table<'a>(
    project: &'a Project,
    schedule_name: &str,
) -> Result<(&'a ScheduleDefinition, ScheduleTable), String> {
    let wanted = schedule_name.trim();
    let definition = project
        .schedules
        .iter()
        .find(|d| d.name.trim() == wanted)
        .ok_or_else(|| format!("Schedule '{wanted}' is missing"))?;
    let table = table_for_project(project, definition)?;
    Ok((definition, table))
}

/// Live table evaluation for callers that only have the authoritative project
/// (publication capture, fingerprinting). Mirrors `query_schedule` exactly:
/// same element ordering, same geometry batch, same quantity projection.
pub fn table_for_project(
    project: &Project,
    definition: &ScheduleDefinition,
) -> Result<ScheduleTable, String> {
    let ids: Vec<u64> = crate::schedule::matching_elements(project, definition)
        .iter()
        .map(|e| e.id)
        .collect();
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let mut read = cache
        .read(project, 0, 0)
        .map_err(|d| format!("Schedule geometry evaluation failed: {}", d.message))?;
    let batch = read.batch(&ids, None);
    Ok(crate::schedule::table(project, definition, |e| {
        batch
            .source(e.id)
            .map(|h| crate::schedule::quantities_from_source(h.source.as_ref()))
            .unwrap_or_default()
    }))
}

/// Source fingerprint of one schedule layout: definition filters, the complete
/// live table (all rows and totals) and the requested 1-based page index.
pub fn source_hash(project: &Project, source: &LayoutSource) -> Result<String, String> {
    let LayoutSource::Schedule {
        schedule_name,
        page_index,
    } = source
    else {
        return Err("Schedule source hash requires a schedule source".into());
    };
    let page = page_index.unwrap_or(1);
    if page == 0 {
        return Err("Schedule layout page_index must be 1-based".into());
    }
    let (definition, table) = definition_and_table(project, schedule_name)?;
    let total_pages = page_count(&table);
    if page as usize > total_pages {
        return Err(format!(
            "Schedule '{}' page_index {} exceeds total pages {} ({} rows)",
            table.name,
            page,
            total_pages,
            table.rows.len()
        ));
    }
    let stories = story_names(project);
    scene_fingerprint(definition, &table, page, &stories)
}

/// Capture one schedule layout page from the authoritative project.
pub fn capture(project: &Project, source: &LayoutSource) -> Result<Scene, String> {
    let LayoutSource::Schedule {
        schedule_name,
        page_index,
    } = source
    else {
        return Err("Schedule capture requires a schedule source".into());
    };
    if *page_index == Some(0) {
        return Err("Schedule layout page_index must be 1-based".into());
    }
    let (definition, table) = definition_and_table(project, schedule_name)?;
    capture_table(project, definition, &table, *page_index)
}

/// Pure table-to-scene layout: the caller supplies the exact table that
/// `query_schedule` returns. `page_index` is 1-based; `None` means page 1.
pub fn capture_table(
    project: &Project,
    definition: &ScheduleDefinition,
    table: &ScheduleTable,
    page_index: Option<u32>,
) -> Result<Scene, String> {
    let page = page_index.unwrap_or(1);
    if page == 0 {
        return Err("Schedule layout page_index must be 1-based".into());
    }
    let total_pages = page_count(table);
    if page as usize > total_pages {
        return Err(format!(
            "Schedule '{}' page_index {} exceeds total pages {} ({} rows)",
            table.name,
            page,
            total_pages,
            table.rows.len()
        ));
    }
    let total_rows = table.rows.len();
    let start = (page as usize - 1) * ROWS_PER_PAGE;
    let end = (start + ROWS_PER_PAGE).min(total_rows);
    let shown = end - start;
    let stories = story_names(project);
    let source_sha256 = scene_fingerprint(definition, table, page, &stories)?;
    let bounds = column_bounds();
    let totals_y = ROWS_Y_MM + shown as f64 * ROW_H_MM;
    let totals_bottom = totals_y + TOTALS_H_MM;

    let mut fills = Vec::new();
    let mut lines = Vec::new();
    let mut texts = Vec::new();
    let mut truncated = false;

    // Background fills: title band, header, zebra rows, totals row.
    fills.push(fill_rect(
        0.,
        TITLE_Y_MM,
        SHEET_W_MM,
        HEADER_Y_MM,
        TITLE_FILL_RGB,
    ));
    fills.push(fill_rect(
        0.,
        HEADER_Y_MM,
        SHEET_W_MM,
        HEADER_Y_MM + HEADER_H_MM,
        HEADER_FILL_RGB,
    ));
    for offset in 0..shown {
        if (start + offset) % 2 == 1 {
            let y0 = ROWS_Y_MM + offset as f64 * ROW_H_MM;
            fills.push(fill_rect(0., y0, SHEET_W_MM, y0 + ROW_H_MM, ZEBRA_FILL_RGB));
        }
    }
    fills.push(fill_rect(
        0.,
        totals_y,
        SHEET_W_MM,
        totals_bottom,
        TOTALS_FILL_RGB,
    ));

    // Thin grid: internal column separators and row separators.
    let mut thin = Vec::new();
    for x in &bounds[1..6] {
        thin.push(vec![mm_point(*x, HEADER_Y_MM), mm_point(*x, totals_bottom)]);
    }
    for offset in 1..shown {
        let y = ROWS_Y_MM + offset as f64 * ROW_H_MM;
        thin.push(vec![mm_point(0., y), mm_point(SHEET_W_MM, y)]);
    }
    if let Some(primitive) = line_group(thin, GRID_RGB, GRID_WIDTH_MM) {
        lines.push(primitive);
    }
    // Strong frame: title top, header top/bottom, totals top/bottom, outer sides.
    let strong = vec![
        vec![mm_point(0., TITLE_Y_MM), mm_point(SHEET_W_MM, TITLE_Y_MM)],
        vec![mm_point(0., HEADER_Y_MM), mm_point(SHEET_W_MM, HEADER_Y_MM)],
        vec![
            mm_point(0., HEADER_Y_MM + HEADER_H_MM),
            mm_point(SHEET_W_MM, HEADER_Y_MM + HEADER_H_MM),
        ],
        vec![mm_point(0., totals_y), mm_point(SHEET_W_MM, totals_y)],
        vec![
            mm_point(0., totals_bottom),
            mm_point(SHEET_W_MM, totals_bottom),
        ],
        vec![mm_point(0., TITLE_Y_MM), mm_point(0., totals_bottom)],
        vec![
            mm_point(SHEET_W_MM, TITLE_Y_MM),
            mm_point(SHEET_W_MM, totals_bottom),
        ],
    ];
    if let Some(primitive) = line_group(strong, STRONG_RGB, STRONG_WIDTH_MM) {
        lines.push(primitive);
    }

    // Title band: schedule name on the left, count/page on the right.
    let title_center = TITLE_Y_MM + TITLE_H_MM * 0.5;
    texts.push(text_left(
        CELL_PAD_MM,
        baseline_y(title_center, TITLE_FONT_MM),
        format!("模型清单 · {}", table.name),
        TITLE_FONT_MM,
        TEXT_RGB,
    ));
    let page_note = if total_pages > 1 {
        format!("共 {total_rows} 条 · 第 {page} / {total_pages} 页")
    } else {
        format!("共 {total_rows} 条")
    };
    texts.push(text_right(
        SHEET_W_MM - CELL_PAD_MM,
        baseline_y(title_center, TITLE_FONT_MM),
        page_note,
        TITLE_FONT_MM,
        TEXT_RGB,
    ));

    // Header row.
    let header_center = HEADER_Y_MM + HEADER_H_MM * 0.5;
    for (column, label) in HEADERS.iter().enumerate() {
        let center_x = (bounds[column] + bounds[column + 1]) * 0.5;
        texts.push(text_center(
            center_x,
            header_center,
            (*label).to_owned(),
            HEADER_FONT_MM,
            HEADER_TEXT_RGB,
        ));
    }

    // Data rows: kind, story, name, length, area, volume.
    for (offset, row) in table.rows[start..end].iter().enumerate() {
        let center_y = ROWS_Y_MM + (offset as f64 + 0.5) * ROW_H_MM;
        let story = stories
            .get(&row.story)
            .cloned()
            .unwrap_or_else(|| row.story.to_string());
        let cells = [
            kind_label(row.kind).to_owned(),
            story,
            row.name.clone(),
            format_quantity(row.length_m),
            format_quantity(row.area_m2),
            format_quantity(row.volume_m3),
        ];
        for (column, cell) in cells.iter().enumerate() {
            let left = bounds[column] + CELL_PAD_MM;
            let right = bounds[column + 1] - CELL_PAD_MM;
            let (text, cut) = fit_text(cell, (right - left).max(1.0), CELL_FONT_MM);
            truncated |= cut;
            let primitive = match column {
                0 | 1 => text_center(
                    (bounds[column] + bounds[column + 1]) * 0.5,
                    center_y,
                    text,
                    CELL_FONT_MM,
                    TEXT_RGB,
                ),
                2 => text_left(
                    left,
                    baseline_y(center_y, CELL_FONT_MM),
                    text,
                    CELL_FONT_MM,
                    TEXT_RGB,
                ),
                _ => text_right(
                    right,
                    baseline_y(center_y, CELL_FONT_MM),
                    text,
                    CELL_FONT_MM,
                    TEXT_RGB,
                ),
            };
            texts.push(primitive);
        }
    }

    // Totals row always reflects the complete table, not only this page.
    let totals_center = totals_y + TOTALS_H_MM * 0.5;
    let totals = table.totals;
    let total_cells = [
        "合计".to_owned(),
        String::new(),
        format!("共 {} 条", totals.count),
        format_quantity(totals.length_m),
        format_quantity(totals.area_m2),
        format_quantity(totals.volume_m3),
    ];
    for (column, cell) in total_cells.iter().enumerate() {
        if cell.is_empty() {
            continue;
        }
        let left = bounds[column] + CELL_PAD_MM;
        let right = bounds[column + 1] - CELL_PAD_MM;
        let (text, cut) = fit_text(cell, (right - left).max(1.0), TOTALS_FONT_MM);
        truncated |= cut;
        let primitive = match column {
            0 => text_center(
                (bounds[column] + bounds[column + 1]) * 0.5,
                totals_center,
                text,
                TOTALS_FONT_MM,
                TEXT_RGB,
            ),
            2 => text_left(
                left,
                baseline_y(totals_center, TOTALS_FONT_MM),
                text,
                TOTALS_FONT_MM,
                TEXT_RGB,
            ),
            _ => text_right(
                right,
                baseline_y(totals_center, TOTALS_FONT_MM),
                text,
                TOTALS_FONT_MM,
                TEXT_RGB,
            ),
        };
        texts.push(primitive);
    }

    // Explicit pagination notice; never silently drop rows.
    let mut warnings = Vec::new();
    if total_pages > 1 {
        let hint = if (page as usize) < total_pages {
            format!(
                "第 {page} / {total_pages} 页，共 {total_rows} 条，显示 {}–{} 条；请新建第 {} 页布局查看其余项",
                start + 1,
                end,
                page + 1
            )
        } else {
            format!(
                "第 {page} / {total_pages} 页，共 {total_rows} 条，显示 {}–{} 条；其余项见前面的页面",
                start + 1,
                end
            )
        };
        texts.push(text_left(
            CELL_PAD_MM,
            totals_bottom + 5.0,
            hint.clone(),
            HINT_FONT_MM,
            HINT_RGB,
        ));
        warnings.push(format!("模型清单分页：{hint}"));
    }
    if truncated {
        warnings.push(
            "模型清单存在过长文字，已用省略号截断以适配列宽；请缩短构件名称或调整清单筛选。".into(),
        );
    }

    let footer = if total_pages > 1 {
        format!("表 · 第 {page} / {total_pages} 页 · A3 · OpenArchi")
    } else {
        "表 · A3 · OpenArchi".to_owned()
    };

    let mut primitives = Vec::with_capacity(fills.len() + lines.len() + texts.len());
    primitives.extend(fills);
    primitives.extend(lines);
    primitives.extend(texts);

    let scene = Scene {
        crop_m: CROP_M,
        scale: SCALE,
        source_sha256,
        primitives,
        warnings,
        footer: Some(footer),
    };
    scene.validate()?;
    Ok(scene)
}
