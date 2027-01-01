//! PDF Content Stream Interpreter and Rasterizer conforming to ISO 32000-1 Section 8 and 9.
//!
//! Traceability: FR-01.1.1-7, FR-01.3.1-7, DR-02.2, NFR-01.2.

use crate::cache::{CachedFont, CachedGlyph, GlyphCacheKey, RenderCache};
use crate::color::PdfColor;
use ravpdf_core::cmap::FontEncodingInfo;
use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::Result;
use ravpdf_core::lexer::{Lexer, Token};
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfStream, PdfString};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient,
    Mask, Paint, PathBuilder, Pixmap, Point, RadialGradient, Rect, SpreadMode, Stroke, StrokeDash,
    Transform,
};

const MAX_FORM_DEPTH: usize = 32;
const MAX_IMAGE_PIXELS: u64 = 64 * 1024 * 1024;
const MAX_PARSE_DEPTH: usize = 32;
const MAX_CS_DEPTH: usize = 16;
const MAX_FUNC_DEPTH: usize = 16;
const D65_WHITE_POINT: [f32; 3] = [0.95047, 1.0, 1.08883];

#[derive(Debug, Clone)]
enum PdfFunction {
    Exponential {
        domain: (f32, f32),
        range: Option<Vec<(f32, f32)>>,
        c0: Vec<f32>,
        c1: Vec<f32>,
        n: f32,
    },
    Stitching {
        domain: (f32, f32),
        range: Option<Vec<(f32, f32)>>,
        functions: Vec<PdfFunction>,
        bounds: Vec<f32>,
        encode: Vec<(f32, f32)>,
    },
}

