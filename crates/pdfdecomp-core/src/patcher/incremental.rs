use std::collections::BTreeMap;
use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, StringFormat};

use crate::error::{PdfDecompError, Result};
use crate::ir::DocumentIR;
use crate::parser::cmap::build_tounicode_cmap;

#[derive(Debug, Clone)]
pub struct NewFontSpec {
    pub resource_name: String,
    pub base_font: String,
    pub subset_bytes: Vec<u8>,
    pub char_to_gid: BTreeMap<char, u16>,
    pub widths_1000: Vec<f32>,
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub bbox: [f32; 4],
}

fn name(s: &str) -> Object {
    Object::Name(s.as_bytes().to_vec())
}

fn int(i: i64) -> Object {
    Object::Integer(i)
}

fn real(f: f32) -> Object {
    Object::Real(f as f64)
}

fn arr(items: Vec<Object>) -> Object {
    Object::Array(items)
}

fn literal(s: &str) -> Object {
    Object::String(s.as_bytes().to_vec(), StringFormat::Literal)
}

fn compress_zlib(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(data)
        .map_err(|e| PdfDecompError::Patch(format!("zlib write: {e}")))?;
    encoder
        .finish()
        .map_err(|e| PdfDecompError::Patch(format!("zlib finish: {e}")))
}

/// Append a new Type0/CIDFontType2 font with an embedded TrueType subset and a
/// ToUnicode CMap to the incremental document, then register it in the page's
/// `/Resources /Font` dictionary.
pub fn add_fallback_font(
    inc: &mut IncrementalDocument,
    page_id: ObjectId,
    spec: &NewFontSpec,
) -> Result<ObjectId> {
    let mut file_dict = Dictionary::new();
    file_dict.set("Length1", int(spec.subset_bytes.len() as i64));
    let font_file_stream = Stream::new(file_dict, spec.subset_bytes.clone()).with_compression(false);
    let font_file_id = inc.new_document.add_object(font_file_stream);

    let mut descriptor = Dictionary::new();
    descriptor.set("Type", name("FontDescriptor"));
    descriptor.set("FontName", name(&spec.base_font));
    descriptor.set("Flags", int(4));
    descriptor.set(
        "FontBBox",
        arr(vec![
            int(spec.bbox[0].round() as i64),
            int(spec.bbox[1].round() as i64),
            int(spec.bbox[2].round() as i64),
            int(spec.bbox[3].round() as i64),
        ]),
    );
    descriptor.set("ItalicAngle", int(0));
    descriptor.set("Ascent", real(spec.ascent));
    descriptor.set("Descent", real(spec.descent));
    descriptor.set("CapHeight", real(spec.cap_height));
    descriptor.set("StemV", int(80));
    descriptor.set("FontFile2", Object::Reference(font_file_id));
    let descriptor_id = inc.new_document.add_object(descriptor);

    let mut cid_system_info = Dictionary::new();
    cid_system_info.set("Registry", literal("Adobe"));
    cid_system_info.set("Ordering", literal("Identity"));
    cid_system_info.set("Supplement", int(0));

    let mut cid_font = Dictionary::new();
    cid_font.set("Type", name("Font"));
    cid_font.set("Subtype", name("CIDFontType2"));
    cid_font.set("BaseFont", name(&spec.base_font));
    cid_font.set("CIDSystemInfo", Object::Dictionary(cid_system_info));
    cid_font.set("FontDescriptor", Object::Reference(descriptor_id));
    cid_font.set("DW", int(1000));
    cid_font.set("CIDToGIDMap", name("Identity"));
    if spec.widths_1000.len() > 1 {
        let widths: Vec<Object> = spec.widths_1000[1..]
            .iter()
            .map(|w| real(*w))
            .collect();
        cid_font.set("W", arr(vec![int(1), arr(widths)]));
    }
    let cid_font_id = inc.new_document.add_object(cid_font);

    let mut entries: Vec<(u16, char)> = spec
        .char_to_gid
        .iter()
        .map(|(ch, gid)| (*gid, *ch))
        .collect();
    entries.sort_by_key(|(gid, _)| *gid);
    entries.dedup_by_key(|(gid, _)| *gid);
    let cmap = build_tounicode_cmap(&entries);
    let tounicode_stream = Stream::new(Dictionary::new(), cmap.into_bytes()).with_compression(false);
    let tounicode_id = inc.new_document.add_object(tounicode_stream);

    let mut type0 = Dictionary::new();
    type0.set("Type", name("Font"));
    type0.set("Subtype", name("Type0"));
    type0.set("BaseFont", name(&spec.base_font));
    type0.set("Encoding", name("Identity-H"));
    type0.set("DescendantFonts", arr(vec![Object::Reference(cid_font_id)]));
    type0.set("ToUnicode", Object::Reference(tounicode_id));
    let type0_id = inc.new_document.add_object(type0);

    add_font_resource(inc, page_id, &spec.resource_name, type0_id)?;
    Ok(type0_id)
}

