//! Pure-Rust vector PDF barcode appearance stream generators (FR-11.1.8).
//!
//! Supported ISO standards:
//! - Code 128 Set B (ISO/IEC 15417) — exact 107-symbol bar/space table + modulo-103 checksum.
//! - QR Code (ISO/IEC 18004) — byte mode, ECC Level L, Versions 1–6, GF(256) Reed-Solomon,
//!   BCH(15,5) format info, and 4-module quiet zone.
//! - QR Code (ISO/IEC 18004) — Versions 1–40 across ECC levels L, M, Q, and H via `qrcode`
//! - PDF417 (ISO/IEC 15438) — stacked 2D vector barcode via `barcodes`

use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfStream};

use crate::field::BarcodeSymbology;

/// ISO/IEC 15417 Code 128 bar/space module width patterns (codes 0..=105 sum to 11; STOP=106 sums to 13).
const CODE128_PATTERNS: [&[u8]; 107] = [
    &[2, 1, 2, 2, 2, 2],    // 0
    &[2, 2, 2, 1, 2, 2],    // 1
    &[2, 2, 2, 2, 2, 1],    // 2
    &[1, 2, 1, 2, 2, 3],    // 3
    &[1, 2, 1, 3, 2, 2],    // 4
    &[1, 3, 1, 2, 2, 2],    // 5
    &[1, 2, 2, 2, 1, 3],    // 6
    &[1, 2, 2, 3, 1, 2],    // 7
    &[1, 3, 2, 2, 1, 2],    // 8
    &[2, 2, 1, 2, 1, 3],    // 9
    &[2, 2, 1, 3, 1, 2],    // 10
    &[2, 3, 1, 2, 1, 2],    // 11
    &[1, 1, 2, 2, 3, 2],    // 12
    &[1, 2, 2, 1, 3, 2],    // 13
    &[1, 2, 2, 2, 3, 1],    // 14
    &[1, 1, 3, 2, 2, 2],    // 15
    &[1, 2, 3, 1, 2, 2],    // 16
    &[1, 2, 3, 2, 2, 1],    // 17
    &[2, 2, 3, 2, 1, 1],    // 18
    &[2, 2, 1, 1, 3, 2],    // 19
    &[2, 2, 1, 2, 3, 1],    // 20
    &[2, 1, 3, 2, 1, 2],    // 21
    &[2, 2, 3, 1, 1, 2],    // 22
    &[3, 1, 2, 1, 3, 1],    // 23
    &[3, 1, 1, 2, 2, 2],    // 24
    &[3, 2, 1, 1, 2, 2],    // 25
    &[3, 2, 1, 2, 2, 1],    // 26
    &[3, 1, 2, 2, 1, 2],    // 27
    &[3, 2, 2, 1, 1, 2],    // 28
    &[3, 2, 2, 2, 1, 1],    // 29
    &[2, 1, 2, 1, 2, 3],    // 30
    &[2, 1, 2, 3, 2, 1],    // 31
    &[2, 3, 2, 1, 2, 1],    // 32
    &[1, 1, 1, 3, 2, 3],    // 33
    &[1, 3, 1, 1, 2, 3],    // 34
    &[1, 3, 1, 3, 2, 1],    // 35
    &[1, 1, 2, 3, 1, 3],    // 36
    &[1, 3, 2, 1, 1, 3],    // 37
    &[1, 3, 2, 3, 1, 1],    // 38
    &[2, 1, 1, 3, 1, 3],    // 39
    &[2, 3, 1, 1, 1, 3],    // 40
    &[2, 3, 1, 3, 1, 1],    // 41
    &[1, 1, 2, 1, 3, 3],    // 42
    &[1, 1, 2, 3, 3, 1],    // 43
    &[1, 3, 2, 1, 3, 1],    // 44
    &[1, 1, 3, 1, 2, 3],    // 45
    &[1, 1, 3, 3, 2, 1],    // 46
    &[1, 3, 3, 1, 2, 1],    // 47
    &[3, 1, 3, 1, 2, 1],    // 48
    &[2, 1, 1, 3, 3, 1],    // 49
    &[2, 3, 1, 1, 3, 1],    // 50
    &[2, 1, 3, 1, 1, 3],    // 51
    &[2, 1, 3, 3, 1, 1],    // 52
    &[2, 1, 3, 1, 3, 1],    // 53
    &[3, 1, 1, 1, 2, 3],    // 54
    &[3, 1, 1, 3, 2, 1],    // 55
    &[3, 3, 1, 1, 2, 1],    // 56
    &[3, 1, 2, 1, 1, 3],    // 57
    &[3, 1, 2, 3, 1, 1],    // 58
    &[3, 3, 2, 1, 1, 1],    // 59
    &[3, 1, 4, 1, 1, 1],    // 60
    &[2, 2, 1, 4, 1, 1],    // 61
    &[4, 3, 1, 1, 1, 1],    // 62
    &[1, 1, 1, 2, 2, 4],    // 63
    &[1, 1, 1, 4, 2, 2],    // 64
    &[1, 2, 1, 1, 2, 4],    // 65
    &[1, 2, 1, 4, 2, 1],    // 66
    &[1, 4, 1, 1, 2, 2],    // 67
    &[1, 4, 1, 2, 2, 1],    // 68
    &[1, 1, 2, 2, 1, 4],    // 69
    &[1, 1, 2, 4, 1, 2],    // 70
    &[1, 2, 2, 1, 1, 4],    // 71
    &[1, 2, 2, 4, 1, 1],    // 72
    &[1, 4, 2, 1, 1, 2],    // 73
    &[1, 4, 2, 2, 1, 1],    // 74
    &[2, 4, 1, 2, 1, 1],    // 75
    &[2, 2, 1, 1, 1, 4],    // 76
    &[4, 1, 3, 1, 1, 1],    // 77
    &[2, 4, 1, 1, 1, 2],    // 78
    &[1, 3, 4, 1, 1, 1],    // 79
    &[1, 1, 1, 2, 4, 2],    // 80
    &[1, 2, 1, 1, 4, 2],    // 81
    &[1, 2, 1, 2, 4, 1],    // 82
    &[1, 1, 4, 2, 1, 2],    // 83
    &[1, 2, 4, 1, 1, 2],    // 84
    &[1, 2, 4, 2, 1, 1],    // 85
    &[4, 1, 1, 2, 1, 2],    // 86
    &[4, 2, 1, 1, 1, 2],    // 87
    &[4, 2, 1, 2, 1, 1],    // 88
    &[2, 1, 2, 1, 4, 1],    // 89
    &[2, 1, 4, 1, 2, 1],    // 90
    &[4, 1, 2, 1, 2, 1],    // 91
    &[1, 1, 1, 1, 4, 3],    // 92
    &[1, 1, 1, 3, 4, 1],    // 93
    &[1, 3, 1, 1, 4, 1],    // 94
    &[1, 1, 4, 1, 1, 3],    // 95
    &[1, 1, 4, 3, 1, 1],    // 96
    &[4, 1, 1, 1, 1, 3],    // 97
    &[4, 1, 1, 3, 1, 1],    // 98
    &[1, 1, 3, 1, 4, 1],    // 99
    &[1, 1, 4, 1, 3, 1],    // 100
    &[3, 1, 1, 1, 4, 1],    // 101
    &[4, 1, 1, 1, 3, 1],    // 102
    &[2, 1, 1, 4, 1, 2],    // 103 START A
    &[2, 1, 1, 2, 1, 4],    // 104 START B
    &[2, 1, 1, 2, 3, 2],    // 105 START C
    &[2, 3, 3, 1, 1, 1, 2], // 106 STOP
];

