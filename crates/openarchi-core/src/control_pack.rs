//! Direction 7 / P7-C: single-camera 4-channel Control Pack export.
//!
//! A Control Pack renders one view through one shared camera and z-buffer and
//! writes four pixel-aligned PNG channels that pixel-art / ControlNet / SAM
//! style pipelines can consume:
//!
//! * `shaded`  - the existing sun-lit shaded fill, visually unchanged.
//! * `line`    - pure white background with pure black depth-tested edges.
//! * `depth`   - 8-bit grayscale depth (near 255, far 32, background 0).
//! * `id_mask` - flat, un-antialiased element id colours on pure black, so a
//!   downstream mask can reverse-lookup the element id from its exact RGB.
//!
//! This module is a pure read-only layer on top of [`view_snapshot`]. It never
//! mutates the model and never re-estimates a camera: every channel comes from
//! the same raster pass, so the masks cannot drift by even one pixel.
use crate::model::Project;
use crate::view_snapshot::{self, Request, SnapshotError, View};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A render channel of the Control Pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlChannel {
    Shaded,
    Line,
    Depth,
    IdMask,
}

impl ControlChannel {
    /// All four channels in their canonical order.
    pub const ALL: [Self; 4] = [Self::Shaded, Self::Line, Self::Depth, Self::IdMask];

    /// Base file name written for this channel.
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Shaded => "shaded.png",
            Self::Line => "line.png",
            Self::Depth => "depth.png",
            Self::IdMask => "id_mask.png",
        }
    }

    /// Stable channel key used in [`ControlPackResult::files`].
    pub fn key(self) -> &'static str {
        match self {
            Self::Shaded => "shaded",
            Self::Line => "line",
            Self::Depth => "depth",
            Self::IdMask => "id_mask",
        }
    }
}

/// One Control Pack request: a single view snapshot request plus the channel
/// subset, output directory and file-name prefix.
#[derive(Clone, Debug)]
pub struct ControlPackRequest {
    /// The view snapshot request. Only its `view`, `max_width`, `sun_direction`,
    /// `shadows` and `show_zones` fields are used; `output_path` is ignored in
    /// favour of `output_dir`/`prefix`, and `render_style` is ignored because
    /// the pack always writes every selected channel.
    pub snapshot_request: Request,
    /// Channels to write. An empty list defaults to all four channels.
    pub channels: Vec<ControlChannel>,
    /// Existing or to-be-created output directory.
    pub output_dir: PathBuf,
    /// Literal file-name prefix, e.g. `"persp_"`, prepended before each channel
    /// base name. Pass an empty string for unprefixed names.
    pub prefix: String,
}

impl ControlPackRequest {
    /// Default channel set: all four channels.
    pub fn default_channels() -> Vec<ControlChannel> {
        ControlChannel::ALL.to_vec()
    }
}

/// One entry of the id-mask legend: the exact flat RGB written for an element
/// plus its governance metadata, so a downstream consumer can map colour back
/// to element without reading the model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdMaskLegendEntry {
    pub element_id: u64,
    pub rgb: [u8; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_key: Option<String>,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub manual_lock: bool,
}

/// Result of one Control Pack render.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ControlPackResult {
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_range_m: Option<[f64; 2]>,
    /// Channel key -> absolute PNG path, for the channels actually written.
    pub files: BTreeMap<String, String>,
    pub legend: Vec<IdMaskLegendEntry>,
}

/// Structured failure with a stable machine-readable code.
#[derive(Clone, Debug)]
pub struct ControlPackError {
    pub code: &'static str,
    pub message: String,
}

