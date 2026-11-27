//! Explicit, offline import of literal Basic Engine attributes from a selected
//! Surface Catalog member. No host indices, name heuristics or AC runtime.
use super::{
    Definition,
    expr::arguments,
    program::{Program, keyword},
    source,
};
use crate::surfaces::{ImportedSurface, TextureImage};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inspect {
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub converter: PathBuf,
    #[serde(default)]
    pub converter_sha256: String,
    #[serde(default)]
    pub action: Action,
    #[serde(default)]
    pub query: String,
    /// Relative catalog member. Omit to browse; select one to parse it.
    #[serde(default)]
    pub member: Option<PathBuf>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "page_size")]
    pub limit: usize,
}
/// Source inspection is separate from durable local installation. Installed
/// browsing never resolves a source or converter path.
#[derive(Clone, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    #[default]
    Inspect,
    Install,
    Update,
    ListInstalled,
    InstalledAll,
    Installed {
        id: String,
    },
}
mod installed;
pub use installed::Summary as InstalledSummary;
impl Default for Inspect {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            converter: PathBuf::new(),
            converter_sha256: String::new(),
            action: Action::default(),
            query: String::new(),
            member: None,
            offset: 0,
            limit: page_size(),
        }
    }
}
fn page_size() -> usize {
    40
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Candidate {
    pub name: String,
    pub color: [u8; 3],
    pub transparency: u8,
    pub imported: Arc<ImportedSurface>,
}
impl Candidate {
    pub fn add_to(
        &self,
        library: &mut crate::surfaces::SurfaceLibrary,
    ) -> Result<crate::surfaces::SurfaceId, String> {
        if let Some(s) = library
            .surfaces
            .iter()
            .find(|s| s.imported.as_ref() == Some(&self.imported))
        {
            return Ok(s.id);
        }
        if let Some(t) = &self.imported.texture {
            let bytes = hex_decode(&t.png_hex)?;
            let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(512);
            limits.max_image_height = Some(512);
            limits.max_alloc = Some(4 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|e| e.to_string())?;
            if image.width() != t.width || image.height() != t.height {
                return Err("SURFACE_TEXTURE_DIMENSIONS".into());
            }
        }
        let mut draft = library.clone();
        let id = draft.add(self.name.clone(), self.color, self.transparency);
        draft.surface_mut(id).unwrap().imported = Some(self.imported.clone());
        draft.validate()?;
        *library = draft;
        Ok(id)
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct ResultSet {
    pub members: Vec<PathBuf>,
    pub total: usize,
    pub next_offset: Option<usize>,
    pub selected: Option<Candidate>,
    pub source_sha256: String,
    pub cache_reused: bool,
    pub installed_id: Option<String>,
    pub libraries: Vec<InstalledSummary>,
    pub member_error: Option<String>,
}
fn walk(root: &Path, at: &Path, out: &mut Vec<PathBuf>, depth: usize) -> Result<(), String> {
    if depth > 20 || out.len() > 16384 {
        return Err("SURFACE_CATALOG_LIMIT".into());
    }
    for entry in std::fs::read_dir(at).map_err(|e| e.to_string())? {
        if out.len() >= 16384 {
            return Err("SURFACE_CATALOG_LIMIT".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if ty.is_symlink() {
            continue;
        }
        if ty.is_dir() {
            walk(root, &entry.path(), out, depth + 1)?;
        } else if ty.is_file() {
            out.push(
                entry
                    .path()
                    .strip_prefix(root)
                    .map_err(|e| e.to_string())?
                    .to_path_buf(),
            );
        }
    }
    Ok(())
}
pub fn inspect(p: &Inspect, cancelled: &AtomicBool) -> Result<ResultSet, String> {
    if !(1..=100).contains(&p.limit) || p.query.len() > 256 {
        return Err("SURFACE_QUERY_LIMIT".into());
    }
    match &p.action {
        Action::ListInstalled => return installed::list(p),
        Action::InstalledAll => return installed::query_all(p),
        Action::Installed { id } => return installed::query(p, id),
        _ => {}
    }
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    let path = p.path.canonicalize().map_err(|e| e.to_string())?;
    let converter_hash = source::file_hash(&p.converter, 512 * 1024 * 1024)?;
    if converter_hash != p.converter_sha256 {
        return Err("GSM_CONVERTER_IDENTITY_CHANGED".into());
    }
    let source_hash = source::file_hash(&path, 1024 * 1024 * 1024)?;
    if matches!(p.action, Action::Install) {
        let id = crate::automation_journal::canonical_hash(&(&source_hash, &converter_hash, 1u32))?;
        if installed::exists(&id)? {
            return installed::query(p, &id);
        }
    }
    let key = crate::automation_journal::canonical_hash(&(&source_hash, &converter_hash, 1u32))?;
    let base = crate::platform::config_dir()
        .ok_or("SURFACE_CACHE_UNAVAILABLE")?
        .join("cache/surface-catalog-v1");
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
    let cache = base.join(&key);
    let ready = cache.join("ready.json");
    let reused = ready.is_file();
    let root = if path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("gsm"))
    {
        path.parent().ok_or("SURFACE_SOURCE_PARENT")?.to_path_buf()
    } else {
        if !reused {
            // Unique staging area + atomic publication; concurrent requests never
            // reuse incomplete extraction or overwrite a valid cache.
            let stage = base.join(format!(
                "{}-{}",
                key,
                crate::storage::new_document_identity()
            ));
            std::fs::create_dir(&stage).map_err(|e| e.to_string())?;
            let (first, _) = source::extract_package(
                &path,
                &p.converter,
                &p.converter_sha256,
                &stage.join("package"),
                cancelled,
            )?;
            let mut members = Vec::new();
            walk(&first, &first, &mut members, 0)?;
            let lcfs = members
                .iter()
                .filter(|x| x.extension().is_some_and(|e| e.eq_ignore_ascii_case("lcf")))
                .collect::<Vec<_>>();
            let content = if lcfs.len() == 1 {
                source::extract_package(
                    &first.join(lcfs[0]),
                    &p.converter,
                    &p.converter_sha256,
                    &stage.join("container"),
                    cancelled,
                )?
                .0
            } else {
                first
            };
            let relative = content.strip_prefix(&stage).map_err(|e| e.to_string())?;
            std::fs::write(
                stage.join("ready.json"),
                serde_json::to_vec(&relative).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::rename(&stage, &cache) {
                if !ready.is_file() {
                    return Err(e.to_string());
                }
                let _ = std::fs::remove_dir_all(&stage);
            }
        }
        let relative: PathBuf =
            serde_json::from_slice(&std::fs::read(&ready).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        if relative
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err("SURFACE_CACHE_PATH".into());
        }
        cache.join(relative)
    };
    let mut files = Vec::new();
    walk(&root, &root, &mut files, 0)?;
    files.sort();
    let mut members = files
        .iter()
        .filter(|x| x.extension().is_some_and(|e| e.eq_ignore_ascii_case("gsm")))
        .filter(|x| {
            x.to_string_lossy()
                .to_lowercase()
                .contains(&p.query.to_lowercase())
        })
        .cloned()
        .collect::<Vec<_>>();
    if matches!(p.action, Action::Install | Action::Update) {
        let mut entries = std::collections::BTreeMap::new();
        for member in files
            .iter()
            .filter(|x| x.extension().is_some_and(|e| e.eq_ignore_ascii_case("gsm")))
        {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("gsm"))
                && root.join(member) != path
            {
                continue;
            }
            if cancelled.load(std::sync::atomic::Ordering::Acquire) {
                return Err("GSM_CANCELLED".into());
            }
            let result = parse_member(
                p,
                member,
                &path,
                &root,
                &files,
                &base,
                &source_hash,
                &converter_hash,
                cancelled,
            );
            entries.insert(member.clone(), result);
        }
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        let id = installed::publish(&path, &source_hash, &converter_hash, entries, cancelled)?;
        return installed::query(p, &id);
    }
    let selected = if let Some(member) = &p.member {
        if !files.contains(member)
            || !member
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("gsm"))
        {
            return Err("SURFACE_MEMBER_NOT_FOUND".into());
        }
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gsm"))
            && root.join(member) != path
        {
            return Err("SURFACE_MEMBER_OUTSIDE_SOURCE".into());
        }
        Some(parse_member(
            p,
            member,
            &path,
            &root,
            &files,
            &base,
            &source_hash,
            &converter_hash,
            cancelled,
        )?)
    } else {
        None
    };
    let total = members.len();
    if p.offset > total {
        return Err("SURFACE_QUERY_OFFSET".into());
    }
    let end = p.offset.saturating_add(p.limit).min(total);
    members = members[p.offset..end].to_vec();
    Ok(ResultSet {
        members,
        total,
        next_offset: (end < total).then_some(end),
        selected,
        source_sha256: source_hash,
        cache_reused: reused,
        installed_id: None,
        libraries: Vec::new(),
        member_error: None,
    })
}
fn parse_member(
    p: &Inspect,
    member: &Path,
    path: &Path,
    root: &Path,
    files: &[PathBuf],
    base: &Path,
    source_hash: &str,
    converter_hash: &str,
    cancelled: &AtomicBool,
) -> Result<Candidate, String> {
    let member_hash = source::file_hash(&root.join(member), 64 * 1024 * 1024)?;
    let parsed_key = crate::automation_journal::canonical_hash(&(
        &member_hash,
        &source_hash,
        &converter_hash,
        1u32,
    ))?;
    let parsed_file = base.join(format!("{parsed_key}.json"));
    if parsed_file.is_file() {
        Ok(
            serde_json::from_slice(&std::fs::read(parsed_file).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?,
        )
    } else {
        let work = base.join(format!("parse-{}", crate::storage::new_document_identity()));
        let (definition, identity) = source::load_gsm(
            &root.join(member),
            &p.converter,
            &p.converter_sha256,
            &work,
            cancelled,
        )?;
        let value = parse(
            &definition,
            path.to_string_lossy().into_owned(),
            source_hash.to_owned(),
            identity.sha256,
            converter_hash.to_owned(),
            &root,
            &files,
        )?;
        std::fs::write(
            parsed_file,
            serde_json::to_vec(&value).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        Ok(value)
    }
}
fn named(s: &str) -> Result<(String, &str), String> {
    let s = s.trim();
    let q = s.chars().next().ok_or("SURFACE_LITERAL_NAME")?;
    if q != '"' && q != '`' {
        return Err("SURFACE_LITERAL_NAME".into());
    }
    let end = s[1..].find(q).ok_or("SURFACE_LITERAL_NAME")? + 1;
    Ok((
        s[1..end].to_owned(),
        s[end + 1..].trim().trim_start_matches(',').trim(),
    ))
}
fn local_name(s: &str) -> Result<String, String> {
    let s = s.trim();
    let s = if s.starts_with("_(") && s.ends_with(')') {
        &s[2..s.len() - 1]
    } else {
        s
    };
    let (name, tail) = named(s)?;
    if !tail.is_empty() {
        return Err("SURFACE_DYNAMIC_TEXTURE_UNSUPPORTED".into());
    }
    Ok(name)
}
pub fn parse(
    d: &Definition,
    source_path: String,
    source_sha256: String,
    member_sha256: String,
    converter_sha256: String,
    root: &Path,
    files: &[PathBuf],
) -> Result<Candidate, String> {
    if d.version != 46 {
        return Err("SURFACE_GSM_VERSION_UNSUPPORTED".into());
    }
    let program = Program::parse(d.scripts.get("Script_1D").ok_or("SURFACE_MASTER_MISSING")?)?;
    let definitions = program
        .lines
        .iter()
        .filter(|l| l.text.to_ascii_lowercase().starts_with("define material"))
        .collect::<Vec<_>>();
    if definitions.len() != 1 {
        return Err("SURFACE_EXPECTED_ONE_LITERAL_MATERIAL".into());
    }
    let source = &definitions[0].text[15..];
    let (name, tail) = named(source)?;
    let core = keyword(tail, "ADDITIONAL_DATA").map_or(tail, |i| &tail[..i]);
    let args = arguments(core)?;
    if args.len() != 20 || args[0].trim() != "20" {
        return Err("SURFACE_BASIC_TYPE_UNSUPPORTED".into());
    }
    let number = |i: usize| -> Result<f64, String> {
        let n = args[i]
            .trim()
            .parse::<f64>()
            .map_err(|_| "SURFACE_NONLITERAL_PROPERTY")?;
        if !n.is_finite() {
            return Err("SURFACE_NONFINITE_PROPERTY".into());
        }
        Ok(n)
    };
    let rgb = [number(1)?, number(2)?, number(3)?];
    let transparency = number(7)?;
    if rgb.iter().any(|v| !(0. ..=1.).contains(v)) || !(0. ..=1.).contains(&transparency) {
        return Err("SURFACE_PROPERTY_RANGE".into());
    }
    let mut limitations = vec![
        "Basic RGB only; Cineware/Redshift procedural and reflection channels are not converted"
            .into(),
        "Opacity is stored; transparency/refraction rendering is unsupported".into(),
    ];
    let texture = if args[19].trim() == "0" {
        None
    } else {
        let texture_ref = args[19].trim();
        let inner = texture_ref
            .strip_prefix("ind(")
            .and_then(|s| s.strip_suffix(')'))
            .ok_or("SURFACE_TEXTURE_REFERENCE_UNSUPPORTED")?;
        let r = arguments(inner)?;
        if r.len() != 2 || !r[0].eq_ignore_ascii_case("texture") {
            return Err("SURFACE_TEXTURE_REFERENCE_UNSUPPORTED".into());
        }
        let texture_name = local_name(r[1])?;
        let mut found = None;
        for line in &program.lines {
            if !line.text.to_ascii_lowercase().starts_with("define texture") {
                continue;
            }
            let (symbol, tail) = named(&line.text[14..])?;
            if symbol != texture_name {
                continue;
            }
            if found.is_some() {
                return Err("SURFACE_TEXTURE_AMBIGUOUS".into());
            }
            let a = arguments(tail)?;
            if a.len() != 5 {
                return Err("SURFACE_TEXTURE_DEFINITION_UNSUPPORTED".into());
            }
            let filename = local_name(a[0])?;
            let size = [
                a[1].parse::<f64>().map_err(|_| "SURFACE_TEXTURE_SIZE")?,
                a[2].parse::<f64>().map_err(|_| "SURFACE_TEXTURE_SIZE")?,
            ];
            if size
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || *v > 1000.)
            {
                return Err("SURFACE_TEXTURE_SIZE".into());
            }
            let matches = files
                .iter()
                .filter(|p| {
                    p.file_stem()
                        .is_some_and(|s| s.to_string_lossy() == filename)
                        && p.extension().is_some_and(|e| {
                            e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("png")
                        })
                })
                .collect::<Vec<_>>();
            if matches.len() != 1 {
                return Err(format!("SURFACE_TEXTURE_MISSING_OR_AMBIGUOUS: {filename}"));
            }
            let path = root.join(matches[0]);
            if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 16 * 1024 * 1024 {
                return Err("SURFACE_IMAGE_LIMIT: source bytes or dimensions".into());
            }
            let mut reader = image::ImageReader::open(&path).map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            limits.max_alloc = Some(256 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|e| e.to_string())?;
            if image.width() > 8192 || image.height() > 8192 {
                return Err("SURFACE_IMAGE_LIMIT: source bytes or dimensions".into());
            }
            let mut image = if image.width() > 512 || image.height() > 512 {
                image.thumbnail(512, 512)
            } else {
                image
            };
            let encode = |image: &image::DynamicImage| -> Result<Vec<u8>, String> {
                let mut png = std::io::Cursor::new(Vec::new());
                image::DynamicImage::ImageRgba8(image.to_rgba8())
                    .write_to(&mut png, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                Ok(png.into_inner())
            };
            let mut bytes = encode(&image)?;
            if bytes.len() > 1024 * 1024 {
                image = image.thumbnail(480, 480);
                bytes = encode(&image)?;
            }
            if bytes.len() > 1024 * 1024 {
                return Err("SURFACE_IMAGE_LIMIT: encoded PNG".into());
            }
            found = Some(TextureImage {
                png_hex: hex_encode(&bytes),
                sha256: source::file_hash(&path, 16 * 1024 * 1024)?,
                size_mm: size.map(|m| (m * 1000.).round() as u32),
                width: image.width(),
                height: image.height(),
            });
        }
        if found.is_none() {
            return Err("SURFACE_TEXTURE_SYMBOL_MISSING".into());
        }
        limitations.push("Texture uses OA local box projection; GDL COOR/TEVE and texture flags are not reproduced".into());
        found
    };
    Ok(Candidate {
        name,
        color: rgb.map(|v| (v * 255.).round() as u8),
        transparency: (transparency * 100.).round() as u8,
        imported: Arc::new(ImportedSurface {
            source_path,
            source_sha256,
            member_sha256,
            converter_sha256,
            main_guid: d.main_guid.clone(),
            limitations,
            texture,
        }),
    })
}
pub fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}
pub fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err("SURFACE_TEXTURE_ENCODING".into());
    }
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| {
            let digit = |c: u8| match c {
                b'0'..=b'9' => Ok(c - b'0'),
                b'a'..=b'f' => Ok(c - b'a' + 10),
                _ => Err("SURFACE_TEXTURE_ENCODING".to_owned()),
            };
            Ok(digit(b[0])? * 16 + digit(b[1])?)
        })
        .collect()
}

// Read admissions contain immutable assets, never a Project or an undo stack.
static ADMITTED: std::sync::Mutex<std::collections::VecDeque<(String, Candidate)>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());
pub fn admit(candidate: &Candidate) -> Result<String, String> {
    let id = crate::automation_journal::canonical_hash(candidate)?;
    let mut cache = ADMITTED
        .lock()
        .map_err(|_| "SURFACE_ADMISSION_UNAVAILABLE")?;
    cache.retain(|(k, _)| k != &id);
    cache.push_back((id.clone(), candidate.clone()));
    while cache.len() > 32 {
        cache.pop_front();
    }
    Ok(id)
}
pub fn resolve(id: &str) -> Result<Candidate, String> {
    if let Some(candidate) = ADMITTED
        .lock()
        .map_err(|_| "SURFACE_ADMISSION_UNAVAILABLE")?
        .iter()
        .find(|(k, _)| k == id)
        .map(|(_, v)| v.clone())
    {
        return Ok(candidate);
    }
    installed::candidate(id).map_err(|e| format!("SURFACE_NOT_ADMITTED: {e}"))
}

impl ResultSet {
    pub fn readback(&self) -> Result<serde_json::Value, String> {
        let selected = if let Some(s) = &self.selected {
            Some(
                serde_json::json!({"candidate_id":admit(s)?,"name":s.name,"color":s.color,"transparency":s.transparency,"source":s.imported.readback()}),
            )
        } else {
            None
        };
        Ok(
            serde_json::json!({"members":self.members,"total":self.total,"next_offset":self.next_offset,"selected":selected,"source_sha256":self.source_sha256,"cache_reused":self.cache_reused,"requires_archicad_running":false,"installed_id":self.installed_id,"libraries":self.libraries,"member_error":self.member_error}),
        )
    }
}