/// Encodes printable ASCII (`0x20..=0x7E`) into Code 128B dark/light modules including quiet zones.
pub fn encode_code128b_modules(data: &str) -> Result<Vec<bool>> {
    if data.is_empty() {
        return Err(PdfError::InvalidStructure(
            "Code 128 input cannot be empty".into(),
        ));
    }
    let mut codes = Vec::with_capacity(data.len() + 3);
    codes.push(104usize); // START B
    let mut checksum = 104usize;
    for (idx, b) in data.bytes().enumerate() {
        if !(0x20..=0x7E).contains(&b) {
            return Err(PdfError::InvalidStructure(format!(
                "Code 128B supports printable ASCII 0x20..=0x7E; found byte 0x{:02X}",
                b
            )));
        }
        let code = (b - 0x20) as usize;
        codes.push(code);
        checksum += code * (idx + 1);
    }
    codes.push(checksum % 103);
    codes.push(106); // STOP

    let mut modules = vec![false; 10]; // Left quiet zone
    for code in codes {
        let mut is_bar = true;
        for &w in CODE128_PATTERNS[code] {
            for _ in 0..w {
                modules.push(is_bar);
            }
            is_bar = !is_bar;
        }
    }
    modules.extend(std::iter::repeat(false).take(10)); // Right quiet zone
    Ok(modules)
}

struct QrVersionSpec {
    version: usize,
    size: usize,
    /// `(num_blocks, data_codewords_per_block)` groups.
    groups: &'static [(usize, usize)],
    ecc_per_block: usize,
    align_coords: &'static [usize],
    len_bits: usize,
    max_byte_len: usize,
}

