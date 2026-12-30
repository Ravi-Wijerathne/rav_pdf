//! Interactive Form Fields conforming to ISO 32000-1 Section 12.7 (AcroForms).
//!
//! Traceability:
//! - FR-11.1 (Form Field Types: Text, Checkbox, Radio, Choice, ListBox, PushButton, Barcode, Signature)
//! - FR-11.2 (Form Field Properties: Name, Tooltip, Required, Read-Only, No-Export, Appearance, Validation, Calculation, Format)
//! - FR-11.3 (Form Management: Duplication, Modification)

use ravpdf_core::document::PdfDocument;
use ravpdf_core::error::{PdfError, Result};
use ravpdf_core::object::{Object, ObjectId, PdfDictionary, PdfName, PdfString};
use serde::{Deserialize, Serialize};

/// Types of AcroForm interactive fields (FR-11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormFieldType {
    Text,
    Checkbox,
    Radio,
    Choice,
    ListBox,
    PushButton,
    Barcode,
    Signature,
}

impl FormFieldType {
    pub fn ft_name(&self) -> &'static str {
        match self {
            FormFieldType::Text | FormFieldType::Barcode => "Tx",
            FormFieldType::Checkbox | FormFieldType::Radio | FormFieldType::PushButton => "Btn",
            FormFieldType::Choice | FormFieldType::ListBox => "Ch",
            FormFieldType::Signature => "Sig",
        }
    }
}

/// Checkbox check styles (FR-11.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CheckboxStyle {
    #[default]
    Check,
    Circle,
    Cross,
    Diamond,
    Square,
    Star,
}

impl CheckboxStyle {
    pub fn zapf_char(&self) -> &'static str {
        match self {
            CheckboxStyle::Check => "4",
            CheckboxStyle::Circle => "l",
            CheckboxStyle::Cross => "8",
            CheckboxStyle::Diamond => "u",
            CheckboxStyle::Square => "n",
            CheckboxStyle::Star => "H",
        }
    }

    /// Parses a ZapfDingbats character from `/MK /CA` back into a `CheckboxStyle`.
    pub fn from_zapf_char(s: &str) -> Option<Self> {
        match s {
            "4" => Some(CheckboxStyle::Check),
            "l" => Some(CheckboxStyle::Circle),
            "8" => Some(CheckboxStyle::Cross),
            "u" => Some(CheckboxStyle::Diamond),
            "n" => Some(CheckboxStyle::Square),
            "H" => Some(CheckboxStyle::Star),
            _ => None,
        }
    }
}

/// 2D / 1D Barcode symbologies for interactive barcode fields (FR-11.1.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BarcodeSymbology {
    #[default]
    QrCode,
    Code128,
    Pdf417,
}

impl BarcodeSymbology {
    pub fn as_pdf_name(&self) -> &'static str {
        match self {
            Self::QrCode => "QrCode",
            Self::Code128 => "Code128",
            Self::Pdf417 => "Pdf417",
        }
    }

    pub fn from_pdf_name(name: &str) -> Option<Self> {
        match name {
            "QrCode" => Some(Self::QrCode),
            "Code128" => Some(Self::Code128),
            "Pdf417" => Some(Self::Pdf417),
            _ => None,
        }
    }
}

/// An interactive AcroForm field representation (FR-11.1, FR-11.2).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormField {
    pub id: Option<ObjectId>,
    pub field_type: FormFieldType,
    pub name: String,
    pub value: Option<String>,
    pub default_value: Option<String>,
    pub rect: [f64; 4],
    pub read_only: bool,
    pub required: bool,
    pub no_export: bool,
    pub options: Vec<String>,

    // Type-specific options
    pub multiline: bool,
    pub password: bool,
    pub rich_text: bool,
    pub check_style: CheckboxStyle,
    pub radio_group: Option<String>,
    pub radio_export_value: Option<String>,
    pub is_multiselect: bool,
    pub barcode_symbology: Option<BarcodeSymbology>,

    // Appearance & behavior properties (FR-11.2)
    pub tooltip: Option<String>,
    pub max_len: Option<usize>,
    pub font_name: Option<String>,
    pub font_size: Option<f32>,
    pub text_color: Option<[f32; 3]>,
    pub border_color: Option<[f32; 3]>,
    pub background_color: Option<[f32; 3]>,
    pub validation_script: Option<String>,
    pub calculation_script: Option<String>,
    pub format_script: Option<String>,
}

