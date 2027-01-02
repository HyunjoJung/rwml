#![cfg(feature = "docx")]

#[cfg(feature = "render")]
use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read, Write};

use rwml::Document;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const R_NS: &str =
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

fn docx_fixture(parts: &[(&str, &str)]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, body) in parts {
            zip.start_file(*name, opts)?;
            zip.write_all(body.as_bytes())?;
        }
        zip.finish()?;
    }
    Ok(cursor.into_inner())
}

fn read_zip_part(bytes: &[u8], name: &str) -> Result<String, Box<dyn std::error::Error>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut entry = archive.by_name(name)?;
    let mut out = String::new();
    entry.read_to_string(&mut out)?;
    Ok(out)
}

#[cfg(feature = "render")]
fn minimal_docx(
    doc_xml: &str,
    extra: &[(&str, &str)],
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut parts = vec![
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/document.xml", doc_xml),
    ];
    parts.extend_from_slice(extra);
    docx_fixture(&parts)
}

#[cfg(feature = "render")]
mod pdf_inspect {
    use super::*;
    use flate2::read::ZlibDecoder;

    pub(super) fn fonts() -> Vec<Vec<u8>> {
        vec![rwml_fonts::noto_sans_kr_subset().to_vec()]
    }

    pub(super) fn render_doc_pdf(docx_bytes: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let doc = Document::open(docx_bytes)?;
        let opts = rwml::RenderOptions::new().with_fonts(fonts());
        Ok(doc.to_pdf_with_options(&opts)?)
    }

    #[derive(Debug)]
    pub(super) struct DrawnText {
        pub(super) y: f32,
        pub(super) text: String,
    }

    #[derive(Debug)]
    pub(super) struct DecodedPage {
        pub(super) items: Vec<DrawnText>,
    }

    impl DecodedPage {
        pub(super) fn full_text(&self) -> String {
            self.items
                .iter()
                .map(|item| item.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        }

        pub(super) fn y_of(&self, needle: &str) -> Option<f32> {
            self.items
                .iter()
                .find(|item| item.text.contains(needle))
                .map(|item| item.y)
        }
    }

    pub(super) fn decode_pdf_pages(
        pdf: &[u8],
    ) -> Result<Vec<DecodedPage>, Box<dyn std::error::Error>> {
        let objects = parse_pdf_objects(pdf);
        let font_cmaps = extract_font_cmaps(&objects);
        let mut page_objs: Vec<(u32, &str)> = Vec::new();
        for (&id, obj) in &objects {
            let is_page = (obj.header.contains("/Type /Page")
                && !obj.header.contains("/Type /Pages"))
                || (obj.header.contains("/Type/Page") && !obj.header.contains("/Type/Pages"));
            if is_page {
                page_objs.push((id, obj.header.as_str()));
            }
        }
        page_objs.sort_by_key(|(id, _)| *id);

        let mut pages = Vec::with_capacity(page_objs.len());
        for (_, header) in page_objs {
            let content_id = parse_ref_after(header, "/Contents")
                .ok_or("page object missing /Contents reference")?;
            let content_bytes = objects
                .get(&content_id)
                .and_then(|obj| obj.decoded_stream.as_deref())
                .ok_or("missing decoded content stream")?;
            let content = String::from_utf8_lossy(content_bytes);
            let font_map = parse_page_font_map(header, &objects, &font_cmaps);
            let items = parse_content_stream_text(&content, &font_map);
            pages.push(DecodedPage { items });
        }
        Ok(pages)
    }

    struct PdfObj {
        header: String,
        decoded_stream: Option<Vec<u8>>,
    }

    fn parse_pdf_objects(pdf: &[u8]) -> BTreeMap<u32, PdfObj> {
        let mut out = BTreeMap::new();
        let mut i = 0usize;
        while i < pdf.len() {
            if let Some((id, body_start)) = parse_obj_header(pdf, i) {
                if let Some(end_pos) = find_bytes(&pdf[body_start..], b"endobj") {
                    let body = &pdf[body_start..body_start + end_pos];
                    let (header, decoded_stream) = split_obj_stream(body);
                    out.insert(
                        id,
                        PdfObj {
                            header,
                            decoded_stream,
                        },
                    );
                    i = body_start + end_pos + 6;
                    continue;
                }
            }
            i += 1;
        }
        out
    }