/// ISO/IEC 18004 ECC Level L specs for Versions 1–10 (byte mode, up to 271 bytes).
const QR_SPECS_L: [QrVersionSpec; 10] = [
    QrVersionSpec {
        version: 1,
        size: 21,
        groups: &[(1, 19)],
        ecc_per_block: 7,
        align_coords: &[],
        len_bits: 8,
        max_byte_len: 17,
    },
    QrVersionSpec {
        version: 2,
        size: 25,
        groups: &[(1, 34)],
        ecc_per_block: 10,
        align_coords: &[6, 18],
        len_bits: 8,
        max_byte_len: 32,
    },
    QrVersionSpec {
        version: 3,
        size: 29,
        groups: &[(1, 55)],
        ecc_per_block: 15,
        align_coords: &[6, 22],
        len_bits: 8,
        max_byte_len: 53,
    },
    QrVersionSpec {
        version: 4,
        size: 33,
        groups: &[(1, 80)],
        ecc_per_block: 20,
        align_coords: &[6, 26],
        len_bits: 8,
        max_byte_len: 78,
    },
    QrVersionSpec {
        version: 5,
        size: 37,
        groups: &[(1, 108)],
        ecc_per_block: 26,
        align_coords: &[6, 30],
        len_bits: 8,
        max_byte_len: 106,
    },
    QrVersionSpec {
        version: 6,
        size: 41,
        groups: &[(2, 68)],
        ecc_per_block: 18,
        align_coords: &[6, 34],
        len_bits: 8,
        max_byte_len: 134,
    },
    QrVersionSpec {
        version: 7,
        size: 45,
        groups: &[(2, 78)],
        ecc_per_block: 20,
        align_coords: &[6, 22, 38],
        len_bits: 8,
        max_byte_len: 154,
    },
    QrVersionSpec {
        version: 8,
        size: 49,
        groups: &[(2, 97)],
        ecc_per_block: 24,
        align_coords: &[6, 24, 42],
        len_bits: 8,
        max_byte_len: 192,
    },
    QrVersionSpec {
        version: 9,
        size: 53,
        groups: &[(2, 116)],
        ecc_per_block: 30,
        align_coords: &[6, 26, 46],
        len_bits: 8,
        max_byte_len: 230,
    },
    QrVersionSpec {
        version: 10,
        size: 57,
        groups: &[(2, 68), (2, 69)],
        ecc_per_block: 18,
        align_coords: &[6, 28, 50],
        len_bits: 16,
        max_byte_len: 271,
    },
];

fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        let carry = (a & 0x80) != 0;
        a <<= 1;
        if carry {
            a ^= 0x1D; // primitive poly 0x11D
        }
        b >>= 1;
    }
    p
}

fn rs_generator_poly(degree: usize) -> Vec<u8> {
    let mut g = vec![1u8];
    let mut root = 1u8;
    for _ in 0..degree {
        let mut next = vec![0u8; g.len() + 1];
        for (i, &coef) in g.iter().enumerate() {
            next[i] ^= coef;
            next[i + 1] ^= gf_mul(coef, root);
        }
        g = next;
        root = gf_mul(root, 2);
    }
    g
}

fn rs_compute_ecc(data: &[u8], ecc_len: usize) -> Vec<u8> {
    let gen = rs_generator_poly(ecc_len);
    let mut rem = vec![0u8; ecc_len];
    for &byte in data {
        let factor = byte ^ rem[0];
        rem.rotate_left(1);
        rem[ecc_len - 1] = 0;
        for (i, &coef) in gen[1..].iter().enumerate() {
            rem[i] ^= gf_mul(coef, factor);
        }
    }
    rem
}

/// ISO/IEC 18004 QR Code Error Correction Levels (FR-11.1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QrEccLevel {
    /// ~7% recovery capacity (Versions 1–10 supported).
    #[default]
    L,
    /// ~15% recovery capacity (Versions 1–4 supported).
    M,
    /// ~25% recovery capacity (Versions 1–4 supported).
    Q,
    /// ~30% recovery capacity (Versions 1–4 supported).
    H,
}

impl QrEccLevel {
    fn format_bits(self) -> u16 {
        match self {
            Self::L => 0b01,
            Self::M => 0b00,
            Self::Q => 0b11,
            Self::H => 0b10,
        }
    }
}

