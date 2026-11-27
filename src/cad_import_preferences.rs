//! Global CAD import defaults. No Project, view, model history or mode ownership.
use serde::{Deserialize, Serialize};
use std::{fs, io::Write, path::Path};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    pub converter: String,
    pub fallback_metres_per_unit: f64,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            converter: String::new(),
            fallback_metres_per_unit: 1.,
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported CAD import settings version".into());
        }
        if !self.fallback_metres_per_unit.is_finite()
            || !(1e-9..=1e6).contains(&self.fallback_metres_per_unit)
        {
            return Err("Invalid CAD transform".into());
        }
        if !self.converter.trim().is_empty() && !Path::new(self.converter.trim()).is_file() {
            return Err("CAD converter does not exist".into());
        }
        Ok(())
    }
}
pub fn load(path: &Path) -> Result<Preferences, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Preferences::default()),
        Err(e) => return Err(e.to_string()),
    };
    if bytes.len() > 16 * 1024 {
        return Err("CAD import settings are too large".into());
    }
    let value: Preferences = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if value.version != 1 {
        return Err("Unsupported CAD import settings version".into());
    }
    if !value.fallback_metres_per_unit.is_finite()
        || !(1e-9..=1e6).contains(&value.fallback_metres_per_unit)
    {
        return Err("Invalid CAD transform".into());
    }
    // A converter may have moved since saving; discovery skips stale paths.
    Ok(value)
}
pub fn save(path: &Path, value: &Preferences) -> Result<(), String> {
    value.validate()?;
    load(path)?; // Preserve malformed/newer existing files.
    let parent = path.parent().ok_or("CAD settings directory unavailable")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = parent.join(format!(
        ".cad-import-{}.tmp",
        crate::storage::new_document_identity()
    ));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(&serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
