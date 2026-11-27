//! Raster placement sizing, independent of source calibration and image bytes.
//! UI and Agent callers prepare the same document edit before SetDrawings commits it.
use super::{DrawingDocument, SourcePage};
use crate::model::Point;

pub const MIN_IMAGE_SIZE_M: f64 = 0.000001;
pub const MAX_IMAGE_SIZE_M: f64 = 100_000.;

impl SourcePage {
    /// Source pixels (X right, Y down) to placed model coordinates. Legacy pages
    /// use the origin without applying the separately owned Trace transform.
    pub fn world(&self, pixel: [f64; 2], base_scale: f64) -> Point {
        let stretched = [
            pixel[0] * self.display_scale[0],
            pixel[1] * self.display_scale[1],
        ];
        self.placement.as_ref().map_or_else(
            || Point::new(stretched[0] * base_scale, -stretched[1] * base_scale),
            |placement| placement.world(stretched, base_scale),
        )
    }

    /// Exact inverse of world for a validated positive display scale.
    pub fn pixel(&self, world: Point, base_scale: f64) -> [f64; 2] {
        let stretched = self.placement.as_ref().map_or_else(
            || [world.x / base_scale, -world.y / base_scale],
            |placement| placement.pixel(world, base_scale),
        );
        [
            stretched[0] / self.display_scale[0],
            stretched[1] / self.display_scale[1],
        ]
    }

    /// Whole source dimensions in metres; crop frames do not redefine sizing.
    pub fn size_m(&self, base_scale: f64) -> [f64; 2] {
        [
            f64::from(self.pixels[0]) * base_scale * self.display_scale[0],
            f64::from(self.pixels[1]) * base_scale * self.display_scale[1],
        ]
    }

    /// A lightweight absolute-size preview. The chosen normalized source
    /// anchor stays fixed; this does not change the document or region revisions.
    pub fn resized_to(
        &self,
        size_m: [f64; 2],
        anchor: [f64; 2],
        base_scale: f64,
    ) -> Result<SourcePage, String> {
        validate_resize_input(size_m, anchor)?;
        if self.placement.is_none() {
            return Err("Place the image before resizing".into());
        }
        validate_page_size(self, base_scale)?;
        if self.size_m(base_scale) == size_m {
            return Ok(self.clone());
        }
        let mut candidate = self.clone();
        let pixel = [
            anchor[0] * f64::from(candidate.pixels[0]),
            anchor[1] * f64::from(candidate.pixels[1]),
        ];
        let fixed = self.world(pixel, base_scale);
        candidate.display_scale = [
            size_m[0] / (f64::from(candidate.pixels[0]) * base_scale),
            size_m[1] / (f64::from(candidate.pixels[1]) * base_scale),
        ];
        let moved = candidate.world(pixel, base_scale);
        let placement = candidate.placement.as_mut().unwrap();
        placement.origin.x += fixed.x - moved.x;
        placement.origin.y += fixed.y - moved.y;
        validate_page_size(&candidate, base_scale)?;
        Ok(candidate)
    }

    /// A lightweight uniform preview about any model point, including a pivot
    /// outside the image. Only this source-page placement is cloned.
    pub fn scaled_about(
        &self,
        factor: f64,
        pivot: Point,
        base_scale: f64,
    ) -> Result<SourcePage, String> {
        let placement = self
            .placement
            .as_ref()
            .ok_or("Place the image before resizing")?;
        if !factor.is_finite() || factor <= 0. || !pivot.finite() {
            return Err("Image size must be positive and within the supported range".into());
        }
        validate_page_size(self, base_scale)?;
        if factor == 1. {
            return Ok(self.clone());
        }
        let mut candidate = self.clone();
        candidate.display_scale = self.display_scale.map(|scale| scale * factor);
        candidate.placement.as_mut().unwrap().origin = Point::new(
            pivot.x + (placement.origin.x - pivot.x) * factor,
            pivot.y + (placement.origin.y - pivot.y) * factor,
        );
        if candidate
            .size_m(base_scale)
            .iter()
            .any(|v| !v.is_finite() || !(MIN_IMAGE_SIZE_M..=MAX_IMAGE_SIZE_M).contains(v))
        {
            return Err("Image size must be positive and within the supported range".into());
        }
        validate_page_size(&candidate, base_scale)?;
        Ok(candidate)
    }
}