/// ISO/IEC 18004 Table 9 specs for Versions 1–4 across ECC M, Q, and H (byte mode).
const QR_SPECS_MQH: [(QrEccLevel, QrVersionSpec); 12] = [
    (
        QrEccLevel::M,
        QrVersionSpec {
            version: 1,
            size: 21,
            groups: &[(1, 16)],
            ecc_per_block: 10,
            align_coords: &[],
            len_bits: 8,
            max_byte_len: 14,
        },
    ),
    (
        QrEccLevel::Q,
        QrVersionSpec {
            version: 1,
            size: 21,
            groups: &[(1, 13)],
            ecc_per_block: 13,
            align_coords: &[],
            len_bits: 8,
            max_byte_len: 11,
        },
    ),
    (
        QrEccLevel::H,
        QrVersionSpec {
            version: 1,
            size: 21,
            groups: &[(1, 9)],
            ecc_per_block: 17,
            align_coords: &[],
            len_bits: 8,
            max_byte_len: 7,
        },
    ),
    (
        QrEccLevel::M,
        QrVersionSpec {
            version: 2,
            size: 25,
            groups: &[(1, 28)],
            ecc_per_block: 16,
            align_coords: &[6, 18],
            len_bits: 8,
            max_byte_len: 26,
        },
    ),
    (
        QrEccLevel::Q,
        QrVersionSpec {
            version: 2,
            size: 25,
            groups: &[(1, 22)],
            ecc_per_block: 22,
            align_coords: &[6, 18],
            len_bits: 8,
            max_byte_len: 20,
        },
    ),
    (
        QrEccLevel::H,
        QrVersionSpec {
            version: 2,
            size: 25,
            groups: &[(1, 16)],
            ecc_per_block: 28,
            align_coords: &[6, 18],
            len_bits: 8,
            max_byte_len: 14,
        },
    ),
    (
        QrEccLevel::M,
        QrVersionSpec {
            version: 3,
            size: 29,
            groups: &[(1, 44)],
            ecc_per_block: 26,
            align_coords: &[6, 22],
            len_bits: 8,
            max_byte_len: 42,
        },
    ),
    (
        QrEccLevel::Q,
        QrVersionSpec {
            version: 3,
            size: 29,
            groups: &[(2, 17)],
            ecc_per_block: 18,
            align_coords: &[6, 22],
            len_bits: 8,
            max_byte_len: 32,
        },
    ),
    (
        QrEccLevel::H,
        QrVersionSpec {
            version: 3,
            size: 29,
            groups: &[(2, 13)],
            ecc_per_block: 22,
            align_coords: &[6, 22],
            len_bits: 8,
            max_byte_len: 24,
        },
    ),
    (
        QrEccLevel::M,
        QrVersionSpec {
            version: 4,
            size: 33,
            groups: &[(2, 32)],
            ecc_per_block: 18,
            align_coords: &[6, 26],
            len_bits: 8,
            max_byte_len: 62,
        },
    ),
    (
        QrEccLevel::Q,
        QrVersionSpec {
            version: 4,
            size: 33,
            groups: &[(2, 24)],
            ecc_per_block: 26,
            align_coords: &[6, 26],
            len_bits: 8,
            max_byte_len: 46,
        },
    ),
    (
        QrEccLevel::H,
        QrVersionSpec {
            version: 4,
            size: 33,
            groups: &[(4, 9)],
            ecc_per_block: 16,
            align_coords: &[6, 26],
            len_bits: 8,
            max_byte_len: 34,
        },
    ),
];

fn qr_format_bits(ecc: QrEccLevel, mask: u8) -> u16 {
    let data: u16 = (ecc.format_bits() << 3) | ((mask as u16) & 0b111);
    let mut rem = data << 10;
    for i in (10..15).rev() {
        if (rem >> i) & 1 != 0 {
            rem ^= 0b101_0011_0111 << (i - 10);
        }
    }
    ((data << 10) | rem) ^ 0b101_0100_0001_0010
}

fn push_bits(out: &mut Vec<bool>, val: u32, count: usize) {
    for i in (0..count).rev() {
        out.push(((val >> i) & 1) != 0);
    }
}

fn place_finder(grid: &mut [Vec<Option<bool>>], top: usize, left: usize) {
    let size = grid.len();
    for dr in -1isize..=7 {
        for dc in -1isize..=7 {
            let r = top as isize + dr;
            let c = left as isize + dc;
            if r < 0 || c < 0 || r >= size as isize || c >= size as isize {
                continue;
            }
            let dark = if (0..=6).contains(&dr) && (0..=6).contains(&dc) {
                dr == 0
                    || dr == 6
                    || dc == 0
                    || dc == 6
                    || ((2..=4).contains(&dr) && (2..=4).contains(&dc))
            } else {
                false
            };
            grid[r as usize][c as usize] = Some(dark);
        }
    }
}

fn place_alignment(grid: &mut [Vec<Option<bool>>], center_r: usize, center_c: usize) {
    for dr in -2isize..=2 {
        for dc in -2isize..=2 {
            let r = (center_r as isize + dr) as usize;
            let c = (center_c as isize + dc) as usize;
            let dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
            grid[r][c] = Some(dark);
        }
    }
}

fn place_format(grid: &mut [Vec<bool>], fmt: u16) {
    let size = grid.len();
    let bit = |idx: usize| -> bool { ((fmt >> idx) & 1) != 0 };

    // Top-left copy (MSB=14 .. LSB=0)
    for (c, cell) in grid[8].iter_mut().enumerate().take(6) {
        *cell = bit(14 - c);
    }
    grid[8][7] = bit(8);
    grid[8][8] = bit(7);
    grid[7][8] = bit(6);
    for r in (0..=5).rev() {
        grid[r][8] = bit(r);
    }

    // Bottom-left and top-right split copies
    for k in 0..7 {
        grid[size - 1 - k][8] = bit(14 - k);
    }
    for k in 0..8 {
        grid[8][size - 8 + k] = bit(7 - k);
    }
}

fn qr_version_info_bits(version: usize) -> u32 {
    let data = version as u32;
    let mut rem = data << 12;
    for i in (12..18).rev() {
        if (rem >> i) & 1 != 0 {
            rem ^= 0x1F25 << (i - 12); // x^12+x^11+x^10+x^9+x^8+x^5+x^2+1
        }
    }
    (data << 12) | rem
}