    fn parse_obj_header(pdf: &[u8], pos: usize) -> Option<(u32, usize)> {
        if pos > 0 && pdf[pos - 1] != b'\n' && pdf[pos - 1] != b'\r' {
            return None;
        }
        let mut idx = pos;
        let id_start = idx;
        while idx < pdf.len() && pdf[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == id_start || idx >= pdf.len() || pdf[idx] != b' ' {
            return None;
        }
        let id = std::str::from_utf8(&pdf[id_start..idx])
            .ok()?
            .parse::<u32>()
            .ok()?;
        idx += 1;
        let gen_start = idx;
        while idx < pdf.len() && pdf[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == gen_start || !pdf[idx..].starts_with(b" obj") {
            return None;
        }
        Some((id, idx + 4))
    }

    fn split_obj_stream(body: &[u8]) -> (String, Option<Vec<u8>>) {
        let Some(stream_pos) = find_bytes(body, b"stream") else {
            return (String::from_utf8_lossy(body).into_owned(), None);
        };
        let header = String::from_utf8_lossy(&body[..stream_pos]).into_owned();
        let mut data_start = stream_pos + 6;
        if body.get(data_start) == Some(&b'\r') {
            data_start += 1;
        }
        if body.get(data_start) == Some(&b'\n') {
            data_start += 1;
        }
        let Some(endstream_rel) = find_bytes(&body[data_start..], b"endstream") else {
            return (header, None);
        };
        let mut raw = &body[data_start..data_start + endstream_rel];
        while raw.ends_with(b"\n") || raw.ends_with(b"\r") {
            raw = &raw[..raw.len() - 1];
        }
        let decoded = if header.contains("/FlateDecode") {
            let mut decoder = ZlibDecoder::new(raw);
            let mut buf = Vec::new();
            decoder.read_to_end(&mut buf).ok().map(|_| buf)
        } else {
            Some(raw.to_vec())
        };
        (header, decoded)
    }

    fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    fn parse_ref_after(text: &str, key: &str) -> Option<u32> {
        let idx = text.find(key)?;
        let rest = text[idx + key.len()..].trim_start();
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        digits.parse().ok()
    }

    fn extract_font_cmaps(objects: &BTreeMap<u32, PdfObj>) -> HashMap<u32, HashMap<u16, String>> {
        let mut cmaps = HashMap::new();
        for (&id, obj) in objects {
            let Some(to_unicode_id) = parse_ref_after(&obj.header, "/ToUnicode") else {
                continue;
            };
            let Some(stream) = objects
                .get(&to_unicode_id)
                .and_then(|o| o.decoded_stream.as_deref())
            else {
                continue;
            };
            let cmap_text = String::from_utf8_lossy(stream);
            cmaps.insert(id, parse_tounicode_cmap(&cmap_text));
        }
        cmaps
    }

    fn parse_tounicode_cmap(text: &str) -> HashMap<u16, String> {
        let mut map = HashMap::new();
        let mut in_bfchar = false;
        let mut in_bfrange = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.ends_with("beginbfchar") {
                in_bfchar = true;
                continue;
            }
            if trimmed == "endbfchar" {
                in_bfchar = false;
                continue;
            }
            if trimmed.ends_with("beginbfrange") {
                in_bfrange = true;
                continue;
            }
            if trimmed == "endbfrange" {
                in_bfrange = false;
                continue;
            }
            if in_bfchar {
                let hexes = extract_angle_hexes(trimmed);
                if hexes.len() >= 2 {
                    if let (Ok(code), Some(decoded)) = (
                        u16::from_str_radix(&hexes[0], 16),
                        decode_utf16be_hex(&hexes[1]),
                    ) {
                        map.insert(code, decoded);
                    }
                }
            } else if in_bfrange {
                let hexes = extract_angle_hexes(trimmed);
                if hexes.len() >= 3 {
                    if let (Ok(start), Ok(end), Ok(mut dst)) = (
                        u16::from_str_radix(&hexes[0], 16),
                        u16::from_str_radix(&hexes[1], 16),
                        u16::from_str_radix(&hexes[2], 16),
                    ) {
                        for code in start..=end {
                            if let Some(ch) = char::from_u32(u32::from(dst)) {
                                map.insert(code, ch.to_string());
                            }
                            dst = dst.saturating_add(1);
                        }
                    }
                }
            }
        }
        map
    }

    fn extract_angle_hexes(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = line;
        while let Some(open) = rest.find('<') {
            rest = &rest[open + 1..];
            let Some(close) = rest.find('>') else {
                break;
            };
            out.push(rest[..close].trim().to_string());
            rest = &rest[close + 1..];
        }
        out
    }

    fn decode_utf16be_hex(hex: &str) -> Option<String> {
        if !hex.len().is_multiple_of(4) {
            return None;
        }
        let mut units = Vec::with_capacity(hex.len() / 4);
        for chunk in hex.as_bytes().chunks_exact(4) {
            let s = std::str::from_utf8(chunk).ok()?;
            units.push(u16::from_str_radix(s, 16).ok()?);
        }
        String::from_utf16(&units).ok()
    }

    fn parse_page_font_map<'a>(
        page_header: &str,
        objects: &BTreeMap<u32, PdfObj>,
        font_cmaps: &'a HashMap<u32, HashMap<u16, String>>,
    ) -> HashMap<String, &'a HashMap<u16, String>> {
        let mut map = HashMap::new();
        let resource_text = if let Some(res_id) = parse_ref_after(page_header, "/Resources") {
            objects
                .get(&res_id)
                .map(|o| o.header.as_str())
                .unwrap_or(page_header)
        } else {
            page_header
        };
        let font_dict_text = if let Some(font_id) = parse_ref_after(resource_text, "/Font") {
            objects
                .get(&font_id)
                .map(|o| o.header.as_str())
                .unwrap_or(resource_text)
        } else {
            resource_text
        };
        let normalized = font_dict_text.replace('/', " /");
        let tokens: Vec<&str> = normalized
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, '<' | '>' | '[' | ']'))
            .filter(|t| !t.is_empty())
            .collect();
        for win in tokens.windows(4) {
            if (win[0].starts_with("/F") || win[0].starts_with("/f")) && win[3] == "R" {
                if let Ok(obj_id) = win[1].parse::<u32>() {
                    if let Some(cmap) = font_cmaps.get(&obj_id) {
                        map.insert(win[0].to_string(), cmap);
                    }
                }
            }
        }
        map
    }

    fn parse_content_stream_text(
        content: &str,
        font_map: &HashMap<String, &HashMap<u16, String>>,
    ) -> Vec<DrawnText> {
        let mut items = Vec::new();
        let mut current_font: Option<String> = None;
        let mut ctm_ty = 0.0_f32;
        let mut ctm_sy = 1.0_f32;
        let mut ctm_stack: Vec<(f32, f32)> = Vec::new();

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.starts_with("q ") || line == "q" {
                ctm_stack.push((ctm_sy, ctm_ty));
                if let Some(cm_idx) = line.find(" cm") {
                    let nums: Vec<f32> = line[..cm_idx]
                        .split_whitespace()
                        .filter_map(|t| t.parse::<f32>().ok())
                        .collect();
                    if nums.len() >= 6 {
                        let tail = &nums[nums.len() - 6..];
                        ctm_ty += ctm_sy * tail[5];
                        ctm_sy *= tail[3];
                    }
                }
                continue;
            }
            if line == "Q" {
                if let Some((sy, ty)) = ctm_stack.pop() {
                    ctm_sy = sy;
                    ctm_ty = ty;
                }
                continue;
            }
            if !line.contains("TJ") && !line.contains("Tj") {
                continue;
            }
            // Extract font token (`/f0` / `/F0`) before `Tf` if present on this line.
            if let Some(tf_idx) = line.find(" Tf") {
                let prefix = &line[..tf_idx];
                if let Some(slash) = prefix.rfind('/') {
                    let tok = prefix[slash..]
                        .split_whitespace()
                        .next()
                        .unwrap_or_default();
                    if !tok.is_empty() {
                        current_font = Some(tok.to_string());
                    }
                }
            }
            // Extract baseline Y from `Tm` (applying active CTM -> PDF bottom-up Y).
            let mut y = ctm_ty;
            if let Some(tm_idx) = line.find(" Tm") {
                let prefix = &line[..tm_idx];
                let nums: Vec<f32> = prefix
                    .split_whitespace()
                    .filter_map(|t| t.parse::<f32>().ok())
                    .collect();
                if nums.len() >= 6 {
                    let tail = &nums[nums.len() - 6..];
                    y = ctm_ty + ctm_sy * tail[5];
                }
            }
            let Some(cmap) = current_font
                .as_deref()
                .and_then(|f| font_map.get(f).copied())
            else {
                continue;
            };
            let mut text = String::new();
            for bytes in extract_pdf_literal_strings(line) {
                for pair in bytes.chunks_exact(2) {
                    let code = u16::from_be_bytes([pair[0], pair[1]]);
                    if let Some(ch) = cmap.get(&code) {
                        text.push_str(ch);
                    }
                }
            }
            for hex in extract_angle_hexes(line) {
                decode_cid_hex(&hex, cmap, &mut text);
            }
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                // Merge runs on the same baseline (e.g. `Page 1` + ` / ` + `3`).
                if let Some(last) = items
                    .last_mut()
                    .filter(|prev: &&mut DrawnText| (prev.y - y).abs() < 0.75)
                {
                    last.text.push_str(&text);
                } else {
                    items.push(DrawnText { y, text });
                }
            }
        }
        items
    }

    fn extract_pdf_literal_strings(line: &str) -> Vec<Vec<u8>> {
        let bytes = line.as_bytes();
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i] != b'(' {
                i += 1;
                continue;
            }
            i += 1;
            let mut depth = 1usize;
            let mut buf = Vec::new();
            while i < bytes.len() && depth > 0 {
                let b = bytes[i];
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    let esc = bytes[i];
                    match esc {
                        b'n' => {
                            buf.push(b'\n');
                            i += 1;
                        }
                        b'r' => {
                            buf.push(b'\r');
                            i += 1;
                        }
                        b't' => {
                            buf.push(b'\t');
                            i += 1;
                        }
                        b'b' => {
                            buf.push(0x08);
                            i += 1;
                        }
                        b'f' => {
                            buf.push(0x0C);
                            i += 1;
                        }
                        b'0'..=b'7' => {
                            let mut val = u32::from(esc - b'0');
                            i += 1;
                            for _ in 0..2 {
                                if i < bytes.len() && matches!(bytes[i], b'0'..=b'7') {
                                    val = (val << 3) | u32::from(bytes[i] - b'0');
                                    i += 1;
                                } else {
                                    break;
                                }
                            }
                            buf.push((val & 0xFF) as u8);
                        }
                        other => {
                            buf.push(other);
                            i += 1;
                        }
                    }
                } else if b == b'(' {
                    depth += 1;
                    buf.push(b);
                    i += 1;
                } else if b == b')' {
                    depth -= 1;
                    if depth > 0 {
                        buf.push(b);
                    }
                    i += 1;
                } else {
                    buf.push(b);
                    i += 1;
                }
            }
            out.push(buf);
        }
        out
    }

    fn decode_cid_hex(hex: &str, cmap: &HashMap<u16, String>, out: &mut String) {
        if hex.len().is_multiple_of(4) && hex.len() >= 4 {
            let mut decoded_two_byte = String::new();
            let mut hits = 0usize;
            for chunk in hex.as_bytes().chunks_exact(4) {
                if let Ok(s) = std::str::from_utf8(chunk) {
                    if let Ok(code) = u16::from_str_radix(s, 16) {
                        if let Some(ch) = cmap.get(&code) {
                            decoded_two_byte.push_str(ch);
                            hits += 1;
                        }
                    }
                }
            }
            if hits > 0 {
                out.push_str(&decoded_two_byte);
                return;
            }
        }
        for chunk in hex.as_bytes().chunks_exact(2) {
            if let Ok(s) = std::str::from_utf8(chunk) {
                if let Ok(code) = u16::from_str_radix(s, 16) {
                    if let Some(ch) = cmap.get(&code) {
                        out.push_str(ch);
                    }
                }
            }
        }
    }
}