fn validate_resize_input(size_m: [f64; 2], anchor: [f64; 2]) -> Result<(), String> {
    if anchor
        .iter()
        .any(|v| !v.is_finite() || !(0.0..=1.).contains(v))
    {
        return Err("Choose an image anchor inside the source".into());
    }
    if size_m
        .iter()
        .any(|v| !v.is_finite() || !(MIN_IMAGE_SIZE_M..=MAX_IMAGE_SIZE_M).contains(v))
    {
        return Err("Image size must be positive and within the supported range".into());
    }
    Ok(())
}

pub(super) fn validate_page_size(page: &SourcePage, base_scale: f64) -> Result<(), String> {
    if !base_scale.is_finite()
        || base_scale <= 0.
        || page
            .display_scale
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
        || page
            .size_m(base_scale)
            .iter()
            // Preserve older positive calibrations below the input UI minimum.
            .any(|v| !v.is_finite() || *v <= 0. || *v > MAX_IMAGE_SIZE_M)
        || [
            [0., 0.],
            [f64::from(page.pixels[0]), f64::from(page.pixels[1])],
        ]
        .iter()
        .any(|pixel| !page.world(*pixel, base_scale).finite())
    {
        return Err("Image size must be positive and within the supported range".into());
    }
    Ok(())
}

impl DrawingDocument {
    /// Existing metric source calibration; resizing never changes this value.
    pub fn image_base_scale(&self, page_id: u64) -> Result<f64, String> {
        if !self.pages.iter().any(|p| p.id == page_id) {
            return Err("Select a source page".into());
        }
        self.regions
            .iter()
            .find(|region| region.page == page_id)
            .and_then(|region| region.calibration.as_ref())
            .map(|calibration| calibration.mm_per_pixel().map(|v| v / 1000.))
            .unwrap_or(Ok(0.01))
    }

    /// Prepare a raster size edit atomically. Anchor is a normalized source
    /// pixel coordinate, independent of the crop frame. Its world point stays
    /// fixed even for rotated or independently stretched images.
    pub fn resize_image(
        &mut self,
        page_id: u64,
        size_m: [f64; 2],
        anchor: [f64; 2],
    ) -> Result<(), String> {
        validate_resize_input(size_m, anchor)?;
        let base_scale = self.image_base_scale(page_id)?;
        let index = self
            .pages
            .iter()
            .position(|page| page.id == page_id)
            .unwrap();
        let candidate = self.pages[index].resized_to(size_m, anchor, base_scale)?;
        if candidate == self.pages[index] {
            return Ok(());
        }
        self.replace_resized_image(index, candidate)
    }

    pub fn scale_image_about(
        &mut self,
        page_id: u64,
        factor: f64,
        pivot: Point,
    ) -> Result<(), String> {
        let base_scale = self.image_base_scale(page_id)?;
        let index = self
            .pages
            .iter()
            .position(|page| page.id == page_id)
            .unwrap();
        let candidate = self.pages[index].scaled_about(factor, pivot, base_scale)?;
        if candidate == self.pages[index] {
            return Ok(());
        }
        self.replace_resized_image(index, candidate)
    }

    fn replace_resized_image(&mut self, index: usize, candidate: SourcePage) -> Result<(), String> {
        let page_id = candidate.id;
        let revisions = self
            .regions
            .iter()
            .enumerate()
            .filter(|(_, region)| region.page == page_id)
            .map(|(index, region)| {
                region
                    .revision
                    .checked_add(1)
                    .map(|revision| (index, revision))
                    .ok_or_else(|| "Drawing revision exhausted".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.pages[index] = candidate;
        for (index, revision) in revisions {
            self.regions[index].revision = revision;
            self.regions[index].needs_review = true;
        }
        Ok(())
    }
}