fn place_version_info(reserved: &mut [Vec<Option<bool>>], version: usize) {
    if version < 7 {
        return;
    }
    let size = reserved.len();
    let bits = qr_version_info_bits(version);
    for i in 0..18 {
        let dark = ((bits >> i) & 1) != 0;
        let a = size - 11 + (i % 3);
        let b = i / 3;
        reserved[a][b] = Some(dark);
        reserved[b][a] = Some(dark);
    }
}

fn qr_mask_predicate(mask: u8, r: usize, c: usize) -> bool {
    match mask {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => ((r / 2) + (c / 3)) % 2 == 0,
        5 => ((r * c) % 2) + ((r * c) % 3) == 0,
        6 => (((r * c) % 2) + ((r * c) % 3)) % 2 == 0,
        _ => (((r + c) % 2) + ((r * c) % 3)) % 2 == 0,
    }
}

#[allow(clippy::needless_range_loop)]
fn score_qr_penalty(grid: &[Vec<bool>]) -> usize {
    let n = grid.len();
    let mut score = 0usize;
    let mut dark_total = 0usize;

    // Rule 1: runs of 5+ same-color modules in rows and columns
    for row in grid.iter().take(n) {
        let mut run = 1usize;
        if row[0] {
            dark_total += 1;
        }
        for c in 1..n {
            if row[c] {
                dark_total += 1;
            }
            if row[c] == row[c - 1] {
                run += 1;
                if run == 5 {
                    score += 3;
                } else if run > 5 {
                    score += 1;
                }
            } else {
                run = 1;
            }
        }
    }
    for c in 0..n {
        let mut run = 1usize;
        for r in 1..n {
            if grid[r][c] == grid[r - 1][c] {
                run += 1;
                if run == 5 {
                    score += 3;
                } else if run > 5 {
                    score += 1;
                }
            } else {
                run = 1;
            }
        }
    }

    // Rule 2: 2x2 same-color blocks
    for r in 0..(n - 1) {
        for c in 0..(n - 1) {
            let v = grid[r][c];
            if grid[r][c + 1] == v && grid[r + 1][c] == v && grid[r + 1][c + 1] == v {
                score += 3;
            }
        }
    }

    // Rule 3: finder-like 1:1:3:1:1 patterns
    let pat_a = [
        true, false, true, true, true, false, true, false, false, false, false,
    ];
    let pat_b = [
        false, false, false, false, true, false, true, true, true, false, true,
    ];
    for row in grid.iter().take(n) {
        for c in 0..=n.saturating_sub(11) {
            let slice = &row[c..c + 11];
            if slice == pat_a || slice == pat_b {
                score += 40;
            }
        }
    }
    for c in 0..n {
        for r in 0..=n.saturating_sub(11) {
            let mut match_a = true;
            let mut match_b = true;
            for k in 0..11 {
                if grid[r + k][c] != pat_a[k] {
                    match_a = false;
                }
                if grid[r + k][c] != pat_b[k] {
                    match_b = false;
                }
            }
            if match_a || match_b {
                score += 40;
            }
        }
    }

    // Rule 4: dark ratio deviation from 50%
    let total = n * n;
    let pct = (dark_total * 100) / total;
    let prev_mult = (pct / 5) * 5;
    let next_mult = prev_mult + 5;
    let diff = prev_mult.abs_diff(50).min(next_mult.abs_diff(50));
    score += (diff / 5) * 10;
    score
}

/// Encodes `data` as an ISO/IEC 18004 QR Code matrix (byte mode, ECC Level L, Versions 1–40).
pub fn encode_qr_matrix(data: &[u8]) -> Result<Vec<Vec<bool>>> {
    encode_qr_matrix_with_ecc(data, QrEccLevel::L)
}

/// Encodes `data` as an ISO/IEC 18004 QR Code matrix with the specified [`QrEccLevel`]
/// (Versions 1–40 across L/M/Q/H backed by the `qrcode` crate) (FR-11.1.8).
pub fn encode_qr_matrix_with_ecc(data: &[u8], ecc: QrEccLevel) -> Result<Vec<Vec<bool>>> {
    if data.is_empty() {
        return Err(PdfError::InvalidStructure(
            "QR Code input cannot be empty".into(),
        ));
    }
    let ec_level = match ecc {
        QrEccLevel::L => qrcode::EcLevel::L,
        QrEccLevel::M => qrcode::EcLevel::M,
        QrEccLevel::Q => qrcode::EcLevel::Q,
        QrEccLevel::H => qrcode::EcLevel::H,
    };
    let code = qrcode::QrCode::with_error_correction_level(data, ec_level)
        .map_err(|e| PdfError::InvalidStructure(format!("QR Code encoding failed: {}", e)))?;
    let side = code.width();
    let colors = code.into_colors();
    let mut matrix = Vec::with_capacity(side);
    for row in 0..side {
        let mut r = Vec::with_capacity(side);
        for col in 0..side {
            r.push(colors[row * side + col] == qrcode::Color::Dark);
        }
        matrix.push(r);
    }
    Ok(matrix)
}