impl ControlPackError {
    fn unsupported(message: impl Into<String>) -> Self {
        Self {
            code: "UNSUPPORTED_CONTROL_VIEW",
            message: message.into(),
        }
    }
    fn output(message: impl Into<String>) -> Self {
        Self {
            code: "INVALID_CONTROL_OUTPUT",
            message: message.into(),
        }
    }
    fn render(message: impl Into<String>) -> Self {
        Self {
            code: "CONTROL_PACK_RENDER_FAILED",
            message: message.into(),
        }
    }
    fn write(message: impl Into<String>) -> Self {
        Self {
            code: "CONTROL_PACK_WRITE_FAILED",
            message: message.into(),
        }
    }
    fn from_snapshot(error: SnapshotError) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

const SUPPORTED: &str = "perspective_3d, axon_3d, cutaway_axon, elevation, section";

fn ensure_supported(view: &View) -> Result<(), ControlPackError> {
    if matches!(
        view,
        View::Perspective3d { .. }
            | View::Axon3d { .. }
            | View::CutawayAxon { .. }
            | View::Elevation { .. }
            | View::Section { .. }
    ) {
        Ok(())
    } else {
        Err(ControlPackError::unsupported(format!(
            "control_pack supports single-camera views: {SUPPORTED}; received composite/unsupported view '{}'",
            view.kind()
        )))
    }
}

fn write_png(path: &Path, width: u32, height: u32, rgba: Vec<u8>) -> Result<(), ControlPackError> {
    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| ControlPackError::render("cannot build the Control Pack channel image"))?;
    image
        .save_with_format(path, image::ImageFormat::Png)
        .map_err(|error| {
            ControlPackError::write(format!(
                "cannot write Control Pack PNG {}: {error}",
                path.display()
            ))
        })
}

/// Render and write a Control Pack. This is the only entry point and performs
/// no model mutation.
pub fn render(
    project: &Project,
    request: &ControlPackRequest,
) -> Result<ControlPackResult, ControlPackError> {
    ensure_supported(&request.snapshot_request.view)?;

    let max_width = request
        .snapshot_request
        .max_width
        .unwrap_or(view_snapshot::DEFAULT_MAX_WIDTH);
    let channels = if request.channels.is_empty() {
        ControlChannel::ALL.to_vec()
    } else {
        request.channels.clone()
    };

    let rendered = view_snapshot::render_control_channels(
        project,
        &request.snapshot_request.view,
        max_width,
        request.snapshot_request.sun_direction,
        request.snapshot_request.shadows.unwrap_or(true),
        request.snapshot_request.show_zones,
    )
    .map_err(ControlPackError::from_snapshot)?;

    std::fs::create_dir_all(&request.output_dir).map_err(|error| {
        ControlPackError::output(format!(
            "cannot create control pack output directory {}: {error}",
            request.output_dir.display()
        ))
    })?;

    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for channel in channels {
        if files.contains_key(channel.key()) {
            continue;
        }
        let file_name = format!("{}{}", request.prefix, channel.file_name());
        let path = request.output_dir.join(file_name);
        let buffer: &Vec<u8> = match channel {
            ControlChannel::Shaded => &rendered.shaded,
            ControlChannel::Line => &rendered.line,
            ControlChannel::Depth => &rendered.depth,
            ControlChannel::IdMask => &rendered.id_mask,
        };
        write_png(&path, rendered.width, rendered.height, buffer.clone())?;
        files.insert(
            channel.key().to_string(),
            path.to_string_lossy().to_string(),
        );
    }

    let mut legend: Vec<IdMaskLegendEntry> = Vec::with_capacity(rendered.id_colors.len());
    for (element_id, rgb) in &rendered.id_colors {
        let element = project.elements.iter().find(|e| e.id == *element_id);
        legend.push(IdMaskLegendEntry {
            element_id: *element_id,
            rgb: *rgb,
            semantic_key: element.and_then(|e| e.semantic_key.clone()),
            kind: element.map_or_else(|| "unknown".to_string(), |e| e.kind().to_string()),
            scope: element.and_then(|e| e.scope.clone()),
            manual_lock: element.is_some_and(|e| e.manual_lock),
        });
    }
    legend.sort_by_key(|entry| entry.element_id);

    Ok(ControlPackResult {
        width: rendered.width,
        height: rendered.height,
        depth_range_m: rendered.depth_range_m,
        files,
        legend,
    })
}