impl FormField {
    /// Creates a single-line text field (FR-11.1.1).
    pub fn new_text(name: impl Into<String>, rect: [f64; 4]) -> Self {
        Self {
            id: None,
            field_type: FormFieldType::Text,
            name: name.into(),
            value: None,
            default_value: None,
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options: Vec::new(),
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::default(),
            radio_group: None,
            radio_export_value: None,
            is_multiselect: false,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: Some("Helv".into()),
            font_size: Some(12.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a multi-line text field (FR-11.1.1).
    pub fn new_multiline_text(name: impl Into<String>, rect: [f64; 4]) -> Self {
        let mut field = Self::new_text(name, rect);
        field.multiline = true;
        field
    }

    /// Creates a password text field (FR-11.1.1).
    pub fn new_password(name: impl Into<String>, rect: [f64; 4]) -> Self {
        let mut field = Self::new_text(name, rect);
        field.password = true;
        field
    }

    /// Creates an interactive checkbox field (FR-11.1.2).
    pub fn new_checkbox(name: impl Into<String>, rect: [f64; 4], checked: bool) -> Self {
        Self {
            id: None,
            field_type: FormFieldType::Checkbox,
            name: name.into(),
            value: Some(if checked { "Yes".into() } else { "Off".into() }),
            default_value: Some("Off".into()),
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options: Vec::new(),
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::Check,
            radio_group: None,
            radio_export_value: None,
            is_multiselect: false,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: Some("ZapfDingbats".into()),
            font_size: Some(12.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a radio button belonging to a mutually exclusive group (FR-11.1.3).
    pub fn new_radio_button(
        group_name: impl Into<String>,
        export_value: impl Into<String>,
        rect: [f64; 4],
        selected: bool,
    ) -> Self {
        let grp = group_name.into();
        let exp = export_value.into();
        Self {
            id: None,
            field_type: FormFieldType::Radio,
            name: grp.clone(),
            value: if selected {
                Some(exp.clone())
            } else {
                Some("Off".into())
            },
            default_value: Some("Off".into()),
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options: Vec::new(),
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::Circle,
            radio_group: Some(grp),
            radio_export_value: Some(exp),
            is_multiselect: false,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: Some("ZapfDingbats".into()),
            font_size: Some(12.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a dropdown / choice combo box field (FR-11.1.4).
    pub fn new_choice(
        name: impl Into<String>,
        rect: [f64; 4],
        options: Vec<String>,
        selected: Option<String>,
    ) -> Self {
        let value = selected.or_else(|| options.first().cloned());
        Self {
            id: None,
            field_type: FormFieldType::Choice,
            name: name.into(),
            value: value.clone(),
            default_value: value,
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options,
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::default(),
            radio_group: None,
            radio_export_value: None,
            is_multiselect: false,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: Some("Helv".into()),
            font_size: Some(12.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a list box field (FR-11.1.5).
    pub fn new_listbox(
        name: impl Into<String>,
        rect: [f64; 4],
        options: Vec<String>,
        selected: Option<String>,
        multiselect: bool,
    ) -> Self {
        let value = selected.or_else(|| options.first().cloned());
        Self {
            id: None,
            field_type: FormFieldType::ListBox,
            name: name.into(),
            value: value.clone(),
            default_value: value,
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options,
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::default(),
            radio_group: None,
            radio_export_value: None,
            is_multiselect: multiselect,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: Some("Helv".into()),
            font_size: Some(12.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a push button field (FR-11.1.6).
    pub fn new_pushbutton(
        name: impl Into<String>,
        rect: [f64; 4],
        label: impl Into<String>,
    ) -> Self {
        let label_str = label.into();
        Self {
            id: None,
            field_type: FormFieldType::PushButton,
            name: name.into(),
            value: Some(label_str.clone()),
            default_value: Some(label_str),
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options: Vec::new(),
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::default(),
            radio_group: None,
            radio_export_value: None,
            is_multiselect: false,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: Some("Helv".into()),
            font_size: Some(12.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a barcode field (FR-11.1.8).
    pub fn new_barcode(
        name: impl Into<String>,
        rect: [f64; 4],
        symbology: BarcodeSymbology,
        initial_value: Option<String>,
    ) -> Self {
        Self {
            id: None,
            field_type: FormFieldType::Barcode,
            name: name.into(),
            value: initial_value.clone(),
            default_value: initial_value,
            rect,
            read_only: true,
            required: false,
            no_export: false,
            options: Vec::new(),
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::default(),
            radio_group: None,
            radio_export_value: None,
            is_multiselect: false,
            barcode_symbology: Some(symbology),
            tooltip: None,
            max_len: None,
            font_name: Some("Courier".into()),
            font_size: Some(8.0),
            text_color: Some([0.0, 0.0, 0.0]),
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Creates a digital signature field (FR-11.1.7).
    pub fn new_signature(name: impl Into<String>, rect: [f64; 4]) -> Self {
        Self {
            id: None,
            field_type: FormFieldType::Signature,
            name: name.into(),
            value: None,
            default_value: None,
            rect,
            read_only: false,
            required: false,
            no_export: false,
            options: Vec::new(),
            multiline: false,
            password: false,
            rich_text: false,
            check_style: CheckboxStyle::default(),
            radio_group: None,
            radio_export_value: None,
            is_multiselect: false,
            barcode_symbology: None,
            tooltip: None,
            max_len: None,
            font_name: None,
            font_size: None,
            text_color: None,
            border_color: None,
            background_color: None,
            validation_script: None,
            calculation_script: None,
            format_script: None,
        }
    }

    /// Serializes this form field into an ISO 32000-1 Widget annotation dictionary.
    pub fn to_widget_dictionary(&self, page_id: ObjectId) -> PdfDictionary {
        let mut dict = PdfDictionary::new();
        dict.insert("Type", PdfName::new("Annot"));
        dict.insert("Subtype", PdfName::new("Widget"));
        dict.insert("FT", PdfName::new(self.field_type.ft_name()));
        dict.insert("T", PdfString::from_str(&self.name));
        dict.insert("P", page_id);
        dict.insert(
            "Rect",
            vec![
                Object::Real(self.rect[0]),
                Object::Real(self.rect[1]),
                Object::Real(self.rect[2]),
                Object::Real(self.rect[3]),
            ],
        );

        if let Some(ref val) = self.value {
            match self.field_type {
                FormFieldType::Checkbox => {
                    dict.insert("V", PdfName::new(val.as_str()));
                    dict.insert("AS", PdfName::new(val.as_str()));
                }
                FormFieldType::Radio => {
                    dict.insert("V", PdfName::new(val.as_str()));
                    dict.insert("AS", PdfName::new(val.as_str()));
                }
                _ => {
                    dict.insert("V", PdfString::from_str(val));
                }
            }
        }

        if let Some(ref dval) = self.default_value {
            if self.field_type == FormFieldType::Checkbox || self.field_type == FormFieldType::Radio
            {
                dict.insert("DV", PdfName::new(dval.as_str()));
            } else {
                dict.insert("DV", PdfString::from_str(dval));
            }
        }

        // Appearance string (/DA)
        let font = self.font_name.as_deref().unwrap_or("Helv");
        let size = self.font_size.unwrap_or(12.0);
        let da_str = if let Some(tc) = self.text_color {
            if (tc[0] - tc[1]).abs() < 1e-4 && (tc[1] - tc[2]).abs() < 1e-4 {
                format!("/{} {:.1} Tf {:.2} g", font, size, tc[0])
            } else {
                format!(
                    "/{} {:.1} Tf {:.2} {:.2} {:.2} rg",
                    font, size, tc[0], tc[1], tc[2]
                )
            }
        } else {
            format!("/{} {:.1} Tf 0 g", font, size)
        };
        dict.insert("DA", PdfString::from_str(&da_str));

        // Field Flags (/Ff)
        let mut flags: i64 = 0;
        if self.read_only {
            flags |= 1 << 0; // Bit 1: ReadOnly
        }
        if self.required {
            flags |= 1 << 1; // Bit 2: Required
        }
        if self.no_export {
            flags |= 1 << 2; // Bit 3: NoExport
        }

        match self.field_type {
            FormFieldType::Text | FormFieldType::Barcode => {
                if self.multiline {
                    flags |= 1 << 12; // Bit 13: Multiline
                }
                if self.password {
                    flags |= 1 << 13; // Bit 14: Password
                }
                if self.rich_text {
                    flags |= 1 << 25; // Bit 26: RichText
                }
            }
            FormFieldType::PushButton => {
                flags |= 1 << 16; // Bit 17: Pushbutton
            }
            FormFieldType::Radio => {
                flags |= 1 << 15; // Bit 16: Radio
                flags |= 1 << 14; // Bit 15: NoToggleToOff
            }
            FormFieldType::Choice => {
                flags |= 1 << 17; // Bit 18: Combo
                if self.is_multiselect {
                    flags |= 1 << 21; // Bit 22: MultiSelect
                }
            }
            FormFieldType::ListBox if self.is_multiselect => {
                flags |= 1 << 21; // Bit 22: MultiSelect
            }
            _ => {}
        }
        dict.insert("Ff", flags);

        // Options for Choice / ListBox
        if !self.options.is_empty() {
            let opt_arr: Vec<Object> = self
                .options
                .iter()
                .map(|s| Object::String(PdfString::from_str(s)))
                .collect();
            dict.insert("Opt", Object::Array(opt_arr));
        }

        // Appearance Characteristics (/MK)
        let mut mk = PdfDictionary::new();
        let mut has_mk = false;
        if let Some(bc) = self.border_color {
            mk.insert(
                "BC",
                vec![
                    Object::Real(bc[0] as f64),
                    Object::Real(bc[1] as f64),
                    Object::Real(bc[2] as f64),
                ],
            );
            has_mk = true;
        }
        if let Some(bg) = self.background_color {
            mk.insert(
                "BG",
                vec![
                    Object::Real(bg[0] as f64),
                    Object::Real(bg[1] as f64),
                    Object::Real(bg[2] as f64),
                ],
            );
            has_mk = true;
        }
        if self.field_type == FormFieldType::PushButton {
            if let Some(ref label) = self.value {
                mk.insert("CA", PdfString::from_str(label));
                has_mk = true;
            }
        } else if self.field_type == FormFieldType::Checkbox
            || self.field_type == FormFieldType::Radio
        {
            mk.insert("CA", PdfString::from_str(self.check_style.zapf_char()));
            has_mk = true;
        }
        if has_mk {
            dict.insert("MK", Object::Dictionary(mk));
        }

        // Widget Annotation Flags (/F): Bit 3 (4) = Print
        dict.insert("F", 4i64);

        // Tooltip (/TU)
        if let Some(ref tu) = self.tooltip {
            dict.insert("TU", PdfString::from_str(tu));
        }

        // Max Length (/MaxLen)
        if let Some(max_len) = self.max_len {
            dict.insert("MaxLen", max_len as i64);
        }

        // Persist barcode symbology marker for appearance regeneration (FR-11.1.8)
        if self.field_type == FormFieldType::Barcode {
            if let Some(sym) = self.barcode_symbology {
                dict.insert("RavPdfBarcodeSymbology", PdfName::new(sym.as_pdf_name()));
            }
        }

        // Additional Actions (/AA: validation, calculation, format scripts)
        let mut aa = PdfDictionary::new();
        let mut has_aa = false;

        if let Some(ref val_js) = self.validation_script {
            let mut v_dict = PdfDictionary::new();
            v_dict.insert("S", PdfName::new("JavaScript"));
            v_dict.insert("JS", PdfString::from_str(val_js));
            aa.insert("V", Object::Dictionary(v_dict));
            has_aa = true;
        }

        if let Some(ref calc_js) = self.calculation_script {
            let mut c_dict = PdfDictionary::new();
            c_dict.insert("S", PdfName::new("JavaScript"));
            c_dict.insert("JS", PdfString::from_str(calc_js));
            aa.insert("C", Object::Dictionary(c_dict));
            has_aa = true;
        }

        if let Some(ref fmt_js) = self.format_script {
            let mut f_dict = PdfDictionary::new();
            f_dict.insert("S", PdfName::new("JavaScript"));
            f_dict.insert("JS", PdfString::from_str(fmt_js));
            aa.insert("F", Object::Dictionary(f_dict));
            has_aa = true;
        }

        if has_aa {
            dict.insert("AA", Object::Dictionary(aa));
        }

        dict
    }

    /// Deserializes an AcroForm widget dictionary conforming to ISO 32000-1.
    pub fn from_dictionary(id: ObjectId, dict: &PdfDictionary) -> Option<Self> {
        let ft = dict.get_name("FT")?;
        let flags = dict.get_i64("Ff").unwrap_or(0);
        let read_only = (flags & (1 << 0)) != 0;
        let required = (flags & (1 << 1)) != 0;
        let no_export = (flags & (1 << 2)) != 0;

        let multiline = (flags & (1 << 12)) != 0;
        let password = (flags & (1 << 13)) != 0;
        let rich_text = (flags & (1 << 25)) != 0;
        let is_multiselect = (flags & (1 << 21)) != 0;

        let field_type = match ft {
            "Tx" => FormFieldType::Text,
            "Btn" => {
                if (flags & (1 << 16)) != 0 {
                    FormFieldType::PushButton
                } else if (flags & (1 << 15)) != 0 {
                    FormFieldType::Radio
                } else {
                    FormFieldType::Checkbox
                }
            }
            "Ch" => {
                if (flags & (1 << 17)) != 0 {
                    FormFieldType::Choice
                } else {
                    FormFieldType::ListBox
                }
            }
            "Sig" => FormFieldType::Signature,
            _ => return None,
        };

        let name = dict.get_str("T").unwrap_or_default();
        let default_value = dict.get_str("DV");

        let value = if field_type == FormFieldType::PushButton && dict.get_str("V").is_none() {
            if let Some(Object::Dictionary(mk)) = dict.get("MK") {
                mk.get_str("CA")
            } else {
                dict.get_str("V")
            }
        } else {
            dict.get_str("V")
        };

        let tooltip = dict.get_str("TU");
        let max_len = dict.get_i64("MaxLen").map(|n| n as usize);

        let mut options = Vec::new();
        if let Some(opt_arr) = dict.get_array("Opt") {
            for item in opt_arr {
                if let Some(s) = item.as_str() {
                    options.push(s.to_string());
                } else if let Object::Array(sub_arr) = item {
                    if let Some(first) = sub_arr.first().and_then(Object::as_str) {
                        options.push(first.to_string());
                    }
                }
            }
        }

        let rect = if let Some(rect_arr) = dict.get_array("Rect") {
            if rect_arr.len() < 4 {
                return None;
            }
            [
                rect_arr[0].as_f64()?,
                rect_arr[1].as_f64()?,
                rect_arr[2].as_f64()?,
                rect_arr[3].as_f64()?,
            ]
        } else if dict.get_array("Kids").is_some() {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            return None;
        };

        // Parse /DA (font name, size, color)
        let (da_font, da_size, da_color) = dict
            .get_str("DA")
            .map(|da| parse_da_string(&da))
            .unwrap_or((None, None, None));

        // Parse /MK (border color, background color, checkbox/radio symbol)
        let mk_dict = dict.get_dict("MK");
        let border_color = mk_dict.and_then(|mk| parse_mk_color(mk, "BC"));
        let background_color = mk_dict.and_then(|mk| parse_mk_color(mk, "BG"));
        let default_check_style = if field_type == FormFieldType::Radio {
            CheckboxStyle::Circle
        } else {
            CheckboxStyle::Check
        };
        let check_style =
            if field_type == FormFieldType::Checkbox || field_type == FormFieldType::Radio {
                mk_dict
                    .and_then(|mk| mk.get_str("CA"))
                    .and_then(|s| CheckboxStyle::from_zapf_char(&s))
                    .unwrap_or(default_check_style)
            } else {
                default_check_style
            };

        // Parse scripts from /AA
        let mut validation_script = None;
        let mut calculation_script = None;
        let mut format_script = None;

        if let Some(Object::Dictionary(aa)) = dict.get("AA") {
            if let Some(Object::Dictionary(v)) = aa.get("V") {
                validation_script = v.get_str("JS");
            }
            if let Some(Object::Dictionary(c)) = aa.get("C") {
                calculation_script = c.get_str("JS");
            }
            if let Some(Object::Dictionary(f)) = aa.get("F") {
                format_script = f.get_str("JS");
            }
        }

        let barcode_symbology = dict
            .get_name("RavPdfBarcodeSymbology")
            .and_then(BarcodeSymbology::from_pdf_name);
        let field_type = if barcode_symbology.is_some() {
            FormFieldType::Barcode
        } else {
            field_type
        };

        Some(Self {
            id: Some(id),
            field_type,
            name,
            value,
            default_value,
            rect,
            read_only,
            required,
            no_export,
            options,
            multiline,
            password,
            rich_text,
            check_style,
            radio_group: None,
            radio_export_value: None,
            is_multiselect,
            barcode_symbology,
            tooltip,
            max_len,
            font_name: da_font.or_else(|| Some("Helv".into())),
            font_size: da_size.or(Some(12.0)),
            text_color: da_color.or(Some([0.0, 0.0, 0.0])),
            border_color,
            background_color,
            validation_script,
            calculation_script,
            format_script,
        })
    }
}

fn parse_da_string(da: &str) -> (Option<String>, Option<f32>, Option<[f32; 3]>) {
    let tokens: Vec<&str> = da.split_whitespace().collect();
    let mut font_name = None;
    let mut font_size = None;
    let mut color = None;

    for (i, &tok) in tokens.iter().enumerate() {
        match tok {
            "Tf" if i >= 2 => {
                if let Some(name) = tokens[i - 2].strip_prefix('/') {
                    font_name = Some(name.to_string());
                }
                if let Ok(sz) = tokens[i - 1].parse::<f32>() {
                    font_size = Some(sz);
                }
            }
            "g" if i >= 1 => {
                if let Ok(gray) = tokens[i - 1].parse::<f32>() {
                    color = Some([gray, gray, gray]);
                }
            }
            "rg" if i >= 3 => {
                if let (Ok(r), Ok(g), Ok(b)) = (
                    tokens[i - 3].parse::<f32>(),
                    tokens[i - 2].parse::<f32>(),
                    tokens[i - 1].parse::<f32>(),
                ) {
                    color = Some([r, g, b]);
                }
            }
            "k" if i >= 4 => {
                if let (Ok(c), Ok(m), Ok(y), Ok(k)) = (
                    tokens[i - 4].parse::<f32>(),
                    tokens[i - 3].parse::<f32>(),
                    tokens[i - 2].parse::<f32>(),
                    tokens[i - 1].parse::<f32>(),
                ) {
                    color = Some([
                        (1.0 - c) * (1.0 - k),
                        (1.0 - m) * (1.0 - k),
                        (1.0 - y) * (1.0 - k),
                    ]);
                }
            }
            _ => {}
        }
    }

    (font_name, font_size, color)
}

fn parse_mk_color(mk: &PdfDictionary, key: &str) -> Option<[f32; 3]> {
    let arr = mk.get_array(key)?;
    match arr.len() {
        1 => {
            let g = arr[0].as_f64()? as f32;
            Some([g, g, g])
        }
        3 => Some([
            arr[0].as_f64()? as f32,
            arr[1].as_f64()? as f32,
            arr[2].as_f64()? as f32,
        ]),
        4 => {
            let c = arr[0].as_f64()? as f32;
            let m = arr[1].as_f64()? as f32;
            let y = arr[2].as_f64()? as f32;
            let k = arr[3].as_f64()? as f32;
            Some([
                (1.0 - c) * (1.0 - k),
                (1.0 - m) * (1.0 - k),
                (1.0 - y) * (1.0 - k),
            ])
        }
        _ => None,
    }
}

fn format_da_string(font: &str, size: f32, color: [f32; 3]) -> String {
    if (color[0] - color[1]).abs() < 1e-4 && (color[1] - color[2]).abs() < 1e-4 {
        format!("/{} {:.1} Tf {:.2} g", font, size, color[0])
    } else {
        format!(
            "/{} {:.1} Tf {:.2} {:.2} {:.2} rg",
            font, size, color[0], color[1], color[2]
        )
    }
}

fn find_radio_group_parent(doc: &PdfDocument, group_name: &str) -> Option<ObjectId> {
    let fields = doc.catalog()?.get_dict("AcroForm")?.get_array("Fields")?;
    for item in fields {
        if let Some(id) = item.as_reference() {
            if let Some(dict) = doc.objects.get(&id).and_then(Object::as_dict) {
                let is_radio = dict.get_name("FT") == Some("Btn")
                    && (dict.get_i64("Ff").unwrap_or(0) & (1 << 15)) != 0;
                if is_radio && dict.get_str("T").as_deref() == Some(group_name) {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn build_radio_child_widget(
    field: &FormField,
    parent_id: ObjectId,
    page_id: ObjectId,
    selected_value: &str,
) -> PdfDictionary {
    let mut widget = PdfDictionary::new();
    widget.insert("Type", PdfName::new("Annot"));
    widget.insert("Subtype", PdfName::new("Widget"));
    widget.insert("Parent", parent_id);
    widget.insert("P", page_id);
    widget.insert(
        "Rect",
        vec![
            Object::Real(field.rect[0]),
            Object::Real(field.rect[1]),
            Object::Real(field.rect[2]),
            Object::Real(field.rect[3]),
        ],
    );
    widget.insert("AS", PdfName::new(selected_value));
    widget.insert("F", 4i64);

    let mut mk = PdfDictionary::new();
    mk.insert("CA", PdfString::from_str(field.check_style.zapf_char()));
    if let Some(bc) = field.border_color {
        mk.insert(
            "BC",
            vec![
                Object::Real(bc[0] as f64),
                Object::Real(bc[1] as f64),
                Object::Real(bc[2] as f64),
            ],
        );
    }
    if let Some(bg) = field.background_color {
        mk.insert(
            "BG",
            vec![
                Object::Real(bg[0] as f64),
                Object::Real(bg[1] as f64),
                Object::Real(bg[2] as f64),
            ],
        );
    }
    widget.insert("MK", Object::Dictionary(mk));
    widget
}

/// Returns whether the widget annotation `/F` Hidden flag (bit 2, value 2) is set (FR-11.2.6).
pub fn is_form_field_hidden(doc: &PdfDocument, field_id: ObjectId) -> bool {
    let Some(dict) = doc.objects.get(&field_id).and_then(Object::as_dict) else {
        return false;
    };
    if let Some(flags) = dict.get_i64("F") {
        return (flags & 2) != 0;
    }
    if let Some(kids) = dict.get_array("Kids") {
        let kid_ids: Vec<ObjectId> = kids.iter().filter_map(Object::as_reference).collect();
        if !kid_ids.is_empty() {
            return kid_ids.iter().all(|kid_id| {
                doc.objects
                    .get(kid_id)
                    .and_then(Object::as_dict)
                    .and_then(|d| d.get_i64("F"))
                    .is_some_and(|f| (f & 2) != 0)
            });
        }
    }
    false
}

/// Sets or clears the widget annotation `/F` Hidden flag (bit 2, value 2), preserving other flags (FR-11.2.6).
pub fn set_form_field_hidden(
    doc: &mut PdfDocument,
    field_id: ObjectId,
    hidden: bool,
) -> Result<()> {
    let kid_ids = {
        let dict = doc
            .objects
            .get_mut(&field_id)
            .and_then(Object::as_dict_mut)
            .ok_or(PdfError::ObjectNotFound(
                field_id.number,
                field_id.generation,
            ))?;
        let mut flags = dict.get_i64("F").unwrap_or(4);
        if hidden {
            flags |= 2;
        } else {
            flags &= !2;
        }
        dict.insert("F", flags);
        dict.get_array("Kids")
            .map(|arr| {
                arr.iter()
                    .filter_map(Object::as_reference)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };

    for kid_id in kid_ids {
        if let Some(kid_dict) = doc.objects.get_mut(&kid_id).and_then(Object::as_dict_mut) {
            let mut flags = kid_dict.get_i64("F").unwrap_or(4);
            if hidden {
                flags |= 2;
            } else {
                flags &= !2;
            }
            kid_dict.insert("F", flags);
        }
    }

    Ok(())
}

/// Adds a form field to a specific page and registers it in the document AcroForm dictionary.
pub fn add_form_field(
    doc: &mut PdfDocument,
    page_index: usize,
    field: &FormField,
) -> Result<ObjectId> {
    let page_ids = doc.page_ids();
    let page_id = *page_ids
        .get(page_index)
        .ok_or_else(|| PdfError::InvalidStructure(format!("Page {} out of range", page_index)))?;

    // ISO 32000-1 Section 12.7.4.2.4: Attach radio widgets in the same group under one parent's /Kids
    if field.field_type == FormFieldType::Radio {
        if let Some(ref group_name) = field.radio_group {
            if let Some(parent_id) = find_radio_group_parent(doc, group_name) {
                let selected_value = field.value.as_deref().unwrap_or("Off");
                let is_selected = selected_value != "Off";
                let has_kids = doc
                    .objects
                    .get(&parent_id)
                    .and_then(Object::as_dict)
                    .is_some_and(|d| d.get_array("Kids").is_some());

                let mut existing_kids: Vec<ObjectId> = if has_kids {
                    doc.objects
                        .get(&parent_id)
                        .and_then(Object::as_dict)
                        .and_then(|d| d.get_array("Kids"))
                        .map(|arr| arr.iter().filter_map(Object::as_reference).collect())
                        .unwrap_or_default()
                } else {
                    // Promote the initial merged radio widget into a parent + first child widget
                    let first_child_id = doc.next_object_id();
                    let (mut first_child, first_page_ref) = {
                        let parent_dict = doc
                            .objects
                            .get_mut(&parent_id)
                            .and_then(Object::as_dict_mut)
                            .ok_or(PdfError::ObjectNotFound(
                                parent_id.number,
                                parent_id.generation,
                            ))?;
                        let mut child = PdfDictionary::new();
                        child.insert("Type", PdfName::new("Annot"));
                        child.insert("Subtype", PdfName::new("Widget"));
                        child.insert("Parent", parent_id);
                        let p_ref = parent_dict.get_ref("P");
                        for key in ["Rect", "P", "AS", "MK", "AP", "BS", "F"] {
                            if let Some(val) = parent_dict.map.remove(&PdfName::new(key)) {
                                child.insert(key, val);
                            }
                        }
                        if !child.contains_key("F") {
                            child.insert("F", 4i64);
                        }
                        parent_dict.remove("Subtype");
                        (child, p_ref)
                    };
                    if !first_child.contains_key("AS") {
                        first_child.insert("AS", PdfName::new("Off"));
                    }
                    doc.objects
                        .insert(first_child_id, Object::Dictionary(first_child));

                    // Replace parent_id with first_child_id in the original page's /Annots
                    let pages_to_scan = if let Some(pid) = first_page_ref {
                        vec![pid]
                    } else {
                        page_ids.clone()
                    };
                    for pid in pages_to_scan {
                        if let Some(pd) = doc.objects.get_mut(&pid).and_then(Object::as_dict_mut) {
                            if let Some(annots) = pd.get_array_mut("Annots") {
                                for item in annots.iter_mut() {
                                    if item.as_reference() == Some(parent_id) {
                                        *item = Object::Reference(first_child_id);
                                    }
                                }
                            }
                        }
                    }

                    vec![first_child_id]
                };

                let new_child_id = doc.next_object_id();
                let new_child_dict =
                    build_radio_child_widget(field, parent_id, page_id, selected_value);
                doc.objects
                    .insert(new_child_id, Object::Dictionary(new_child_dict));

                if is_selected {
                    for &sibling_id in &existing_kids {
                        if let Some(sib) = doc
                            .objects
                            .get_mut(&sibling_id)
                            .and_then(Object::as_dict_mut)
                        {
                            sib.insert("AS", PdfName::new("Off"));
                        }
                    }
                }

                existing_kids.push(new_child_id);
                if let Some(parent_dict) = doc
                    .objects
                    .get_mut(&parent_id)
                    .and_then(Object::as_dict_mut)
                {
                    parent_dict.insert(
                        "Kids",
                        Object::Array(existing_kids.into_iter().map(Object::Reference).collect()),
                    );
                    if is_selected {
                        parent_dict.insert("V", PdfName::new(selected_value));
                    }
                }

                // Attach new child widget to the target page's /Annots
                let page_dict = doc
                    .objects
                    .get_mut(&page_id)
                    .and_then(Object::as_dict_mut)
                    .ok_or_else(|| PdfError::InvalidStructure("Expected page dictionary".into()))?;
                let annots = page_dict
                    .map
                    .entry(PdfName::new("Annots"))
                    .or_insert_with(|| Object::Array(Vec::new()));
                if let Object::Array(arr) = annots {
                    arr.push(Object::Reference(new_child_id));
                }

                return Ok(new_child_id);
            }
        }
    }

    let field_id = doc.next_object_id();
    let mut widget_dict = field.to_widget_dictionary(page_id);
    // Generate vector barcode /AP /N appearance stream for QrCode and Code128 (FR-11.1.8)
    let barcode_ap_stream = if field.field_type == FormFieldType::Barcode {
        if let (Some(sym), Some(val)) = (
            field.barcode_symbology,
            field.value.as_deref().filter(|s| !s.is_empty()),
        ) {
            let w = (field.rect[2] - field.rect[0]).abs();
            let h = (field.rect[3] - field.rect[1]).abs();
            crate::barcode::generate_barcode_appearance(sym, val, w, h).ok()
        } else {
            None
        }
    } else {
        None
    };
    doc.objects
        .insert(field_id, Object::Dictionary(widget_dict.clone()));
    if let Some(ap_stream) = barcode_ap_stream {
        let ap_id = doc.next_object_id();
        doc.objects.insert(ap_id, Object::Stream(ap_stream));
        let mut ap_dict = PdfDictionary::new();
        ap_dict.insert("N", Object::Reference(ap_id));
        widget_dict.insert("AP", Object::Dictionary(ap_dict));
        doc.objects
            .insert(field_id, Object::Dictionary(widget_dict));
    }

    // 1. Add to page /Annots
    let page_obj = doc
        .objects
        .get_mut(&page_id)
        .ok_or(PdfError::ObjectNotFound(page_id.number, page_id.generation))?;
    let page_dict = page_obj
        .as_dict_mut()
        .ok_or_else(|| PdfError::InvalidStructure("Expected page dictionary".into()))?;

    let annots = page_dict
        .map
        .entry(PdfName::new("Annots"))
        .or_insert_with(|| Object::Array(Vec::new()));
    if let Object::Array(arr) = annots {
        arr.push(Object::Reference(field_id));
    }

    // 2. Add to Catalog /AcroForm /Fields
    let root_id = doc.root_id;
    let root_obj = doc
        .objects
        .get_mut(&root_id)
        .ok_or(PdfError::ObjectNotFound(root_id.number, root_id.generation))?;
    let root_dict = root_obj
        .as_dict_mut()
        .ok_or_else(|| PdfError::InvalidStructure("Expected root catalog".into()))?;

    let acroform = root_dict
        .map
        .entry(PdfName::new("AcroForm"))
        .or_insert_with(|| Object::Dictionary(PdfDictionary::new()));

    if let Object::Dictionary(af_dict) = acroform {
        let fields = af_dict
            .map
            .entry(PdfName::new("Fields"))
            .or_insert_with(|| Object::Array(Vec::new()));
        if let Object::Array(arr) = fields {
            arr.push(Object::Reference(field_id));
        }
    }

    Ok(field_id)
}

/// Duplicates an interactive form field across multiple specified pages (FR-11.3.5).
pub fn duplicate_form_field(
    doc: &mut PdfDocument,
    field: &FormField,
    target_pages: &[usize],
) -> Result<Vec<ObjectId>> {
    let mut created_ids = Vec::new();
    for &page_idx in target_pages {
        let id = add_form_field(doc, page_idx, field)?;
        created_ids.push(id);
    }
    Ok(created_ids)
}

/// Retrieves all form fields registered in the document.
pub fn get_form_fields(doc: &PdfDocument) -> Result<Vec<FormField>> {
    let root_dict = doc
        .catalog()
        .ok_or_else(|| PdfError::InvalidStructure("Missing catalog".into()))?;

    let mut fields = Vec::new();

    if let Some(af_dict) = root_dict.get_dict("AcroForm") {
        if let Some(arr) = af_dict.get_array("Fields") {
            for item in arr {
                if let Some(field_id) = item.as_reference() {
                    if let Some(f_dict) = doc.objects.get(&field_id).and_then(Object::as_dict) {
                        if let Some(mut field) = FormField::from_dictionary(field_id, f_dict) {
                            // Fill Rect and check_style from first kid widget when parent omits them
                            if let Some(first_kid_id) = f_dict
                                .get_array("Kids")
                                .and_then(|kids| kids.first())
                                .and_then(Object::as_reference)
                            {
                                if let Some(kid_dict) =
                                    doc.objects.get(&first_kid_id).and_then(Object::as_dict)
                                {
                                    if !f_dict.contains_key("Rect") {
                                        if let Some(ra) = kid_dict.get_array("Rect") {
                                            if ra.len() >= 4 {
                                                if let (Some(x0), Some(y0), Some(x1), Some(y1)) = (
                                                    ra[0].as_f64(),
                                                    ra[1].as_f64(),
                                                    ra[2].as_f64(),
                                                    ra[3].as_f64(),
                                                ) {
                                                    field.rect = [x0, y0, x1, y1];
                                                }
                                            }
                                        }
                                    }
                                    if !f_dict.contains_key("MK")
                                        && (field.field_type == FormFieldType::Checkbox
                                            || field.field_type == FormFieldType::Radio)
                                    {
                                        if let Some(cs) = kid_dict
                                            .get_dict("MK")
                                            .and_then(|mk| mk.get_str("CA"))
                                            .and_then(|s| CheckboxStyle::from_zapf_char(&s))
                                        {
                                            field.check_style = cs;
                                        }
                                    }
                                }
                            }
                            fields.push(field);
                        }
                    }
                }
            }
        }
    }

    Ok(fields)
}

/// Retrieves form fields associated with a specific page.
pub fn get_page_form_fields(doc: &PdfDocument, page_index: usize) -> Result<Vec<FormField>> {
    let page_ids = doc.page_ids();
    let page_id = match page_ids.get(page_index) {
        Some(id) => *id,
        None => return Ok(Vec::new()),
    };

    let page_obj = match doc.objects.get(&page_id).and_then(Object::as_dict) {
        Some(d) => d,
        None => return Ok(Vec::new()),
    };

    let mut fields = Vec::new();
    if let Some(annots) = page_obj.get_array("Annots") {
        for item in annots {
            if let Some(ref_id) = item.as_reference() {
                if let Some(dict) = doc.objects.get(&ref_id).and_then(Object::as_dict) {
                    if dict.get_name("Subtype") == Some("Widget") {
                        let resolved = if !dict.contains_key("FT") {
                            if let Some(parent_dict) = dict
                                .get_ref("Parent")
                                .and_then(|pid| doc.objects.get(&pid))
                                .and_then(Object::as_dict)
                            {
                                let mut merged = dict.clone();
                                for key in
                                    ["FT", "T", "Ff", "DV", "DA", "TU", "AA", "Opt", "MaxLen"]
                                {
                                    if !merged.contains_key(key) {
                                        if let Some(val) = parent_dict.get(key) {
                                            merged.insert(key, val.clone());
                                        }
                                    }
                                }
                                if !merged.contains_key("V") {
                                    if let Some(as_val) = dict.get("AS") {
                                        merged.insert("V", as_val.clone());
                                    } else if let Some(v_val) = parent_dict.get("V") {
                                        merged.insert("V", v_val.clone());
                                    }
                                }
                                Some(merged)
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        let effective = resolved.as_ref().unwrap_or(dict);
                        if let Some(field) = FormField::from_dictionary(ref_id, effective) {
                            fields.push(field);
                        }
                    }
                }
            }
        }
    }

    Ok(fields)
}

/// Updates the value of an existing interactive form field conforming to ISO 32000-1 Section 12.7.4.3.
pub fn set_form_field_value(doc: &mut PdfDocument, field_id: ObjectId, value: &str) -> Result<()> {
    let barcode_info = {
        let field_obj = doc
            .objects
            .get_mut(&field_id)
            .ok_or(PdfError::ObjectNotFound(
                field_id.number,
                field_id.generation,
            ))?;
        let field_dict = field_obj
            .as_dict_mut()
            .ok_or_else(|| PdfError::InvalidStructure("Expected field dictionary".into()))?;

        let ft = field_dict.get_name("FT").unwrap_or("Tx");
        if ft == "Btn" {
            field_dict.insert("V", PdfName::new(value));
            field_dict.insert("AS", PdfName::new(value));
        } else {
            field_dict.insert("V", PdfString::from_str(value));
        }

        let sym = field_dict
            .get_name("RavPdfBarcodeSymbology")
            .and_then(BarcodeSymbology::from_pdf_name);
        let dims = field_dict.get_array("Rect").and_then(|arr| {
            if arr.len() >= 4 {
                Some((
                    (arr[2].as_f64()? - arr[0].as_f64()?).abs(),
                    (arr[3].as_f64()? - arr[1].as_f64()?).abs(),
                ))
            } else {
                None
            }
        });
        sym.zip(dims)
    };

    if let Some((sym, (w, h))) = barcode_info {
        if !value.is_empty() {
            if let Ok(ap_stream) = crate::barcode::generate_barcode_appearance(sym, value, w, h) {
                let ap_id = doc.next_object_id();
                doc.objects.insert(ap_id, Object::Stream(ap_stream));
                if let Some(fd) = doc.objects.get_mut(&field_id).and_then(Object::as_dict_mut) {
                    let mut ap_dict = PdfDictionary::new();
                    ap_dict.insert("N", Object::Reference(ap_id));
                    fd.insert("AP", Object::Dictionary(ap_dict));
                }
            }
        }
    }

    Ok(())
}

/// Deletes an interactive form field from the document, unlinking it from page annotations
/// and from the AcroForm Fields array conforming to ISO 32000-1 (FR-11.1, FR-11.3).
pub fn delete_form_field(doc: &mut PdfDocument, field_id: ObjectId) -> Result<()> {
    // 1. Remove from Catalog /AcroForm /Fields
    if let Some(catalog) = doc.catalog_mut() {
        if let Some(af_dict) = catalog.get_dict_mut("AcroForm") {
            if let Some(fields_arr) = af_dict.get_array_mut("Fields") {
                fields_arr.retain(|item| item.as_reference() != Some(field_id));
            }
        }
    }

    // 2. Unlink from page /Annots
    let p_ref = doc
        .objects
        .get(&field_id)
        .and_then(Object::as_dict)
        .and_then(|d| d.get("P"))
        .and_then(Object::as_reference);

    if let Some(page_id) = p_ref {
        if let Some(page_dict) = doc.objects.get_mut(&page_id).and_then(Object::as_dict_mut) {
            if let Some(annots_arr) = page_dict.get_array_mut("Annots") {
                annots_arr.retain(|item| item.as_reference() != Some(field_id));
            }
        }
    } else {
        // Fallback: search across all pages
        let page_ids = doc.page_ids();
        for pid in page_ids {
            if let Some(page_dict) = doc.objects.get_mut(&pid).and_then(Object::as_dict_mut) {
                if let Some(annots_arr) = page_dict.get_array_mut("Annots") {
                    annots_arr.retain(|item| item.as_reference() != Some(field_id));
                }
            }
        }
    }

    // 3. Remove field object itself
    doc.objects.remove(&field_id);

    Ok(())
}

/// Updates the spatial rectangle of an existing form field (FR-11.2).
pub fn update_form_field_rect(
    doc: &mut PdfDocument,
    field_id: ObjectId,
    new_rect: [f64; 4],
) -> Result<()> {
    let field_obj = doc
        .objects
        .get_mut(&field_id)
        .ok_or(PdfError::ObjectNotFound(
            field_id.number,
            field_id.generation,
        ))?;
    let field_dict = field_obj
        .as_dict_mut()
        .ok_or_else(|| PdfError::InvalidStructure("Expected field dictionary".into()))?;

    field_dict.insert(
        "Rect",
        vec![
            Object::Real(new_rect[0]),
            Object::Real(new_rect[1]),
            Object::Real(new_rect[2]),
            Object::Real(new_rect[3]),
        ],
    );

    Ok(())
}

/// Updates the metadata and appearance properties of an existing form field (FR-11.2.1 - FR-11.2.6).
#[allow(clippy::too_many_arguments)]
pub fn update_form_field_properties(
    doc: &mut PdfDocument,
    field_id: ObjectId,
    name: Option<&str>,
    tooltip: Option<&str>,
    default_value: Option<&str>,
    read_only: Option<bool>,
    required: Option<bool>,
    text_color: Option<[f32; 3]>,
    font_size: Option<f32>,
) -> Result<()> {
    let field_obj = doc
        .objects
        .get_mut(&field_id)
        .ok_or(PdfError::ObjectNotFound(
            field_id.number,
            field_id.generation,
        ))?;
    let field_dict = field_obj
        .as_dict_mut()
        .ok_or_else(|| PdfError::InvalidStructure("Expected field dictionary".into()))?;

    if let Some(n) = name {
        field_dict.insert("T", PdfString::from_str(n));
    }
    if let Some(tu) = tooltip {
        if tu.is_empty() {
            field_dict.remove("TU");
        } else {
            field_dict.insert("TU", PdfString::from_str(tu));
        }
    }
    if let Some(dv) = default_value {
        field_dict.insert("DV", PdfString::from_str(dv));
    }

    // Flags:
    let mut flags = field_dict.get_i64("Ff").unwrap_or(0);
    if let Some(ro) = read_only {
        if ro {
            flags |= 1 << 0;
        } else {
            flags &= !(1 << 0);
        }
    }
    if let Some(req) = required {
        if req {
            flags |= 1 << 1;
        } else {
            flags &= !(1 << 1);
        }
    }
    field_dict.insert("Ff", flags);

    // Appearance DA string: preserve existing font, size, and color unless overridden
    if font_size.is_some() || text_color.is_some() {
        let (existing_font, existing_size, existing_color) = field_dict
            .get_str("DA")
            .map(|da| parse_da_string(&da))
            .unwrap_or((None, None, None));
        let font = existing_font.unwrap_or_else(|| "Helv".to_string());
        let size = font_size.or(existing_size).unwrap_or(12.0);
        let color = text_color.or(existing_color).unwrap_or([0.0, 0.0, 0.0]);
        let da_str = format_da_string(&font, size, color);
        field_dict.insert("DA", PdfString::from_str(&da_str));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_checkbox_style_da_and_mk_roundtrip() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let mut cb = FormField::new_checkbox("Approve", [50.0, 50.0, 70.0, 70.0], true);
        cb.check_style = CheckboxStyle::Diamond;
        cb.font_name = Some("Cour".into());
        cb.font_size = Some(15.0);
        cb.text_color = Some([0.2, 0.4, 0.6]);
        cb.border_color = Some([0.1, 0.2, 0.3]);
        cb.background_color = Some([0.9, 0.9, 0.8]);

        let cb_id = add_form_field(&mut doc, 0, &cb).expect("add checkbox");
        let loaded = get_form_fields(&doc).expect("get fields");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].check_style, CheckboxStyle::Diamond);
        assert_eq!(loaded[0].font_name.as_deref(), Some("Cour"));
        assert_eq!(loaded[0].font_size, Some(15.0));
        let tc = loaded[0].text_color.unwrap();
        assert!(
            (tc[0] - 0.2).abs() < 0.02 && (tc[1] - 0.4).abs() < 0.02 && (tc[2] - 0.6).abs() < 0.02
        );
        let bc = loaded[0].border_color.unwrap();
        assert!(
            (bc[0] - 0.1).abs() < 0.02 && (bc[1] - 0.2).abs() < 0.02 && (bc[2] - 0.3).abs() < 0.02
        );
        let bg = loaded[0].background_color.unwrap();
        assert!(
            (bg[0] - 0.9).abs() < 0.02 && (bg[1] - 0.9).abs() < 0.02 && (bg[2] - 0.8).abs() < 0.02
        );

        // Update only font_size and verify font & color are preserved
        update_form_field_properties(
            &mut doc,
            cb_id,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(18.0),
        )
        .expect("update font_size only");
        let updated = get_form_fields(&doc).expect("get updated");
        assert_eq!(updated[0].font_name.as_deref(), Some("Cour"));
        assert_eq!(updated[0].font_size, Some(18.0));
        let utc = updated[0].text_color.unwrap();
        assert!(
            (utc[0] - 0.2).abs() < 0.02
                && (utc[1] - 0.4).abs() < 0.02
                && (utc[2] - 0.6).abs() < 0.02
        );
    }

    #[test]
    fn test_radio_group_kids_and_hidden_flag() {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);

        let r1 = FormField::new_radio_button("Plan", "Basic", [50.0, 100.0, 70.0, 120.0], true);
        let r2 = FormField::new_radio_button("Plan", "Pro", [50.0, 70.0, 70.0, 90.0], true);
        let r3 = FormField::new_radio_button("Plan", "Enterprise", [50.0, 40.0, 70.0, 60.0], false);

        let _id1 = add_form_field(&mut doc, 0, &r1).expect("add r1");
        let _id2 = add_form_field(&mut doc, 0, &r2).expect("add r2");
        let _id3 = add_form_field(&mut doc, 0, &r3).expect("add r3");

        // AcroForm /Fields should have exactly 1 parent radio group with 3 /Kids
        let fields = get_form_fields(&doc).expect("get fields");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "Plan");
        assert_eq!(fields[0].field_type, FormFieldType::Radio);
        assert_eq!(fields[0].value.as_deref(), Some("Pro"));

        let parent_id = fields[0].id.unwrap();
        let kid_ids: Vec<ObjectId> = doc
            .objects
            .get(&parent_id)
            .unwrap()
            .as_dict()
            .unwrap()
            .get_array("Kids")
            .expect("kids array")
            .iter()
            .map(|k| k.as_reference().unwrap())
            .collect();
        assert_eq!(kid_ids.len(), 3);

        // Mutual exclusivity: only r2 should have /AS /Pro
        let kid0 = doc.objects.get(&kid_ids[0]).unwrap().as_dict().unwrap();
        let kid1 = doc.objects.get(&kid_ids[1]).unwrap().as_dict().unwrap();
        let kid2 = doc.objects.get(&kid_ids[2]).unwrap().as_dict().unwrap();
        assert_eq!(kid0.get_name("AS"), Some("Off"));
        assert_eq!(kid1.get_name("AS"), Some("Pro"));
        assert_eq!(kid2.get_name("AS"), Some("Off"));

        // Page fields should still list all 3 radio widgets inheriting group name and type
        let page_fields = get_page_form_fields(&doc, 0).expect("page fields");
        assert_eq!(page_fields.len(), 3);
        assert!(page_fields
            .iter()
            .all(|f| f.name == "Plan" && f.field_type == FormFieldType::Radio));

        // Hidden flag toggle preserves Print flag (bit 3 = 4)
        assert!(!is_form_field_hidden(&doc, parent_id));
        set_form_field_hidden(&mut doc, parent_id, true).expect("hide");
        assert!(is_form_field_hidden(&doc, parent_id));
        assert_eq!(
            doc.objects
                .get(&kid_ids[0])
                .unwrap()
                .as_dict()
                .unwrap()
                .get_i64("F"),
            Some(6)
        );
        set_form_field_hidden(&mut doc, parent_id, false).expect("show");
        assert!(!is_form_field_hidden(&doc, parent_id));
        assert_eq!(
            doc.objects
                .get(&kid_ids[0])
                .unwrap()
                .as_dict()
                .unwrap()
                .get_i64("F"),
            Some(4)
        );
    }
}