impl PdfFunction {
    fn parse<'r>(doc: Option<&'r PdfDocument>, obj: &'r Object, depth: usize) -> Option<Self> {
        if depth >= MAX_FUNC_DEPTH {
            return None;
        }
        let dict = resolve_obj(doc, obj)?.as_dict()?;
        let fn_type = dict.get_i64("FunctionType")?;
        let domain = dict
            .get("Domain")
            .and_then(|o| resolve_obj(doc, o))
            .and_then(Object::as_array)
            .and_then(|arr| {
                if arr.len() >= 2 {
                    let d0 = arr[0].as_f64()? as f32;
                    let d1 = arr[1].as_f64()? as f32;
                    if d0.is_finite() && d1.is_finite() {
                        Some((d0.min(d1), d0.max(d1)))
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .unwrap_or((0.0, 1.0));

        let range = dict
            .get("Range")
            .and_then(|o| resolve_obj(doc, o))
            .and_then(Object::as_array)
            .map(|arr| {
                let mut pairs = Vec::with_capacity(arr.len() / 2);
                let mut i = 0;
                while i + 1 < arr.len() {
                    if let (Some(r0), Some(r1)) = (arr[i].as_f64(), arr[i + 1].as_f64()) {
                        let lo = r0 as f32;
                        let hi = r1 as f32;
                        if lo.is_finite() && hi.is_finite() {
                            pairs.push((lo.min(hi), lo.max(hi)));
                        }
                    }
                    i += 2;
                }
                pairs
            })
            .filter(|v| !v.is_empty());

        match fn_type {
            2 => {
                let c0 = dict
                    .get("C0")
                    .and_then(|o| resolve_obj(doc, o))
                    .and_then(Object::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Object::as_f64)
                            .map(|v| v as f32)
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| vec![0.0]);
                let c1 = dict
                    .get("C1")
                    .and_then(|o| resolve_obj(doc, o))
                    .and_then(Object::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Object::as_f64)
                            .map(|v| v as f32)
                            .collect::<Vec<_>>()
                    })
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| vec![1.0]);
                let n = dict.get_f64("N").unwrap_or(1.0) as f32;
                if !n.is_finite() {
                    return None;
                }
                Some(PdfFunction::Exponential {
                    domain,
                    range,
                    c0,
                    c1,
                    n,
                })
            }
            3 => {
                let funcs_arr = dict
                    .get("Functions")
                    .and_then(|o| resolve_obj(doc, o))
                    .and_then(Object::as_array)?;
                if funcs_arr.is_empty() {
                    return None;
                }
                let mut functions = Vec::with_capacity(funcs_arr.len());
                for item in funcs_arr {
                    functions.push(PdfFunction::parse(doc, item, depth + 1)?);
                }
                let bounds: Vec<f32> = dict
                    .get("Bounds")
                    .and_then(|o| resolve_obj(doc, o))
                    .and_then(Object::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Object::as_f64)
                            .map(|v| v as f32)
                            .collect()
                    })
                    .unwrap_or_default();
                let encode_arr = dict
                    .get("Encode")
                    .and_then(|o| resolve_obj(doc, o))
                    .and_then(Object::as_array)?;
                let mut encode = Vec::with_capacity(encode_arr.len() / 2);
                let mut i = 0;
                while i + 1 < encode_arr.len() {
                    encode.push((
                        encode_arr[i].as_f64().unwrap_or(0.0) as f32,
                        encode_arr[i + 1].as_f64().unwrap_or(1.0) as f32,
                    ));
                    i += 2;
                }
                if bounds.len() < functions.len().saturating_sub(1)
                    || encode.len() < functions.len()
                {
                    return None;
                }
                Some(PdfFunction::Stitching {
                    domain,
                    range,
                    functions,
                    bounds,
                    encode,
                })
            }
            _ => None,
        }
    }

    fn eval(&self, x: f32) -> Vec<f32> {
        match self {
            PdfFunction::Exponential {
                domain,
                range,
                c0,
                c1,
                n,
            } => {
                let xc = x.clamp(domain.0, domain.1);
                let factor = if xc == 0.0 && *n == 0.0 {
                    1.0
                } else {
                    let p = xc.powf(*n);
                    if p.is_finite() {
                        p
                    } else {
                        0.0
                    }
                };
                let len = c0.len().max(c1.len());
                let mut out = Vec::with_capacity(len);
                for i in 0..len {
                    let a = c0.get(i).copied().unwrap_or(0.0);
                    let b = c1.get(i).copied().unwrap_or(1.0);
                    let mut val = a + factor * (b - a);
                    if let Some(ref r) = range {
                        if let Some(&(lo, hi)) = r.get(i) {
                            val = val.clamp(lo, hi);
                        }
                    }
                    out.push(val);
                }
                out
            }
            PdfFunction::Stitching {
                domain,
                range,
                functions,
                bounds,
                encode,
            } => {
                let xc = x.clamp(domain.0, domain.1);
                let mut idx = functions.len().saturating_sub(1);
                let mut sub_lo = domain.0;
                let mut sub_hi = domain.1;
                for (i, &b) in bounds.iter().enumerate() {
                    if i >= functions.len().saturating_sub(1) {
                        break;
                    }
                    if xc < b {
                        idx = i;
                        sub_hi = b;
                        break;
                    }
                    sub_lo = b;
                }
                let (e0, e1) = encode[idx];
                let span = sub_hi - sub_lo;
                let t = if span.abs() <= f32::EPSILON {
                    e0
                } else {
                    e0 + ((xc - sub_lo) / span) * (e1 - e0)
                };
                let mut out = functions[idx].eval(t);
                if let Some(ref r) = range {
                    for (i, val) in out.iter_mut().enumerate() {
                        if let Some(&(lo, hi)) = r.get(i) {
                            *val = val.clamp(lo, hi);
                        }
                    }
                }
                out
            }
        }
    }

    fn collect_sample_points(&self, d0: f32, d1: f32, out: &mut Vec<f32>) {
        match self {
            PdfFunction::Exponential { n, .. } => {
                if (*n - 1.0).abs() > 1e-3 {
                    const STEPS: usize = 16;
                    for i in 1..STEPS {
                        out.push(i as f32 / STEPS as f32);
                    }
                }
            }
            PdfFunction::Stitching {
                bounds, functions, ..
            } => {
                let span = d1 - d0;
                if span.abs() > f32::EPSILON {
                    let mut edges = Vec::with_capacity(bounds.len() + 2);
                    edges.push(d0);
                    edges.extend(bounds.iter().copied().filter(|b| b.is_finite()));
                    edges.push(d1);
                    for &b in bounds {
                        if b.is_finite() {
                            out.push(((b - d0) / span).clamp(0.0, 1.0));
                        }
                    }
                    for (pair, func) in edges.windows(2).zip(functions.iter()) {
                        if let PdfFunction::Exponential { n, .. } = func {
                            if (*n - 1.0).abs() > 1e-3 {
                                const SUB_STEPS: usize = 8;
                                for i in 1..SUB_STEPS {
                                    let t = pair[0]
                                        + (i as f32 / SUB_STEPS as f32) * (pair[1] - pair[0]);
                                    out.push(((t - d0) / span).clamp(0.0, 1.0));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

enum ShadingFunction {
    Single(PdfFunction),
    Multi(Vec<PdfFunction>),
}

impl ShadingFunction {
    fn parse<'r>(doc: Option<&'r PdfDocument>, obj: &'r Object) -> Option<Self> {
        let resolved = resolve_obj(doc, obj)?;
        match resolved {
            Object::Array(arr) if !arr.is_empty() => {
                let mut funcs = Vec::with_capacity(arr.len());
                for item in arr {
                    funcs.push(PdfFunction::parse(doc, item, 0)?);
                }
                Some(ShadingFunction::Multi(funcs))
            }
            _ => PdfFunction::parse(doc, resolved, 0).map(ShadingFunction::Single),
        }
    }

    fn eval(&self, t: f32) -> Vec<f32> {
        match self {
            ShadingFunction::Single(f) => f.eval(t),
            ShadingFunction::Multi(funcs) => funcs
                .iter()
                .map(|f| f.eval(t).into_iter().next().unwrap_or(0.0))
                .collect(),
        }
    }

    fn collect_sample_points(&self, d0: f32, d1: f32, out: &mut Vec<f32>) {
        match self {
            ShadingFunction::Single(f) => f.collect_sample_points(d0, d1, out),
            ShadingFunction::Multi(funcs) => {
                for f in funcs {
                    f.collect_sample_points(d0, d1, out);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
enum ActiveColorSpace {
    DeviceGray,
    DeviceRGB,
    DeviceCMYK,
    CalGray {
        gamma: f32,
        white_point: [f32; 3],
    },
    CalRGB {
        gamma: [f32; 3],
        white_point: [f32; 3],
        matrix: [f32; 9],
    },
    Lab {
        range: [f32; 4],
        white_point: [f32; 3],
    },
    Separation {
        name: String,
        alternate: Box<ActiveColorSpace>,
        tint_transform: Option<PdfFunction>,
    },
    Indexed {
        base: Box<ActiveColorSpace>,
        hival: u32,
        lookup: Vec<u8>,
    },
}

impl ActiveColorSpace {
    fn num_components(&self) -> usize {
        match self {
            ActiveColorSpace::DeviceGray
            | ActiveColorSpace::CalGray { .. }
            | ActiveColorSpace::Separation { .. }
            | ActiveColorSpace::Indexed { .. } => 1,
            ActiveColorSpace::DeviceRGB
            | ActiveColorSpace::CalRGB { .. }
            | ActiveColorSpace::Lab { .. } => 3,
            ActiveColorSpace::DeviceCMYK => 4,
        }
    }

    fn eval(&self, comps: &[f32]) -> PdfColor {
        match self {
            ActiveColorSpace::DeviceGray => PdfColor::Gray(comps.first().copied().unwrap_or(0.0)),
            ActiveColorSpace::DeviceRGB => PdfColor::Rgb(
                comps.first().copied().unwrap_or(0.0),
                comps.get(1).copied().unwrap_or(0.0),
                comps.get(2).copied().unwrap_or(0.0),
            ),
            ActiveColorSpace::DeviceCMYK => PdfColor::Cmyk(
                comps.first().copied().unwrap_or(0.0),
                comps.get(1).copied().unwrap_or(0.0),
                comps.get(2).copied().unwrap_or(0.0),
                comps.get(3).copied().unwrap_or(0.0),
            ),
            ActiveColorSpace::CalGray { gamma, white_point } => PdfColor::CalGray {
                gray: comps.first().copied().unwrap_or(0.0),
                gamma: *gamma,
                white_point: *white_point,
            },
            ActiveColorSpace::CalRGB {
                gamma,
                white_point,
                matrix,
            } => PdfColor::CalRGB {
                r: comps.first().copied().unwrap_or(0.0),
                g: comps.get(1).copied().unwrap_or(0.0),
                b: comps.get(2).copied().unwrap_or(0.0),
                gamma: *gamma,
                white_point: *white_point,
                matrix: *matrix,
            },
            ActiveColorSpace::Lab { range, white_point } => PdfColor::Lab {
                l: comps.first().copied().unwrap_or(0.0),
                a: comps.get(1).copied().unwrap_or(0.0),
                b: comps.get(2).copied().unwrap_or(0.0),
                range: *range,
                white_point: *white_point,
            },
            ActiveColorSpace::Separation {
                name,
                alternate,
                tint_transform,
            } => {
                let tint = comps.first().copied().unwrap_or(0.0).clamp(0.0, 1.0);
                if name == "All" || name == "None" {
                    PdfColor::Separation {
                        name: name.clone(),
                        tint,
                        alternate_rgb: (0.0, 0.0, 0.0),
                    }
                } else if let Some(ref func) = tint_transform {
                    let alt_comps = func.eval(tint);
                    let alt_rgb = alternate.eval(&alt_comps).to_rgb();
                    PdfColor::Separation {
                        name: name.clone(),
                        tint: 1.0,
                        alternate_rgb: alt_rgb,
                    }
                } else {
                    PdfColor::Separation {
                        name: name.clone(),
                        tint,
                        alternate_rgb: (0.0, 0.0, 0.0),
                    }
                }
            }
            ActiveColorSpace::Indexed {
                base,
                hival,
                lookup,
            } => {
                let idx = comps
                    .first()
                    .copied()
                    .unwrap_or(0.0)
                    .round()
                    .clamp(0.0, *hival as f32) as usize;
                let n = base.num_components();
                let start = match idx.checked_mul(n) {
                    Some(s) => s,
                    None => return PdfColor::BLACK,
                };
                let end = match start.checked_add(n) {
                    Some(e) if e <= lookup.len() => e,
                    _ => return PdfColor::BLACK,
                };
                let slice = &lookup[start..end];
                let base_comps: Vec<f32> = match base.as_ref() {
                    ActiveColorSpace::Lab { range, .. } => {
                        let l = (slice[0] as f32 / 255.0) * 100.0;
                        let a = range[0] + (slice[1] as f32 / 255.0) * (range[1] - range[0]);
                        let b = range[2] + (slice[2] as f32 / 255.0) * (range[3] - range[2]);
                        vec![l, a, b]
                    }
                    _ => slice.iter().map(|&b| b as f32 / 255.0).collect(),
                };
                base.eval(&base_comps)
            }
        }
    }

    fn resolve<'r>(
        doc: Option<&'r PdfDocument>,
        resources: Option<&'r PdfDictionary>,
        obj: &'r Object,
        depth: usize,
    ) -> Option<Self> {
        if depth >= MAX_CS_DEPTH {
            return None;
        }
        let resolved = resolve_obj(doc, obj)?;
        match resolved {
            Object::Name(n) => {
                let name = n.as_str().strip_prefix('/').unwrap_or(n.as_str());
                match name {
                    "DeviceGray" | "G" => Some(ActiveColorSpace::DeviceGray),
                    "DeviceRGB" | "RGB" => Some(ActiveColorSpace::DeviceRGB),
                    "DeviceCMYK" | "CMYK" => Some(ActiveColorSpace::DeviceCMYK),
                    _ => {
                        let cs_dict = resources
                            .and_then(|r| r.get("ColorSpace"))
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_dict)?;
                        let entry = cs_dict.get(name)?;
                        Self::resolve(doc, resources, entry, depth + 1)
                    }
                }
            }
            Object::Array(arr) => {
                let cs_name = arr.first()?.as_name()?;
                let cs_name = cs_name.strip_prefix('/').unwrap_or(cs_name);
                match cs_name {
                    "DeviceGray" | "G" => Some(ActiveColorSpace::DeviceGray),
                    "DeviceRGB" | "RGB" => Some(ActiveColorSpace::DeviceRGB),
                    "DeviceCMYK" | "CMYK" => Some(ActiveColorSpace::DeviceCMYK),
                    "CalGray" => {
                        let dict = arr
                            .get(1)
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_dict)?;
                        let gamma = dict.get_f64("Gamma").unwrap_or(1.0) as f32;
                        let wp = parse_f32_array3(doc, dict.get("WhitePoint"))
                            .unwrap_or(D65_WHITE_POINT);
                        Some(ActiveColorSpace::CalGray {
                            gamma: if gamma.is_finite() && gamma > 0.0 {
                                gamma
                            } else {
                                1.0
                            },
                            white_point: wp,
                        })
                    }
                    "CalRGB" => {
                        let dict = arr
                            .get(1)
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_dict)?;
                        let gamma =
                            parse_f32_array3(doc, dict.get("Gamma")).unwrap_or([1.0, 1.0, 1.0]);
                        let wp = parse_f32_array3(doc, dict.get("WhitePoint"))
                            .unwrap_or(D65_WHITE_POINT);
                        let matrix = parse_f32_array9(doc, dict.get("Matrix"))
                            .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
                        Some(ActiveColorSpace::CalRGB {
                            gamma,
                            white_point: wp,
                            matrix,
                        })
                    }
                    "Lab" => {
                        let dict = arr
                            .get(1)
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_dict)?;
                        let wp = parse_f32_array3(doc, dict.get("WhitePoint"))
                            .unwrap_or(D65_WHITE_POINT);
                        let range = dict
                            .get("Range")
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_array)
                            .and_then(|r| {
                                if r.len() >= 4 {
                                    Some([
                                        r[0].as_f64()? as f32,
                                        r[1].as_f64()? as f32,
                                        r[2].as_f64()? as f32,
                                        r[3].as_f64()? as f32,
                                    ])
                                } else {
                                    None
                                }
                            })
                            .unwrap_or([-100.0, 100.0, -100.0, 100.0]);
                        Some(ActiveColorSpace::Lab {
                            range,
                            white_point: wp,
                        })
                    }
                    "Separation" => {
                        let sep_name = arr
                            .get(1)
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_name)
                            .unwrap_or("")
                            .to_string();
                        let alternate = arr
                            .get(2)
                            .and_then(|o| Self::resolve(doc, resources, o, depth + 1))
                            .unwrap_or(ActiveColorSpace::DeviceRGB);
                        let tint_transform = arr.get(3).and_then(|o| PdfFunction::parse(doc, o, 0));
                        Some(ActiveColorSpace::Separation {
                            name: sep_name,
                            alternate: Box::new(alternate),
                            tint_transform,
                        })
                    }
                    "Indexed" | "I" => {
                        let base = arr
                            .get(1)
                            .and_then(|o| Self::resolve(doc, resources, o, depth + 1))?;
                        let hival = arr
                            .get(2)
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_i64)?
                            .clamp(0, 255) as u32;
                        let lookup_obj = arr.get(3).and_then(|o| resolve_obj(doc, o))?;
                        let lookup = match lookup_obj {
                            Object::String(s) => s.bytes.clone(),
                            Object::Stream(s) => s.decode().ok()?,
                            _ => return None,
                        };
                        Some(ActiveColorSpace::Indexed {
                            base: Box::new(base),
                            hival,
                            lookup,
                        })
                    }
                    "ICCBased" => {
                        let stream_dict = arr
                            .get(1)
                            .and_then(|o| resolve_obj(doc, o))
                            .and_then(Object::as_dict)?;
                        if let Some(alt_obj) = stream_dict.get("Alternate") {
                            if let Some(alt_cs) = Self::resolve(doc, resources, alt_obj, depth + 1)
                            {
                                return Some(alt_cs);
                            }
                        }
                        match stream_dict.get_i64("N").unwrap_or(3) {
                            1 => Some(ActiveColorSpace::DeviceGray),
                            4 => Some(ActiveColorSpace::DeviceCMYK),
                            _ => Some(ActiveColorSpace::DeviceRGB),
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
struct ColorSpaceState {
    fill_cs: ActiveColorSpace,
    stroke_cs: ActiveColorSpace,
    fill_explicit: bool,
    stroke_explicit: bool,
}

impl Default for ColorSpaceState {
    fn default() -> Self {
        Self {
            fill_cs: ActiveColorSpace::DeviceGray,
            stroke_cs: ActiveColorSpace::DeviceGray,
            fill_explicit: false,
            stroke_explicit: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DashState {
    array: Vec<f32>,
    phase: f32,
}

fn resolve_obj<'r>(doc: Option<&'r PdfDocument>, obj: &'r Object) -> Option<&'r Object> {
    match obj {
        Object::Reference(id) => doc.and_then(|d| d.objects.get(id)),
        other => Some(other),
    }
}

fn parse_f32_array3<'r>(doc: Option<&'r PdfDocument>, obj: Option<&'r Object>) -> Option<[f32; 3]> {
    let arr = resolve_obj(doc, obj?)?.as_array()?;
    if arr.len() < 3 {
        return None;
    }
    let vals = [
        arr[0].as_f64()? as f32,
        arr[1].as_f64()? as f32,
        arr[2].as_f64()? as f32,
    ];
    if vals.iter().all(|v| v.is_finite()) {
        Some(vals)
    } else {
        None
    }
}

fn parse_f32_array9<'r>(doc: Option<&'r PdfDocument>, obj: Option<&'r Object>) -> Option<[f32; 9]> {
    let arr = resolve_obj(doc, obj?)?.as_array()?;
    if arr.len() < 9 {
        return None;
    }
    let mut vals = [0.0f32; 9];
    for (slot, item) in vals.iter_mut().zip(arr.iter().take(9)) {
        let v = item.as_f64()? as f32;
        if !v.is_finite() {
            return None;
        }
        *slot = v;
    }
    Some(vals)
}

fn parse_transform_array(arr: &[Object]) -> Option<Transform> {
    if arr.len() < 6 {
        return None;
    }
    let a = arr[0].as_f64().unwrap_or(1.0) as f32;
    let b = arr[1].as_f64().unwrap_or(0.0) as f32;
    let c = arr[2].as_f64().unwrap_or(0.0) as f32;
    let d = arr[3].as_f64().unwrap_or(1.0) as f32;
    let e = arr[4].as_f64().unwrap_or(0.0) as f32;
    let f = arr[5].as_f64().unwrap_or(0.0) as f32;
    if [a, b, c, d, e, f].iter().all(|v| v.is_finite()) {
        Some(Transform::from_row(a, b, c, d, e, f))
    } else {
        None
    }
}

fn compute_bbox_to_rect_transform(bbox: [f64; 4], matrix: Transform, rect: [f64; 4]) -> Transform {
    let bx0 = bbox[0].min(bbox[2]) as f32;
    let by0 = bbox[1].min(bbox[3]) as f32;
    let bx1 = bbox[0].max(bbox[2]) as f32;
    let by1 = bbox[1].max(bbox[3]) as f32;

    let mut corners = [
        Point::from_xy(bx0, by0),
        Point::from_xy(bx1, by0),
        Point::from_xy(bx1, by1),
        Point::from_xy(bx0, by1),
    ];
    for pt in &mut corners {
        matrix.map_point(pt);
    }

    let mut tmin_x = f32::INFINITY;
    let mut tmin_y = f32::INFINITY;
    let mut tmax_x = f32::NEG_INFINITY;
    let mut tmax_y = f32::NEG_INFINITY;
    for pt in &corners {
        tmin_x = tmin_x.min(pt.x);
        tmin_y = tmin_y.min(pt.y);
        tmax_x = tmax_x.max(pt.x);
        tmax_y = tmax_y.max(pt.y);
    }

    let tw = tmax_x - tmin_x;
    let th = tmax_y - tmin_y;
    let rmin_x = rect[0].min(rect[2]) as f32;
    let rmin_y = rect[1].min(rect[3]) as f32;
    let rmax_x = rect[0].max(rect[2]) as f32;
    let rmax_y = rect[1].max(rect[3]) as f32;
    let rw = rmax_x - rmin_x;
    let rh = rmax_y - rmin_y;

    if !tw.is_finite()
        || !th.is_finite()
        || tw.abs() < 1e-5
        || th.abs() < 1e-5
        || rw <= 0.0
        || rh <= 0.0
    {
        return Transform::identity();
    }

    let sx = rw / tw;
    let sy = rh / th;
    if !sx.is_finite() || !sy.is_finite() {
        return Transform::identity();
    }
    let tx = rmin_x - tmin_x * sx;
    let ty = rmin_y - tmin_y * sy;
    Transform::from_row(sx, 0.0, 0.0, sy, tx, ty)
}

fn parse_array(lexer: &mut Lexer<'_>, depth: usize) -> Vec<Object> {
    let mut arr = Vec::new();
    while let Ok(sub) = lexer.next_token() {
        match sub {
            Token::ArrayClose | Token::Eof => break,
            Token::Integer(i) => arr.push(Object::Integer(i)),
            Token::Real(r) => arr.push(Object::Real(r)),
            Token::StringLiteral(s) => arr.push(Object::String(PdfString::from_bytes(s))),
            Token::HexString(s) => arr.push(Object::String(PdfString::from_hex(s))),
            Token::Name(n) => arr.push(Object::Name(PdfName::new(n))),
            Token::ArrayOpen => {
                if depth < MAX_PARSE_DEPTH {
                    arr.push(Object::Array(parse_array(lexer, depth + 1)));
                } else {
                    skip_nested_array(lexer);
                }
            }
            Token::DictOpen => {
                if depth < MAX_PARSE_DEPTH {
                    arr.push(Object::Dictionary(parse_dict(lexer, depth + 1)));
                } else {
                    skip_nested_dict(lexer);
                }
            }
            Token::Keyword(kw) => match kw.as_str() {
                "true" => arr.push(Object::Boolean(true)),
                "false" => arr.push(Object::Boolean(false)),
                "null" => arr.push(Object::Null),
                _ => {}
            },
            Token::DictClose => {}
        }
    }
    arr
}

fn parse_dict(lexer: &mut Lexer<'_>, depth: usize) -> PdfDictionary {
    let mut dict = PdfDictionary::new();
    while let Ok(tok) = lexer.next_token() {
        let key = match tok {
            Token::DictClose | Token::Eof => break,
            Token::Name(n) => n,
            Token::ArrayOpen => {
                skip_nested_array(lexer);
                continue;
            }
            Token::DictOpen => {
                skip_nested_dict(lexer);
                continue;
            }
            _ => continue,
        };
        let val = match lexer.next_token() {
            Ok(Token::DictClose) | Ok(Token::Eof) | Err(_) => break,
            Ok(Token::Integer(i)) => Object::Integer(i),
            Ok(Token::Real(r)) => Object::Real(r),
            Ok(Token::StringLiteral(s)) => Object::String(PdfString::from_bytes(s)),
            Ok(Token::HexString(s)) => Object::String(PdfString::from_hex(s)),
            Ok(Token::Name(n)) => Object::Name(PdfName::new(n)),
            Ok(Token::ArrayOpen) => {
                if depth < MAX_PARSE_DEPTH {
                    Object::Array(parse_array(lexer, depth + 1))
                } else {
                    skip_nested_array(lexer);
                    continue;
                }
            }
            Ok(Token::DictOpen) => {
                if depth < MAX_PARSE_DEPTH {
                    Object::Dictionary(parse_dict(lexer, depth + 1))
                } else {
                    skip_nested_dict(lexer);
                    continue;
                }
            }
            Ok(Token::Keyword(kw)) => match kw.as_str() {
                "true" => Object::Boolean(true),
                "false" => Object::Boolean(false),
                "null" => Object::Null,
                _ => continue,
            },
            Ok(Token::ArrayClose) => continue,
        };
        dict.insert(key, val);
    }
    dict
}

fn skip_nested_array(lexer: &mut Lexer<'_>) {
    let mut depth = 1usize;
    while depth > 0 {
        match lexer.next_token() {
            Ok(Token::ArrayOpen) => depth += 1,
            Ok(Token::ArrayClose) => depth -= 1,
            Ok(Token::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn skip_nested_dict(lexer: &mut Lexer<'_>) {
    let mut depth = 1usize;
    while depth > 0 {
        match lexer.next_token() {
            Ok(Token::DictOpen) => depth += 1,
            Ok(Token::DictClose) => depth -= 1,
            Ok(Token::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// The graphics state stack element conforming to ISO 32000-1 Section 8.4.
#[derive(Debug, Clone)]
pub struct GraphicsState {
    pub ctm: Transform,
    pub stroke_color: PdfColor,
    pub fill_color: PdfColor,
    pub stroke_alpha: f32,
    pub fill_alpha: f32,
    pub line_width: f32,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f32,
    pub blend_mode: BlendMode,
    pub text_matrix: Transform,
    pub text_line_matrix: Transform,
    pub font_name: String,
    pub font_size: f32,
    pub text_leading: f32,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            ctm: Transform::identity(),
            stroke_color: PdfColor::BLACK,
            fill_color: PdfColor::BLACK,
            stroke_alpha: 1.0,
            fill_alpha: 1.0,
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            blend_mode: BlendMode::SourceOver,
            text_matrix: Transform::identity(),
            text_line_matrix: Transform::identity(),
            font_name: "Helvetica".into(),
            font_size: 12.0,
            text_leading: 14.4,
        }
    }
}

/// Rendering configuration for drawing a PDF page onto a Pixmap.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// Zoom scaling factor (1.0 = 100%, 72 DPI base).
    pub zoom: f32,
    /// Page rotation in degrees (0, 90, 180, 270).
    pub rotation: i64,
    /// Background color of the rendered page.
    pub background_color: Color,
    /// Optional Content Groups (OCGs) to suppress / hide during rendering (FR-35.5).
    pub hidden_ocgs: std::collections::HashSet<String>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            rotation: 0,
            background_color: Color::WHITE,
            hidden_ocgs: std::collections::HashSet::new(),
        }
    }
}

pub struct ContentInterpreter<'a> {
    pixmap: &'a mut Pixmap,
    doc: Option<&'a PdfDocument>,
    cache: Option<&'a RenderCache>,
    state: GraphicsState,
    state_stack: Vec<GraphicsState>,
    color_spaces: ColorSpaceState,
    color_space_stack: Vec<ColorSpaceState>,
    dash: DashState,
    dash_stack: Vec<DashState>,
    current_mask: Option<Arc<Mask>>,
    mask_stack: Vec<Option<Arc<Mask>>>,
    pending_clip: Option<FillRule>,
    path_builder: Option<PathBuilder>,
    /// Tracks whether the current path consists solely of a single `re` rectangle,
    /// allowing full-pixmap clip paths to be skipped without allocating a Mask.
    last_path_rect: Option<Rect>,
    path_segment_count: usize,
    current_point: Option<(f32, f32)>,
    in_text_object: bool,
    pub crop_box: [f64; 4],
    pub zoom: f32,
    resources: Option<&'a PdfDictionary>,
    fonts: HashMap<String, Arc<CachedFont>>,
    pub hidden_ocgs: HashSet<String>,
    hidden_ocgs_ref: Option<&'a HashSet<String>>,
    oc_block_stack: Vec<bool>,
    form_depth: usize,
    image_filter_quality: FilterQuality,
}

impl<'a> ContentInterpreter<'a> {
    pub fn new(pixmap: &'a mut Pixmap, crop_box: [f64; 4], zoom: f32) -> Self {
        Self::new_with_offset(pixmap, crop_box, zoom, (0.0, 0.0))
    }

    fn new_with_offset(
        pixmap: &'a mut Pixmap,
        crop_box: [f64; 4],
        zoom: f32,
        viewport_offset: (f32, f32),
    ) -> Self {
        let ctm = Transform::from_row(
            zoom,
            0.0,
            0.0,
            -zoom,
            (-crop_box[0] as f32) * zoom - viewport_offset.0,
            (crop_box[3] as f32) * zoom - viewport_offset.1,
        );

        let initial_state = GraphicsState {
            ctm,
            ..Default::default()
        };

        Self {
            pixmap,
            doc: None,
            cache: None,
            state: initial_state,
            state_stack: Vec::new(),
            color_spaces: ColorSpaceState::default(),
            color_space_stack: Vec::new(),
            dash: DashState::default(),
            dash_stack: Vec::new(),
            current_mask: None,
            mask_stack: Vec::new(),
            pending_clip: None,
            path_builder: None,
            last_path_rect: None,
            path_segment_count: 0,
            current_point: None,
            in_text_object: false,
            crop_box,
            zoom,
            resources: None,
            fonts: HashMap::new(),
            hidden_ocgs: HashSet::new(),
            hidden_ocgs_ref: None,
            oc_block_stack: Vec::new(),
            form_depth: 0,
            image_filter_quality: FilterQuality::Bicubic,
        }
    }

    /// Creates an interpreter with access to the underlying `PdfDocument` for resolving indirect resources.
    pub fn with_doc(
        pixmap: &'a mut Pixmap,
        doc: &'a PdfDocument,
        crop_box: [f64; 4],
        zoom: f32,
    ) -> Self {
        let mut interp = Self::new(pixmap, crop_box, zoom);
        interp.doc = Some(doc);
        interp
    }

    /// Creates an interpreter configured for viewport-clipped rendering, resource caching,
    /// and zero-copy borrowed OCG visibility sets (NFR-01.2, NFR-01.6, NFR-01.8).
    pub(crate) fn with_doc_and_viewport(
        pixmap: &'a mut Pixmap,
        doc: &'a PdfDocument,
        crop_box: [f64; 4],
        zoom: f32,
        viewport_offset: (f32, f32),
        cache: Option<&'a RenderCache>,
        hidden_ocgs: &'a HashSet<String>,
        fast_images: bool,
    ) -> Self {
        let mut interp = Self::new_with_offset(pixmap, crop_box, zoom, viewport_offset);
        interp.doc = Some(doc);
        interp.cache = cache;
        interp.hidden_ocgs_ref = Some(hidden_ocgs);
        if fast_images {
            interp.image_filter_quality = FilterQuality::Bilinear;
        }
        interp
    }

    #[inline]
    fn effective_hidden_ocgs(&self) -> &HashSet<String> {
        self.hidden_ocgs_ref.unwrap_or(&self.hidden_ocgs)
    }

    fn save_graphics_state(&mut self) {
        self.state_stack.push(self.state.clone());
        self.color_space_stack.push(self.color_spaces.clone());
        self.dash_stack.push(self.dash.clone());
        // O(1) refcount bump instead of cloning full-page alpha mask buffers.
        self.mask_stack.push(self.current_mask.clone());
    }

    fn restore_graphics_state(&mut self) {
        if let Some(prev) = self.state_stack.pop() {
            self.state = prev;
        }
        if let Some(prev_cs) = self.color_space_stack.pop() {
            self.color_spaces = prev_cs;
        }
        if let Some(prev_dash) = self.dash_stack.pop() {
            self.dash = prev_dash;
        }
        if let Some(prev_mask) = self.mask_stack.pop() {
            self.current_mask = prev_mask;
        }
    }

    fn is_oc_hidden(&self) -> bool {
        self.oc_block_stack.iter().any(|&hidden| hidden)
    }

    fn is_dict_oc_hidden(&self, dict: &PdfDictionary) -> bool {
        let hidden = self.effective_hidden_ocgs();
        if hidden.is_empty() {
            return false;
        }
        let oc_obj = match dict.get("OC").and_then(|o| resolve_obj(self.doc, o)) {
            Some(o) => o,
            None => return false,
        };
        match oc_obj {
            Object::Name(n) => {
                let name = n.as_str().strip_prefix('/').unwrap_or(n.as_str());
                hidden.contains(name)
            }
            Object::Dictionary(oc_dict) => oc_dict
                .get_str("Name")
                .map(|name| hidden.contains(name.as_str()))
                .unwrap_or(false),
            _ => false,
        }
    }

    /// Renders an annotation appearance stream (`/AP /N`) with `/Matrix`, `/BBox` clip, and `/Rect` mapping.
    pub(crate) fn render_appearance_stream(
        &mut self,
        stream: &'a PdfStream,
        rect: Option<[f64; 4]>,
        resources: Option<&'a PdfDictionary>,
    ) -> Result<()> {
        self.render_scoped_form(stream, rect, resources)
    }

    fn load_fonts(&mut self, resources: Option<&'a PdfDictionary>) {
        let Some(doc) = self.doc else {
            return;
        };
        let Some(res) = resources else {
            return;
        };
        let font_dict = match res.get("Font") {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Reference(id)) => doc.get_object(*id).and_then(Object::as_dict),
            _ => None,
        };
        let Some(fd) = font_dict else {
            return;
        };
        for (name, val) in &fd.map {
            let (obj_id_opt, single_font_dict) = match val {
                Object::Dictionary(d) => (None, Some(d)),
                Object::Reference(id) => (Some(*id), doc.get_object(*id).and_then(Object::as_dict)),
                _ => (None, None),
            };
            let Some(sfd) = single_font_dict else {
                continue;
            };
            let cached = if let (Some(cache), Some(id)) = (self.cache, obj_id_opt) {
                if let Some(hit) = cache.get_font(id) {
                    hit
                } else {
                    let entry = Arc::new(CachedFont::from_info(FontEncodingInfo::from_dict(
                        doc, sfd,
                    )));
                    cache.insert_font(id, Arc::clone(&entry));
                    entry
                }
            } else {
                Arc::new(CachedFont::from_info(FontEncodingInfo::from_dict(doc, sfd)))
            };
            let key = name.as_str().to_string();
            let unslashed = key.strip_prefix('/').unwrap_or(&key).to_string();
            self.fonts.insert(key, Arc::clone(&cached));
            self.fonts.insert(unslashed, cached);
        }
    }

    fn decode_string_bytes(&self, bytes: &[u8]) -> String {
        let font_key = self
            .state
            .font_name
            .strip_prefix('/')
            .unwrap_or(&self.state.font_name);
        if let Some(cached) = self.fonts.get(font_key) {
            cached.info.decode_string(bytes)
        } else {
            FontEncodingInfo::default().decode_string(bytes)
        }
    }

    /// Interprets raw page content stream instructions and rasterizes them onto the Pixmap.
    pub fn interpret(
        &mut self,
        content: &[u8],
        resources: Option<&'a PdfDictionary>,
    ) -> Result<()> {
        self.resources = resources;
        self.load_fonts(resources);
        let mut lexer = Lexer::new(content);
        let mut operands = Vec::with_capacity(16);

        while let Ok(token) = lexer.next_token() {
            match token {
                Token::Eof => break,
                Token::Integer(i) => operands.push(Object::Integer(i)),
                Token::Real(r) => operands.push(Object::Real(r)),
                Token::StringLiteral(s) => operands.push(Object::String(
                    ravpdf_core::object::PdfString::from_bytes(s),
                )),
                Token::HexString(s) => {
                    operands.push(Object::String(ravpdf_core::object::PdfString::from_hex(s)))
                }
                Token::Name(n) => operands.push(Object::Name(PdfName::new(n))),
                Token::ArrayOpen => {
                    operands.push(Object::Array(parse_array(&mut lexer, 0)));
                }
                Token::DictOpen => {
                    operands.push(Object::Dictionary(parse_dict(&mut lexer, 0)));
                }
                Token::Keyword(op) => {
                    self.execute_operator(&op, &operands)?;
                    operands.clear();
                }
                _ => {}
            }
        }

        Ok(())
    }

    fn execute_operator(&mut self, op: &str, args: &[Object]) -> Result<()> {
        match op {
            // Graphics State Operators
            "q" => {
                self.save_graphics_state();
            }
            "Q" => {
                self.restore_graphics_state();
            }
            "cm" => {
                if args.len() >= 6 {
                    let a = args[0].as_f64().unwrap_or(1.0) as f32;
                    let b = args[1].as_f64().unwrap_or(0.0) as f32;
                    let c = args[2].as_f64().unwrap_or(0.0) as f32;
                    let d = args[3].as_f64().unwrap_or(1.0) as f32;
                    let e = args[4].as_f64().unwrap_or(0.0) as f32;
                    let f = args[5].as_f64().unwrap_or(0.0) as f32;
                    let matrix = Transform::from_row(a, b, c, d, e, f);
                    self.state.ctm = self.state.ctm.pre_concat(matrix);
                }
            }
            "w" => {
                if let Some(w) = args.first().and_then(Object::as_f64) {
                    self.state.line_width = (w as f32).max(0.1);
                }
            }
            "J" => {
                if let Some(cap) = args.first().and_then(Object::as_i64) {
                    self.state.line_cap = match cap {
                        1 => LineCap::Round,
                        2 => LineCap::Square,
                        _ => LineCap::Butt,
                    };
                }
            }
            "j" => {
                if let Some(join) = args.first().and_then(Object::as_i64) {
                    self.state.line_join = match join {
                        1 => LineJoin::Round,
                        2 => LineJoin::Bevel,
                        _ => LineJoin::Miter,
                    };
                }
            }
            "M" => {
                if let Some(m) = args.first().and_then(Object::as_f64) {
                    self.state.miter_limit = m as f32;
                }
            }
            "d" => {
                if args.len() >= 2 {
                    let arr: Vec<f32> = args[0]
                        .as_array()
                        .map(|items| {
                            items
                                .iter()
                                .filter_map(Object::as_f64)
                                .map(|v| v as f32)
                                .filter(|v| v.is_finite() && *v >= 0.0)
                                .collect()
                        })
                        .unwrap_or_default();
                    let phase = args[1].as_f64().unwrap_or(0.0) as f32;
                    if arr.iter().any(|&v| v > 0.0) && phase.is_finite() {
                        self.dash.array = arr;
                        self.dash.phase = phase;
                    } else {
                        self.dash.array.clear();
                        self.dash.phase = 0.0;
                    }
                }
            }

            // Color Operators
            "g" => {
                if let Some(val) = args.first().and_then(Object::as_f64) {
                    self.color_spaces.fill_cs = ActiveColorSpace::DeviceGray;
                    self.color_spaces.fill_explicit = true;
                    self.state.fill_color = PdfColor::Gray(val as f32);
                }
            }
            "G" => {
                if let Some(val) = args.first().and_then(Object::as_f64) {
                    self.color_spaces.stroke_cs = ActiveColorSpace::DeviceGray;
                    self.color_spaces.stroke_explicit = true;
                    self.state.stroke_color = PdfColor::Gray(val as f32);
                }
            }
            "rg" => {
                if args.len() >= 3 {
                    let r = args[0].as_f64().unwrap_or(0.0) as f32;
                    let g = args[1].as_f64().unwrap_or(0.0) as f32;
                    let b = args[2].as_f64().unwrap_or(0.0) as f32;
                    self.color_spaces.fill_cs = ActiveColorSpace::DeviceRGB;
                    self.color_spaces.fill_explicit = true;
                    self.state.fill_color = PdfColor::Rgb(r, g, b);
                }
            }
            "RG" => {
                if args.len() >= 3 {
                    let r = args[0].as_f64().unwrap_or(0.0) as f32;
                    let g = args[1].as_f64().unwrap_or(0.0) as f32;
                    let b = args[2].as_f64().unwrap_or(0.0) as f32;
                    self.color_spaces.stroke_cs = ActiveColorSpace::DeviceRGB;
                    self.color_spaces.stroke_explicit = true;
                    self.state.stroke_color = PdfColor::Rgb(r, g, b);
                }
            }
            "k" => {
                if args.len() >= 4 {
                    let c = args[0].as_f64().unwrap_or(0.0) as f32;
                    let m = args[1].as_f64().unwrap_or(0.0) as f32;
                    let y = args[2].as_f64().unwrap_or(0.0) as f32;
                    let k = args[3].as_f64().unwrap_or(0.0) as f32;
                    self.color_spaces.fill_cs = ActiveColorSpace::DeviceCMYK;
                    self.color_spaces.fill_explicit = true;
                    self.state.fill_color = PdfColor::Cmyk(c, m, y, k);
                }
            }
            "K" => {
                if args.len() >= 4 {
                    let c = args[0].as_f64().unwrap_or(0.0) as f32;
                    let m = args[1].as_f64().unwrap_or(0.0) as f32;
                    let y = args[2].as_f64().unwrap_or(0.0) as f32;
                    let k = args[3].as_f64().unwrap_or(0.0) as f32;
                    self.color_spaces.stroke_cs = ActiveColorSpace::DeviceCMYK;
                    self.color_spaces.stroke_explicit = true;
                    self.state.stroke_color = PdfColor::Cmyk(c, m, y, k);
                }
            }
            // General Color Space & Color Setting Operators (ISO 32000-1 Section 8.6.8)
            "cs" => {
                if let Some(cs_obj) = args.first() {
                    if let Some(cs) = ActiveColorSpace::resolve(self.doc, self.resources, cs_obj, 0)
                    {
                        self.color_spaces.fill_cs = cs;
                        self.color_spaces.fill_explicit = true;
                    }
                }
            }
            "CS" => {
                if let Some(cs_obj) = args.first() {
                    if let Some(cs) = ActiveColorSpace::resolve(self.doc, self.resources, cs_obj, 0)
                    {
                        self.color_spaces.stroke_cs = cs;
                        self.color_spaces.stroke_explicit = true;
                    }
                }
            }
            "sc" | "scn" => {
                let mut comps = [0.0f32; 8];
                let mut count = 0usize;
                for arg in args {
                    if let Some(v) = arg.as_f64() {
                        if count < comps.len() {
                            comps[count] = v as f32;
                            count += 1;
                        }
                    }
                }
                let comps = &comps[..count];
                if self.color_spaces.fill_explicit {
                    if !comps.is_empty() {
                        self.state.fill_color = self.color_spaces.fill_cs.eval(comps);
                    }
                } else {
                    match comps.len() {
                        1 => self.state.fill_color = PdfColor::Gray(comps[0]),
                        3 => self.state.fill_color = PdfColor::Rgb(comps[0], comps[1], comps[2]),
                        4 => {
                            self.state.fill_color =
                                PdfColor::Cmyk(comps[0], comps[1], comps[2], comps[3]);
                        }
                        _ => {}
                    }
                }
            }
            "SC" | "SCN" => {
                let mut comps = [0.0f32; 8];
                let mut count = 0usize;
                for arg in args {
                    if let Some(v) = arg.as_f64() {
                        if count < comps.len() {
                            comps[count] = v as f32;
                            count += 1;
                        }
                    }
                }
                let comps = &comps[..count];
                if self.color_spaces.stroke_explicit {
                    if !comps.is_empty() {
                        self.state.stroke_color = self.color_spaces.stroke_cs.eval(comps);
                    }
                } else {
                    match comps.len() {
                        1 => self.state.stroke_color = PdfColor::Gray(comps[0]),
                        3 => self.state.stroke_color = PdfColor::Rgb(comps[0], comps[1], comps[2]),
                        4 => {
                            self.state.stroke_color =
                                PdfColor::Cmyk(comps[0], comps[1], comps[2], comps[3]);
                        }
                        _ => {}
                    }
                }
            }

            // Path Construction Operators
            "m" => {
                if args.len() >= 2 {
                    let x = args[0].as_f64().unwrap_or(0.0) as f32;
                    let y = args[1].as_f64().unwrap_or(0.0) as f32;
                    let pb = self.path_builder.get_or_insert_with(PathBuilder::new);
                    pb.move_to(x, y);
                    self.last_path_rect = None;
                    self.path_segment_count += 1;
                    self.current_point = Some((x, y));
                }
            }
            "l" => {
                if args.len() >= 2 {
                    let x = args[0].as_f64().unwrap_or(0.0) as f32;
                    let y = args[1].as_f64().unwrap_or(0.0) as f32;
                    let pb = self.path_builder.get_or_insert_with(PathBuilder::new);
                    pb.line_to(x, y);
                    self.last_path_rect = None;
                    self.path_segment_count += 1;
                    self.current_point = Some((x, y));
                }
            }
            "c" => {
                if args.len() >= 6 {
                    let x1 = args[0].as_f64().unwrap_or(0.0) as f32;
                    let y1 = args[1].as_f64().unwrap_or(0.0) as f32;
                    let x2 = args[2].as_f64().unwrap_or(0.0) as f32;
                    let y2 = args[3].as_f64().unwrap_or(0.0) as f32;
                    let x3 = args[4].as_f64().unwrap_or(0.0) as f32;
                    let y3 = args[5].as_f64().unwrap_or(0.0) as f32;
                    let pb = self.path_builder.get_or_insert_with(PathBuilder::new);
                    pb.cubic_to(x1, y1, x2, y2, x3, y3);
                    self.last_path_rect = None;
                    self.path_segment_count += 1;
                    self.current_point = Some((x3, y3));
                }
            }
            "v" => {
                if args.len() >= 4 {
                    let (curr_x, curr_y) = self.current_point.unwrap_or((0.0, 0.0));
                    let x2 = args[0].as_f64().unwrap_or(0.0) as f32;
                    let y2 = args[1].as_f64().unwrap_or(0.0) as f32;
                    let x3 = args[2].as_f64().unwrap_or(0.0) as f32;
                    let y3 = args[3].as_f64().unwrap_or(0.0) as f32;
                    let pb = self.path_builder.get_or_insert_with(PathBuilder::new);
                    pb.cubic_to(curr_x, curr_y, x2, y2, x3, y3);
                    self.last_path_rect = None;
                    self.path_segment_count += 1;
                    self.current_point = Some((x3, y3));
                }
            }
            "y" => {
                if args.len() >= 4 {
                    let x1 = args[0].as_f64().unwrap_or(0.0) as f32;
                    let y1 = args[1].as_f64().unwrap_or(0.0) as f32;
                    let x3 = args[2].as_f64().unwrap_or(0.0) as f32;
                    let y3 = args[3].as_f64().unwrap_or(0.0) as f32;
                    let pb = self.path_builder.get_or_insert_with(PathBuilder::new);
                    pb.cubic_to(x1, y1, x3, y3, x3, y3);
                    self.last_path_rect = None;
                    self.path_segment_count += 1;
                    self.current_point = Some((x3, y3));
                }
            }
            "re" => {
                if args.len() >= 4 {
                    let x = args[0].as_f64().unwrap_or(0.0) as f32;
                    let y = args[1].as_f64().unwrap_or(0.0) as f32;
                    let w = args[2].as_f64().unwrap_or(0.0) as f32;
                    let h = args[3].as_f64().unwrap_or(0.0) as f32;
                    let was_empty = self.path_segment_count == 0;
                    let pb = self.path_builder.get_or_insert_with(PathBuilder::new);
                    pb.move_to(x, y);
                    pb.line_to(x + w, y);
                    pb.line_to(x + w, y + h);
                    pb.line_to(x, y + h);
                    pb.close();
                    self.last_path_rect = if was_empty {
                        let min_x = x.min(x + w);
                        let min_y = y.min(y + h);
                        Rect::from_xywh(min_x, min_y, w.abs(), h.abs())
                    } else {
                        None
                    };
                    self.path_segment_count += 1;
                    self.current_point = Some((x, y));
                }
            }
            "h" => {
                if let Some(ref mut pb) = self.path_builder {
                    pb.close();
                }
            }

            // Path Painting Operators
            "S" => {
                self.paint_path(false, true, FillRule::Winding);
            }
            "s" => {
                if let Some(ref mut pb) = self.path_builder {
                    pb.close();
                }
                self.paint_path(false, true, FillRule::Winding);
            }
            "f" | "F" => {
                self.paint_path(true, false, FillRule::Winding);
            }
            "f*" => {
                self.paint_path(true, false, FillRule::EvenOdd);
            }
            "B" => {
                self.paint_path(true, true, FillRule::Winding);
            }
            "B*" => {
                self.paint_path(true, true, FillRule::EvenOdd);
            }
            "b" => {
                if let Some(ref mut pb) = self.path_builder {
                    pb.close();
                }
                self.paint_path(true, true, FillRule::Winding);
            }
            "b*" => {
                if let Some(ref mut pb) = self.path_builder {
                    pb.close();
                }
                self.paint_path(true, true, FillRule::EvenOdd);
            }
            "W" => {
                // Clipping path operator (nonzero winding rule) ISO 32000-1 Section 8.5.4
                self.pending_clip = Some(FillRule::Winding);
            }
            "W*" => {
                // Clipping path operator (even-odd rule) ISO 32000-1 Section 8.5.4
                self.pending_clip = Some(FillRule::EvenOdd);
            }
            "n" => {
                // Clear path after applying any pending clipping
                self.apply_pending_clip();
                self.path_builder = None;
                self.last_path_rect = None;
                self.path_segment_count = 0;
            }

            // Text Object Operators
            "BT" => {
                self.in_text_object = true;
                self.state.text_matrix = Transform::identity();
                self.state.text_line_matrix = Transform::identity();
            }
            "ET" => {
                self.in_text_object = false;
            }
            "Tf" => {
                if args.len() >= 2 {
                    if let Some(font) = args[0].as_name() {
                        self.state.font_name = font.to_string();
                    }
                    if let Some(size) = args[1].as_f64() {
                        self.state.font_size = (size as f32).max(1.0);
                    }
                }
            }
            "Td" => {
                if args.len() >= 2 {
                    let tx = args[0].as_f64().unwrap_or(0.0) as f32;
                    let ty = args[1].as_f64().unwrap_or(0.0) as f32;
                    let move_matrix = Transform::from_translate(tx, ty);
                    self.state.text_line_matrix =
                        self.state.text_line_matrix.pre_concat(move_matrix);
                    self.state.text_matrix = self.state.text_line_matrix;
                }
            }
            "TD" => {
                if args.len() >= 2 {
                    let tx = args[0].as_f64().unwrap_or(0.0) as f32;
                    let ty = args[1].as_f64().unwrap_or(0.0) as f32;
                    self.state.text_leading = -ty;
                    let move_matrix = Transform::from_translate(tx, ty);
                    self.state.text_line_matrix =
                        self.state.text_line_matrix.pre_concat(move_matrix);
                    self.state.text_matrix = self.state.text_line_matrix;
                }
            }
            "Tm" => {
                if args.len() >= 6 {
                    let a = args[0].as_f64().unwrap_or(1.0) as f32;
                    let b = args[1].as_f64().unwrap_or(0.0) as f32;
                    let c = args[2].as_f64().unwrap_or(0.0) as f32;
                    let d = args[3].as_f64().unwrap_or(1.0) as f32;
                    let e = args[4].as_f64().unwrap_or(0.0) as f32;
                    let f = args[5].as_f64().unwrap_or(0.0) as f32;
                    let matrix = Transform::from_row(a, b, c, d, e, f);
                    self.state.text_matrix = matrix;
                    self.state.text_line_matrix = matrix;
                }
            }
            "T*" => {
                let move_matrix = Transform::from_translate(0.0, -self.state.text_leading);
                self.state.text_line_matrix = self.state.text_line_matrix.pre_concat(move_matrix);
                self.state.text_matrix = self.state.text_line_matrix;
            }
            "TL" => {
                if let Some(leading) = args.first().and_then(Object::as_f64) {
                    self.state.text_leading = leading as f32;
                }
            }
            "Tj" => {
                if let Some(str_obj) = args.first() {
                    let bytes = match str_obj {
                        Object::String(s) => s.bytes.as_slice(),
                        _ => &[],
                    };
                    let text = self.decode_string_bytes(bytes);
                    self.draw_text(bytes, &text);
                }
            }
            "TJ" => {
                if let Some(Object::Array(items)) = args.first() {
                    for item in items {
                        match item {
                            Object::String(s) => {
                                let text = self.decode_string_bytes(&s.bytes);
                                self.draw_text(&s.bytes, &text);
                            }
                            Object::Real(n) => {
                                let adj = (-*n as f32 / 1000.0) * self.state.font_size;
                                let trans = Transform::from_translate(adj, 0.0);
                                self.state.text_matrix = self.state.text_matrix.pre_concat(trans);
                            }
                            Object::Integer(n) => {
                                let adj = (-*n as f32 / 1000.0) * self.state.font_size;
                                let trans = Transform::from_translate(adj, 0.0);
                                self.state.text_matrix = self.state.text_matrix.pre_concat(trans);
                            }
                            _ => {}
                        }
                    }
                }
            }
            // XObject Invocation (FR-01.1.1, FR-05.1 - FR-05.12)
            "Do" => {
                if let Some(name_obj) = args.first() {
                    if let Some(xobj_name) = name_obj.as_name() {
                        if let Err(err) = self.render_xobject(xobj_name) {
                            tracing::warn!(xobject = xobj_name, error = %err, "Failed to render XObject");
                        }
                    }
                }
            }
            // Extended Graphics State (FR-01.1.5, FR-05.10)
            "gs" => {
                if let Some(name_obj) = args.first() {
                    if let Some(gs_name) = name_obj.as_name() {
                        self.apply_extgstate(gs_name);
                    }
                }
            }
            // Smooth Shading (ISO 32000-1 Section 8.7.4)
            "sh" => {
                if let Some(name_obj) = args.first().and_then(Object::as_name) {
                    if let Err(err) = self.render_shading(name_obj) {
                        tracing::warn!(shading = name_obj, error = %err, "Failed to render shading");
                    }
                }
            }
            // Marked Content and Optional Content Groups / Layers (ISO 32000-1 Section 8.11, FR-35.5)
            "BDC" | "BMC" => {
                let is_hidden_oc = if args.first().and_then(Object::as_name) == Some("OC") {
                    match args.get(1).and_then(Object::as_name) {
                        Some(prop_name) => {
                            let prop_name = prop_name.strip_prefix('/').unwrap_or(prop_name);
                            self.effective_hidden_ocgs().contains(prop_name)
                        }
                        None => false,
                    }
                } else {
                    false
                };
                self.oc_block_stack.push(is_hidden_oc);
            }
            "EMC" => {
                self.oc_block_stack.pop();
            }
            _ => {
                // Ignore unrecognized operators gracefully (NFR-03.3)
            }
        }

        Ok(())
    }

    #[inline]
    fn rect_covers_pixmap(&self, rect: Rect) -> bool {
        let ctm = self.state.ctm;
        if ctm.kx.abs() > 1e-4 || ctm.ky.abs() > 1e-4 {
            return false;
        }
        let mut p0 = Point::from_xy(rect.left(), rect.top());
        let mut p1 = Point::from_xy(rect.right(), rect.bottom());
        ctm.map_point(&mut p0);
        ctm.map_point(&mut p1);
        let min_x = p0.x.min(p1.x);
        let max_x = p0.x.max(p1.x);
        let min_y = p0.y.min(p1.y);
        let max_y = p0.y.max(p1.y);
        let w = self.pixmap.width() as f32;
        let h = self.pixmap.height() as f32;
        min_x <= 0.01 && min_y <= 0.01 && max_x >= w - 0.01 && max_y >= h - 0.01
    }

    #[inline]
    fn rect_intersects_pixmap(&self, rect: Rect, margin: f32) -> bool {
        let ctm = self.state.ctm;
        let mut corners = [
            Point::from_xy(rect.left(), rect.top()),
            Point::from_xy(rect.right(), rect.top()),
            Point::from_xy(rect.right(), rect.bottom()),
            Point::from_xy(rect.left(), rect.bottom()),
        ];
        ctm.map_points(&mut corners);
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for c in &corners {
            min_x = min_x.min(c.x);
            max_x = max_x.max(c.x);
            min_y = min_y.min(c.y);
            max_y = max_y.max(c.y);
        }
        let w = self.pixmap.width() as f32;
        let h = self.pixmap.height() as f32;
        max_x >= -margin && min_x <= w + margin && max_y >= -margin && min_y <= h + margin
    }

    fn apply_pending_clip(&mut self) {
        if let Some(rule) = self.pending_clip.take() {
            // Skip allocating/intersecting a full-page clip mask when an axis-aligned
            // rectangle covers the entire pixmap.
            if let Some(r) = self.last_path_rect {
                if self.rect_covers_pixmap(r) {
                    return;
                }
            }
            if let Some(ref pb) = self.path_builder {
                if let Some(path) = pb.clone().finish() {
                    let mut mask_arc = match self.current_mask.take() {
                        Some(m) => m,
                        None => match Mask::new(self.pixmap.width(), self.pixmap.height()) {
                            Some(mut m) => {
                                m.data_mut().fill(255);
                                Arc::new(m)
                            }
                            None => return,
                        },
                    };
                    Arc::make_mut(&mut mask_arc).intersect_path(&path, rule, true, self.state.ctm);
                    self.current_mask = Some(mask_arc);
                }
            }
        }
    }

    fn paint_path(&mut self, fill: bool, stroke: bool, rule: FillRule) {
        self.apply_pending_clip();
        let rect_hint = self.last_path_rect.take();
        self.path_segment_count = 0;
        if self.is_oc_hidden() {
            self.path_builder = None;
            return;
        }
        if let Some(pb) = self.path_builder.take() {
            if let Some(r) = rect_hint {
                let margin = if stroke {
                    let scale = self
                        .state
                        .ctm
                        .sx
                        .hypot(self.state.ctm.ky)
                        .max(self.state.ctm.kx.hypot(self.state.ctm.sy));
                    self.state.line_width * scale * 2.0 + 2.0
                } else {
                    2.0
                };
                if !self.rect_intersects_pixmap(r, margin) {
                    return;
                }
            }
            if let Some(path) = pb.finish() {
                let mask_ref = self.current_mask.as_deref();
                if fill {
                    let mut paint = Paint::default();
                    paint.set_color(self.state.fill_color.to_skia_color(self.state.fill_alpha));
                    paint.blend_mode = self.state.blend_mode;
                    paint.anti_alias = true;
                    self.pixmap
                        .fill_path(&path, &paint, rule, self.state.ctm, mask_ref);
                }
                if stroke {
                    let mut paint = Paint::default();
                    paint.set_color(
                        self.state
                            .stroke_color
                            .to_skia_color(self.state.stroke_alpha),
                    );
                    paint.blend_mode = self.state.blend_mode;
                    paint.anti_alias = true;

                    let dash = if self.dash.array.is_empty() {
                        None
                    } else {
                        let mut intervals = self.dash.array.clone();
                        if intervals.len() % 2 == 1 {
                            let copy = intervals.clone();
                            intervals.extend(copy);
                        }
                        StrokeDash::new(intervals, self.dash.phase)
                    };

                    let skia_stroke = Stroke {
                        width: self.state.line_width,
                        line_cap: self.state.line_cap,
                        line_join: self.state.line_join,
                        miter_limit: self.state.miter_limit,
                        dash,
                    };

                    self.pixmap
                        .stroke_path(&path, &paint, &skia_stroke, self.state.ctm, mask_ref);
                }
            }
        }
    }

    fn render_xobject(&mut self, name: &str) -> Result<()> {
        let doc = match self.doc {
            Some(d) => d,
            None => return Ok(()),
        };
        let resources = match self.resources {
            Some(r) => r,
            None => return Ok(()),
        };
        let xobj_dict = match resources.get("XObject") {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Reference(id)) => doc.objects.get(id).and_then(Object::as_dict),
            _ => None,
        };
        let xobj_dict = match xobj_dict {
            Some(d) => d,
            None => return Ok(()),
        };

        let (obj_id_opt, stream) = match xobj_dict.get(name) {
            Some(Object::Stream(s)) => (None, Some(s)),
            Some(Object::Reference(id)) => (Some(*id), doc.objects.get(id).and_then(Object::as_stream)),
            _ => (None, None),
        };
        let stream = match stream {
            Some(s) => s,
            None => return Ok(()),
        };

        let subtype = stream.dict.get_name("Subtype").unwrap_or("");
        if subtype == "Image" {
            self.render_image_xobject(obj_id_opt, stream)?;
        } else if subtype == "Form" {
            self.render_form_xobject(stream)?;
        }

        Ok(())
    }

    fn render_image_xobject(
        &mut self,
        obj_id: Option<ObjectId>,
        stream: &'a PdfStream,
    ) -> Result<()> {
        if self.is_oc_hidden() || self.is_dict_oc_hidden(&stream.dict) {
            return Ok(());
        }

        // Viewport culling: skip decoding/decompressing images completely outside the target region.
        if let Some(unit_rect) = Rect::from_xywh(0.0, 0.0, 1.0, 1.0) {
            if !self.rect_intersects_pixmap(unit_rect, 2.0) {
                return Ok(());
            }
        }

        // Fast path: reuse cached decoded premultiplied Pixmap for repeated renders/zooms.
        if let (Some(cache), Some(id)) = (self.cache, obj_id) {
            if let Some(cached_pm) = cache.get_image(id) {
                self.draw_image_pixmap(&cached_pm);
                return Ok(());
            }
        }

        let raw_w = stream.dict.get_i64("Width").unwrap_or(0);
        let raw_h = stream.dict.get_i64("Height").unwrap_or(0);
        if raw_w <= 0 || raw_h <= 0 {
            return Ok(());
        }
        let width = match u32::try_from(raw_w) {
            Ok(w) => w,
            Err(_) => return Ok(()),
        };
        let height = match u32::try_from(raw_h) {
            Ok(h) => h,
            Err(_) => return Ok(()),
        };
        let pixel_count = match width.checked_mul(height) {
            Some(p) if (p as u64) <= MAX_IMAGE_PIXELS => p as usize,
            _ => {
                tracing::warn!(
                    width,
                    height,
                    "Image XObject dimensions exceed safe limit; skipping"
                );
                return Ok(());
            }
        };
        let rgba_len = match pixel_count.checked_mul(4) {
            Some(len) => len,
            None => return Ok(()),
        };

        let color_space = stream.dict.get_name("ColorSpace").unwrap_or("DeviceRGB");
        let bpc = stream.dict.get_i64("BitsPerComponent").unwrap_or(8);

        let is_jpeg = stream.dict.get_name("Filter") == Some("DCTDecode")
            || (stream.raw_data.len() >= 2
                && stream.raw_data[0] == 0xFF
                && stream.raw_data[1] == 0xD8);

        let decoded_bytes = if is_jpeg {
            if let Ok(dyn_img) = image::load_from_memory(&stream.raw_data) {
                let rgba = dyn_img.to_rgba8();
                let pm = self.build_image_pixmap(rgba.width(), rgba.height(), &rgba.into_raw());
                if let Some(pm) = pm {
                    if let (Some(cache), Some(id)) = (self.cache, obj_id) {
                        cache.insert_image(id, Arc::clone(&pm));
                    }
                    self.draw_image_pixmap(&pm);
                }
                return Ok(());
            }
            stream.decode().unwrap_or_default()
        } else {
            stream.decode().unwrap_or_default()
        };

        if decoded_bytes.is_empty() {
            return Ok(());
        }

        // Only probe image::load_from_memory when bytes actually match an encoded image signature,
        // avoiding wasted header probing on raw RGB/Gray/CMYK streams.
        if looks_like_encoded_image(&decoded_bytes) {
            if let Ok(dyn_img) = image::load_from_memory(&decoded_bytes) {
                let rgba = dyn_img.to_rgba8();
                if let Some(pm) =
                    self.build_image_pixmap(rgba.width(), rgba.height(), &rgba.into_raw())
                {
                    if let (Some(cache), Some(id)) = (self.cache, obj_id) {
                        cache.insert_image(id, Arc::clone(&pm));
                    }
                    self.draw_image_pixmap(&pm);
                }
                return Ok(());
            }
        }

        let mut img_pixmap = match Pixmap::new(width, height) {
            Some(p) => p,
            None => {
                tracing::warn!(
                    width,
                    height,
                    "Failed to allocate Pixmap buffer for image XObject"
                );
                return Ok(());
            }
        };

        let pixels = img_pixmap.pixels_mut();
        if bpc == 1 {
            // Bi-level 1-bit image: ISO 32000-1 Table 89 defaults /Decode to [0, 1]
            // (bit 0 = black, bit 1 = white) unless /Decode [1 0] or /DecodeParms /BlackIs1 true.
            let decode_inverted = stream
                .dict
                .get("Decode")
                .and_then(|o| resolve_obj(self.doc, o))
                .and_then(Object::as_array)
                .map(|arr| {
                    if arr.len() >= 2 {
                        let d0 = arr[0].as_f64().unwrap_or(0.0);
                        let d1 = arr[1].as_f64().unwrap_or(1.0);
                        d0 > d1
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            let black_is_1_parm = stream
                .dict
                .get("DecodeParms")
                .and_then(|o| resolve_obj(self.doc, o))
                .and_then(|o| match o {
                    Object::Dictionary(d) => Some(d),
                    Object::Array(arr) => arr
                        .first()
                        .and_then(|item| resolve_obj(self.doc, item))
                        .and_then(Object::as_dict),
                    _ => None,
                })
                .and_then(|d| d.get_bool("BlackIs1"))
                .unwrap_or(false);
            let black_is_1 = decode_inverted || black_is_1_parm;

            let row_bytes = (width as usize).div_ceil(8);
            let mut out_idx = 0usize;
            for y in 0..height {
                let row_start = match (y as usize).checked_mul(row_bytes) {
                    Some(s) => s,
                    None => break,
                };
                for x in 0..width {
                    if out_idx >= pixels.len() {
                        break;
                    }
                    let byte = decoded_bytes
                        .get(row_start.saturating_add(x as usize / 8))
                        .copied()
                        .unwrap_or(0);
                    let bit = (byte >> (7 - (x % 8))) & 1;
                    let val = if black_is_1 {
                        if bit == 1 {
                            0u8
                        } else {
                            255u8
                        }
                    } else if bit == 1 {
                        255u8
                    } else {
                        0u8
                    };
                    if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(val, val, val, 255)
                    {
                        pixels[out_idx] = c;
                    }
                    out_idx += 1;
                }
            }
            if out_idx < pixel_count {
                return Ok(());
            }
        } else {
            let written = match color_space {
                "DeviceGray" => {
                    let count = decoded_bytes.len().min(pixel_count);
                    for (dst, &g) in pixels.iter_mut().zip(&decoded_bytes[..count]) {
                        if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(g, g, g, 255) {
                            *dst = c;
                        }
                    }
                    count
                }
                "DeviceCMYK" => {
                    let mut count = 0usize;
                    for (dst, chunk) in pixels.iter_mut().zip(decoded_bytes.chunks_exact(4)) {
                        let (c, m, y, k) = (
                            chunk[0] as f32 / 255.0,
                            chunk[1] as f32 / 255.0,
                            chunk[2] as f32 / 255.0,
                            chunk[3] as f32 / 255.0,
                        );
                        let (r, g, b) = PdfColor::Cmyk(c, m, y, k).to_rgb();
                        if let Some(px) = tiny_skia::PremultipliedColorU8::from_rgba(
                            (r * 255.0).round() as u8,
                            (g * 255.0).round() as u8,
                            (b * 255.0).round() as u8,
                            255,
                        ) {
                            *dst = px;
                        }
                        count += 1;
                    }
                    count
                }
                _ => {
                    let mut count = 0usize;
                    for (dst, chunk) in pixels.iter_mut().zip(decoded_bytes.chunks_exact(3)) {
                        if let Some(px) = tiny_skia::PremultipliedColorU8::from_rgba(
                            chunk[0], chunk[1], chunk[2], 255,
                        ) {
                            *dst = px;
                        }
                        count += 1;
                    }
                    count
                }
            };
            if written.saturating_mul(4) < rgba_len {
                return Ok(());
            }
        }

        let pm = Arc::new(img_pixmap);
        if let (Some(cache), Some(id)) = (self.cache, obj_id) {
            cache.insert_image(id, Arc::clone(&pm));
        }
        self.draw_image_pixmap(&pm);

        Ok(())
    }

    fn build_image_pixmap(&self, img_w: u32, img_h: u32, rgba_bytes: &[u8]) -> Option<Arc<Pixmap>> {
        if img_w == 0 || img_h == 0 {
            return None;
        }
        match img_w.checked_mul(img_h) {
            Some(p) if (p as u64) <= MAX_IMAGE_PIXELS => {}
            _ => return None,
        }
        let mut img_pixmap = Pixmap::new(img_w, img_h)?;
        let pixels = img_pixmap.pixels_mut();
        for (dst, chunk) in pixels.iter_mut().zip(rgba_bytes.chunks_exact(4)) {
            let (r, g, b, a) = (chunk[0], chunk[1], chunk[2], chunk[3]);
            if a == 255 {
                if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, 255) {
                    *dst = c;
                }
            } else {
                let af = a as f32 / 255.0;
                let pr = ((r as f32 * af).round() as u8).min(a);
                let pg = ((g as f32 * af).round() as u8).min(a);
                let pb = ((b as f32 * af).round() as u8).min(a);
                if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(pr, pg, pb, a) {
                    *dst = c;
                }
            }
        }
        Some(Arc::new(img_pixmap))
    }

    fn draw_image_pixmap(&mut self, img_pixmap: &Pixmap) {
        if self.is_oc_hidden() {
            return;
        }
        let img_w = img_pixmap.width();
        let img_h = img_pixmap.height();
        let img_to_unit = Transform::from_row(
            1.0 / (img_w as f32),
            0.0,
            0.0,
            -1.0 / (img_h as f32),
            0.0,
            1.0,
        );

        let final_transform = self.state.ctm.pre_concat(img_to_unit);
        let paint = tiny_skia::PixmapPaint {
            quality: self.image_filter_quality,
            opacity: self.state.fill_alpha,
            blend_mode: self.state.blend_mode,
        };

        self.pixmap.draw_pixmap(
            0,
            0,
            img_pixmap.as_ref(),
            &paint,
            final_transform,
            self.current_mask.as_deref(),
        );
    }

    #[allow(dead_code)]
    fn draw_rgba_image(&mut self, img_w: u32, img_h: u32, rgba_bytes: &[u8]) -> Result<()> {
        if let Some(pm) = self.build_image_pixmap(img_w, img_h, rgba_bytes) {
            self.draw_image_pixmap(&pm);
        }
        Ok(())
    }

    fn render_form_xobject(&mut self, stream: &'a PdfStream) -> Result<()> {
        self.render_scoped_form(stream, None, None)
    }

    fn render_scoped_form(
        &mut self,
        stream: &'a PdfStream,
        rect_override: Option<[f64; 4]>,
        resources_override: Option<&'a PdfDictionary>,
    ) -> Result<()> {
        if self.is_oc_hidden() || self.is_dict_oc_hidden(&stream.dict) {
            return Ok(());
        }
        if self.form_depth >= MAX_FORM_DEPTH {
            tracing::warn!(
                max_depth = MAX_FORM_DEPTH,
                "Form XObject recursion limit exceeded; stopping recursion"
            );
            return Ok(());
        }

        let form_content = stream.decode()?;
        let form_res = resources_override
            .or_else(|| match stream.dict.get("Resources") {
                Some(Object::Dictionary(d)) => Some(d),
                Some(Object::Reference(id)) => self
                    .doc
                    .and_then(|d| d.objects.get(id))
                    .and_then(Object::as_dict),
                _ => None,
            })
            .or(self.resources);

        let form_matrix = stream
            .dict
            .get("Matrix")
            .and_then(|o| resolve_obj(self.doc, o))
            .and_then(Object::as_array)
            .and_then(parse_transform_array)
            .unwrap_or_else(Transform::identity);

        let bbox_opt = stream
            .dict
            .get("BBox")
            .and_then(|o| resolve_obj(self.doc, o))
            .and_then(Object::as_array)
            .filter(|arr| arr.len() >= 4)
            .map(|arr| {
                [
                    arr[0].as_f64().unwrap_or(0.0),
                    arr[1].as_f64().unwrap_or(0.0),
                    arr[2].as_f64().unwrap_or(0.0),
                    arr[3].as_f64().unwrap_or(0.0),
                ]
            });

        self.save_graphics_state();
        let prev_resources = self.resources;
        let has_own_fonts = form_res.is_some_and(|r| r.get("Font").is_some())
            && !std::ptr::eq(
                form_res.map(|r| r as *const _).unwrap_or(std::ptr::null()),
                prev_resources
                    .map(|r| r as *const _)
                    .unwrap_or(std::ptr::null()),
            );
        let prev_fonts = if has_own_fonts {
            Some(std::mem::take(&mut self.fonts))
        } else {
            None
        };
        let prev_path = self.path_builder.take();
        let prev_last_rect = self.last_path_rect.take();
        let prev_seg_count = std::mem::take(&mut self.path_segment_count);
        let prev_pending_clip = self.pending_clip.take();
        let prev_point = self.current_point.take();
        let prev_oc_len = self.oc_block_stack.len();
        self.form_depth += 1;

        if let (Some(bbox), Some(rect)) = (bbox_opt, rect_override) {
            let rect_map = compute_bbox_to_rect_transform(bbox, form_matrix, rect);
            self.state.ctm = self.state.ctm.pre_concat(rect_map);
        }
        self.state.ctm = self.state.ctm.pre_concat(form_matrix);

        if let Some(bbox) = bbox_opt {
            let min_x = bbox[0].min(bbox[2]) as f32;
            let min_y = bbox[1].min(bbox[3]) as f32;
            let bw = (bbox[2] - bbox[0]).abs() as f32;
            let bh = (bbox[3] - bbox[1]).abs() as f32;
            if bw.is_finite() && bh.is_finite() && bw > 0.0 && bh > 0.0 {
                if let Some(clip_rect) = Rect::from_xywh(min_x, min_y, bw, bh) {
                    if !self.rect_covers_pixmap(clip_rect) {
                        let mut pb = PathBuilder::new();
                        pb.push_rect(clip_rect);
                        if let Some(path) = pb.finish() {
                            if let Some(mut mask_arc) = self.current_mask.take().or_else(|| {
                                let mut m = Mask::new(self.pixmap.width(), self.pixmap.height())?;
                                m.data_mut().fill(255);
                                Some(Arc::new(m))
                            }) {
                                Arc::make_mut(&mut mask_arc).intersect_path(
                                    &path,
                                    FillRule::Winding,
                                    true,
                                    self.state.ctm,
                                );
                                self.current_mask = Some(mask_arc);
                            }
                        }
                    }
                }
            }
        }

        if let Err(err) = self.interpret(&form_content, form_res) {
            tracing::warn!(error = %err, "Form XObject interpretation failed; continuing");
        }

        self.form_depth -= 1;
        self.oc_block_stack.truncate(prev_oc_len);
        self.current_point = prev_point;
        self.pending_clip = prev_pending_clip;
        self.path_segment_count = prev_seg_count;
        self.last_path_rect = prev_last_rect;
        self.path_builder = prev_path;
        if let Some(pf) = prev_fonts {
            self.fonts = pf;
        }
        self.resources = prev_resources;
        self.restore_graphics_state();

        Ok(())
    }

    fn apply_extgstate(&mut self, name: &str) {
        let doc = match self.doc {
            Some(d) => d,
            None => return,
        };
        let resources = match self.resources {
            Some(r) => r,
            None => return,
        };
        let extg_dict = match resources.get("ExtGState") {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Reference(id)) => doc.objects.get(id).and_then(Object::as_dict),
            _ => None,
        };
        if let Some(dict) = extg_dict {
            let gs_obj = match dict.get(name) {
                Some(Object::Dictionary(d)) => Some(d),
                Some(Object::Reference(id)) => doc.objects.get(id).and_then(Object::as_dict),
                _ => None,
            };
            if let Some(gs) = gs_obj {
                if let Some(ca) = gs.get_f64("ca") {
                    self.state.fill_alpha = (ca as f32).clamp(0.0, 1.0);
                }
                if let Some(ca_stroke) = gs.get_f64("CA") {
                    self.state.stroke_alpha = (ca_stroke as f32).clamp(0.0, 1.0);
                }
                if let Some(lw) = gs.get_f64("LW") {
                    self.state.line_width = (lw as f32).max(0.1);
                }
                if let Some(bm_obj) = gs.get("BM") {
                    let mode_name = match bm_obj {
                        Object::Name(n) => Some(n.as_str()),
                        Object::Array(arr) => arr.first().and_then(Object::as_name),
                        _ => None,
                    };
                    if let Some(bm) = mode_name {
                        let bm = bm.strip_prefix('/').unwrap_or(bm);
                        self.state.blend_mode = match bm {
                            "Multiply" => BlendMode::Multiply,
                            "Screen" => BlendMode::Screen,
                            "Overlay" => BlendMode::Overlay,
                            "Darken" => BlendMode::Darken,
                            "Lighten" => BlendMode::Lighten,
                            "ColorDodge" => BlendMode::ColorDodge,
                            "ColorBurn" => BlendMode::ColorBurn,
                            "HardLight" => BlendMode::HardLight,
                            "SoftLight" => BlendMode::SoftLight,
                            "Difference" => BlendMode::Difference,
                            "Exclusion" => BlendMode::Exclusion,
                            "Hue" => BlendMode::Hue,
                            "Saturation" => BlendMode::Saturation,
                            "Color" => BlendMode::Color,
                            "Luminosity" => BlendMode::Luminosity,
                            _ => BlendMode::SourceOver,
                        };
                    }
                }
            }
        }
    }

    fn render_shading(&mut self, name: &str) -> Result<()> {
        if self.is_oc_hidden() {
            return Ok(());
        }
        let doc = match self.doc {
            Some(d) => d,
            None => return Ok(()),
        };
        let resources = match self.resources {
            Some(r) => r,
            None => return Ok(()),
        };
        let shading_dict = match resources.get("Shading") {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Reference(id)) => doc.objects.get(id).and_then(Object::as_dict),
            _ => None,
        };
        let shading_dict = match shading_dict {
            Some(d) => d,
            None => return Ok(()),
        };
        let sh_obj = match shading_dict.get(name) {
            Some(Object::Dictionary(d)) => Some(d),
            Some(Object::Reference(id)) => doc.objects.get(id).and_then(Object::as_dict),
            _ => None,
        };
        let sh = match sh_obj {
            Some(d) => d,
            None => return Ok(()),
        };

        let shading_type = sh.get_i64("ShadingType").unwrap_or(2);
        let coords: Vec<f32> = sh
            .get("Coords")
            .and_then(|o| resolve_obj(self.doc, o))
            .and_then(Object::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Object::as_f64)
                    .map(|v| v as f32)
                    .collect()
            })
            .unwrap_or_default();

        let (d0, d1) = sh
            .get("Domain")
            .and_then(|o| resolve_obj(self.doc, o))
            .and_then(Object::as_array)
            .and_then(|arr| {
                if arr.len() >= 2 {
                    let a = arr[0].as_f64()? as f32;
                    let b = arr[1].as_f64()? as f32;
                    if a.is_finite() && b.is_finite() {
                        Some((a, b))
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .unwrap_or((0.0, 1.0));

        let shading_cs = sh
            .get("ColorSpace")
            .and_then(|o| ActiveColorSpace::resolve(self.doc, self.resources, o, 0))
            .unwrap_or(ActiveColorSpace::DeviceRGB);

        let raw_stops: Vec<(f32, Color)> = match sh
            .get("Function")
            .and_then(|o| ShadingFunction::parse(self.doc, o))
        {
            Some(func) => {
                let mut sample_u = vec![0.0f32, 1.0f32];
                func.collect_sample_points(d0, d1, &mut sample_u);
                sample_u.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                sample_u.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
                sample_u
                    .into_iter()
                    .map(|u| {
                        let t = d0 + u * (d1 - d0);
                        let comps = func.eval(t);
                        let col = shading_cs.eval(&comps).to_skia_color(self.state.fill_alpha);
                        (u.clamp(0.0, 1.0), col)
                    })
                    .collect()
            }
            None => vec![
                (0.0, Color::from_rgba8(240, 240, 240, 255)),
                (1.0, Color::from_rgba8(50, 50, 50, 255)),
            ],
        };

        let shader = match shading_type {
            2 => {
                // Axial shading (LinearGradient)
                if coords.len() >= 4 {
                    let stops: Vec<GradientStop> = raw_stops
                        .into_iter()
                        .map(|(pos, col)| GradientStop::new(pos, col))
                        .collect();
                    LinearGradient::new(
                        Point::from_xy(coords[0], coords[1]),
                        Point::from_xy(coords[2], coords[3]),
                        stops,
                        SpreadMode::Pad,
                        Transform::identity(),
                    )
                } else {
                    None
                }
            }
            3 => {
                // Radial shading (RadialGradient) with inner radius r0 stop-offset handling
                if coords.len() >= 6 {
                    let (x0, y0, r0, x1, y1, r1) = (
                        coords[0],
                        coords[1],
                        coords[2].max(0.0),
                        coords[3],
                        coords[4],
                        coords[5].max(0.0),
                    );
                    let (start, end, start_r, end_r, ordered_stops) = if r0 > r1 {
                        let reversed: Vec<(f32, Color)> = raw_stops
                            .into_iter()
                            .rev()
                            .map(|(pos, col)| ((1.0 - pos).clamp(0.0, 1.0), col))
                            .collect();
                        (
                            Point::from_xy(x1, y1),
                            Point::from_xy(x0, y0),
                            r1,
                            r0,
                            reversed,
                        )
                    } else {
                        (
                            Point::from_xy(x0, y0),
                            Point::from_xy(x1, y1),
                            r0,
                            r1,
                            raw_stops,
                        )
                    };

                    if end_r <= 0.0 || ordered_stops.is_empty() {
                        None
                    } else {
                        let stops: Vec<GradientStop> = if start_r > 0.0 {
                            let offset = (start_r / end_r).clamp(0.0, 0.9999);
                            let first_color = ordered_stops[0].1;
                            let mut shifted = Vec::with_capacity(ordered_stops.len() + 1);
                            shifted.push(GradientStop::new(0.0, first_color));
                            for (pos, col) in ordered_stops {
                                let mapped = (offset + pos * (1.0 - offset)).clamp(0.0, 1.0);
                                shifted.push(GradientStop::new(mapped, col));
                            }
                            shifted
                        } else {
                            ordered_stops
                                .into_iter()
                                .map(|(pos, col)| GradientStop::new(pos, col))
                                .collect()
                        };
                        RadialGradient::new(
                            start,
                            end,
                            end_r,
                            stops,
                            SpreadMode::Pad,
                            Transform::identity(),
                        )
                    }
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some(shader) = shader {
            let paint = Paint {
                shader,
                blend_mode: self.state.blend_mode,
                anti_alias: true,
                ..Default::default()
            };

            let bbox_rect = sh
                .get("BBox")
                .and_then(|o| resolve_obj(self.doc, o))
                .and_then(Object::as_array)
                .filter(|arr| arr.len() >= 4)
                .and_then(|arr| {
                    let x0 = arr[0].as_f64()? as f32;
                    let y0 = arr[1].as_f64()? as f32;
                    let x1 = arr[2].as_f64()? as f32;
                    let y1 = arr[3].as_f64()? as f32;
                    Rect::from_xywh(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs())
                });

            let rect = bbox_rect
                .or_else(|| {
                    Rect::from_xywh(
                        self.crop_box[0] as f32,
                        self.crop_box[1] as f32,
                        (self.crop_box[2] - self.crop_box[0]).abs() as f32,
                        (self.crop_box[3] - self.crop_box[1]).abs() as f32,
                    )
                })
                .or_else(|| Rect::from_xywh(0.0, 0.0, 1000.0, 1000.0));

            if let Some(rect) = rect {
                self.pixmap
                    .fill_rect(rect, &paint, self.state.ctm, self.current_mask.as_deref());
            }
        }

        Ok(())
    }

    fn draw_text(&mut self, bytes: &[u8], text: &str) {
        if self.is_oc_hidden() {
            return;
        }
        let font_key = self
            .state
            .font_name
            .strip_prefix('/')
            .unwrap_or(&self.state.font_name);

        let cached_font = self.fonts.get(font_key);
        let (is_bold, is_italic, is_mono, is_serif, is_type0) = if let Some(cf) = cached_font {
            (
                cf.is_bold,
                cf.is_italic,
                cf.is_mono,
                cf.is_serif,
                cf.is_type0,
            )
        } else {
            let font_name_lower = self.state.font_name.to_ascii_lowercase();
            (
                font_name_lower.contains("bold")
                    || font_name_lower.contains("black")
                    || font_name_lower.contains("heavy"),
                font_name_lower.contains("italic") || font_name_lower.contains("oblique"),
                font_name_lower.contains("courier") || font_name_lower.contains("mono"),
                font_name_lower.contains("times")
                    || font_name_lower.contains("serif")
                    || font_name_lower.contains("georgia")
                    || font_name_lower.contains("garamond"),
                false,
            )
        };

        let combined = self.state.ctm.pre_concat(self.state.text_matrix);
        let v_scale = combined.kx.hypot(combined.sy);
        let eff_v_scale = if v_scale.is_finite() && v_scale > 1e-4 {
            v_scale
        } else {
            self.zoom
        };
        let h_scale = combined.sx.hypot(combined.ky);
        let eff_h_scale = if h_scale.is_finite() && h_scale > 1e-4 {
            h_scale
        } else {
            self.zoom
        };
        let font_px_scale = (self.state.font_size * eff_v_scale).max(4.0);
        let mut pt = tiny_skia::Point::from_xy(0.0, 0.0);
        combined.map_point(&mut pt);
        let (base_x, base_y) = (pt.x, pt.y);

        let pixmap_w = self.pixmap.width() as i32;
        let pixmap_h = self.pixmap.height() as i32;

        // Pre-parsed font handles with unique UIDs for glyph alpha caching.
        let primary_font = cached_font.and_then(|cf| cf.parsed_font.as_deref().map(|f| (cf.uid, f)));
        let sys_font = get_system_font_parsed(is_bold, is_italic, is_mono, is_serif);
        let fallback_font = get_fallback_font_parsed(is_mono);
        let emoji_font = get_emoji_font_parsed();

        let fill_col = self.state.fill_color.to_skia_color(self.state.fill_alpha);
        let (r, g, b, a_base) = (
            fill_col.red(),
            fill_col.green(),
            fill_col.blue(),
            fill_col.alpha(),
        );

        let gamma_lut = stem_darkening_lut();
        let vertical_margin = font_px_scale * 2.5 + 8.0;
        let y_visible = base_y >= -vertical_margin && base_y <= pixmap_h as f32 + vertical_margin;
        let horizontal_margin = font_px_scale * 2.0 + 8.0;

        struct GlyphDrawTarget {
            cid_gid: Option<ab_glyph::GlyphId>,
            ch: Option<char>,
        }

        let font_info = cached_font.map(|cf| &cf.info);
        let mut glyph_targets: Vec<GlyphDrawTarget> = Vec::with_capacity(if is_type0 {
            bytes.len().div_ceil(2)
        } else {
            text.len()
        });

        if is_type0 && !bytes.is_empty() {
            let cmap = font_info.and_then(|f| f.to_unicode.as_ref());
            let mut i = 0;
            while i + 1 < bytes.len() {
                let cid = ((bytes[i] as u16) << 8) | (bytes[i + 1] as u16);
                let decoded_char = cmap
                    .and_then(|c| c.code_to_unicode.get(&(cid as u32)))
                    .and_then(|s| s.chars().next());
                glyph_targets.push(GlyphDrawTarget {
                    cid_gid: Some(ab_glyph::GlyphId(cid)),
                    ch: decoded_char,
                });
                i += 2;
            }
            if i < bytes.len() {
                let cid = bytes[i] as u16;
                let decoded_char = cmap
                    .and_then(|c| c.code_to_unicode.get(&(cid as u32)))
                    .and_then(|s| s.chars().next());
                glyph_targets.push(GlyphDrawTarget {
                    cid_gid: Some(ab_glyph::GlyphId(cid)),
                    ch: decoded_char,
                });
            }
        } else {
            for ch in text.chars() {
                glyph_targets.push(GlyphDrawTarget {
                    cid_gid: None,
                    ch: Some(ch),
                });
            }
        }

        enum ActiveFontRef<'f> {
            Owned(&'f ab_glyph::FontVec),
            Static(&'f ab_glyph::FontRef<'static>),
        }

        impl<'f> ActiveFontRef<'f> {
            #[inline]
            fn glyph_id(&self, ch: char) -> ab_glyph::GlyphId {
                use ab_glyph::Font;
                match self {
                    ActiveFontRef::Owned(f) => f.glyph_id(ch),
                    ActiveFontRef::Static(f) => f.glyph_id(ch),
                }
            }
            #[inline]
            fn h_advance(&self, gid: ab_glyph::GlyphId, scale: f32) -> f32 {
                use ab_glyph::{Font, ScaleFont};
                match self {
                    ActiveFontRef::Owned(f) => f.as_scaled(scale).h_advance(gid),
                    ActiveFontRef::Static(f) => f.as_scaled(scale).h_advance(gid),
                }
            }
            #[inline]
            fn outline_glyph(
                &self,
                glyph: ab_glyph::Glyph,
            ) -> Option<ab_glyph::OutlinedGlyph> {
                use ab_glyph::Font;
                match self {
                    ActiveFontRef::Owned(f) => f.outline_glyph(glyph),
                    ActiveFontRef::Static(f) => f.outline_glyph(glyph),
                }
            }
        }

        let mut cur_x = base_x;
        let baseline_y = base_y;
        const INV_255: f32 = 1.0 / 255.0;
        let has_mask = self.current_mask.is_some();
        let is_source_over = self.state.blend_mode == BlendMode::SourceOver;
        let can_cache_glyph = is_source_over && font_px_scale <= 96.0;
        let scale_q = (font_px_scale * 4.0).round() as u32;
        let subpx_y = ((baseline_y.rem_euclid(1.0)) * 4.0).floor() as u8 & 3;
        let anchor_y_floor = baseline_y.floor() as i32;

        for target in glyph_targets {
            if let Some(ch) = target.ch {
                if ch.is_control() && ch != '\t' && ch != '\n' && ch != '\r' {
                    continue;
                }
            }

            let mut active_font: Option<(u64, ActiveFontRef<'_>)> = None;
            let mut active_gid = ab_glyph::GlyphId(0);
            let mut pre_outlined: Option<ab_glyph::OutlinedGlyph> = None;

            let glyph_x_visible = y_visible
                && cur_x >= -horizontal_margin
                && cur_x <= pixmap_w as f32 + horizontal_margin;

            // 1. In Type0 CIDFontType2, CID directly indexes the TrueType Glyph Index (ISO 32000-1 Clause 9.7)
            if let (Some(gid), Some((fuid, font))) = (target.cid_gid, primary_font) {
                if gid.0 != 0 {
                    let fref = ActiveFontRef::Owned(font);
                    let cached_hit = can_cache_glyph
                        && self.cache.is_some_and(|c| {
                            let subpx_x = ((cur_x.rem_euclid(1.0)) * 4.0).floor() as u8 & 3;
                            c.get_glyph(GlyphCacheKey {
                                font_uid: fuid,
                                glyph_id: gid.0,
                                scale_q,
                                subpx_x,
                                subpx_y,
                            })
                            .is_some()
                        });
                    if cached_hit {
                        active_font = Some((fuid, fref));
                        active_gid = gid;
                    } else if glyph_x_visible {
                        let glyph = gid.with_scale_and_position(
                            font_px_scale,
                            ab_glyph::Point {
                                x: cur_x,
                                y: baseline_y,
                            },
                        );
                        // Rasterize once and reuse directly instead of probing twice.
                        if let Some(outlined) = fref.outline_glyph(glyph) {
                            pre_outlined = Some(outlined);
                            active_font = Some((fuid, fref));
                            active_gid = gid;
                        } else if fref.h_advance(gid, font_px_scale) > 0.0 {
                            active_font = Some((fuid, fref));
                            active_gid = gid;
                        }
                    } else if fref.h_advance(gid, font_px_scale) > 0.0 {
                        active_font = Some((fuid, fref));
                        active_gid = gid;
                    }
                }
            }

            // 2. Query primary embedded font with character
            if active_font.is_none() {
                if let (Some(ch), Some((fuid, font))) = (target.ch, primary_font) {
                    let fref = ActiveFontRef::Owned(font);
                    let fgid = fref.glyph_id(ch);
                    if fgid.0 != 0 {
                        active_font = Some((fuid, fref));
                        active_gid = fgid;
                    }
                }
            }

            // 3. Fallback to system font (e.g. Arial / Arial Bold)
            if active_font.is_none() {
                if let (Some(ch), Some((fuid, font))) = (target.ch, sys_font) {
                    let fref = ActiveFontRef::Static(font);
                    let fgid = fref.glyph_id(ch);
                    if fgid.0 != 0 {
                        active_font = Some((fuid, fref));
                        active_gid = fgid;
                    }
                }
            }

            // 4. Fallback to universal bundled font (Ubuntu Light / Hack Regular)
            if active_font.is_none() {
                if let (Some(ch), Some((fuid, font))) = (target.ch, fallback_font) {
                    let fref = ActiveFontRef::Static(font);
                    let fgid = fref.glyph_id(ch);
                    if fgid.0 != 0 {
                        active_font = Some((fuid, fref));
                        active_gid = fgid;
                    }
                }
            }

            // 5. Fallback to emoji font
            if active_font.is_none() {
                if let (Some(ch), Some((fuid, font))) = (target.ch, emoji_font) {
                    let fref = ActiveFontRef::Static(font);
                    let fgid = fref.glyph_id(ch);
                    if fgid.0 != 0 {
                        active_font = Some((fuid, fref));
                        active_gid = fgid;
                    }
                }
            }

            let mut h_advance = font_px_scale * 0.28;
            if let Some((font_uid, font)) = active_font {
                let adv = font.h_advance(active_gid, font_px_scale);
                if adv > 0.0 {
                    h_advance = adv;
                }

                if glyph_x_visible {
                    let subpx_x = ((cur_x.rem_euclid(1.0)) * 4.0).floor() as u8 & 3;
                    let anchor_x_floor = cur_x.floor() as i32;
                    let glyph_key = GlyphCacheKey {
                        font_uid,
                        glyph_id: active_gid.0,
                        scale_q,
                        subpx_x,
                        subpx_y,
                    };

                    // Fast path: reuse cached stem-darkened alpha coverage bitmap.
                    if can_cache_glyph {
                        if let Some(cached_g) = self.cache.and_then(|c| c.get_glyph(glyph_key)) {
                            let gx0 = anchor_x_floor + cached_g.offset_x;
                            let gy0 = anchor_y_floor + cached_g.offset_y;
                            let gw = cached_g.width as i32;
                            let gh = cached_g.height as i32;
                            let w_usize = pixmap_w as usize;
                            let mask_data = self.current_mask.as_deref().map(|m| m.data());
                            let pixels = self.pixmap.pixels_mut();
                            for row in 0..gh {
                                let py = gy0 + row;
                                if py < 0 || py >= pixmap_h {
                                    continue;
                                }
                                let row_off = (row * gw) as usize;
                                let dst_row = (py as usize) * w_usize;
                                for col in 0..gw {
                                    let px = gx0 + col;
                                    if px < 0 || px >= pixmap_w {
                                        continue;
                                    }
                                    let cov_u8 = cached_g.alpha[row_off + col as usize];
                                    if cov_u8 == 0 {
                                        continue;
                                    }
                                    let idx = dst_row + px as usize;
                                    let eff_a = if !has_mask {
                                        cov_u8 as f32 * INV_255 * a_base
                                    } else if let Some(mdata) = mask_data {
                                        let m = mdata.get(idx).copied().unwrap_or(0);
                                        if m == 0 {
                                            continue;
                                        }
                                        cov_u8 as f32 * INV_255 * a_base * (m as f32 * INV_255)
                                    } else {
                                        continue;
                                    };
                                    if eff_a > 0.005 {
                                        let existing = pixels[idx];
                                        let inv_a = 1.0 - eff_a;
                                        let new_r = ((r * eff_a
                                            + existing.red() as f32 * INV_255 * inv_a)
                                            * 255.0)
                                            .round()
                                            as u8;
                                        let new_g = ((g * eff_a
                                            + existing.green() as f32 * INV_255 * inv_a)
                                            * 255.0)
                                            .round()
                                            as u8;
                                        let new_b = ((b * eff_a
                                            + existing.blue() as f32 * INV_255 * inv_a)
                                            * 255.0)
                                            .round()
                                            as u8;
                                        let new_a = ((eff_a
                                            + existing.alpha() as f32 * INV_255 * inv_a)
                                            * 255.0)
                                            .round()
                                            as u8;
                                        if let Some(c) =
                                            tiny_skia::PremultipliedColorU8::from_rgba(
                                                new_r, new_g, new_b, new_a,
                                            )
                                        {
                                            pixels[idx] = c;
                                        }
                                    }
                                }
                            }
                            cur_x += h_advance;
                            let user_advance = h_advance / eff_h_scale;
                            let adv_m = Transform::from_translate(user_advance, 0.0);
                            self.state.text_matrix = self.state.text_matrix.pre_concat(adv_m);
                            continue;
                        }
                    }

                    let outlined = pre_outlined.or_else(|| {
                        let glyph = active_gid.with_scale_and_position(
                            font_px_scale,
                            ab_glyph::Point {
                                x: cur_x,
                                y: baseline_y,
                            },
                        );
                        font.outline_glyph(glyph)
                    });

                    if let Some(outlined) = outlined {
                        let bounds = outlined.px_bounds();
                        let bx = bounds.min.x as i32;
                        let by = bounds.min.y as i32;
                        if is_source_over {
                            let gw_u = (bounds.width().ceil().max(0.0) as u32).min(4096);
                            let gh_u = (bounds.height().ceil().max(0.0) as u32).min(4096);
                            let should_store = can_cache_glyph
                                && self.cache.is_some()
                                && gw_u > 0
                                && gh_u > 0
                                && gw_u <= 128
                                && gh_u <= 128;
                            let mut cached_buf = if should_store {
                                vec![0u8; (gw_u as usize) * (gh_u as usize)]
                            } else {
                                Vec::new()
                            };

                            let mask_data = self.current_mask.as_deref().map(|m| m.data());
                            let pixels = self.pixmap.pixels_mut();
                            let w_usize = pixmap_w as usize;

                            if !has_mask {
                                outlined.draw(|gx, gy, coverage| {
                                    let lut_idx =
                                        (coverage.clamp(0.0, 1.0) * 255.0 + 0.5) as usize;
                                    let boosted = gamma_lut[lut_idx.min(255)];
                                    if should_store && gx < gw_u && gy < gh_u {
                                        cached_buf[(gy * gw_u + gx) as usize] =
                                            (boosted * 255.0 + 0.5) as u8;
                                    }
                                    let px = bx + gx as i32;
                                    let py = by + gy as i32;
                                    if px >= 0 && px < pixmap_w && py >= 0 && py < pixmap_h {
                                        let eff_a = boosted * a_base;
                                        if eff_a > 0.005 {
                                            let idx = (py as usize) * w_usize + (px as usize);
                                            let existing = pixels[idx];
                                            let inv_a = 1.0 - eff_a;
                                            let new_r = ((r * eff_a
                                                + existing.red() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            let new_g = ((g * eff_a
                                                + existing.green() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            let new_b = ((b * eff_a
                                                + existing.blue() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            let new_a = ((eff_a
                                                + existing.alpha() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            if let Some(c) =
                                                tiny_skia::PremultipliedColorU8::from_rgba(
                                                    new_r, new_g, new_b, new_a,
                                                )
                                            {
                                                pixels[idx] = c;
                                            }
                                        }
                                    }
                                });
                            } else if let Some(mdata) = mask_data {
                                outlined.draw(|gx, gy, coverage| {
                                    let lut_idx =
                                        (coverage.clamp(0.0, 1.0) * 255.0 + 0.5) as usize;
                                    let boosted = gamma_lut[lut_idx.min(255)];
                                    if should_store && gx < gw_u && gy < gh_u {
                                        cached_buf[(gy * gw_u + gx) as usize] =
                                            (boosted * 255.0 + 0.5) as u8;
                                    }
                                    let px = bx + gx as i32;
                                    let py = by + gy as i32;
                                    if px >= 0 && px < pixmap_w && py >= 0 && py < pixmap_h {
                                        let idx = (py as usize) * w_usize + (px as usize);
                                        let mask_byte = mdata.get(idx).copied().unwrap_or(0);
                                        if mask_byte == 0 {
                                            return;
                                        }
                                        let eff_a =
                                            boosted * a_base * (mask_byte as f32 * INV_255);
                                        if eff_a > 0.005 {
                                            let existing = pixels[idx];
                                            let inv_a = 1.0 - eff_a;
                                            let new_r = ((r * eff_a
                                                + existing.red() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            let new_g = ((g * eff_a
                                                + existing.green() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            let new_b = ((b * eff_a
                                                + existing.blue() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            let new_a = ((eff_a
                                                + existing.alpha() as f32 * INV_255 * inv_a)
                                                * 255.0)
                                                .round()
                                                as u8;
                                            if let Some(c) =
                                                tiny_skia::PremultipliedColorU8::from_rgba(
                                                    new_r, new_g, new_b, new_a,
                                                )
                                            {
                                                pixels[idx] = c;
                                            }
                                        }
                                    }
                                });
                            }

                            if should_store {
                                if let Some(cache) = self.cache {
                                    cache.insert_glyph(
                                        glyph_key,
                                        Arc::new(CachedGlyph {
                                            offset_x: bx - anchor_x_floor,
                                            offset_y: by - anchor_y_floor,
                                            width: gw_u,
                                            height: gh_u,
                                            alpha: cached_buf.into_boxed_slice(),
                                        }),
                                    );
                                }
                            }
                        } else {
                            let min_x = bounds.min.x.floor() as i32;
                            let min_y = bounds.min.y.floor() as i32;
                            let max_x = bounds.max.x.ceil() as i32;
                            let max_y = bounds.max.y.ceil() as i32;
                            let bw = max_x.saturating_sub(min_x).clamp(0, 4096) as u32;
                            let bh = max_y.saturating_sub(min_y).clamp(0, 4096) as u32;
                            if bw > 0 && bh > 0 {
                                if let Some(mut glyph_pm) = Pixmap::new(bw, bh) {
                                    let g_pixels = glyph_pm.pixels_mut();
                                    let gw = bw as i32;
                                    let gh = bh as i32;
                                    outlined.draw(|gx, gy, coverage| {
                                        let lx = bx + gx as i32 - min_x;
                                        let ly = by + gy as i32 - min_y;
                                        if lx >= 0 && lx < gw && ly >= 0 && ly < gh {
                                            let lut_idx =
                                                (coverage.clamp(0.0, 1.0) * 255.0 + 0.5) as usize;
                                            let eff_a = (gamma_lut[lut_idx.min(255)] * a_base)
                                                .clamp(0.0, 1.0);
                                            if eff_a > 0.005 {
                                                let pa = (eff_a * 255.0).round() as u8;
                                                let pr =
                                                    ((r * eff_a * 255.0).round() as u8).min(pa);
                                                let pg =
                                                    ((g * eff_a * 255.0).round() as u8).min(pa);
                                                let pb =
                                                    ((b * eff_a * 255.0).round() as u8).min(pa);
                                                if let Some(c) =
                                                    tiny_skia::PremultipliedColorU8::from_rgba(
                                                        pr, pg, pb, pa,
                                                    )
                                                {
                                                    g_pixels[(ly * gw + lx) as usize] = c;
                                                }
                                            }
                                        }
                                    });
                                    let paint = tiny_skia::PixmapPaint {
                                        opacity: 1.0,
                                        blend_mode: self.state.blend_mode,
                                        quality: tiny_skia::FilterQuality::Nearest,
                                    };
                                    self.pixmap.draw_pixmap(
                                        min_x,
                                        min_y,
                                        glyph_pm.as_ref(),
                                        &paint,
                                        Transform::identity(),
                                        self.current_mask.as_deref(),
                                    );
                                }
                            }
                        }
                    }
                }
            } else if let Some(ch) = target.ch {
                if ch == ' ' {
                    h_advance = font_px_scale * 0.28;
                }
            }

            cur_x += h_advance;
            let user_advance = h_advance / eff_h_scale;
            let adv_m = Transform::from_translate(user_advance, 0.0);
            self.state.text_matrix = self.state.text_matrix.pre_concat(adv_m);
        }
    }
}

#[inline]
fn looks_like_encoded_image(bytes: &[u8]) -> bool {
    if bytes.len() < 8 {
        return false;
    }
    // JPEG, PNG, GIF, TIFF (LE/BE), BMP, WebP (RIFF....WEBP)
    (bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF)
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
        || bytes.starts_with(b"II*\x00")
        || bytes.starts_with(b"MM\x00*")
        || (bytes[0] == b'B' && bytes[1] == b'M')
        || (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

/// Precomputed perceptual stem-darkening LUT (`coverage.powf(0.85)`).
fn stem_darkening_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f32; 256];
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = (i as f32 / 255.0).powf(0.85);
        }
        table
    })
}

fn get_fallback_font_parsed(is_mono: bool) -> Option<(u64, &'static ab_glyph::FontRef<'static>)> {
    static MONO: OnceLock<Option<ab_glyph::FontRef<'static>>> = OnceLock::new();
    static SANS: OnceLock<Option<ab_glyph::FontRef<'static>>> = OnceLock::new();
    if is_mono {
        MONO.get_or_init(|| ab_glyph::FontRef::try_from_slice(epaint_default_fonts::HACK_REGULAR).ok())
            .as_ref()
            .map(|f| (21, f))
    } else {
        SANS.get_or_init(|| ab_glyph::FontRef::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).ok())
            .as_ref()
            .map(|f| (20, f))
    }
}

fn get_emoji_font_parsed() -> Option<(u64, &'static ab_glyph::FontRef<'static>)> {
    static EMOJI: OnceLock<Option<ab_glyph::FontRef<'static>>> = OnceLock::new();
    EMOJI
        .get_or_init(|| {
            ab_glyph::FontRef::try_from_slice(epaint_default_fonts::NOTO_EMOJI_REGULAR).ok()
        })
        .as_ref()
        .map(|f| (22, f))
}

fn get_system_font_parsed(
    is_bold: bool,
    is_italic: bool,
    is_mono: bool,
    is_serif: bool,
) -> Option<(u64, &'static ab_glyph::FontRef<'static>)> {
    static CACHE: OnceLock<[Option<ab_glyph::FontRef<'static>>; 12]> = OnceLock::new();
    let table = CACHE.get_or_init(|| {
        let init = |m, s, b, i| {
            get_system_font(b, i, m, s).and_then(|bytes| ab_glyph::FontRef::try_from_slice(bytes).ok())
        };
        [
            init(false, false, false, false),
            init(false, false, false, true),
            init(false, false, true, false),
            init(false, false, true, true),
            init(false, true, false, false),
            init(false, true, false, true),
            init(false, true, true, false),
            init(false, true, true, true),
            init(true, false, false, false),
            init(true, false, false, true),
            init(true, false, true, false),
            init(true, false, true, true),
        ]
    });
    let family = if is_mono {
        2
    } else if is_serif {
        1
    } else {
        0
    };
    let style = (if is_bold { 2 } else { 0 }) + (if is_italic { 1 } else { 0 });
    let idx = family * 4 + style;
    table[idx].as_ref().map(|f| ((idx + 1) as u64, f))
}

#[cfg(any(target_os = "macos", target_os = "windows", unix))]
fn load_first_font(paths: &[&str]) -> Option<Vec<u8>> {
    for path in paths {
        if let Ok(bytes) = std::fs::read(path) {
            return Some(bytes);
        }
    }
    None
}

fn get_system_font(
    is_bold: bool,
    is_italic: bool,
    is_mono: bool,
    is_serif: bool,
) -> Option<&'static [u8]> {
    #[cfg(target_os = "macos")]
    {
        use std::sync::OnceLock;
        static SANS_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();

        match (is_mono, is_serif, is_bold, is_italic) {
            (true, _, true, true) => MONO_BI
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Courier New Bold Italic.ttf",
                        "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                        "/System/Library/Fonts/Supplemental/Courier New.ttf",
                    ])
                })
                .as_deref(),
            (true, _, true, false) => MONO_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Courier New Bold.ttf",
                        "/System/Library/Fonts/Supplemental/Courier New.ttf",
                    ])
                })
                .as_deref(),
            (true, _, false, true) => MONO_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Courier New Italic.ttf",
                        "/System/Library/Fonts/Supplemental/Courier New.ttf",
                    ])
                })
                .as_deref(),
            (true, _, false, false) => MONO_REG
                .get_or_init(|| {
                    load_first_font(&["/System/Library/Fonts/Supplemental/Courier New.ttf"])
                })
                .as_deref(),
            (false, true, true, true) => SERIF_BI
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Times New Roman Bold Italic.ttf",
                        "/System/Library/Fonts/Supplemental/Times New Roman Bold.ttf",
                        "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                    ])
                })
                .as_deref(),
            (false, true, true, false) => SERIF_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Times New Roman Bold.ttf",
                        "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                    ])
                })
                .as_deref(),
            (false, true, false, true) => SERIF_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Times New Roman Italic.ttf",
                        "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                    ])
                })
                .as_deref(),
            (false, true, false, false) => SERIF_REG
                .get_or_init(|| {
                    load_first_font(&["/System/Library/Fonts/Supplemental/Times New Roman.ttf"])
                })
                .as_deref(),
            (false, false, true, true) => SANS_BI
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Arial Bold Italic.ttf",
                        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                        "/System/Library/Fonts/Supplemental/Arial.ttf",
                    ])
                })
                .as_deref(),
            (false, false, true, false) => SANS_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                        "/System/Library/Fonts/Supplemental/Arial.ttf",
                    ])
                })
                .as_deref(),
            (false, false, false, true) => SANS_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        "/System/Library/Fonts/Supplemental/Arial Italic.ttf",
                        "/System/Library/Fonts/Supplemental/Arial.ttf",
                    ])
                })
                .as_deref(),
            (false, false, false, false) => SANS_REG
                .get_or_init(|| load_first_font(&["/System/Library/Fonts/Supplemental/Arial.ttf"]))
                .as_deref(),
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::sync::OnceLock;
        static SANS_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();

        match (is_mono, is_serif, is_bold, is_italic) {
            (true, _, true, true) => MONO_BI
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\courbi.ttf",
                        r"C:\Windows\Fonts\courbd.ttf",
                        r"C:\Windows\Fonts\cour.ttf",
                    ])
                })
                .as_deref(),
            (true, _, true, false) => MONO_BOLD
                .get_or_init(|| {
                    load_first_font(&[r"C:\Windows\Fonts\courbd.ttf", r"C:\Windows\Fonts\cour.ttf"])
                })
                .as_deref(),
            (true, _, false, true) => MONO_ITAL
                .get_or_init(|| {
                    load_first_font(&[r"C:\Windows\Fonts\couri.ttf", r"C:\Windows\Fonts\cour.ttf"])
                })
                .as_deref(),
            (true, _, false, false) => MONO_REG
                .get_or_init(|| load_first_font(&[r"C:\Windows\Fonts\cour.ttf"]))
                .as_deref(),
            (false, true, true, true) => SERIF_BI
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\timesbi.ttf",
                        r"C:\Windows\Fonts\timesbd.ttf",
                        r"C:\Windows\Fonts\times.ttf",
                    ])
                })
                .as_deref(),
            (false, true, true, false) => SERIF_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\timesbd.ttf",
                        r"C:\Windows\Fonts\times.ttf",
                    ])
                })
                .as_deref(),
            (false, true, false, true) => SERIF_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\timesi.ttf",
                        r"C:\Windows\Fonts\times.ttf",
                    ])
                })
                .as_deref(),
            (false, true, false, false) => SERIF_REG
                .get_or_init(|| load_first_font(&[r"C:\Windows\Fonts\times.ttf"]))
                .as_deref(),
            (false, false, true, true) => SANS_BI
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\arialbi.ttf",
                        r"C:\Windows\Fonts\arialbd.ttf",
                        r"C:\Windows\Fonts\arial.ttf",
                    ])
                })
                .as_deref(),
            (false, false, true, false) => SANS_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\arialbd.ttf",
                        r"C:\Windows\Fonts\arial.ttf",
                    ])
                })
                .as_deref(),
            (false, false, false, true) => SANS_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        r"C:\Windows\Fonts\ariali.ttf",
                        r"C:\Windows\Fonts\arial.ttf",
                    ])
                })
                .as_deref(),
            (false, false, false, false) => SANS_REG
                .get_or_init(|| load_first_font(&[r"C:\Windows\Fonts\arial.ttf"]))
                .as_deref(),
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::sync::OnceLock;
        static SANS_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SANS_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static SERIF_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_REG: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_BOLD: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_ITAL: OnceLock<Option<Vec<u8>>> = OnceLock::new();
        static MONO_BI: OnceLock<Option<Vec<u8>>> = OnceLock::new();

        match (is_mono, is_serif, is_bold, is_italic) {
            (true, _, true, true) => MONO_BI
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-BoldOblique.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationMono-BoldItalic.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    ])
                })
                .as_deref(),
            (true, _, true, false) => MONO_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    ])
                })
                .as_deref(),
            (true, _, false, true) => MONO_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Oblique.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationMono-Italic.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    ])
                })
                .as_deref(),
            (true, _, false, false) => MONO_REG
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, true, true, true) => SERIF_BI
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-BoldItalic.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, true, true, false) => SERIF_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, true, false, true) => SERIF_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Italic.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, true, false, false) => SERIF_REG
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                    ])
                })
                .as_deref(),
            (false, false, true, true) => SANS_BI
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSans-BoldItalic.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans-BoldOblique.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, false, true, false) => SANS_BOLD
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, false, false, true) => SANS_ITAL
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf",
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    ])
                })
                .as_deref(),
            (false, false, false, false) => SANS_REG
                .get_or_init(|| {
                    load_first_font(&[
                        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    ])
                })
                .as_deref(),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", unix)))]
    {
        let _ = (is_bold, is_italic, is_mono, is_serif);
        None
    }
}
