//! Immutable, bounded publication artifacts. Rendering and disk IO run on a worker.
//! The project remains authoritative; output files are never loaded as model state.
use super::{Primitive, Scene};
use crate::model::Project;
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, TextStr};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{Read, Write as _},
    path::{Path, PathBuf},
};

const MAX_ARTIFACT_BYTES: usize = 64 * 1024 * 1024;
const MAX_PLAN_BYTES: usize = 32 * 1024 * 1024;
const MAX_RECEIPT_BYTES: usize = 1024 * 1024;
const PAGE_MM: [f64; 2] = [420., 297.];
const POINTS_PER_MM: f32 = 72. / 25.4;

#[derive(Clone, Debug, Serialize)]
pub struct Page {
    pub layout_id: u64,
    pub view_id: u64,
    pub name: String,
    pub scene: Scene,
}

/// Constructed only from a checked current project. No file handles or live editor.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    set_id: u64,
    name: String,
    pages: Vec<Page>,
    source_states: Vec<SourceState>,
    sha256: String,
    original_request: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "super::PublicationOptions::is_default")]
    options: super::PublicationOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    page_levels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    page_kinds: Vec<PageKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<ResolvedTitle>,
}

/// Drawing source family, used only by the opt-in title block labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum PageKind {
    Plan,
    Viewpoint,
    Schedule,
}

