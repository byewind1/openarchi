//! Parameter planning over the existing raster document. No file IO or project
//! mutation occurs here; the host admits immutable source bytes separately.
use crate::{
    drawings::{DrawingDocument, DrawingPlacement, SourcePage},
    model::{Point, Project},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FigureParameters {
    pub name: String,
    pub story: u32,
    pub worksheet: Option<u64>,
    pub origin_m: [f64; 2],
    pub angle_degrees: f64,
    pub size_m: [f64; 2],
    pub visible: bool,
    pub opacity: u8,
    /// Optional source-pixel crop, never model metres.
    pub frame_pixels: Option<[f64; 4]>,
}

#[derive(Clone, Debug)]
pub struct FigurePlan {
    pub document: DrawingDocument,
    pub page_id: u64,
}

fn validate_parameters(project: &Project, p: &FigureParameters) -> Result<(), String> {
    if p.name.trim().is_empty() || p.name.len() > 256 || p.name.chars().any(char::is_control) {
        return Err(
            "Figure name must be nonblank, at most 256 UTF-8 bytes, without control characters"
                .into(),
        );
    }
    if !project.stories.iter().any(|s| s.id == p.story)
        || p.worksheet
            .is_some_and(|id| !project.drawings.worksheet_exists(id))
    {
        return Err("Figure story or worksheet does not exist".into());
    }
    if p.origin_m
        .iter()
        .any(|v| !v.is_finite() || v.abs() >= 100000.)
        || !p.angle_degrees.is_finite()
        || p.angle_degrees.abs() > 360000.
        || p.size_m.iter().any(|v| {
            !v.is_finite()
                || !(crate::drawings::MIN_IMAGE_SIZE_M..=crate::drawings::MAX_IMAGE_SIZE_M)
                    .contains(v)
        })
    {
        return Err("Figure position, angle or model-metre size is invalid".into());
    }
    Ok(())
}
fn placement(p: &FigureParameters) -> DrawingPlacement {
    DrawingPlacement {
        worksheet: p.worksheet,
        story: p.story,
        origin: Point::new(p.origin_m[0], p.origin_m[1]),
        angle: p.angle_degrees,
        visible: p.visible,
        opacity: p.opacity,
        frame: p.frame_pixels,
    }
}
fn check_world(document: &DrawingDocument, id: u64) -> Result<(), String> {
    let page = document
        .pages
        .iter()
        .find(|p| p.id == id)
        .ok_or("Figure does not exist")?;
    let scale = document.image_base_scale(id)?;
    for pixel in [
        [0., 0.],
        [page.pixels[0] as f64, 0.],
        [page.pixels[0] as f64, page.pixels[1] as f64],
        [0., page.pixels[1] as f64],
    ] {
        let p = page.world(pixel, scale);
        if !p.finite() || p.x.abs() >= 100000. || p.y.abs() >= 100000. {
            return Err("Figure corners exceed model coordinate range".into());
        }
    }
    Ok(())
}

/// `source` is host-admitted source metadata, not deserialised wire input.
/// Never call this as a substitute for source byte/hash/decode admission.
pub(crate) fn create(
    project: &Project,
    source: &SourcePage,
    p: &FigureParameters,
) -> Result<FigurePlan, String> {
    validate_parameters(project, p)?;
    let mut document = project.drawings.clone();
    let id = document.next_id()?;
    let mut page = source.clone();
    page.id = id;
    page.name = p.name.clone();
    page.display_scale = [1., 1.];
    page.placement = Some(placement(p));
    page = page.resized_to(p.size_m, [0., 0.], 0.01)?;
    document.pages.push(page);
    document.add_region(
        id,
        p.story,
        [0., 0., source.pixels[0] as f64, source.pixels[1] as f64],
    )?;
    document.validate(&project.stories)?;
    check_world(&document, id)?;
    Ok(FigurePlan {
        document,
        page_id: id,
    })
}

pub(crate) fn update(
    project: &Project,
    id: u64,
    expected_source_sha256: &str,
    p: &FigureParameters,
) -> Result<FigurePlan, String> {
    validate_parameters(project, p)?;
    let mut document = project.drawings.clone();
    let index = document
        .pages
        .iter()
        .position(|page| page.id == id)
        .ok_or("Figure does not exist")?;
    let original = &document.pages[index];
    if original.sha256 != expected_source_sha256 {
        return Err("Figure source has changed".into());
    }
    if original.placement.is_none() {
        return Err("Unplaced source pages are not placed figures".into());
    }
    document.resize_image(id, p.size_m, [0., 0.])?;
    document.pages[index].name = p.name.clone();
    document.pages[index].placement = Some(placement(p));
    if document.pages[index] != project.drawings.pages[index] {
        for region in document.regions.iter_mut().filter(|r| r.page == id) {
            let old = project
                .drawings
                .regions
                .iter()
                .find(|r| r.id == region.id)
                .ok_or("Figure region disappeared")?;
            region.revision = old
                .revision
                .checked_add(1)
                .ok_or("Figure region revision exhausted")?;
            region.needs_review = true;
        }
    }
    document.validate(&project.stories)?;
    check_world(&document, id)?;
    Ok(FigurePlan {
        document,
        page_id: id,
    })
}

pub(crate) fn remove(
    project: &Project,
    id: u64,
    expected_source_sha256: &str,
) -> Result<FigurePlan, String> {
    let mut document = project.drawings.clone();
    let index = document
        .pages
        .iter()
        .position(|page| page.id == id)
        .ok_or("Figure does not exist")?;
    let original = &document.pages[index];
    if original.sha256 != expected_source_sha256 {
        return Err("Figure source has changed".into());
    }
    if original.placement.is_none() {
        return Err("Unplaced source pages are not placed figures".into());
    }
    let trace_ref = crate::trace::TraceReference::Worksheet(id);
    if project.trace.recent.contains(&trace_ref)
        || project
            .trace
            .windows
            .iter()
            .any(|w| w.settings.reference == trace_ref)
    {
        return Err("Figure is referenced by Trace; clear Trace reference before removing".into());
    }
    document.pages.remove(index);
    document.regions.retain(|r| r.page != id);
    document.external_display_order.remove(&id);
    document.validate(&project.stories)?;
    Ok(FigurePlan {
        document,
        page_id: id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> SourcePage {
        SourcePage {
            id: 999,
            name: "source".into(),
            sha256: "a".repeat(64),
            path: "/host-admitted/asset.png".into(),
            pixels: [200, 100],
            display_scale: [1., 1.],
            placement: None,
            linked_source: None,
        }
    }
    fn params() -> FigureParameters {
        FigureParameters {
            name: "方案图片".into(),
            story: 0,
            worksheet: None,
            origin_m: [10., 20.],
            angle_degrees: 90.,
            size_m: [4., 2.],
            visible: true,
            opacity: 180,
            frame_pixels: None,
        }
    }
    #[test]
    fn figure_plans_share_one_document_and_preserve_source_and_origin() {
        let project = Project::default();
        let before = project.clone();
        let asset = source();
        let first = create(&project, &asset, &params()).unwrap();
        assert_eq!(project, before);
        assert_eq!(asset, source());
        let page = &first.document.pages[0];
        assert_eq!(page.id, first.page_id);
        assert_eq!(page.sha256, asset.sha256);
        assert_eq!(page.path, asset.path);
        assert_eq!(
            page.size_m(first.document.image_base_scale(page.id).unwrap()),
            [4., 2.]
        );
        assert_eq!(
            page.placement.as_ref().unwrap().origin,
            Point::new(10., 20.)
        );
        let corner = page.world([200., 100.], 0.01);
        assert!(corner.distance(Point::new(12., 24.)) < 1e-9);
        let mut project = project;
        project.drawings = first.document;
        let second = create(&project, &asset, &params()).unwrap();
        assert_ne!(second.page_id, first.page_id);
        assert_eq!(second.document.pages.len(), 2);
        assert_eq!(second.document.pages[0], project.drawings.pages[0]);
        assert_eq!(second.document.regions.len(), 2);
        let rows = readback(&project).unwrap();
        assert_eq!(rows["figures"][0]["page_id"], first.page_id);
        assert_eq!(rows["figures"][0]["size_m"], serde_json::json!([4., 2.]));
        assert_eq!(rows["figures"][0]["source_bytes"], "not_checked");
        assert!(rows["figures"][0].get("path").is_none());

        let mut p = params();
        p.size_m = [8., 3.];
        p.origin_m = [-1., 2.];
        p.angle_degrees = 30.;
        let changed = update(&project, first.page_id, &asset.sha256, &p).unwrap();
        assert_eq!(project.drawings.regions[0].revision, 0);
        assert_eq!(changed.document.regions[0].revision, 1);
        assert!(changed.document.regions[0].needs_review);
        assert_eq!(changed.document.pages[0].size_m(0.01), [8., 3.]);
        assert_eq!(
            changed.document.pages[0].placement.as_ref().unwrap().origin,
            Point::new(-1., 2.)
        );
        assert_eq!(changed.document.pages[0].pixels, asset.pixels);
        assert_eq!(changed.document.pages[0].sha256, asset.sha256);
    }
    #[test]
    fn figure_rejects_bad_parameters_and_stale_source_without_mutation() {
        let mut project = Project::default();
        let asset = source();
        let first = create(&project, &asset, &params()).unwrap();
        project.drawings = first.document;
        let original = project.clone();
        assert!(update(&project, first.page_id, &"b".repeat(64), &params()).is_err());
        for p in [
            FigureParameters {
                size_m: [0., 2.],
                ..params()
            },
            FigureParameters {
                worksheet: Some(999),
                ..params()
            },
            FigureParameters {
                frame_pixels: Some([0., 0., 201., 100.]),
                ..params()
            },
            FigureParameters {
                origin_m: [99999., 0.],
                angle_degrees: 0.,
                ..params()
            },
        ] {
            assert!(create(&project, &asset, &p).is_err());
            assert!(update(&project, first.page_id, &asset.sha256, &p).is_err());
        }
        assert_eq!(project, original);
    }
}

/// Metadata and derived placement only. This never reads the source file and
/// never claims that bytes or an external linked source are currently available.
pub(crate) fn readback(project: &Project) -> Result<serde_json::Value, String> {
    let mut rows = Vec::new();
    for page in project
        .drawings
        .pages
        .iter()
        .filter(|p| p.placement.is_some())
    {
        let scale = project.drawings.image_base_scale(page.id)?;
        let placement = page.placement.as_ref().unwrap();
        let corners = [
            [0., 0.],
            [page.pixels[0] as f64, 0.],
            [page.pixels[0] as f64, page.pixels[1] as f64],
            [0., page.pixels[1] as f64],
        ]
        .map(|p| page.world(p, scale));
        rows.push(serde_json::json!({"page_id":page.id,"kind":"Figure","name":page.name,"source_sha256":page.sha256,"pixels":page.pixels,"size_m":page.size_m(scale),"origin_m":[placement.origin.x,placement.origin.y],"angle_degrees":placement.angle,"story":placement.story,"worksheet":placement.worksheet,"visible":placement.visible,"opacity":placement.opacity,"frame_pixels":placement.frame,"corners_m":corners,"source_bytes":"not_checked","linked_source_refresh":"manual"}));
    }
    Ok(
        serde_json::json!({"figures":rows,"units":{"length":"m","angle":"degrees","crop":"source pixels"},"metadata_only":true}),
    )
}
