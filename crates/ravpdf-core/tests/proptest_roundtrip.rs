//! Property-based round-trip and fuzz-resilience tests (NFR-07.5, NFR-03.3, NFR-04.2).

use proptest::prelude::*;
use ravpdf_core::document::PdfDocument;
use ravpdf_core::filter::{
    decode_ascii85, decode_ascii_hex, decode_flate, decode_lzw, decode_run_length, encode_ascii85,
    encode_ascii_hex, encode_flate, encode_lzw, encode_run_length,
};
use ravpdf_core::lexer::{Lexer, Token};
use ravpdf_core::object::{Object, PdfDictionary, PdfName, PdfString};
use ravpdf_core::parser::Parser;
use ravpdf_core::writer::PdfWriter;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn prop_flate_roundtrip(data in prop::collection::vec(any::<u8>(), 0..4096)) {
        let encoded = encode_flate(&data).expect("encode flate");
        let decoded = decode_flate(&encoded).expect("decode flate");
        prop_assert_eq!(decoded, data);
    }

    #[test]
    fn prop_lzw_roundtrip(
        data in prop::collection::vec(any::<u8>(), 0..2048),
        early_change in any::<bool>()
    ) {
        let encoded = encode_lzw(&data, early_change).expect("encode lzw");
        let decoded = decode_lzw(&encoded, early_change).expect("decode lzw");
        prop_assert_eq!(decoded, data);
    }

    #[test]
    fn prop_ascii_hex_roundtrip(data in prop::collection::vec(any::<u8>(), 0..1024)) {
        let encoded = encode_ascii_hex(&data).expect("encode ascii hex");
        let decoded = decode_ascii_hex(&encoded).expect("decode ascii hex");
        prop_assert_eq!(decoded, data);
    }

    #[test]
    fn prop_ascii85_roundtrip(data in prop::collection::vec(any::<u8>(), 0..1024)) {
        let encoded = encode_ascii85(&data).expect("encode ascii85");
        let decoded = decode_ascii85(&encoded).expect("decode ascii85");
        prop_assert_eq!(decoded, data);
    }

    #[test]
    fn prop_run_length_roundtrip(data in prop::collection::vec(any::<u8>(), 0..2048)) {
        let encoded = encode_run_length(&data).expect("encode run length");
        let decoded = decode_run_length(&encoded).expect("decode run length");
        prop_assert_eq!(decoded, data);
    }

    #[test]
    fn prop_lexer_never_panics_on_arbitrary_bytes(data in prop::collection::vec(any::<u8>(), 0..512)) {
        let mut lexer = Lexer::new(&data);
        for _ in 0..256 {
            match lexer.next_token() {
                Ok(Token::Eof) | Err(_) => break,
                Ok(_) => {}
            }
        }
    }

    #[test]
    fn prop_parser_never_panics_on_arbitrary_bytes(data in prop::collection::vec(any::<u8>(), 0..512)) {
        let parser = Parser::new(&data);
        let mut lexer = Lexer::new(&data);
        let _ = parser.parse_object(&mut lexer);
        let _ = PdfDocument::load_from_bytes(&data);
    }

    #[test]
    fn prop_pdf_document_info_roundtrip(
        title in "[a-zA-Z0-9 _\\-\\(\\)\\\\]{0,64}",
        int_val in -1_000_000i64..=1_000_000i64,
        flag in any::<bool>()
    ) {
        let mut doc = PdfDocument::new();
        doc.add_blank_page(612.0, 792.0);
        let info_id = doc.next_object_id();
        let mut info = PdfDictionary::new();
        info.insert(PdfName::new("Title"), PdfString::from_str(&title));
        info.insert(PdfName::new("Count"), Object::Integer(int_val));
        info.insert(PdfName::new("Flag"), Object::Boolean(flag));
        doc.set_object(info_id, Object::Dictionary(info));
        doc.info_id = Some(info_id);

        let bytes = PdfWriter::write_document_with_version_and_trailer(
            &doc.objects,
            doc.root_id,
            doc.info_id,
            doc.version,
            Some(&doc.trailer),
        )
        .expect("serialize doc");

        let reloaded = PdfDocument::load_from_bytes(&bytes).expect("reload doc");
        let reloaded_info = reloaded
            .get_object(reloaded.info_id.expect("info id"))
            .and_then(Object::as_dict)
            .expect("info dict");
        let reloaded_title = reloaded_info.get_str("Title");
        prop_assert_eq!(reloaded_title.as_deref(), Some(title.as_str()));
        prop_assert_eq!(reloaded_info.get_i64("Count"), Some(int_val));
        prop_assert_eq!(reloaded_info.get_bool("Flag"), Some(flag));
    }
}