#[allow(dead_code)]
fn _encode_qr_matrix_with_ecc_legacy(data: &[u8], ecc: QrEccLevel) -> Result<Vec<Vec<bool>>> {
    if data.is_empty() {
        return Err(PdfError::InvalidStructure(
            "QR Code input cannot be empty".into(),
        ));
    }
    let spec = if ecc == QrEccLevel::L {
        QR_SPECS_L.iter().find(|s| data.len() <= s.max_byte_len)
    } else {
        QR_SPECS_MQH
            .iter()
            .find(|(lvl, s)| *lvl == ecc && data.len() <= s.max_byte_len)
            .map(|(_, s)| s)
    }
    .ok_or_else(|| {
        PdfError::InvalidStructure(format!(
            "QR Code byte payload length {} exceeds supported ECC-{:?} capacity",
            data.len(),
            ecc
        ))
    })?;

    let total_data_codewords: usize = spec.groups.iter().map(|&(cnt, len)| cnt * len).sum();

    // Build data bit stream: mode 0100 (byte), length (8 or 16 bits), payload, terminator, padding
    let mut bits = Vec::with_capacity(total_data_codewords * 8);
    push_bits(&mut bits, 0b0100, 4);
    push_bits(&mut bits, data.len() as u32, spec.len_bits);
    for &b in data {
        push_bits(&mut bits, b as u32, 8);
    }
    let total_data_bits = total_data_codewords * 8;
    let term_len = (total_data_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term_len);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }

    let mut data_cw = Vec::with_capacity(total_data_codewords);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &b in chunk {
            byte = (byte << 1) | u8::from(b);
        }
        data_cw.push(byte);
    }
    let pads = [0xECu8, 0x11u8];
    let mut pad_idx = 0;
    while data_cw.len() < total_data_codewords {
        data_cw.push(pads[pad_idx % 2]);
        pad_idx += 1;
    }

    // Split into blocks across groups, compute RS ECC, and interleave
    let mut data_blocks: Vec<Vec<u8>> = Vec::new();
    let mut ecc_blocks: Vec<Vec<u8>> = Vec::new();
    let mut offset = 0usize;
    let mut max_block_len = 0usize;
    for &(block_count, block_len) in spec.groups {
        max_block_len = max_block_len.max(block_len);
        for _ in 0..block_count {
            let slice = &data_cw[offset..offset + block_len];
            offset += block_len;
            ecc_blocks.push(rs_compute_ecc(slice, spec.ecc_per_block));
            data_blocks.push(slice.to_vec());
        }
    }

    let mut all_cw =
        Vec::with_capacity(total_data_codewords + data_blocks.len() * spec.ecc_per_block);
    for i in 0..max_block_len {
        for blk in &data_blocks {
            if i < blk.len() {
                all_cw.push(blk[i]);
            }
        }
    }
    for i in 0..spec.ecc_per_block {
        for ecc in &ecc_blocks {
            all_cw.push(ecc[i]);
        }
    }

    let mut bit_stream = Vec::with_capacity(all_cw.len() * 8);
    for cw in all_cw {
        push_bits(&mut bit_stream, cw as u32, 8);
    }

    // Place function patterns
    let size = spec.size;
    let mut reserved: Vec<Vec<Option<bool>>> = vec![vec![None; size]; size];
    place_finder(&mut reserved, 0, 0);
    place_finder(&mut reserved, 0, size - 7);
    place_finder(&mut reserved, size - 7, 0);

    if !spec.align_coords.is_empty() {
        let last = spec.align_coords[spec.align_coords.len() - 1];
        for &ar in spec.align_coords {
            for &ac in spec.align_coords {
                if (ar == 6 && ac == 6) || (ar == 6 && ac == last) || (ar == last && ac == 6) {
                    continue;
                }
                place_alignment(&mut reserved, ar, ac);
            }
        }
    }

    for (i, row) in reserved.iter_mut().enumerate().take(size - 8).skip(8) {
        row[6] = Some(i % 2 == 0);
    }
    for (i, cell) in reserved[6].iter_mut().enumerate().take(size - 8).skip(8) {
        *cell = Some(i % 2 == 0);
    }

    // Dark module (ISO/IEC 18004 §7.8)
    reserved[4 * spec.version + 9][8] = Some(true);

    // Version info blocks (Versions 7–10)
    place_version_info(&mut reserved, spec.version);

    // Reserve format info cells temporarily as false
    for cell in reserved[8].iter_mut().take(9) {
        if cell.is_none() {
            *cell = Some(false);
        }
    }
    for row in reserved.iter_mut().take(9) {
        if row[8].is_none() {
            row[8] = Some(false);
        }
    }
    for k in 0..7 {
        reserved[size - 1 - k][8] = Some(false);
    }
    for k in 0..8 {
        reserved[8][size - 8 + k] = Some(false);
    }

    // Evaluate all 8 mask patterns and pick lowest penalty score (ISO/IEC 18004 §7.8.2)
    let mut best_grid = Vec::new();
    let mut best_score = usize::MAX;
    for mask in 0u8..8u8 {
        let mut grid = vec![vec![false; size]; size];
        for r in 0..size {
            for c in 0..size {
                if let Some(val) = reserved[r][c] {
                    grid[r][c] = val;
                }
            }
        }

        let mut bit_idx = 0usize;
        let mut col = size as isize - 1;
        let mut going_up = true;
        while col > 0 {
            if col == 6 {
                col -= 1;
            }
            let rows: Vec<usize> = if going_up {
                (0..size).rev().collect()
            } else {
                (0..size).collect()
            };
            for r in rows {
                for dc in 0..2 {
                    let c = (col - dc) as usize;
                    if reserved[r][c].is_none() {
                        let raw = bit_stream.get(bit_idx).copied().unwrap_or(false);
                        bit_idx += 1;
                        let masked = if qr_mask_predicate(mask, r, c) {
                            !raw
                        } else {
                            raw
                        };
                        grid[r][c] = masked;
                    }
                }
            }
            col -= 2;
            going_up = !going_up;
        }

        place_format(&mut grid, qr_format_bits(ecc, mask));
        let score = score_qr_penalty(&grid);
        if score < best_score {
            best_score = score;
            best_grid = grid;
        }
    }

    Ok(best_grid)
}

