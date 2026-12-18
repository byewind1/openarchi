//! Typed transport contracts and host-side source admission for placed Figures.
use crate::{
    automation::Target, drawings::DrawingDocument, figure::FigureParameters, model::Project,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Bounded base64 payload limit inside the 64 KiB IPC frame.
pub const MAX_INLINE_BASE64_BYTES: usize = 48 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub target: Target,
    pub expected_revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// Reuse an already-registered SourcePage from the authoritative project.
    /// Re-verifies its frozen bytes/SHA-256 into drawing-assets; never trusts arbitrary paths.
    CreateFromRegisteredPage {
        source_page_id: u64,
        expected_source_sha256: String,
        parameters: FigureParameters,
    },
    /// Admit explicitly authorized PNG/JPEG bytes (bounded to <=48 KiB base64 in IPC)
    /// into immutable drawing-assets after exact SHA-256 and image-decode verification.
    CreateFromAuthorizedBytes {
        display_name: String,
        expected_sha256: String,
        base64_bytes: String,
        parameters: FigureParameters,
    },
    Update {
        page_id: u64,
        expected_source_sha256: String,
        parameters: FigureParameters,
    },
    Remove {
        page_id: u64,
        expected_source_sha256: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub target: Target,
    pub expected_revision: u64,
    pub expected_context_revision: String,
    pub edit: Edit,
}

pub fn decode_base64_strict(input: &str) -> Result<Vec<u8>, String> {
    if input.is_empty() || input.len() > MAX_INLINE_BASE64_BYTES {
        return Err("Inline base64 image payload must be non-empty and at most 48 KiB".into());
    }
    let bytes = input.as_bytes();
    if bytes.len() % 4 != 0 {
        return Err("Invalid base64 length".into());
    }
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (chunk_idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let is_last = (chunk_idx + 1) * 4 == bytes.len();
        let a = val(chunk[0]).ok_or("Invalid base64 character")?;
        let b = val(chunk[1]).ok_or("Invalid base64 character")?;
        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' || (b & 0x0f) != 0 {
                return Err("Invalid base64 padding".into());
            }
            out.push((a << 2) | (b >> 4));
        } else if chunk[3] == b'=' {
            if !is_last {
                return Err("Invalid base64 padding".into());
            }
            let c = val(chunk[2]).ok_or("Invalid base64 character")?;
            if (c & 0x03) != 0 {
                return Err("Invalid base64 padding".into());
            }
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
        } else {
            let c = val(chunk[2]).ok_or("Invalid base64 character")?;
            let d = val(chunk[3]).ok_or("Invalid base64 character")?;
            out.push((a << 2) | (b >> 4));
            out.push((b << 4) | (c >> 2));
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

pub(crate) fn plan_edit(
    project: &Project,
    edit: &Edit,
    cache_dir: &Path,
) -> Result<(DrawingDocument, u64), String> {
    match edit {
        Edit::CreateFromRegisteredPage {
            source_page_id,
            expected_source_sha256,
            parameters,
        } => {
            let page = project
                .drawings
                .pages
                .iter()
                .find(|p| p.id == *source_page_id)
                .ok_or("Registered source page does not exist")?;
            let admitted = crate::figure_admission::from_registered_page(
                page,
                expected_source_sha256,
                cache_dir,
            )?;
            let plan = crate::figure::create(project, &admitted.page(), parameters)?;
            Ok((plan.document, plan.page_id))
        }
        Edit::CreateFromAuthorizedBytes {
            display_name,
            expected_sha256,
            base64_bytes,
            parameters,
        } => {
            let bytes = decode_base64_strict(base64_bytes)?;
            let admitted = crate::figure_admission::from_authorized_bytes(
                &bytes,
                expected_sha256,
                display_name,
                cache_dir,
            )?;
            let plan = crate::figure::create(project, &admitted.page(), parameters)?;
            Ok((plan.document, plan.page_id))
        }
        Edit::Update {
            page_id,
            expected_source_sha256,
            parameters,
        } => {
            let plan =
                crate::figure::update(project, *page_id, expected_source_sha256, parameters)?;
            Ok((plan.document, plan.page_id))
        }
        Edit::Remove {
            page_id,
            expected_source_sha256,
        } => {
            let plan = crate::figure::remove(project, *page_id, expected_source_sha256)?;
            Ok((plan.document, plan.page_id))
        }
    }
}

pub fn description(name: &str) -> Option<serde_json::Value> {
    let schema = match name {
        "figure" | "prepare_figure_change" => {
            serde_json::to_value(schemars::schema_for!(Prepare)).ok()?
        }
        "query_figures" => serde_json::to_value(schemars::schema_for!(Query)).ok()?,
        _ => return None,
    };
    Some(serde_json::json!({
        "name": name,
        "version": 1,
        "native_type": false,
        "input_schema": schema,
        "parameters_schema": schema,
        "units": {"length": "m", "angle": "degrees", "crop": "source pixels"},
        "method": if name == "figure" { "prepare_figure_change" } else { name },
        "semantics": "2D placed raster Figure management over existing DrawingDocument SourcePage/DrawingPlacement and immutable content-addressed drawing-assets cache. Never accepts arbitrary filesystem paths over wire; create admits either an already-registered authoritative SourcePage or explicitly bounded PNG/JPEG bytes verified against expected_sha256. Update/remove require exact expected_source_sha256 and refuse unplaced source pages. Cancellation never deletes shared immutable cache objects. query_figures returns metadata and world corners without exposing cache filesystem paths. Full contract is discovered individually to preserve the aggregate transport budget.",
        "limits": {
            "max_source_bytes": crate::figure_admission::MAX_SOURCE_BYTES,
            "max_inline_base64_bytes": MAX_INLINE_BASE64_BYTES,
            "image_formats": ["image/png", "image/jpeg"]
        },
        "unsupported": "Arbitrary path grants over IPC, raster PDF figures, automatic linked-file refresh, BIM recognition and multi-page figure sets are not implemented."
    }))
}