fn add_font_resource(
    inc: &mut IncrementalDocument,
    page_id: ObjectId,
    resource_name: &str,
    font_id: ObjectId,
) -> Result<()> {
    let font_ref_id = {
        let resources = inc.get_or_create_resources(page_id)?;
        resources
            .as_dict()
            .ok()
            .and_then(|d| d.get(b"Font").ok())
            .and_then(|o| match o {
                Object::Reference(id) => Some(*id),
                _ => None,
            })
    };
    let referenced = font_ref_id.and_then(|id| {
        inc.new_document
            .get_dictionary(id)
            .ok()
            .or_else(|| inc.get_prev_documents().get_dictionary(id).ok())
            .cloned()
    });
    let resources = inc.get_or_create_resources(page_id)?;
    let res_dict = resources
        .as_dict_mut()
        .map_err(|e| PdfDecompError::Patch(format!("page resources: {e}")))?;
    let mut font_dict = match res_dict.get(b"Font") {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => referenced.unwrap_or_default(),
    };
    font_dict.set(resource_name, Object::Reference(font_id));
    res_dict.set("Font", Object::Dictionary(font_dict));
    Ok(())
}

/// Write a new page content stream and return the complete incrementally-updated PDF.
pub fn apply_incremental(
    ir: &DocumentIR,
    page_index: u32,
    new_content: &[u8],
    new_font: Option<&NewFontSpec>,
) -> Result<Vec<u8>> {
    if ir.encrypted {
        return Err(PdfDecompError::Encrypted);
    }
    let page = ir
        .page(page_index)
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let page_id = page.page_object_id;
    let doc = Document::load_mem(&ir.source_bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("reload source PDF: {e}")))?;
    let mut inc = IncrementalDocument::create_from(ir.source_bytes.clone(), doc);

    if let Some(spec) = new_font {
        add_fallback_font(&mut inc, page_id, spec)?;
    }

    inc.opt_clone_object_to_new_document(page_id)?;
    let compressed = compress_zlib(new_content)?;
    let mut stream_dict = Dictionary::new();
    stream_dict.set("Filter", name("FlateDecode"));
    let stream = Stream::new(stream_dict, compressed).with_compression(false);
    let content_id = inc.new_document.add_object(stream);
    let page_dict = inc
        .new_document
        .get_dictionary_mut(page_id)
        .map_err(|e| PdfDecompError::Patch(format!("page dict: {e}")))?;
    page_dict.set("Contents", Object::Reference(content_id));

    let mut out = Vec::new();
    inc.save_to(&mut out)
        .map_err(|e| PdfDecompError::Patch(format!("incremental save: {e}")))?;
    Ok(out)
}

/// Replace the largest image XObject on a page with a new RGB raster, writing
/// an incremental update. Used to persist scanned-page inpainting edits.
pub fn replace_page_image(
    ir: &DocumentIR,
    page_index: u32,
    rgb: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<u8>> {
    if ir.encrypted {
        return Err(PdfDecompError::Encrypted);
    }
    let page = ir
        .page(page_index)
        .ok_or(PdfDecompError::PageNotFound(page_index))?;
    let page_id = page.page_object_id;
    let doc = Document::load_mem(&ir.source_bytes)
        .map_err(|e| PdfDecompError::Pdf(format!("reload source PDF: {e}")))?;
    let images = doc
        .get_page_images(page_id)
        .map_err(|e| PdfDecompError::Pdf(format!("get_page_images: {e}")))?;
    let image = images
        .into_iter()
        .max_by_key(|i| (i.width as u64) * (i.height as u64))
        .ok_or_else(|| PdfDecompError::Scanner("page has no image XObject".into()))?;
    let image_id = image.id;
    let expected = (width as usize) * (height as usize) * 3;
    if rgb.len() < expected {
        return Err(PdfDecompError::Scanner(format!(
            "image buffer too small: {} < {expected}",
            rgb.len()
        )));
    }
    let mut inc = IncrementalDocument::create_from(ir.source_bytes.clone(), doc);
    inc.opt_clone_object_to_new_document(image_id)?;
    let compressed = compress_zlib(&rgb[..expected])?;
    let object = inc
        .new_document
        .get_object_mut(image_id)
        .map_err(|e| PdfDecompError::Patch(format!("image object: {e}")))?;
    let stream = object
        .as_stream_mut()
        .map_err(|e| PdfDecompError::Patch(format!("image stream: {e}")))?;
    stream.dict.set("Width", int(width as i64));
    stream.dict.set("Height", int(height as i64));
    stream.dict.set("ColorSpace", name("DeviceRGB"));
    stream.dict.set("BitsPerComponent", int(8));
    stream.dict.set("Filter", name("FlateDecode"));
    stream.dict.set("Length", int(compressed.len() as i64));
    stream.dict.remove(b"DecodeParms");
    stream.dict.remove(b"SMask");
    stream.dict.remove(b"Mask");
    stream.content = compressed;
    stream.allows_compression = false;
    let mut out = Vec::new();
    inc.save_to(&mut out)
        .map_err(|e| PdfDecompError::Patch(format!("incremental save: {e}")))?;
    Ok(out)
}