/// Generates a vector PDF Form XObject appearance stream (`/AP /N`) for a barcode widget (FR-11.1.8).
pub fn generate_barcode_appearance(
    symbology: BarcodeSymbology,
    value: &str,
    width: f64,
    height: f64,
) -> Result<PdfStream> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(PdfError::InvalidStructure(
            "Barcode widget dimensions must be positive".into(),
        ));
    }

    let mut content = String::new();
    content.push_str(&format!(
        "q\n1 1 1 rg\n0 0 {:.3} {:.3} re f\n0 0 0 rg\n",
        width, height
    ));

    match symbology {
        BarcodeSymbology::Code128 => {
            let modules = encode_code128b_modules(value)?;
            let mod_w = width / modules.len() as f64;
            let bar_y = height * 0.1;
            let bar_h = height * 0.8;
            let mut i = 0;
            while i < modules.len() {
                if modules[i] {
                    let start = i;
                    while i < modules.len() && modules[i] {
                        i += 1;
                    }
                    let x = start as f64 * mod_w;
                    let w = (i - start) as f64 * mod_w;
                    content.push_str(&format!(
                        "{:.3} {:.3} {:.3} {:.3} re f\n",
                        x, bar_y, w, bar_h
                    ));
                } else {
                    i += 1;
                }
            }
        }
        BarcodeSymbology::QrCode => {
            let matrix = encode_qr_matrix(value.as_bytes())?;
            let quiet = 4usize;
            let total_mods = matrix.len() + quiet * 2;
            let mod_size = width.min(height) / total_mods as f64;
            let offset_x = (width - mod_size * total_mods as f64) * 0.5;
            let offset_y = (height - mod_size * total_mods as f64) * 0.5;

            for (r, row) in matrix.iter().enumerate() {
                let mut c = 0;
                while c < row.len() {
                    if row[c] {
                        let start = c;
                        while c < row.len() && row[c] {
                            c += 1;
                        }
                        let x = offset_x + (start + quiet) as f64 * mod_size;
                        let w = (c - start) as f64 * mod_size;
                        let y = offset_y + (matrix.len() - 1 - r + quiet) as f64 * mod_size;
                        content.push_str(&format!(
                            "{:.3} {:.3} {:.3} {:.3} re f\n",
                            x, y, w, mod_size
                        ));
                    } else {
                        c += 1;
                    }
                }
            }
        }
        BarcodeSymbology::Pdf417 => {
            use barcodes::common::traits::BarcodeEncoder;
            use barcodes::common::types::BarcodeOutput;
            use barcodes::twod::pdf417::Pdf417;

            if value.is_empty() {
                return Err(PdfError::InvalidStructure(
                    "PDF417 input cannot be empty".into(),
                ));
            }
            let encoded = Pdf417::encode(value).map_err(|e| {
                PdfError::InvalidStructure(format!("PDF417 encoding failed: {:?}", e))
            })?;
            let BarcodeOutput::Matrix(mat) = encoded else {
                return Err(PdfError::InvalidStructure(
                    "Unexpected non-matrix output from PDF417 encoder".into(),
                ));
            };
            let rows = mat.height;
            let cols = mat.width;
            if rows == 0 || cols == 0 {
                return Err(PdfError::InvalidStructure(
                    "PDF417 encoder returned empty matrix".into(),
                ));
            }
            let quiet_x = 2usize;
            let quiet_y = 2usize;
            let mod_w = width / (cols + quiet_x * 2) as f64;
            let mod_h = height / (rows + quiet_y * 2) as f64;
            for (r, row) in mat.modules.iter().enumerate().take(rows) {
                let mut c = 0;
                while c < cols {
                    if row[c] {
                        let start = c;
                        while c < cols && row[c] {
                            c += 1;
                        }
                        let x = (start + quiet_x) as f64 * mod_w;
                        let w = (c - start) as f64 * mod_w;
                        let y = (rows - 1 - r + quiet_y) as f64 * mod_h;
                        content
                            .push_str(&format!("{:.3} {:.3} {:.3} {:.3} re f\n", x, y, w, mod_h));
                    } else {
                        c += 1;
                    }
                }
            }
        }
    }

    content.push_str("Q\n");

    let mut dict = PdfDictionary::new();
    dict.insert("Type", PdfName::new("XObject"));
    dict.insert("Subtype", PdfName::new("Form"));
    dict.insert(
        "BBox",
        Object::Array(vec![
            Object::Real(0.0),
            Object::Real(0.0),
            Object::Real(width),
            Object::Real(height),
        ]),
    );
    let mut stream = PdfStream::with_plain_data(dict, content.into_bytes());
    let _ = stream.compress_flate();
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_code128_pattern_table_sums_and_encoding() {
        for (i, pat) in CODE128_PATTERNS.iter().enumerate() {
            let sum: u8 = pat.iter().sum();
            let expected = if i == 106 { 13 } else { 11 };
            assert_eq!(sum, expected, "Code 128 pattern {} width sum mismatch", i);
        }

        let mods = encode_code128b_modules("ABC-123").expect("encode code128");
        // 10 quiet + (1 start + 7 data + 1 check)*11 + 13 stop + 10 quiet = 132
        assert_eq!(mods.len(), 132);
        assert!(mods[..10].iter().all(|&m| !m));
        assert!(mods[122..].iter().all(|&m| !m));
        assert!(encode_code128b_modules("").is_err());
        assert!(encode_code128b_modules("bad\nline").is_err());
    }

    #[test]
    fn test_qr_matrix_and_appearance_streams() {
        let matrix = encode_qr_matrix(b"https://ravpdf.org/track/12345").expect("qr v2");
        assert_eq!(matrix.len(), 25); // 30 bytes fits in Version 2 (max 32)
                                      // Top-left finder corners dark
        assert!(matrix[0][0] && matrix[0][6] && matrix[6][0] && matrix[3][3]);
        // Dark module at (4*2+9, 8) = (17, 8)
        assert!(matrix[17][8]);

        // Version 6 multi-block interleaved RS test (lowercase forces byte mode)
        let v6 = encode_qr_matrix(&[b'x'; 120]).expect("qr v6");
        assert_eq!(v6.len(), 41);

        // Version 7 BCH(18,6) version info exact check (ISO/IEC 18004 Annex D: V7 = 0x07C94)
        assert_eq!(qr_version_info_bits(7), 0x07C94);
        let v7 = encode_qr_matrix(&[b'a'; 145]).expect("qr v7");
        assert_eq!(v7.len(), 45);

        // Version 10 mixed RS block group lengths + 16-bit byte length indicator
        let v10 = encode_qr_matrix(&[b'z'; 260]).expect("qr v10");
        assert_eq!(v10.len(), 57);
        assert!(v10[49][8]); // Dark module at (4*10+9, 8)

        // ECC M / Q / H support (all Versions 1–40 via qrcode)
        let m1 = encode_qr_matrix_with_ecc(b"HELLO", QrEccLevel::M).expect("qr M");
        assert_eq!(m1.len(), 21);
        let q3 = encode_qr_matrix_with_ecc(&[b'q'; 30], QrEccLevel::Q).expect("qr Q v3");
        assert_eq!(q3.len(), 29);
        let h4 = encode_qr_matrix_with_ecc(&[b'h'; 30], QrEccLevel::H).expect("qr H v4");
        assert_eq!(h4.len(), 33);
        // Full ISO/IEC 18004 Versions 1–40 supported (40 bytes at ECC H succeeds in Version 5+)
        let h_large = encode_qr_matrix_with_ecc(&[b'h'; 40], QrEccLevel::H).expect("qr H v5");
        assert!(h_large.len() >= 37);
        let l_v12 = encode_qr_matrix_with_ecc(&[b'a'; 320], QrEccLevel::L).expect("qr L v12+");
        assert!(l_v12.len() >= 61);

        let qr_ap = generate_barcode_appearance(BarcodeSymbology::QrCode, "HELLO", 100.0, 100.0)
            .expect("qr ap");
        let qr_str = String::from_utf8(qr_ap.decode().unwrap()).unwrap();
        assert!(qr_str.contains("re f"));

        let c128_ap = generate_barcode_appearance(BarcodeSymbology::Code128, "DOC-42", 200.0, 50.0)
            .expect("c128 ap");
        let c128_str = String::from_utf8(c128_ap.decode().unwrap()).unwrap();
        assert!(c128_str.contains("re f"));

        let pdf417_ap =
            generate_barcode_appearance(BarcodeSymbology::Pdf417, "RAVPDF-417-TEST", 220.0, 60.0)
                .expect("pdf417 ap");
        let pdf417_str = String::from_utf8(pdf417_ap.decode().unwrap()).unwrap();
        assert!(pdf417_str.contains("re f"));
    }
}
