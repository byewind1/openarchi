//! Host-only admission of already-authorized image sources into drawing-assets.
//!
//! This module does not grant file access or accept arbitrary wire paths. Callers
//! must bind the original source authority, project/session and source context
//! before scheduling IO, then recheck that context before preparing a model edit.
//! Decode and cache publication use one owned byte snapshot. Cancellation leaves
//! immutable cache objects in place: another project/preview/Undo may need them.
use crate::drawings::{self, SourcePage};
use schemars::JsonSchema;
use serde::Serialize;
use std::path::Path;

/// Same encoded-byte limit as drawings::source_bytes. File reads use that helper;
/// memory inputs must be bounded before copying, hashing or decoding as well.
pub const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;

/// Informational readback only. It is not an admission token or model input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FigureAssetDescription {
    pub display_name: String,
    pub sha256: String,
    pub pixels: [u32; 2],
    pub byte_length: usize,
    pub mime_type: String,
}

/// No serde traits, no public fields, no constructor from client metadata.
/// This proves a bounded byte/hash/decode admission, not continuing authorization
/// or immunity to later external tampering with a cache directory.
#[derive(Debug)]
pub(crate) struct AdmittedFigureAsset {
    page: SourcePage,
    description: FigureAssetDescription,
}

impl AdmittedFigureAsset {
    /// Planner input only; it must allocate the actual document page/region IDs.
    /// The source is unplaced and unlinked, regardless of the input page placement.
    pub(crate) fn page(&self) -> SourcePage {
        self.page.clone()
    }

    pub(crate) fn description(&self) -> FigureAssetDescription {
        self.description.clone()
    }
}

fn validate_metadata(expected_sha256: &str, display_name: &str) -> Result<(), String> {
    if expected_sha256.len() != 64
        || !expected_sha256
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
    {
        return Err(
            "Figure expected SHA-256 must contain 64 lowercase hexadecimal characters".into(),
        );
    }
    if display_name.trim().is_empty()
        || display_name.len() > 256
        || display_name.chars().any(char::is_control)
    {
        return Err("Figure source display name must be nonblank, at most 256 UTF-8 bytes, without control characters".into());
    }
    Ok(())
}

/// Bytes must already be covered by the caller's original source authorization.
/// This function never opens a source path or creates/renews a write grant.
pub(crate) fn from_authorized_bytes(
    bytes: &[u8],
    expected_sha256: &str,
    display_name: &str,
    cache: &Path,
) -> Result<AdmittedFigureAsset, String> {
    validate_metadata(expected_sha256, display_name)?;
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err("Figure source exceeds 32 MiB".into());
    }
    admit_owned(bytes.to_vec(), expected_sha256, display_name, None, cache)
}

/// `page` must come from the current authoritative project, never a wire object.
/// The caller checks target/revision/source context before this background read.
/// verified_bytes uses the existing bounded source reader; no linked-source
/// refresh occurs, and the original file is not reopened after this byte snapshot.
pub(crate) fn from_registered_page(
    page: &SourcePage,
    expected_sha256: &str,
    cache: &Path,
) -> Result<AdmittedFigureAsset, String> {
    validate_metadata(expected_sha256, &page.name)?;
    if page.sha256 != expected_sha256 {
        return Err("Registered Figure source has changed".into());
    }
    // Do not block on directories/devices/FIFOs or follow a substituted final
    // symlink. Hash verification below still controls the actual bytes read.
    let metadata = std::fs::symlink_metadata(&page.path).map_err(|e| e.to_string())?;
    if !metadata.file_type().is_file() {
        return Err("Registered Figure source must be a regular non-symlink file".into());
    }
    let bytes = drawings::verified_bytes(page)?;
    admit_owned(bytes, expected_sha256, &page.name, Some(page.pixels), cache)
}