#[cfg(feature = "render")]
fn table_row_height_docx(
    row0_tr_height: &str,
    row1_tr_height: &str,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let doc = format!(
        r#"<w:document {W_NS}><w:body>
            <w:tbl>
                <w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid>
                <w:tr>
                    <w:trPr>{row0_tr_height}</w:trPr>
                    <w:tc><w:p><w:r><w:t>ROW_ZERO_MARKER</w:t></w:r></w:p></w:tc>
                </w:tr>
                <w:tr>
                    <w:trPr>{row1_tr_height}</w:trPr>
                    <w:tc><w:p><w:r><w:t>ROW_ONE_MARKER</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
        </w:body></w:document>"#
    );
    minimal_docx(&doc, &[])
}

#[cfg(feature = "render")]
#[test]
fn item111_row_height_at_least_and_exact_state_inversion_and_to_docx_roundtrip() -> TestResult {
    // 100pt (2000 twips) vs 20pt (400 twips) for atLeast, omitted hRule (default atLeast), and exact.
    let tall_at_least = table_row_height_docx(
        r#"<w:trHeight w:val="2000" w:hRule="atLeast"/>"#,
        r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
    )?;
    let short_at_least = table_row_height_docx(
        r#"<w:trHeight w:val="400" w:hRule="atLeast"/>"#,
        r#"<w:trHeight w:val="400" w:hRule="exact"/>"#,
    )?;
    let omitted_rule = table_row_height_docx(r#"<w:trHeight w:val="2000"/>"#, "")?;
    let tall_exact = table_row_height_docx(r#"<w:trHeight w:val="2000" w:hRule="exact"/>"#, "")?;
    let short_exact = table_row_height_docx(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#, "")?;

    let row_gap = |docx: &[u8]| -> Result<f32, Box<dyn std::error::Error>> {
        let pdf = pdf_inspect::render_doc_pdf(docx)?;
        let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
        assert_eq!(pages.len(), 1);
        let y0 = pages[0]
            .y_of("ROW_ZERO_MARKER")
            .ok_or("ROW_ZERO_MARKER missing")?;
        let y1 = pages[0]
            .y_of("ROW_ONE_MARKER")
            .ok_or("ROW_ONE_MARKER missing")?;
        Ok((y0 - y1).abs())
    };

    let gap_tall_at_least = row_gap(&tall_at_least)?;
    let gap_short_at_least = row_gap(&short_at_least)?;
    let gap_omitted = row_gap(&omitted_rule)?;
    let gap_tall_exact = row_gap(&tall_exact)?;
    let gap_short_exact = row_gap(&short_exact)?;

    assert!(
        (gap_tall_at_least - 100.0).abs() < 4.0,
        "100pt atLeast row gap should be ~100pt, got {gap_tall_at_least}"
    );
    assert!(
        (gap_short_at_least - 20.0).abs() < 6.0,
        "20pt atLeast row gap should be ~20pt, got {gap_short_at_least}"
    );
    assert!(
        gap_tall_at_least - gap_short_at_least > 70.0,
        "state inversion 100pt vs 20pt must shift row 1 by ~80pt: {gap_tall_at_least} vs {gap_short_at_least}"
    );
    assert!(
        (gap_omitted - 100.0).abs() < 4.0,
        "omitted w:hRule must default to atLeast (100pt), got {gap_omitted}"
    );
    assert!(
        (gap_tall_exact - 100.0).abs() < 4.0,
        "100pt exact row gap should be ~100pt, got {gap_tall_exact}"
    );
    assert!(
        (gap_short_exact - 20.0).abs() < 4.0,
        "20pt exact row gap should be ~20pt, got {gap_short_exact}"
    );

    // to_docx() must preserve both atLeast and exact trHeight attributes and reopen with identical PDF geometry.
    let saved = Document::open(&tall_at_least)?.to_docx();
    let saved_xml = read_zip_part(&saved, "word/document.xml")?;
    assert!(
        saved_xml.contains(r#"<w:trHeight w:val="2000" w:hRule="atLeast"/>"#),
        "to_docx() dropped atLeast trHeight: {saved_xml}"
    );
    assert!(
        saved_xml.contains(r#"<w:trHeight w:val="400" w:hRule="exact"/>"#),
        "to_docx() dropped exact trHeight: {saved_xml}"
    );
    let roundtrip_gap = row_gap(&saved)?;
    assert!(
        (roundtrip_gap - gap_tall_at_least).abs() < 1.0,
        "roundtrip PDF row gap drifted: {roundtrip_gap} vs {gap_tall_at_least}"
    );
    Ok(())
}

#[cfg(feature = "render")]
#[test]
fn item111_valign_top_center_bottom_in_expanded_row() -> TestResult {
    let doc = format!(
        r#"<w:document {W_NS}><w:body>
            <w:tbl>
                <w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>
                <w:tr>
                    <w:trPr><w:trHeight w:val="2400" w:hRule="atLeast"/></w:trPr>
                    <w:tc><w:tcPr><w:vAlign w:val="top"/></w:tcPr><w:p><w:r><w:t>VALIGN_TOP</w:t></w:r></w:p></w:tc>
                    <w:tc><w:tcPr><w:vAlign w:val="center"/></w:tcPr><w:p><w:r><w:t>VALIGN_MID</w:t></w:r></w:p></w:tc>
                    <w:tc><w:tcPr><w:vAlign w:val="bottom"/></w:tcPr><w:p><w:r><w:t>VALIGN_BOT</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
        </w:body></w:document>"#
    );
    let bytes = minimal_docx(&doc, &[])?;
    let pdf = pdf_inspect::render_doc_pdf(&bytes)?;
    let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
    assert_eq!(pages.len(), 1);
    let y_top = pages[0].y_of("VALIGN_TOP").ok_or("VALIGN_TOP missing")?;
    let y_mid = pages[0].y_of("VALIGN_MID").ok_or("VALIGN_MID missing")?;
    let y_bot = pages[0].y_of("VALIGN_BOT").ok_or("VALIGN_BOT missing")?;
    // In PDF coordinate space, Y increases upward from bottom of page.
    assert!(
        y_top - y_mid > 35.0,
        "top cell should sit well above center cell: top={y_top}, mid={y_mid}"
    );
    assert!(
        y_mid - y_bot > 35.0,
        "center cell should sit well above bottom cell: mid={y_mid}, bot={y_bot}"
    );
    Ok(())
}

#[cfg(feature = "render")]
#[test]
fn item111_exact_height_clips_overflow_and_bounds_extreme_values() -> TestResult {
    let mut overflow_paras = String::new();
    for idx in 1..=10 {
        overflow_paras.push_str(&format!(
            r#"<w:p><w:r><w:t>OVERFLOW_LINE_{idx:02}</w:t></w:r></w:p>"#
        ));
    }
    let overflow_doc = format!(
        r#"<w:document {W_NS}><w:body>
            <w:tbl>
                <w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid>
                <w:tr>
                    <w:trPr><w:trHeight w:val="480" w:hRule="exact"/></w:trPr>
                    <w:tc>{overflow_paras}</w:tc>
                </w:tr>
                <w:tr>
                    <w:tc><w:p><w:r><w:t>AFTER_EXACT_ROW</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
        </w:body></w:document>"#
    );
    let bytes = minimal_docx(&overflow_doc, &[])?;
    let pdf = pdf_inspect::render_doc_pdf(&bytes)?;
    let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
    assert_eq!(pages.len(), 1, "exact row must not split onto extra pages");
    let y_first = pages[0]
        .y_of("OVERFLOW_LINE_01")
        .ok_or("OVERFLOW_LINE_01 missing")?;
    let y_after = pages[0]
        .y_of("AFTER_EXACT_ROW")
        .ok_or("AFTER_EXACT_ROW missing")?;
    assert!(
        (y_first - y_after).abs() < 32.0,
        "row following 24pt exact row must stay near 24pt below row 0, got {}",
        (y_first - y_after).abs()
    );
    assert!(
        pages[0].y_of("OVERFLOW_LINE_10").is_none(),
        "lines past the 24pt exact clip boundary must not be painted"
    );

    // Extreme values must be safely clamped to page height without panic or runaway pagination.
    for rule in ["exact", "atLeast"] {
        let extreme = table_row_height_docx(
            &format!(r#"<w:trHeight w:val="99999999" w:hRule="{rule}"/>"#),
            "",
        )?;
        let pdf = pdf_inspect::render_doc_pdf(&extreme)?;
        let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
        assert!(
            pages.len() <= 2,
            "extreme {rule} row height caused runaway pages: {}",
            pages.len()
        );
    }
    Ok(())
}

#[cfg(feature = "render")]
#[test]
fn item111_vmerge_and_table_style_tr_height_with_auto_override() -> TestResult {
    // 1. vMerge combined with explicit trHeight on every row.
    let vmerge_doc = format!(
        r#"<w:document {W_NS}><w:body>
            <w:tbl>
                <w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>
                <w:tr>
                    <w:trPr><w:trHeight w:val="1200" w:hRule="atLeast"/></w:trPr>
                    <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>MERGED_COL</w:t></w:r></w:p></w:tc>
                    <w:tc><w:p><w:r><w:t>VMERGE_R0</w:t></w:r></w:p></w:tc>
                </w:tr>
                <w:tr>
                    <w:trPr><w:trHeight w:val="1000" w:hRule="exact"/></w:trPr>
                    <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
                    <w:tc><w:p><w:r><w:t>VMERGE_R1</w:t></w:r></w:p></w:tc>
                </w:tr>
                <w:tr>
                    <w:trPr><w:trHeight w:val="800"/></w:trPr>
                    <w:tc><w:p><w:r><w:t>AFTER_MERGE</w:t></w:r></w:p></w:tc>
                    <w:tc><w:p><w:r><w:t>VMERGE_R2</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
        </w:body></w:document>"#
    );
    let vmerge_bytes = minimal_docx(&vmerge_doc, &[])?;
    let pdf = pdf_inspect::render_doc_pdf(&vmerge_bytes)?;
    let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
    assert_eq!(pages.len(), 1);
    let y0 = pages[0].y_of("VMERGE_R0").ok_or("VMERGE_R0 missing")?;
    let y1 = pages[0].y_of("VMERGE_R1").ok_or("VMERGE_R1 missing")?;
    let y2 = pages[0].y_of("VMERGE_R2").ok_or("VMERGE_R2 missing")?;
    assert!(
        (y0 - y1 - 60.0).abs() < 4.0,
        "row 0 height expected ~60pt, got {}",
        y0 - y1
    );
    assert!(
        (y1 - y2 - 50.0).abs() < 4.0,
        "row 1 height expected ~50pt, got {}",
        y1 - y2
    );

    // 2. Table style trHeight inherited by row 0, reset via w:hRule="auto" on row 1.
    let styles = format!(
        r#"<w:styles {W_NS}>
            <w:style w:type="table" w:styleId="TallRows">
                <w:trPr><w:trHeight w:val="1600" w:hRule="atLeast"/></w:trPr>
            </w:style>
        </w:styles>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
    let styled_doc = format!(
        r#"<w:document {W_NS}><w:body>
            <w:tbl>
                <w:tblPr><w:tblStyle w:val="TallRows"/><w:tblW w:w="9000" w:type="dxa"/></w:tblPr>
                <w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid>
                <w:tr><w:tc><w:p><w:r><w:t>STYLE_INHERIT_R0</w:t></w:r></w:p></w:tc></w:tr>
                <w:tr><w:trPr><w:trHeight w:val="1600" w:hRule="auto"/></w:trPr><w:tc><w:p><w:r><w:t>STYLE_AUTO_R1</w:t></w:r></w:p></w:tc></w:tr>
                <w:tr><w:tc><w:p><w:r><w:t>STYLE_AFTER_R2</w:t></w:r></w:p></w:tc></w:tr>
            </w:tbl>
            <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
        </w:body></w:document>"#
    );
    let styled_bytes = minimal_docx(
        &styled_doc,
        &[
            ("word/_rels/document.xml.rels", rels),
            ("word/styles.xml", &styles),
        ],
    )?;
    let pdf = pdf_inspect::render_doc_pdf(&styled_bytes)?;
    let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
    assert_eq!(pages.len(), 1);
    let r0 = pages[0].y_of("STYLE_INHERIT_R0").ok_or("R0 missing")?;
    let r1 = pages[0].y_of("STYLE_AUTO_R1").ok_or("R1 missing")?;
    let r2 = pages[0].y_of("STYLE_AFTER_R2").ok_or("R2 missing")?;
    assert!(
        (r0 - r1 - 80.0).abs() < 4.0,
        "inherited row 0 should be ~80pt, got {}",
        r0 - r1
    );
    assert!(
        (r1 - r2) < 30.0,
        "auto-overridden row 1 should collapse to natural height (<30pt), got {}",
        r1 - r2
    );
    Ok(())
}

#[cfg(feature = "render")]
fn numpages_three_page_docx(
    cached_numpages: Option<&str>,
    app_pages: &str,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let numpages_field = match cached_numpages {
        Some(cached) => format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> NUMPAGES \* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{cached}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        ),
        None => r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> NUMPAGES </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#.to_string(),
    };
    let footer = format!(
        r#"<w:ftr {W_NS}><w:p>
            <w:r><w:t xml:space="preserve">Page </w:t></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:t xml:space="preserve"> / </w:t></w:r>
            {numpages_field}
        </w:p></w:ftr>"#
    );
    let doc = format!(
        r#"<w:document {W_NS} {R_NS}><w:body>
            <w:p><w:r><w:t>BODY_ONE</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p><w:r><w:t>BODY_TWO</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p><w:r><w:t>BODY_THREE</w:t></w:r></w:p>
            <w:sectPr><w:footerReference w:type="default" r:id="rIdF1"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>
        </w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#;
    let app_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Pages>{app_pages}</Pages></Properties>"#
    );
    let root_rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rIdApp" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/></Relationships>"#;
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/><Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/></Types>"#,
        ),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", rels),
        ("word/document.xml", &doc),
        ("word/footer1.xml", &footer),
        ("docProps/app.xml", &app_xml),
    ])
}

#[cfg(feature = "render")]
#[test]
fn item118_numpages_and_sectionpages_use_live_pdf_page_counts() -> TestResult {
    for (cached, app_pages) in [(Some("1"), "1"), (Some("99"), "99"), (None, "1")] {
        let bytes = numpages_three_page_docx(cached, app_pages)?;
        let pdf = pdf_inspect::render_doc_pdf(&bytes)?;
        let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
        assert_eq!(pages.len(), 3, "expected 3 PDF pages for cached={cached:?}");
        assert!(
            pages[0].full_text().contains("Page 1 / 3"),
            "page 1 footer mismatch (cached={cached:?}): {}",
            pages[0].full_text()
        );
        assert!(
            pages[1].full_text().contains("Page 2 / 3"),
            "page 2 footer mismatch (cached={cached:?}): {}",
            pages[1].full_text()
        );
        assert!(
            pages[2].full_text().contains("Page 3 / 3"),
            "page 3 footer mismatch (cached={cached:?}): {}",
            pages[2].full_text()
        );
    }

    // Two sections: Section 1 (2 pages) + Section 2 (3 pages) = 5 total pages.
    let footer = format!(
        r#"<w:ftr {W_NS}><w:p>
            <w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple>
            <w:r><w:t xml:space="preserve">/</w:t></w:r>
            <w:fldSimple w:instr="SECTIONPAGES"><w:r><w:t>99</w:t></w:r></w:fldSimple>
            <w:r><w:t xml:space="preserve"> of </w:t></w:r>
            <w:fldSimple w:instr="NUMPAGES"><w:r><w:t>1</w:t></w:r></w:fldSimple>
        </w:p></w:ftr>"#
    );
    let doc = format!(
        r#"<w:document {W_NS} {R_NS}><w:body>
            <w:p><w:r><w:t>S1_P1</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p><w:r><w:t>S1_P2</w:t></w:r></w:p>
            <w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/><w:footerReference w:type="default" r:id="rIdF1"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr></w:pPr></w:p>
            <w:p><w:r><w:t>S2_P1</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p><w:r><w:t>S2_P2</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p><w:r><w:t>S2_P3</w:t></w:r></w:p>
            <w:sectPr><w:pgNumType w:start="1"/><w:footerReference w:type="default" r:id="rIdF1"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>
        </w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#;
    let bytes = docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/_rels/document.xml.rels", rels),
        ("word/document.xml", &doc),
        ("word/footer1.xml", &footer),
    ])?;
    let pdf = pdf_inspect::render_doc_pdf(&bytes)?;
    let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
    assert_eq!(pages.len(), 5);
    assert!(
        pages[0].full_text().contains("1/2 of 5"),
        "p1: {}",
        pages[0].full_text()
    );
    assert!(
        pages[1].full_text().contains("2/2 of 5"),
        "p2: {}",
        pages[1].full_text()
    );
    assert!(
        pages[2].full_text().contains("1/3 of 5"),
        "p3: {}",
        pages[2].full_text()
    );
    assert!(
        pages[3].full_text().contains("2/3 of 5"),
        "p4: {}",
        pages[3].full_text()
    );
    assert!(
        pages[4].full_text().contains("3/3 of 5"),
        "p5: {}",
        pages[4].full_text()
    );
    Ok(())
}

fn title_pg_toggle_docx(title_pg_xml: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let doc = format!(
        r#"<w:document {W_NS} {R_NS}><w:body>
            <w:p><w:r><w:t>PAGE_ONE_BODY</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p><w:r><w:t>PAGE_TWO_BODY</w:t></w:r></w:p>
            <w:sectPr>
                {title_pg_xml}
                <w:headerReference w:type="default" r:id="rIdHDef"/>
                <w:headerReference w:type="first" r:id="rIdHFirst"/>
                <w:footerReference w:type="default" r:id="rIdFDef"/>
                <w:footerReference w:type="first" r:id="rIdFFirst"/>
                <w:pgSz w:w="11906" w:h="16838"/>
                <w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/>
            </w:sectPr>
        </w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
        <Relationship Id="rIdHDef" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
        <Relationship Id="rIdHFirst" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/>
        <Relationship Id="rIdFDef" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>
        <Relationship Id="rIdFFirst" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer2.xml"/>
    </Relationships>"#;
    let h_def =
        format!(r#"<w:hdr {W_NS}><w:p><w:r><w:t>DEFAULT_HEADER_TEXT</w:t></w:r></w:p></w:hdr>"#);
    let h_first =
        format!(r#"<w:hdr {W_NS}><w:p><w:r><w:t>FIRST_ONLY_HEADER_TEXT</w:t></w:r></w:p></w:hdr>"#);
    let f_def =
        format!(r#"<w:ftr {W_NS}><w:p><w:r><w:t>DEFAULT_FOOTER_TEXT</w:t></w:r></w:p></w:ftr>"#);
    let f_first =
        format!(r#"<w:ftr {W_NS}><w:p><w:r><w:t>FIRST_ONLY_FOOTER_TEXT</w:t></w:r></w:p></w:ftr>"#);
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/header2.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/><Override PartName="/word/footer2.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/_rels/document.xml.rels", rels),
        ("word/document.xml", &doc),
        ("word/header1.xml", &h_def),
        ("word/header2.xml", &h_first),
        ("word/footer1.xml", &f_def),
        ("word/footer2.xml", &f_first),
    ])
}

#[test]
fn item118_title_pg_off_vs_on_toggles_first_header_footer_in_pdf_and_to_docx() -> TestResult {
    for off_xml in [
        "",
        r#"<w:titlePg w:val="0"/>"#,
        r#"<w:titlePg w:val="false"/>"#,
    ] {
        let bytes = title_pg_toggle_docx(off_xml)?;
        let doc = Document::open(&bytes)?;
        assert_eq!(rwml::extract_text(&bytes)?, doc.text());
        assert!(
            !doc.text().contains("FIRST_ONLY_HEADER_TEXT")
                && !doc.text().contains("FIRST_ONLY_FOOTER_TEXT"),
            "titlePg OFF ({off_xml}) leaked first header/footer into text: {}",
            doc.text()
        );
        let saved = doc.to_docx();
        let saved_doc_xml = read_zip_part(&saved, "word/document.xml")?;
        assert!(
            !saved_doc_xml.contains("<w:titlePg") && !saved_doc_xml.contains(r#"w:type="first""#),
            "titlePg OFF ({off_xml}) emitted first ref or titlePg in to_docx(): {saved_doc_xml}"
        );
        let reopened = Document::open(&saved)?;
        assert!(!reopened.text().contains("FIRST_ONLY_HEADER_TEXT"));
        assert!(reopened.text().contains("DEFAULT_HEADER_TEXT"));

        #[cfg(feature = "render")]
        {
            let pdf = pdf_inspect::render_doc_pdf(&bytes)?;
            let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
            assert_eq!(pages.len(), 2);
            assert!(
                pages[0].full_text().contains("DEFAULT_HEADER_TEXT")
                    && pages[0].full_text().contains("DEFAULT_FOOTER_TEXT"),
                "titlePg OFF ({off_xml}) page 1 should use default header/footer: {}",
                pages[0].full_text()
            );
            assert!(
                !pages[0].full_text().contains("FIRST_ONLY_HEADER_TEXT")
                    && !pages[0].full_text().contains("FIRST_ONLY_FOOTER_TEXT"),
                "titlePg OFF ({off_xml}) page 1 must not show first header/footer: {}",
                pages[0].full_text()
            );
        }
    }

    for on_xml in ["<w:titlePg/>", r#"<w:titlePg w:val="1"/>"#] {
        let bytes = title_pg_toggle_docx(on_xml)?;
        let doc = Document::open(&bytes)?;
        assert_eq!(rwml::extract_text(&bytes)?, doc.text());
        assert!(doc.text().contains("FIRST_ONLY_HEADER_TEXT"));
        assert!(doc.text().contains("FIRST_ONLY_FOOTER_TEXT"));
        let saved = doc.to_docx();
        let saved_doc_xml = read_zip_part(&saved, "word/document.xml")?;
        assert!(
            saved_doc_xml.contains("<w:titlePg/>")
                && saved_doc_xml.contains(r#"<w:headerReference w:type="first""#)
                && saved_doc_xml.contains(r#"<w:footerReference w:type="first""#),
            "titlePg ON ({on_xml}) lost titlePg/first refs in to_docx(): {saved_doc_xml}"
        );

        #[cfg(feature = "render")]
        {
            let pdf = pdf_inspect::render_doc_pdf(&bytes)?;
            let pages = pdf_inspect::decode_pdf_pages(&pdf)?;
            assert_eq!(pages.len(), 2);
            assert!(
                pages[0].full_text().contains("FIRST_ONLY_HEADER_TEXT")
                    && pages[0].full_text().contains("FIRST_ONLY_FOOTER_TEXT"),
                "titlePg ON ({on_xml}) page 1 must show first header/footer: {}",
                pages[0].full_text()
            );
            assert!(
                pages[1].full_text().contains("DEFAULT_HEADER_TEXT")
                    && pages[1].full_text().contains("DEFAULT_FOOTER_TEXT"),
                "titlePg ON ({on_xml}) page 2 must show default header/footer: {}",
                pages[1].full_text()
            );
        }
    }
    Ok(())
}

fn body_top_level_sequence(doc_xml: &str) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut reader = quick_xml::Reader::from_str(doc_xml);
    let mut in_body = false;
    let mut depth = 0usize;
    let mut seq = Vec::new();
    let mut current_para: Option<String> = None;
    let mut in_text = false;
    loop {
        match reader.read_event()? {
            quick_xml::events::Event::Start(e) => {
                let local = e.local_name();
                if local.as_ref() == b"body" {
                    in_body = true;
                    continue;
                }
                if !in_body {
                    continue;
                }
                depth += 1;
                if depth == 1 {
                    if local.as_ref() == b"p" {
                        current_para = Some(String::new());
                    } else if local.as_ref() == b"tbl" {
                        seq.push("TBL".to_string());
                    }
                } else if current_para.is_some() && local.as_ref() == b"t" {
                    in_text = true;
                }
            }
            quick_xml::events::Event::Empty(e) => {
                let local = e.local_name();
                if in_body && depth == 0 && local.as_ref() == b"p" {
                    seq.push("BLANK".to_string());
                }
            }
            quick_xml::events::Event::Text(t) => {
                if in_text {
                    if let Some(p) = current_para.as_mut() {
                        p.push_str(&t.decode()?);
                    }
                }
            }
            quick_xml::events::Event::End(e) => {
                let local = e.local_name();
                if local.as_ref() == b"body" {
                    break;
                }
                if !in_body {
                    continue;
                }
                if local.as_ref() == b"t" {
                    in_text = false;
                }
                if depth == 1 {
                    if let Some(p) = current_para.take() {
                        let trimmed = p.trim();
                        if trimmed.is_empty() {
                            seq.push("BLANK".to_string());
                        } else {
                            seq.push(format!("P:{trimmed}"));
                        }
                    }
                }
                depth = depth.saturating_sub(1);
            }
            quick_xml::events::Event::Eof => break,
            _ => {}
        }
    }
    Ok(seq)
}

#[test]
fn item118_to_docx_preserves_empty_paragraphs_alongside_footnotes_and_section_resets() -> TestResult
{
    let doc = format!(
        r#"<w:document {W_NS} {R_NS}><w:body>
            <w:p/>
            <w:p><w:r><w:t>FIRST_LINE</w:t></w:r><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r></w:p>
            <w:p/>
            <w:p><w:pPr><w:spacing w:after="240"/></w:pPr></w:p>
            <w:p><w:r><w:t>SECOND_LINE</w:t></w:r></w:p>
            <w:p/>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>CELL</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p/>
            <w:p><w:r><w:t>FINAL_LINE</w:t></w:r></w:p>
            <w:p/>
            <w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/></w:sectPr>
        </w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
        <Relationship Id="rIdH1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
        <Relationship Id="rIdFn" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>
    </Relationships>"#;
    let hdr = format!(r#"<w:hdr {W_NS}><w:p><w:r><w:t>HDR</w:t></w:r></w:p></w:hdr>"#);
    let footnotes = format!(
        r#"<w:footnotes {W_NS}><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t>NOTE_BODY</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let source = docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/_rels/document.xml.rels", rels),
        ("word/document.xml", &doc),
        ("word/header1.xml", &hdr),
        ("word/footnotes.xml", &footnotes),
    ])?;

    let expected = vec![
        "BLANK",
        "P:FIRST_LINE",
        "BLANK",
        "BLANK",
        "P:SECOND_LINE",
        "BLANK",
        "TBL",
        "BLANK",
        "P:FINAL_LINE",
        "BLANK",
    ];
    let saved1 = Document::open(&source)?.to_docx();
    let xml1 = read_zip_part(&saved1, "word/document.xml")?;
    assert_eq!(body_top_level_sequence(&xml1)?, expected);
    assert!(
        xml1.contains(r#"w:after="240""#),
        "styled blank paragraph pPr lost: {xml1}"
    );
    let fn_xml = read_zip_part(&saved1, "word/footnotes.xml")?;
    assert!(
        fn_xml.contains("NOTE_BODY"),
        "footnote lost alongside blank paragraphs"
    );

    // Reopen saved1 and call to_docx() again: count and positions must remain idempotent.
    let reopened = Document::open(&saved1)?;
    assert_eq!(reopened.text(), Document::open(&source)?.text());
    let saved2 = reopened.to_docx();
    let xml2 = read_zip_part(&saved2, "word/document.xml")?;
    assert_eq!(body_top_level_sequence(&xml2)?, expected);
    Ok(())
}