/// Page-independent title block data resolved once at prepare time.
#[derive(Clone, Debug, Serialize)]
struct ResolvedTitle {
    project_name: String,
    drawing_number: String,
    date: String,
    revision: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct SourceState {
    update_mode: super::UpdateMode,
    source_status: String,
    current_source_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageReceipt {
    pub layout_id: u64,
    pub view_id: u64,
    pub name: String,
    pub source_sha256: String,
    pub update_mode: super::UpdateMode,
    pub source_status: String,
    pub current_source_sha256: Option<String>,
    pub scale: u32,
    pub paper_mm: [f64; 2],
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub request_id: String,
    pub set_id: u64,
    pub plan_sha256: String,
    pub original_request: serde_json::Value,
    pub path: PathBuf,
    pub pdf_sha256: String,
    pub bytes: u64,
    pub pages: Vec<PageReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PublicationStatus {
    NotFound,
    InProgress {
        plan_sha256: Option<String>,
        original_request: Option<serde_json::Value>,
    },
    Succeeded {
        receipt: Receipt,
    },
    Failed {
        plan_sha256: String,
        original_request: serde_json::Value,
        message: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    request_id: String,
    plan_sha256: String,
    set_id: u64,
    original_request: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Failure {
    plan_sha256: String,
    message: String,
}

/// Capture every automatic drawing now; manual drawings keep their stored scene.
/// Source warnings remain explicit in the resulting receipt.
pub fn prepare(project: &Project, set_id: u64) -> Result<Plan, String> {
    prepare_with_options(project, set_id, &super::PublicationOptions::default())
}

/// Same capture contract with explicitly enabled optional extras. Default
/// options produce the identical scene vector and plan fingerprint as before.
pub fn prepare_with_options(
    project: &Project,
    set_id: u64,
    options: &super::PublicationOptions,
) -> Result<Plan, String> {
    options.validate()?;
    let set = super::publisher_set(project, set_id)?;
    if set.layout_ids.is_empty() || set.layout_ids.len() > 32 {
        return Err("PDF publication requires 1 to 32 layouts".into());
    }
    let mut pages = Vec::with_capacity(set.layout_ids.len());
    let mut source_states = Vec::with_capacity(set.layout_ids.len());
    let mut page_levels = Vec::with_capacity(set.layout_ids.len());
    let mut page_kinds = Vec::with_capacity(set.layout_ids.len());
    let mut ids = std::collections::HashSet::new();
    for &id in &set.layout_ids {
        if !ids.insert(id) {
            return Err("Publisher set contains a duplicate layout".into());
        }
        let layout = super::layout(project, id)?;
        let scene = super::render_layout_with_options(project, layout, options)?;
        check_paper_fit(&scene)?;
        page_levels.push(source_level(project, layout));
        page_kinds.push(match layout.effective_source() {
            super::LayoutSource::SavedView { .. } => PageKind::Plan,
            super::LayoutSource::Viewpoint { .. } => PageKind::Viewpoint,
            super::LayoutSource::Schedule { .. } => PageKind::Schedule,
        });
        let current_source = super::source_fingerprint(project, &layout.effective_source());
        source_states.push(SourceState {
            update_mode: layout.update_mode,
            source_status: match &current_source {
                Err(_) => "missing",
                Ok(hash) if *hash == scene.source_sha256 => "current",
                Ok(_) => "stale",
            }
            .into(),
            current_source_sha256: current_source.ok(),
        });
        pages.push(Page {
            layout_id: id,
            view_id: layout.view_id,
            name: layout.name.clone(),
            scene,
        });
    }
    let bytes = if options.is_default() {
        serde_json::to_vec(&("openarchi-pdf-v1", set, &pages, &source_states))
    } else {
        serde_json::to_vec(&(
            "openarchi-pdf-v1",
            set,
            &pages,
            &source_states,
            options,
            &page_levels,
            &page_kinds,
        ))
    }
    .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_PLAN_BYTES {
        return Err("Publication scene exceeds 32 MiB".into());
    }
    let title = options.title_block.as_ref().map(|meta| ResolvedTitle {
        project_name: meta
            .project_name
            .clone()
            .unwrap_or_else(|| project.name.clone()),
        drawing_number: meta.drawing_number.clone(),
        date: meta.date.clone(),
        revision: meta.revision.clone(),
    });
    Ok(Plan {
        set_id,
        name: set.name.clone(),
        pages,
        source_states,
        sha256: digest(&bytes),
        original_request: None,
        options: options.clone(),
        page_levels,
        page_kinds,
        title,
    })
}

/// Human label for the title block's level/source row.
fn source_level(project: &Project, layout: &super::Layout) -> String {
    match layout.effective_source() {
        super::LayoutSource::SavedView { view_id } => super::saved_view(project, view_id)
            .ok()
            .map(|view| {
                project
                    .stories
                    .iter()
                    .find(|story| story.id == view.story)
                    .map(|story| story.name.clone())
                    .unwrap_or_else(|| format!("Story {}", view.story))
            })
            .unwrap_or_else(|| "Plan".into()),
        super::LayoutSource::Viewpoint { viewpoint_kind, .. } => match viewpoint_kind {
            super::LayoutViewpointKind::Section => "Section",
            super::LayoutViewpointKind::Elevation => "Elevation",
            super::LayoutViewpointKind::InteriorElevation => "Interior Elevation",
            super::LayoutViewpointKind::Detail => "Detail",
            super::LayoutViewpointKind::Document3d => "3D Document",
        }
        .into(),
        super::LayoutSource::Schedule { .. } => "Schedule".into(),
    }
}

impl Plan {
    /// Bind the exact originating transport request once, before dispatch.
    /// Target/session/revision remain part of the artifact identity even when
    /// another project happens to contain geometrically identical drawings.
    pub fn bind_request<T: Serialize>(mut self, request: &T) -> Result<Self, String> {
        if self.original_request.is_some() {
            return Err("Publication plan is already bound to its original request".into());
        }
        let request = serde_json::to_value(request).map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
        if bytes.len() > 64 * 1024
            || serde_json::from_value::<crate::automation::Target>(request["target"].clone())
                .is_err()
            || request["expected_revision"].as_u64().is_none()
            || request["set_id"].as_u64() != Some(self.set_id)
            || request["output_dir"].as_str().is_none()
            || request["request_id"].as_str().is_none()
        {
            return Err("Invalid publication request identity".into());
        }
        check_request_id(request["request_id"].as_str().unwrap())?;
        self.sha256 = super::hash(&(&self.sha256, &request))?;
        self.original_request = Some(request);
        Ok(self)
    }

    pub fn fingerprint(&self) -> &str {
        &self.sha256
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    /// Vector SVG for every prepared page, including enabled optional extras.
    /// Diagnostics and raster acceptance use the identical markup as the PDF.
    pub fn svg_pages(&self) -> Result<Vec<String>, String> {
        self.pages
            .iter()
            .enumerate()
            .map(|(index, page)| {
                page_svg_with(
                    page,
                    self.title.as_ref().map(|meta| TitleContext {
                        meta,
                        level: self
                            .page_levels
                            .get(index)
                            .map(String::as_str)
                            .unwrap_or("Plan"),
                        kind: self
                            .page_kinds
                            .get(index)
                            .copied()
                            .unwrap_or(PageKind::Plan),
                        index,
                        total: self.pages.len(),
                    }),
                )
            })
            .collect()
    }

    /// Exclusive request directory binds the operation before rendering starts.
    /// Reusing an ID only reads its original result, never renders or rewrites it.
    pub fn execute(&self, output_dir: &Path, request_id: &str) -> Result<Receipt, String> {
        let root = checked_root(output_dir)?;
        check_request_id(request_id)?;
        let original_request = self
            .original_request
            .as_ref()
            .ok_or("Bind the original publication request before dispatch")?;
        if original_request["request_id"].as_str() != Some(request_id)
            || checked_root(Path::new(
                original_request["output_dir"]
                    .as_str()
                    .ok_or("Missing original output directory")?,
            ))? != root
        {
            return Err("Publication dispatch does not match its original request".into());
        }
        let root_handle = Directory::open(&root)?;
        let directory = match root_handle.create_child(request_id)? {
            Some(directory) => directory,
            None => {
                return match status(&root, request_id)? {
                    PublicationStatus::Succeeded { receipt }
                        if receipt.plan_sha256 == self.sha256 => Ok(receipt),
                    PublicationStatus::Succeeded { .. } => {
                        Err("Publication request ID is already bound to different inputs".into())
                    }
                    _ => Err("Publication request already exists; read its original status, do not replay it".into()),
                };
            }
        };
        let manifest = Manifest {
            request_id: request_id.into(),
            plan_sha256: self.sha256.clone(),
            set_id: self.set_id,
            original_request: original_request.clone(),
        };
        #[cfg(unix)]
        File::open(&root)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        atomic_new_json(&directory, "request.json", &manifest)?;
        let result = self.write_result(&directory, request_id);
        if let Err(message) = &result {
            // Failure logging must not turn a failed/unknown output into success.
            let _ = atomic_new_json(
                &directory,
                "failure.json",
                &Failure {
                    plan_sha256: self.sha256.clone(),
                    message: message.clone(),
                },
            );
        }
        result
    }

    fn write_result(&self, directory: &Directory, request_id: &str) -> Result<Receipt, String> {
        let pdf = self.pdf()?;
        let path = directory.path.join("publication.pdf");
        atomic_new_bytes(directory, "publication.pdf", &pdf)?;
        let receipt = Receipt {
            request_id: request_id.into(),
            set_id: self.set_id,
            plan_sha256: self.sha256.clone(),
            original_request: self
                .original_request
                .clone()
                .ok_or("Missing original publication request")?,
            path,
            pdf_sha256: digest(&pdf),
            bytes: pdf.len() as u64,
            pages: self
                .pages
                .iter()
                .zip(&self.source_states)
                .map(|(page, state)| PageReceipt {
                    layout_id: page.layout_id,
                    view_id: page.view_id,
                    name: page.name.clone(),
                    source_sha256: page.scene.source_sha256.clone(),
                    update_mode: state.update_mode,
                    source_status: state.source_status.clone(),
                    current_source_sha256: state.current_source_sha256.clone(),
                    scale: page.scene.scale,
                    paper_mm: PAGE_MM,
                    warnings: page.scene.warnings.clone(),
                })
                .collect(),
        };
        atomic_new_json(directory, "receipt.json", &receipt)?;
        // Independent readback checks bytes and immutable operation identity.
        match status(
            directory.path.parent().ok_or("Missing output directory")?,
            request_id,
        )? {
            PublicationStatus::Succeeded { receipt: checked } if checked == receipt => Ok(checked),
            _ => Err("Published PDF could not be independently verified".into()),
        }
    }

    /// In-memory vector PDF for the background output worker, never the paint loop.
    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        if self.pages.is_empty()
            || self.pages.len() > 32
            || self.source_states.len() != self.pages.len()
        {
            return Err("PDF publication requires 1 to 32 layouts".into());
        }
        let options = font_options();
        // Only our generated paths/text are parsed. No external references or
        // system font search are introduced by a title or model annotation.
        let mut alloc = Ref::new(1);
        let catalogue = alloc.bump();
        let tree_id = alloc.bump();
        let info_id = alloc.bump();
        let mut pdf = Pdf::new();
        pdf.catalog(catalogue).pages(tree_id);
        pdf.document_info(info_id)
            .title(TextStr(&self.name))
            .producer(TextStr("OpenArchi"));
        let mut page_ids = Vec::new();
        for (index, page) in self.pages.iter().enumerate() {
            let svg = page_svg_with(
                page,
                self.title.as_ref().map(|meta| TitleContext {
                    meta,
                    level: self
                        .page_levels
                        .get(index)
                        .map(String::as_str)
                        .unwrap_or("Plan"),
                    kind: self
                        .page_kinds
                        .get(index)
                        .copied()
                        .unwrap_or(PageKind::Plan),
                    index,
                    total: self.pages.len(),
                }),
            )?;
            let tree = svg2pdf::usvg::Tree::from_str(&svg, &options)
                .map_err(|e| format!("Cannot parse publication page: {e}"))?;
            let (chunk, svg_id) = svg2pdf::to_chunk(&tree, svg2pdf::ConversionOptions::default())
                .map_err(|e| format!("Cannot convert publication page: {e}"))?;
            let mut ids = HashMap::new();
            let chunk = chunk.renumber(|old| *ids.entry(old).or_insert_with(|| alloc.bump()));
            let svg_id = *ids.get(&svg_id).ok_or("Missing PDF page object")?;
            let page_id = alloc.bump();
            let content_id = alloc.bump();
            let width = PAGE_MM[0] as f32 * POINTS_PER_MM;
            let height = PAGE_MM[1] as f32 * POINTS_PER_MM;
            let mut output_page = pdf.page(page_id);
            output_page
                .parent(tree_id)
                .media_box(Rect::new(0., 0., width, height))
                .contents(content_id);
            output_page
                .resources()
                .x_objects()
                .pair(Name(b"PageArt"), svg_id);
            output_page.finish();
            let mut content = Content::new();
            content
                .transform([width, 0., 0., height, 0., 0.])
                .x_object(Name(b"PageArt"));
            pdf.stream(content_id, &content.finish());
            pdf.extend(&chunk);
            page_ids.push(page_id);
        }
        pdf.pages(tree_id)
            .kids(page_ids.iter().copied())
            .count(page_ids.len() as i32);
        let bytes = pdf.finish();
        if bytes.len() > MAX_ARTIFACT_BYTES {
            return Err("Publication PDF exceeds 64 MiB".into());
        }
        Ok(bytes)
    }
}

/// White opaque preview pixels, in RGBA order. Build once on a worker and cache
/// by immutable page fingerprint; never render or load fonts per UI frame.
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn font_options() -> svg2pdf::usvg::Options<'static> {
    let mut options = svg2pdf::usvg::Options {
        font_family: "Noto Sans SC".into(),
        ..Default::default()
    };
    options
        .fontdb_mut()
        .load_font_data(crate::bundled_font::BUNDLED_CJK_FONT.to_vec());
    options
}

pub fn preview(page: &Page, max_width: u32) -> Result<Preview, String> {
    if !(128..=4096).contains(&max_width) {
        return Err("Publication preview width must be 128–4096 pixels".into());
    }
    let svg = page_svg(page)?;
    let tree = svg2pdf::usvg::Tree::from_str(&svg, &font_options()).map_err(|e| e.to_string())?;
    let height = (f64::from(max_width) * PAGE_MM[1] / PAGE_MM[0]).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(max_width, height)
        .ok_or("Cannot allocate publication preview")?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    let scale = max_width as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(Preview {
        width: max_width,
        height,
        rgba: pixmap.take(),
    })
}

fn check_paper_fit(scene: &Scene) -> Result<(), String> {
    let c = scene.crop_m;
    if c.iter().any(|v| !v.is_finite())
        || c[2] <= c[0]
        || c[3] <= c[1]
        || !(1..=10_000).contains(&scene.scale)
    {
        return Err("Invalid saved view crop or drawing scale".into());
    }
    let f = 1000. / f64::from(scene.scale);
    if (c[2] - c[0]) * f > 400. + 1e-7 || (c[3] - c[1]) * f > 277. + 1e-7 {
        return Err(
            "Drawing exceeds A3 margins at the saved scale; change the crop or scale".into(),
        );
    }
    Ok(())
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn rgb(color: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

fn text_spans(svg: &mut String, text: &str, height: f64) {
    for (i, line) in text.lines().enumerate() {
        write!(
            svg,
            "<tspan x=\"0\" y=\"{}\">{}</tspan>",
            i as f64 * height * 1.2,
            xml(line)
        )
        .unwrap();
    }
}

/// Actual outline bounds after the same bundled-font layout used by PDF and
/// preview. No character-count width or SVG logical text box is substituted.
fn centered_text_offset(
    text: &str,
    height: f64,
    options: &svg2pdf::usvg::Options<'_>,
) -> Result<[f64; 2], String> {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"><text id=\"measure\" font-family=\"Noto Sans SC\" font-size=\"{height}\">"
    );
    text_spans(&mut svg, text, height);
    svg.push_str("</text></svg>");
    let tree = svg2pdf::usvg::Tree::from_str(&svg, options)
        .map_err(|e| format!("Cannot measure centered publication text: {e}"))?;
    let Some(svg2pdf::usvg::Node::Text(text)) = tree.node_by_id("measure") else {
        return Err("Cannot lay out centered publication text with the bundled font".into());
    };
    let bounds = text.flattened().bounding_box();
    Ok([
        -(f64::from(bounds.x()) + f64::from(bounds.width()) * 0.5),
        -(f64::from(bounds.y()) + f64::from(bounds.height()) * 0.5),
    ])
}

struct TitleContext<'a> {
    meta: &'a ResolvedTitle,
    level: &'a str,
    kind: PageKind,
    index: usize,
    total: usize,
}

/// SVG is an internal vector bridge with paper coordinates in millimetres.
pub fn page_svg(page: &Page) -> Result<String, String> {
    page_svg_with(page, None)
}

fn page_svg_with(page: &Page, title: Option<TitleContext<'_>>) -> Result<String, String> {
    let scene = &page.scene;
    scene.validate()?;
    check_paper_fit(scene)?;
    let c = scene.crop_m;
    let f = 1000. / f64::from(scene.scale);
    // Font bytes are loaded once per page containing centered text. Existing
    // LeftBottom pages keep their original output path and serialized receipts.
    let center_options = scene
        .primitives
        .iter()
        .any(|p| {
            matches!(
                p,
                Primitive::Text {
                    anchor: crate::annotation::TextAnchor::Center,
                    ..
                }
            )
        })
        .then(font_options);
    let mut center_offsets = HashMap::new();
    let point = |p: [f64; 2]| {
        [
            210. + (p[0] - (c[0] + c[2]) / 2.) * f,
            148.5 - (p[1] - (c[1] + c[3]) / 2.) * f,
        ]
    };
    let left_top = point([c[0], c[3]]);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"420\" height=\"297\" viewBox=\"0 0 420 297\"><title>{}</title><rect width=\"420\" height=\"297\" fill=\"white\"/><defs><clipPath id=\"crop\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"/></clipPath></defs><g clip-path=\"url(#crop)\">",
        xml(&page.name),
        left_top[0],
        left_top[1],
        (c[2] - c[0]) * f,
        (c[3] - c[1]) * f
    );
    for (index, primitive) in scene.primitives.iter().enumerate() {
        let clip = match primitive {
            Primitive::Path { clip_polygon_m, .. } | Primitive::Text { clip_polygon_m, .. } => {
                clip_polygon_m
            }
        };
        if let Some(polygon) = clip {
            write!(svg, "<defs><clipPath id=\"p{index}\"><polygon points=\"").unwrap();
            for p in polygon {
                let p = point(*p);
                write!(svg, "{},{} ", p[0], p[1]).unwrap();
            }
            write!(
                svg,
                "\"/></clipPath></defs><g clip-path=\"url(#p{index})\">"
            )
            .unwrap();
        }
        match primitive {
            Primitive::Path {
                rings,
                closed,
                line_rgb,
                line_width_mm,
                fill_rgb,
                ..
            } => {
                write!(svg,"<path fill=\"{}\" fill-rule=\"evenodd\" stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\" d=\"",fill_rgb.map(rgb).unwrap_or_else(|| "none".into()),rgb(*line_rgb),line_width_mm).unwrap();
                for ring in rings {
                    for (i, p) in ring.iter().enumerate() {
                        let p = point(*p);
                        write!(svg, "{}{} {} ", if i == 0 { 'M' } else { 'L' }, p[0], p[1])
                            .unwrap();
                    }
                    if *closed {
                        svg.push_str("Z ");
                    }
                }
                svg.push_str("\"/>");
            }
            Primitive::Text {
                position_m,
                text,
                height_m,
                angle_degrees,
                width_factor,
                anchor,
                color,
                ..
            } => {
                let p = point(*position_m);
                match anchor {
                    crate::annotation::TextAnchor::LeftBottom
                    | crate::annotation::TextAnchor::RightBottom => {
                        let anchor = if matches!(anchor, crate::annotation::TextAnchor::RightBottom)
                        {
                            " text-anchor=\"end\""
                        } else {
                            ""
                        };
                        write!(svg,"<text{anchor} font-family=\"Noto Sans SC\" font-size=\"{}\" fill=\"{}\" transform=\"translate({} {}) rotate({}) scale({} 1)\">",height_m*f,rgb(*color),p[0],p[1],-angle_degrees,width_factor).unwrap();
                        // Keep the historic arithmetic order as well as markup
                        // for existing immutable publication scenes.
                        for (i, line) in text.lines().enumerate() {
                            write!(
                                svg,
                                "<tspan x=\"0\" y=\"{}\">{}</tspan>",
                                i as f64 * height_m * f * 1.2,
                                xml(line)
                            )
                            .unwrap();
                        }
                    }
                    crate::annotation::TextAnchor::Center => {
                        let key = (text.as_str(), (height_m * f).to_bits());
                        let offset = if let Some(offset) = center_offsets.get(&key) {
                            *offset
                        } else {
                            let offset = centered_text_offset(
                                text,
                                height_m * f,
                                center_options.as_ref().unwrap(),
                            )?;
                            center_offsets.insert(key, offset);
                            offset
                        };
                        write!(svg,"<text id=\"center-text-{index}\" font-family=\"Noto Sans SC\" font-size=\"{}\" fill=\"{}\" transform=\"translate({} {}) rotate({}) scale({} 1) translate({} {})\">",height_m*f,rgb(*color),p[0],p[1],-angle_degrees,width_factor,offset[0],offset[1]).unwrap();
                        text_spans(&mut svg, text, height_m * f);
                    }
                }
                svg.push_str("</text>");
            }
        }
        if clip.is_some() {
            svg.push_str("</g>");
        }
        if svg.len() > MAX_PLAN_BYTES {
            return Err("Publication SVG exceeds 32 MiB".into());
        }
    }
    let footer = match &scene.footer {
        Some(footer) => xml(footer),
        None => format!("1:{} · A3 · OpenArchi", scene.scale),
    };
    write!(svg,"</g><rect x=\"10\" y=\"10\" width=\"400\" height=\"277\" fill=\"none\" stroke=\"#444444\" stroke-width=\"0.18\"/><text x=\"10\" y=\"293\" font-family=\"Noto Sans SC\" font-size=\"3\" fill=\"#222222\">{}</text><text x=\"410\" y=\"293\" text-anchor=\"end\" font-family=\"Noto Sans SC\" font-size=\"3\" fill=\"#222222\">{}</text>",xml(&page.name),footer).unwrap();
    if let Some(context) = title {
        svg.push_str(&title_block_svg(page, &context));
    }
    svg.push_str("</svg>");
    Ok(svg)
}

/// Standard A3 title block in paper millimetres. An opaque white body keeps
/// the table legible over any drawing content; the footer stays below it.
fn title_block_svg(page: &Page, context: &TitleContext<'_>) -> String {
    const X0: f64 = 292.;
    const Y0: f64 = 247.;
    const X1: f64 = 410.;
    const Y1: f64 = 287.;
    const LABEL: f64 = 26.;
    const SPLIT_LABEL: f64 = 20.;
    let mut svg = String::from("<g id=\"title-block\">");
    write!(
        svg,
        "<rect x=\"{X0}\" y=\"{Y0}\" width=\"{}\" height=\"{}\" fill=\"white\" stroke=\"#333333\" stroke-width=\"0.25\"/>",
        X1 - X0,
        Y1 - Y0
    )
    .unwrap();
    for row in 1..4 {
        let y = Y0 + row as f64 * 10.;
        write!(
            svg,
            "<line x1=\"{X0}\" y1=\"{y}\" x2=\"{X1}\" y2=\"{y}\" stroke=\"#333333\" stroke-width=\"0.15\"/>"
        )
        .unwrap();
    }
    write!(
        svg,
        "<line x1=\"{}\" y1=\"{Y0}\" x2=\"{}\" y2=\"{Y1}\" stroke=\"#333333\" stroke-width=\"0.15\"/>",
        X0 + LABEL,
        X0 + LABEL
    )
    .unwrap();
    let split = X0 + LABEL + (X1 - X0 - LABEL) * 0.5;
    for row in [2., 3.] {
        let y = Y0 + row * 10.;
        write!(
            svg,
            "<line x1=\"{split}\" y1=\"{y}\" x2=\"{split}\" y2=\"{}\" stroke=\"#333333\" stroke-width=\"0.15\"/>",
            y + 10.
        )
        .unwrap();
    }
    write!(
        svg,
        "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{Y1}\" stroke=\"#333333\" stroke-width=\"0.15\"/>",
        split - SPLIT_LABEL,
        Y0 + 20.,
        split - SPLIT_LABEL
    )
    .unwrap();
    let drawing_number = if context.total > 1 {
        format!("{}-{}", context.meta.drawing_number, context.index + 1)
    } else {
        context.meta.drawing_number.clone()
    };
    let date = match &context.meta.revision {
        Some(revision) => format!("{} · {}", context.meta.date, revision),
        None => context.meta.date.clone(),
    };
    let rows: [(&str, &str); 2] = [
        ("项目名称", &context.meta.project_name),
        ("图名", &page.name),
    ];
    for (index, (label, value)) in rows.iter().enumerate() {
        let baseline = Y0 + index as f64 * 10. + 6.3;
        write!(
            svg,
            "<text x=\"{}\" y=\"{baseline}\" font-family=\"Noto Sans SC\" font-size=\"2.4\" fill=\"#222222\">{}</text><text x=\"{}\" y=\"{baseline}\" font-family=\"Noto Sans SC\" font-size=\"2.4\" fill=\"#222222\">{}</text>",
            X0 + 2.,
            xml(label),
            X0 + LABEL + 2.,
            xml(value)
        )
        .unwrap();
    }
    let scale = if context.kind == PageKind::Schedule {
        "-".to_string()
    } else {
        format!("1:{}", page.scene.scale)
    };
    let level_label = if context.kind == PageKind::Plan {
        "楼层"
    } else {
        "来源"
    };
    let lower: [(&str, &str, &str, &str); 2] = [
        ("比例", &scale, level_label, context.level),
        ("图号", &drawing_number, "日期/版本", &date),
    ];
    for (index, (label, value, label2, value2)) in lower.iter().enumerate() {
        let baseline = Y0 + (index + 2) as f64 * 10. + 6.3;
        write!(
            svg,
            "<text x=\"{}\" y=\"{baseline}\" font-family=\"Noto Sans SC\" font-size=\"2.4\" fill=\"#222222\">{}</text><text x=\"{}\" y=\"{baseline}\" font-family=\"Noto Sans SC\" font-size=\"2.4\" fill=\"#222222\">{}</text><text x=\"{}\" y=\"{baseline}\" font-family=\"Noto Sans SC\" font-size=\"2.4\" fill=\"#222222\">{}</text><text x=\"{}\" y=\"{baseline}\" font-family=\"Noto Sans SC\" font-size=\"2.4\" fill=\"#222222\">{}</text>",
            X0 + 2.,
            xml(label),
            X0 + LABEL + 2.,
            xml(value),
            split - SPLIT_LABEL + 2.,
            xml(label2),
            split + 2.,
            xml(value2)
        )
        .unwrap();
    }
    svg.push_str("</g>");
    svg
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn check_request_id(request: &str) -> Result<(), String> {
    if request.is_empty()
        || request.len() > 80
        || !request.as_bytes()[0].is_ascii_alphanumeric()
        || !request
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err("Publication request ID must be 1–80 ASCII letters, digits, hyphens or underscores, starting with a letter or digit".into());
    }
    Ok(())
}

fn checked_root(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err("Publication output directory must be absolute".into());
    }
    let metadata =
        fs::symlink_metadata(path).map_err(|e| format!("Output directory unavailable: {e}"))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Publication output directory must be an existing ordinary directory".into());
    }
    fs::canonicalize(path).map_err(|e| e.to_string())
}

/// On Unix every artifact is resolved relative to an open directory capability.
/// Replacing a path with a symlink cannot redirect the reserved operation.
struct Directory {
    path: PathBuf,
    #[cfg(unix)]
    file: File,
}
impl Directory {
    fn open(path: &Path) -> Result<Self, String> {
        let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err("Publication path is not an ordinary directory".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                .open(path)
                .map_err(|e| e.to_string())?;
            Ok(Self {
                path: path.into(),
                file,
            })
        }
        #[cfg(not(unix))]
        Ok(Self { path: path.into() })
    }
    fn child(&self, name: &str) -> Result<Option<Self>, String> {
        #[cfg(unix)]
        {
            use std::os::fd::{AsRawFd, FromRawFd};
            let name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
            let fd = unsafe {
                libc::openat(
                    self.file.as_raw_fd(),
                    name.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::NotFound {
                    return Ok(None);
                }
                return Err(e.to_string());
            }
            Ok(Some(Self {
                path: self.path.join(name.to_str().map_err(|e| e.to_string())?),
                file: unsafe { File::from_raw_fd(fd) },
            }))
        }
        #[cfg(not(unix))]
        {
            let path = self.path.join(name);
            if !path.exists() {
                return Ok(None);
            }
            Self::open(&path).map(Some)
        }
    }
    fn create_child(&self, name: &str) -> Result<Option<Self>, String> {
        #[cfg(unix)]
        let result = {
            use std::os::fd::AsRawFd;
            let name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
            let result = unsafe { libc::mkdirat(self.file.as_raw_fd(), name.as_ptr(), 0o700) };
            if result < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        };
        #[cfg(not(unix))]
        let result = fs::create_dir(self.path.join(name));
        match result {
            Ok(()) => self
                .child(name)?
                .ok_or_else(|| "Reserved publication directory disappeared".into())
                .map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
    fn file(&self, name: &str, create: bool) -> Result<File, std::io::Error> {
        #[cfg(unix)]
        {
            use std::os::fd::{AsRawFd, FromRawFd};
            let name = std::ffi::CString::new(name)?;
            let flags = libc::O_NOFOLLOW
                | libc::O_CLOEXEC
                | if create {
                    libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL
                } else {
                    libc::O_RDONLY
                };
            let fd = unsafe { libc::openat(self.file.as_raw_fd(), name.as_ptr(), flags, 0o600) };
            if fd < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(unsafe { File::from_raw_fd(fd) })
            }
        }
        #[cfg(not(unix))]
        {
            let mut options = OpenOptions::new();
            if create {
                options.write(true).create_new(true);
            } else {
                options.read(true);
            }
            let path = self.path.join(name);
            if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(std::io::Error::other("Publication artifact is a symlink"));
            }
            options.open(path)
        }
    }
    fn install(&self, temporary: &str, name: &str) -> Result<(), String> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let temporary = std::ffi::CString::new(temporary).map_err(|e| e.to_string())?;
            let name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
            let fd = self.file.as_raw_fd();
            if unsafe { libc::linkat(fd, temporary.as_ptr(), fd, name.as_ptr(), 0) } < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            if unsafe { libc::unlinkat(fd, temporary.as_ptr(), 0) } < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            self.file.sync_all().map_err(|e| e.to_string())
        }
        #[cfg(not(unix))]
        {
            fs::hard_link(self.path.join(temporary), self.path.join(name))
                .map_err(|e| e.to_string())?;
            fs::remove_file(self.path.join(temporary)).map_err(|e| e.to_string())
        }
    }
}

