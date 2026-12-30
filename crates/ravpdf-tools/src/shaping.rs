//! OpenType Complex Text Layout (CTL), BiDi, Kerning, Ligature, and CJK Shaping via `rustybuzz`.
//!
//! `rustybuzz` is a pure-Rust port of the HarfBuzz shaping engine (Section 7.3, FR-04, NFR-09.1).
//!
//! Traceability:
//! - FR-04 (Complex script and typographic text metrics)
//! - NFR-09.1 (Unicode text shaping across Latin, Arabic, Hebrew, Indic, and CJK scripts)
//! - Section 7.3 (Font Management and OpenType layout tables GSUB/GPOS)

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

/// A single positioned glyph produced by HarfBuzz/OpenType shaping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub cluster: u32,
    /// Horizontal advance scaled to PDF user-space points.
    pub x_advance: f32,
    /// Vertical advance scaled to PDF user-space points.
    pub y_advance: f32,
    /// Horizontal positioning offset scaled to PDF user-space points.
    pub x_offset: f32,
    /// Vertical positioning offset scaled to PDF user-space points.
    pub y_offset: f32,
}

/// Result of shaping a Unicode text run against a TrueType/OpenType font binary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapedRun {
    pub glyphs: Vec<ShapedGlyph>,
    pub total_x_advance: f32,
    pub total_y_advance: f32,
    pub units_per_em: u16,
    pub is_rtl: bool,
}

/// Shapes `text` with OpenType GSUB/GPOS tables using `rustybuzz` (HarfBuzz port) and scales
/// advances/offsets into PDF points for `font_size`.
pub fn shape_text_run(font_bytes: &[u8], text: &str, font_size: f32) -> Result<ShapedRun> {
    let face = rustybuzz::Face::from_slice(font_bytes, 0)
        .ok_or_else(|| anyhow!("Failed to parse font binary for OpenType shaping"))?;
    let upem = face.units_per_em();
    if upem <= 0 {
        return Err(anyhow!("Font reports invalid units_per_em <= 0"));
    }
    let scale = font_size / upem as f32;

    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    let is_rtl = buffer.direction() == rustybuzz::Direction::RightToLeft;

    let glyph_buffer = rustybuzz::shape(&face, &[], buffer);
    let infos = glyph_buffer.glyph_infos();
    let positions = glyph_buffer.glyph_positions();

    let mut glyphs = Vec::with_capacity(infos.len());
    let mut total_x_advance = 0.0f32;
    let mut total_y_advance = 0.0f32;

    for (info, pos) in infos.iter().zip(positions.iter()) {
        let xa = pos.x_advance as f32 * scale;
        let ya = pos.y_advance as f32 * scale;
        total_x_advance += xa;
        total_y_advance += ya;
        glyphs.push(ShapedGlyph {
            glyph_id: info.glyph_id,
            cluster: info.cluster,
            x_advance: xa,
            y_advance: ya,
            x_offset: pos.x_offset as f32 * scale,
            y_offset: pos.y_offset as f32 * scale,
        });
    }

    Ok(ShapedRun {
        glyphs,
        total_x_advance,
        total_y_advance,
        units_per_em: upem as u16,
        is_rtl,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shape_text_run_rejects_invalid_font_and_shapes_os_font() {
        assert!(shape_text_run(b"not a font", "Hello", 12.0).is_err());

        #[cfg(target_os = "windows")]
        if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\arial.ttf") {
            let run = shape_text_run(&bytes, "AVATAR fi", 12.0).expect("shape arial");
            assert!(!run.glyphs.is_empty());
            assert!(run.total_x_advance > 0.0);
            assert!(!run.is_rtl);

            let rtl = shape_text_run(&bytes, "مرحبا", 12.0).expect("shape arabic");
            assert!(!rtl.glyphs.is_empty());
            assert!(rtl.is_rtl);
        }
    }
}