fn admit_owned(
    bytes: Vec<u8>,
    expected_sha256: &str,
    display_name: &str,
    expected_pixels: Option<[u32; 2]>,
    cache: &Path,
) -> Result<AdmittedFigureAsset, String> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err("Figure source exceeds 32 MiB".into());
    }
    let sha256 = drawings::digest(&bytes);
    if sha256 != expected_sha256 {
        return Err("Figure source SHA-256 does not match the original request".into());
    }
    // This existing decoder enforces single-page PNG/JPEG, no APNG, dimensions
    // <=16384 per axis, <=16M pixels and the existing decode allocation budget.
    let image = drawings::decode(&bytes)?;
    let pixels = [image.width(), image.height()];
    if expected_pixels.is_some_and(|expected| expected != pixels) {
        return Err(
            "Registered Figure source pixel dimensions do not match its verified bytes".into(),
        );
    }
    drop(image);
    let mime_type = match image::guess_format(&bytes).map_err(|e| e.to_string())? {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        _ => return Err("Only single-page PNG and JPEG are supported".into()),
    };
    // Side effect is immutable content-addressed cache publication, never a
    // Project mutation. Never reread the original source for decode or store.
    let path = drawings::store(&bytes, cache)?;
    let description = FigureAssetDescription {
        display_name: display_name.into(),
        sha256: sha256.clone(),
        pixels,
        byte_length: bytes.len(),
        mime_type: mime_type.into(),
    };
    Ok(AdmittedFigureAsset {
        page: SourcePage {
            id: 0,
            name: display_name.into(),
            sha256,
            path,
            pixels,
            display_scale: [1., 1.],
            placement: None,
            linked_source: None,
        },
        description,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Cursor, path::PathBuf};

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "openarchi-figure-admission-{}",
                crate::storage::new_document_identity()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn cache(&self) -> PathBuf {
            self.0.join("drawing-assets")
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn encoded(format: image::ImageFormat, width: u32, height: u32) -> Vec<u8> {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            width,
            height,
            image::Rgb([20, 80, 140]),
        ));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn admitted_png_is_an_independently_readable_immutable_asset_not_a_project_edit() {
        let sandbox = Sandbox::new();
        let mut bytes = encoded(image::ImageFormat::Png, 4, 2);
        let original = bytes.clone();
        let sha = drawings::digest(&bytes);
        let asset = from_authorized_bytes(&bytes, &sha, "已授权方案图", &sandbox.cache()).unwrap();
        assert_eq!(bytes, original);
        let page = asset.page();
        assert_eq!(page.id, 0);
        assert!(page.placement.is_none());
        assert!(page.linked_source.is_none());
        assert_eq!(page.display_scale, [1., 1.]);
        assert_eq!(drawings::verified_bytes(&page).unwrap(), original);
        assert_eq!(
            drawings::decode(&drawings::verified_bytes(&page).unwrap())
                .unwrap()
                .dimensions(),
            (4, 2)
        );
        let description = asset.description();
        assert_eq!(description.pixels, [4, 2]);
        assert_eq!(description.byte_length, original.len());
        assert_eq!(description.mime_type, "image/png");
        let readback = serde_json::to_value(&description).unwrap();
        assert!(readback.get("path").is_none());
        assert!(readback.get("placement").is_none());
        bytes.fill(0); // caller changes its source memory after admission
        assert_eq!(drawings::verified_bytes(&page).unwrap(), original);
        drop(asset); // cancellation/drop does not remove a shared cache object
        assert_eq!(drawings::verified_bytes(&page).unwrap(), original);
        let duplicate =
            from_authorized_bytes(&original, &sha, "第二个名称", &sandbox.cache()).unwrap();
        assert_eq!(duplicate.page().path, page.path);
    }

    #[test]
    fn registered_page_admission_uses_frozen_bytes_and_refuses_stale_metadata() {
        let sandbox = Sandbox::new();
        let bytes = encoded(image::ImageFormat::Jpeg, 3, 2);
        let original = sandbox.0.join("registered.jpg");
        std::fs::write(&original, &bytes).unwrap();
        let page = SourcePage {
            id: 41,
            name: "登记图像".into(),
            sha256: drawings::digest(&bytes),
            path: original.clone(),
            pixels: [3, 2],
            display_scale: [2., 3.],
            placement: None,
            linked_source: Some(original.clone()),
        };
        let before = page.clone();
        let asset = from_registered_page(&page, &page.sha256, &sandbox.cache()).unwrap();
        assert_eq!(page, before);
        assert_eq!(asset.description().mime_type, "image/jpeg");
        assert!(asset.page().linked_source.is_none());
        assert_ne!(asset.page().path, page.path);
        let mut wrong_pixels = page.clone();
        wrong_pixels.pixels = [30, 20];
        assert!(from_registered_page(&wrong_pixels, &page.sha256, &sandbox.cache()).is_err());
        assert!(from_registered_page(&page, &"0".repeat(64), &sandbox.cache()).is_err());
        std::fs::write(&original, b"changed original").unwrap();
        assert!(from_registered_page(&page, &page.sha256, &sandbox.cache()).is_err());
        assert_eq!(drawings::verified_bytes(&asset.page()).unwrap(), bytes);
        std::fs::remove_file(&original).unwrap();
        assert_eq!(drawings::verified_bytes(&asset.page()).unwrap(), bytes);
    }

    #[test]
    fn bad_hash_format_name_or_unsupported_content_does_not_publish_assets() {
        let sandbox = Sandbox::new();
        let bytes = encoded(image::ImageFormat::Png, 2, 2);
        let sha = drawings::digest(&bytes);
        assert!(from_authorized_bytes(&bytes, &"0".repeat(64), "image", &sandbox.cache()).is_err());
        assert!(from_authorized_bytes(&bytes, "not-a-hash", "image", &sandbox.cache()).is_err());
        assert!(from_authorized_bytes(&bytes, &sha, "\n", &sandbox.cache()).is_err());
        assert!(from_authorized_bytes(&bytes, &sha, &"长".repeat(100), &sandbox.cache()).is_err());
        for unsupported in [
            b"not an image".to_vec(),
            b"GIF89a\x01\x00\x01\x00\x00\x00\x00".to_vec(),
        ] {
            assert!(
                from_authorized_bytes(
                    &unsupported,
                    &drawings::digest(&unsupported),
                    "image",
                    &sandbox.cache()
                )
                .is_err()
            );
        }
        assert!(!sandbox.cache().exists());
    }

    #[test]
    fn encoded_and_pixel_budgets_refuse_before_cache_publication() {
        let sandbox = Sandbox::new();
        let oversized = vec![0_u8; MAX_SOURCE_BYTES + 1];
        assert!(
            from_authorized_bytes(&oversized, &"0".repeat(64), "large", &sandbox.cache())
                .unwrap_err()
                .contains("32 MiB")
        );
        // Efficiently encoded image, still forbidden by actual decoded dimensions.
        let pixels = encoded(image::ImageFormat::Png, 16385, 1);
        assert!(
            from_authorized_bytes(
                &pixels,
                &drawings::digest(&pixels),
                "wide",
                &sandbox.cache()
            )
            .unwrap_err()
            .contains("pixel limits")
        );
        assert!(!sandbox.cache().exists());
    }

    #[test]
    fn conflicting_cache_object_is_not_overwritten_or_silently_trusted() {
        let sandbox = Sandbox::new();
        let bytes = encoded(image::ImageFormat::Png, 2, 3);
        let sha = drawings::digest(&bytes);
        std::fs::create_dir(&sandbox.cache()).unwrap();
        let collision = sandbox.cache().join(format!("{sha}.image"));
        std::fs::write(&collision, b"existing unrelated bytes").unwrap();
        assert!(from_authorized_bytes(&bytes, &sha, "image", &sandbox.cache()).is_err());
        assert_eq!(
            std::fs::read(&collision).unwrap(),
            b"existing unrelated bytes"
        );
        assert_eq!(std::fs::read_dir(sandbox.cache()).unwrap().count(), 1);
    }
}