fn read_bounded(
    directory: &Directory,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>, String> {
    let file = match directory.file(name, false) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err("Invalid or oversized publication artifact".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Publication artifact exceeds its limit".into());
    }
    Ok(Some(bytes))
}

fn atomic_new_json<T: Serialize>(
    directory: &Directory,
    name: &str,
    value: &T,
) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_RECEIPT_BYTES {
        return Err("Publication receipt exceeds 1 MiB".into());
    }
    atomic_new_bytes(directory, name, &bytes)
}

fn atomic_new_bytes(directory: &Directory, name: &str, bytes: &[u8]) -> Result<(), String> {
    let temporary = format!(".{name}.partial");
    let mut file = directory
        .file(&temporary, true)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    // The hard link atomically installs a complete file and refuses an existing
    // destination, including symlinks. No overwrite-capable rename is used.
    directory.install(&temporary, name)
}

/// Read-only result lookup. A crash with only a reservation stays in_progress;
/// it is never guessed failed or replayed under a new identity by this service.
pub fn status(output_dir: &Path, request_id: &str) -> Result<PublicationStatus, String> {
    let root = checked_root(output_dir)?;
    check_request_id(request_id)?;
    let root_handle = Directory::open(&root)?;
    let Some(directory) = root_handle.child(request_id)? else {
        return Ok(PublicationStatus::NotFound);
    };
    let Some(manifest) = read_bounded(&directory, "request.json", MAX_RECEIPT_BYTES)? else {
        return Ok(PublicationStatus::InProgress {
            plan_sha256: None,
            original_request: None,
        });
    };
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
    if manifest.request_id != request_id {
        return Err("Publication request identity mismatch".into());
    }
    if let Some(bytes) = read_bounded(&directory, "receipt.json", MAX_RECEIPT_BYTES)? {
        let receipt: Receipt = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let expected_path = directory.path.join("publication.pdf");
        if receipt.request_id != request_id
            || receipt.plan_sha256 != manifest.plan_sha256
            || receipt.set_id != manifest.set_id
            || receipt.original_request != manifest.original_request
            || receipt.path != expected_path
        {
            return Err("Publication receipt identity mismatch".into());
        }
        let bytes = read_bounded(&directory, "publication.pdf", MAX_ARTIFACT_BYTES)?
            .ok_or("Published PDF is missing")?;
        if bytes.len() as u64 != receipt.bytes
            || digest(&bytes) != receipt.pdf_sha256
            || !bytes.starts_with(b"%PDF-")
        {
            return Err("Published PDF no longer matches its receipt".into());
        }
        return Ok(PublicationStatus::Succeeded { receipt });
    }
    if let Some(bytes) = read_bounded(&directory, "failure.json", MAX_RECEIPT_BYTES)? {
        let failure: Failure = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if failure.plan_sha256 != manifest.plan_sha256 {
            return Err("Publication failure identity mismatch".into());
        }
        return Ok(PublicationStatus::Failed {
            plan_sha256: failure.plan_sha256,
            original_request: manifest.original_request,
            message: failure.message,
        });
    }
    Ok(PublicationStatus::InProgress {
        plan_sha256: Some(manifest.plan_sha256),
        original_request: Some(manifest.original_request),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Page {
        Page {
            layout_id: 2,
            view_id: 1,
            name: "首层平面图 & <图纸>".into(),
            scene: Scene {
                crop_m: [0., 0., 20., 10.],
                scale: 100,
                source_sha256: "a".repeat(64),
                warnings: vec![],
                footer: None,
                primitives: vec![
                    Primitive::Path {
                        rings: vec![
                            vec![[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
                            vec![[2., 2.], [2., 8.], [8., 8.], [8., 2.]],
                        ],
                        closed: true,
                        line_rgb: [0, 0, 0],
                        line_width_mm: 0.25,
                        fill_rgb: Some([230, 120, 80]),
                        clip_polygon_m: None,
                    },
                    Primitive::Text {
                        position_m: [10.5, 5.],
                        text: "客房 101\n试验图纸".into(),
                        height_m: 0.4,
                        angle_degrees: 0.,
                        width_factor: 1.,
                        anchor: crate::annotation::TextAnchor::LeftBottom,
                        color: [0, 0, 0],
                        clip_polygon_m: None,
                    },
                ],
            },
        }
    }

    fn plan() -> Plan {
        let pages = vec![page()];
        Plan {
            set_id: 3,
            name: "方案出图".into(),
            sha256: super::super::hash(&pages).unwrap(),
            original_request: None,
            pages,
            source_states: vec![SourceState {
                update_mode: super::super::UpdateMode::Automatic,
                source_status: "current".into(),
                current_source_sha256: Some("a".repeat(64)),
            }],
            options: super::super::PublicationOptions::default(),
            page_levels: vec!["Ground floor".into()],
            page_kinds: vec![PageKind::Plan],
            title: None,
        }
    }

    fn directory() -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "oa-publication-{}",
            crate::storage::new_document_identity()
        ));
        fs::create_dir(&root).unwrap();
        fs::canonicalize(root).unwrap()
    }

    fn bind(plan: Plan, directory: &Path, request_id: &str, project: &str) -> Plan {
        plan.bind_request(&serde_json::json!({
            "target":{"instance_id":"test","project_id":project,"document_session_id":1},
            "expected_revision":7,"set_id":3,"output_dir":directory,"request_id":request_id,
        }))
        .unwrap()
    }

    #[test]
    fn paper_geometry_chinese_text_and_holes_share_the_vector_preview() {
        let page = page();
        let svg = page_svg(&page).unwrap();
        assert!(
            svg.contains("M110 198.5 L210 198.5"),
            "10 model metres at 1:100 must occupy 100 paper mm"
        );
        assert!(svg.contains("fill-rule=\"evenodd\""));
        assert!(svg.contains("首层平面图 &amp; &lt;图纸&gt;"));
        let preview = preview(&page, 840).unwrap();
        assert_eq!((preview.width, preview.height), (840, 594));
        let pixel = |x: usize, y: usize| &preview.rgba[(y * 840 + x) * 4..(y * 840 + x) * 4 + 4];
        assert_eq!(pixel(240, 377), &[230, 120, 80, 255]);
        assert_eq!(
            pixel(320, 297),
            &[255, 255, 255, 255],
            "inner ring must remain a hole"
        );
        let pdf = plan().pdf().unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let strings = String::from_utf8_lossy(&pdf);
        assert!(
            strings.contains("/ToUnicode"),
            "Chinese text must retain a Unicode mapping"
        );
        assert!(
            strings.contains("/FontFile"),
            "Font must be embedded, not require local CJK fonts"
        );
        let bounds = strings
            .split("/MediaBox [")
            .nth(1)
            .unwrap()
            .split(']')
            .next()
            .unwrap();
        let bounds: Vec<f64> = bounds
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        assert!((bounds[2] * 25.4 / 72. - 420.).abs() < 0.001);
        assert!((bounds[3] * 25.4 / 72. - 297.).abs() < 0.001);
    }

    #[test]
    fn centered_text_uses_actual_bundled_glyph_layout_before_width_and_rotation() {
        use crate::annotation::TextAnchor;
        let options = font_options();
        let narrow = centered_text_offset("iii", 4., &options).unwrap();
        let wide = centered_text_offset("WWW", 4., &options).unwrap();
        assert!(
            wide[0].abs() > narrow[0].abs() * 1.5,
            "Equal character counts must not imply equal glyph widths"
        );
        for text in ["I", "WWW", "轴网 A1\n二层"] {
            for degrees in [0_f64, 37., 90.] {
                let mut page = page();
                page.scene.primitives = vec![Primitive::Text {
                    position_m: [10., 5.],
                    text: text.into(),
                    height_m: 0.4,
                    angle_degrees: degrees,
                    width_factor: 1.7,
                    anchor: TextAnchor::Center,
                    color: [0; 3],
                    clip_polygon_m: None,
                }];
                let svg = page_svg(&page).unwrap();
                let tree = svg2pdf::usvg::Tree::from_str(&svg, &options).unwrap();
                let Some(svg2pdf::usvg::Node::Text(text)) = tree.node_by_id("center-text-0") else {
                    panic!("Missing centered glyph layout")
                };
                let bounds = text.flattened().bounding_box();
                let x = bounds.x() + bounds.width() * 0.5;
                let y = bounds.y() + bounds.height() * 0.5;
                let t = text.abs_transform();
                assert!((t.sx * x + t.kx * y + t.tx - 210.).abs() < 0.002);
                assert!((t.ky * x + t.sy * y + t.ty - 148.5).abs() < 0.002);
                let (sin, cos) = (-degrees).to_radians().sin_cos();
                assert!((f64::from(t.sx) - 1.7 * cos).abs() < 1e-5);
                assert!((f64::from(t.ky) - 1.7 * sin).abs() < 1e-5);
                if degrees == 37. {
                    let mut publication = plan();
                    publication.pages = vec![page];
                    let pdf = publication.pdf().unwrap();
                    assert!(pdf.starts_with(b"%PDF-"));
                    assert!(String::from_utf8_lossy(&pdf).contains("/FontFile"));
                }
            }
        }
    }

    #[test]
    fn publication_is_immutable_idempotent_and_verifies_original_bytes() {
        let directory = directory();
        let plan = bind(plan(), &directory, "proof_1", "original-project");
        let other = bind(super::tests::plan(), &directory, "proof_1", "other-project");
        assert_ne!(plan.fingerprint(), other.fingerprint());
        assert!(matches!(
            status(&directory, "proof_1").unwrap(),
            PublicationStatus::NotFound
        ));
        let original = plan.execute(&directory, "proof_1").unwrap();
        assert_eq!(original, plan.execute(&directory, "proof_1").unwrap());
        assert_eq!(
            original.original_request["target"]["project_id"],
            "original-project"
        );
        assert!(other.execute(&directory, "proof_1").is_err());
        let mut changed = plan.clone();
        changed.sha256 = "b".repeat(64);
        assert!(
            changed
                .execute(&directory, "proof_1")
                .unwrap_err()
                .contains("different inputs")
        );
        fs::write(&original.path, b"%PDF-corrupt").unwrap();
        assert!(
            status(&directory, "proof_1")
                .unwrap_err()
                .contains("no longer matches")
        );
        assert!(
            plan.execute(&directory, "proof_1").is_err(),
            "a replay cannot repair or replace changed bytes"
        );
        assert_eq!(fs::read(&original.path).unwrap(), b"%PDF-corrupt");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn incomplete_request_and_unsafe_paths_are_never_replayed() {
        let directory = directory();
        let plan = bind(plan(), &directory, "reserved", "test");
        fs::create_dir(directory.join("reserved")).unwrap();
        assert!(matches!(
            status(&directory, "reserved").unwrap(),
            PublicationStatus::InProgress {
                plan_sha256: None,
                ..
            }
        ));
        assert!(plan.execute(&directory, "reserved").is_err());
        assert!(!directory.join("reserved/publication.pdf").exists());
        assert!(plan.execute(&directory, "../escape").is_err());
        assert!(plan.execute(Path::new("relative"), "good").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&directory, directory.join("redirect")).unwrap();
            let redirected = bind(super::tests::plan(), &directory, "redirect", "test");
            assert!(redirected.execute(&directory, "redirect").is_err());
            assert!(plan.execute(&directory.join("redirect"), "good").is_err());
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn oversize_at_fixed_scale_is_rejected_without_silent_fit() {
        let mut page = page();
        page.scene.crop_m = [0., 0., 41., 10.];
        assert!(page_svg(&page).is_err());
        page.scene.scale = 200;
        assert!(page_svg(&page).is_ok());
    }

    #[test]
    fn failed_publication_keeps_its_original_failure_and_does_not_replay() {
        let directory = directory();
        let mut invalid = plan();
        invalid.pages[0].scene.crop_m[2] = 1000.;
        let invalid = bind(invalid, &directory, "failed", "test");
        assert!(invalid.execute(&directory, "failed").is_err());
        assert!(matches!(
            status(&directory, "failed").unwrap(),
            PublicationStatus::Failed { .. }
        ));
        let corrected = bind(plan(), &directory, "failed", "test");
        assert!(corrected.execute(&directory, "failed").is_err());
        assert!(!directory.join("failed/publication.pdf").exists());
        fs::remove_dir_all(directory).unwrap();
    }
}
