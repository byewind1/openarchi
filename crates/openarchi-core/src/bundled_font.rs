//! Bundled Simplified Chinese font shared by headless publication output.
//!
//! Noto Sans SC Regular, licensed under the SIL Open Font License 1.1.
//! See `assets/fonts/README.md` and `assets/fonts/OFL.txt`. The desktop shell
//! (`src/fonts.rs`) re-exports this constant and additionally prefers an
//! installed system CJK font before falling back to this embedded copy.

pub const BUNDLED_CJK_FONT: &[u8] = include_bytes!("../../../assets/fonts/NotoSansSC-Regular.ttf");
