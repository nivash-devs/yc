use crate::ocr;
use anyhow::{Context, Result, anyhow, bail};
use calamine::{Data, Reader as _, open_workbook_auto};
use image::DynamicImage;
use pdfium_render::prelude::*;
use quick_xml::events::Event;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

/// A piece of a file with the place it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// Page number, for files that have real pages
    pub page: Option<u32>,
    /// Shown to the user, like "Page 3" or "Sheet Sales, rows 2 to 40"
    pub label: String,
    pub text: String,
}

const MAX_FILE: u64 = 200 * 1024 * 1024;
const MAX_XML: u64 = 100 * 1024 * 1024;
/// Target size of one searchable passage, in characters
const PASSAGE: usize = 1000;
const OVERLAP: usize = 150;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Pdf,
    Image,
    Word,
    Slides,
    Sheet,
    Csv,
    Text,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "pdf" => Kind::Pdf,
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" => Kind::Image,
        "docx" => Kind::Word,
        "pptx" => Kind::Slides,
        "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" => Kind::Sheet,
        "csv" | "tsv" => Kind::Csv,
        "txt" | "md" | "markdown" => Kind::Text,
        _ => return None,
    })
}

/// Reads a file and splits it into passages that are small enough to search.
pub fn passages(path: &Path, pdfium: &Path) -> Result<Vec<Section>> {
    let size = path.metadata().context("The file could not be opened")?.len();
    if size > MAX_FILE {
        bail!("The file is bigger than 200 MB");
    }
    let sections = match kind_of(path).context("This file type is not supported")? {
        Kind::Pdf => pdf(path, pdfium)?,
        Kind::Image => vec![Section { page: None, label: "Picture".into(), text: ocr::read(&open_image(path)?)? }],
        Kind::Word => word(path)?,
        Kind::Slides => slides(path)?,
        Kind::Sheet => sheets(path)?,
        Kind::Csv => csv_rows(path)?,
        Kind::Text => vec![Section { page: None, label: String::new(), text: read_text(path)? }],
    };
    Ok(sections.into_iter().flat_map(split).collect())
}

/// How a document starts. Later pages rarely say which contract or client they belong to, the start does.
pub fn opening(path: &Path, sections: &[Section]) -> String {
    let prose = matches!(kind_of(path), Some(Kind::Pdf | Kind::Word | Kind::Slides | Kind::Text));
    match sections {
        [first, _, ..] if prose => {
            let flat: Vec<&str> = first.text.split_whitespace().collect();
            flat.join(" ").chars().take(200).collect()
        }
        _ => String::new(),
    }
}

fn open_image(path: &Path) -> Result<DynamicImage> {
    use image::ImageDecoder;
    let mut decoder = image::ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
    // Phone photos are often stored sideways with a rotation note
    if decoder.total_bytes() > 512 * 1024 * 1024 {
        bail!("The picture is too large");
    }
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}

// ---------- PDF ----------

fn pdfium(library: &Path) -> Result<&'static Pdfium> {
    static PDFIUM: OnceLock<std::result::Result<Pdfium, String>> = OnceLock::new();
    PDFIUM
        .get_or_init(|| Pdfium::bind_to_library(library).map(Pdfium::new).map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow!("The PDF reader could not start. {e}"))
}

fn open_pdf<'a>(path: &Path, library: &Path) -> Result<PdfDocument<'a>> {
    pdfium(library)?.load_pdf_from_file(path, None).map_err(|error| match error {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            anyhow!("The PDF is locked with a password")
        }
        _ => anyhow!("The PDF is damaged or not really a PDF"),
    })
}

fn pdf(path: &Path, library: &Path) -> Result<Vec<Section>> {
    let document = open_pdf(path, library)?;
    let mut sections = Vec::new();
    let mut problem = None;
    for index in 0..document.pages().len() {
        let number = index as u32 + 1;
        // One bad page must not cost the user the rest of the document
        match document.pages().get(index).map_err(|_| anyhow!("Page {number} is damaged")) {
            Ok(page) => {
                let (text, error) = pdf_page(&page);
                problem = problem.or(error);
                sections.push(Section { page: Some(number), label: format!("Page {number}"), text });
            }
            Err(error) => problem = problem.or(Some(error)),
        }
    }
    match problem {
        Some(error) if sections.iter().all(|s| s.text.trim().is_empty()) => Err(error),
        _ => Ok(sections),
    }
}

/// A page's text, and what went wrong if its picture could not be read.
fn pdf_page(page: &PdfPage) -> (String, Option<anyhow::Error>) {
    let letters = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).count();
    let text = page.text().map(|t| characters(&t)).unwrap_or_default();
    // Scans have a picture and little or no real text
    if letters(&text) >= 50 || page.objects().iter().all(|o| o.object_type() == PdfPageObjectType::Text) {
        return (text, None);
    }
    match render(page, 1700).and_then(|picture| ocr::read(&picture)) {
        Ok(read) if letters(&read) > letters(&text) => (read, None),
        Ok(_) => (text, None),
        Err(error) => (text, Some(error)),
    }
}

/// Not `all()`, which selects by position. On rotated pages that cuts text off and glues lines together.
fn characters(text: &PdfPageText) -> String {
    let mut units: Vec<u16> = Vec::new();
    for character in text.chars().iter() {
        let value = character.unicode_value();
        match u16::try_from(value) {
            Ok(unit) => units.push(unit),
            Err(_) => units.extend(char::from_u32(value).unwrap_or(' ').encode_utf16(&mut [0; 2]).iter()),
        }
    }
    String::from_utf16_lossy(&units)
}

fn render(page: &PdfPage, width: i32) -> Result<DynamicImage> {
    // The height cap keeps very long pages from eating all the memory
    let config = PdfRenderConfig::new().set_target_width(width).set_maximum_height(width * 3);
    Ok(page.render_with_config(&config)?.as_image()?)
}

/// A picture of the page or image a passage came from.
pub fn page_picture(path: &Path, page: Option<u32>, library: &Path) -> Result<Vec<u8>> {
    let image = match kind_of(path) {
        Some(Kind::Pdf) => {
            let document = open_pdf(path, library)?;
            let index = page.unwrap_or(1).saturating_sub(1);
            let page = document.pages().get(index as _).map_err(|_| anyhow!("That page is gone"))?;
            render(&page, 1400)?
        }
        Some(Kind::Image) => {
            let image = open_image(path)?;
            if image.width().max(image.height()) > 2000 { image.thumbnail(2000, 2000) } else { image }
        }
        _ => bail!("This file has no picture"),
    };
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(image.to_rgb8()).write_to(&mut out, image::ImageFormat::Jpeg)?;
    Ok(out.into_inner())
}

// ---------- Word and PowerPoint ----------

type Archive = zip::ZipArchive<std::io::BufReader<std::fs::File>>;

fn open_archive(path: &Path) -> Result<Archive> {
    let file = std::io::BufReader::new(std::fs::File::open(path)?);
    zip::ZipArchive::new(file).map_err(|_| anyhow!("The file is damaged or locked with a password"))
}

fn part(archive: &mut Archive, name: &str) -> Result<String> {
    let mut xml = String::new();
    archive.by_name(name)?.take(MAX_XML).read_to_string(&mut xml)?;
    Ok(xml)
}

/// Pulls the readable text out of Word and PowerPoint XML.
fn office_text(xml: &str) -> Result<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = String::new();
    let mut in_text = false;
    let mut skip = 0;
    loop {
        match reader.read_event()? {
            Event::Start(e) => match e.local_name().as_ref() {
                // Old-format copies of content that already appears once
                "Fallback" => skip += 1,
                "t" => in_text = true,
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "Fallback" => skip -= 1,
                "t" => in_text = false,
                "p" if skip == 0 => out.push('\n'),
                "tc" if skip == 0 => {
                    while out.ends_with('\n') {
                        out.pop();
                    }
                    out.push_str(" | ");
                }
                "tr" if skip == 0 => out.push('\n'),
                _ => {}
            },
            Event::Empty(e) if skip == 0 => match e.local_name().as_ref() {
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                _ => {}
            },
            Event::Text(e) if in_text && skip == 0 => out.push_str(&e.xml10_content()),
            Event::GeneralRef(e) if in_text && skip == 0 => match e.resolve_char_ref()? {
                Some(c) => out.push(c),
                None => out.push_str(match e.xml10_content().as_ref() {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                }),
            },
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

fn word(path: &Path) -> Result<Vec<Section>> {
    let mut archive = open_archive(path)?;
    let xml = part(&mut archive, "word/document.xml").context("This is not a normal Word file")?;
    Ok(vec![Section { page: None, label: String::new(), text: office_text(&xml)? }])
}

/// Every value of `attribute` on tags called `tag`, with a second attribute next to it.
fn attributes(xml: &str, tag: &str, first: &str, second: &str) -> Result<Vec<(String, String)>> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == tag => {
                let mut pair = (String::new(), String::new());
                for attribute in e.attributes().flatten() {
                    let value = attribute.value.to_string();
                    if attribute.key.as_ref() == first {
                        pair.0 = value;
                    } else if attribute.key.as_ref() == second {
                        pair.1 = value;
                    }
                }
                found.push(pair);
            }
            Event::Eof => return Ok(found),
            _ => {}
        }
    }
}

fn slides(path: &Path) -> Result<Vec<Section>> {
    let mut archive = open_archive(path)?;
    let deck = part(&mut archive, "ppt/presentation.xml").context("This is not a normal PowerPoint file")?;
    let links = part(&mut archive, "ppt/_rels/presentation.xml.rels")?;
    let targets: HashMap<String, String> = attributes(&links, "Relationship", "Id", "Target")?.into_iter().collect();
    let mut sections = Vec::new();
    // File names do not follow the slide order, the deck's own list does
    for (index, (id, _)) in attributes(&deck, "sldId", "r:id", "")?.into_iter().enumerate() {
        let Some(target) = targets.get(&id) else { continue };
        let name = match target.strip_prefix('/') {
            Some(absolute) => absolute.to_string(),
            None => format!("ppt/{target}"),
        };
        let number = index as u32 + 1;
        let text = office_text(&part(&mut archive, &name)?)?;
        sections.push(Section { page: Some(number), label: format!("Slide {number}"), text });
    }
    Ok(sections)
}

// ---------- Spreadsheets and text ----------

fn cell(data: &Data) -> String {
    match data {
        Data::Empty => String::new(),
        Data::DateTime(value) if value.is_datetime() => match value.as_datetime() {
            Some(d) if d.time() == chrono::NaiveTime::MIN => d.format("%d %b %Y").to_string(),
            Some(d) => d.format("%d %b %Y %H:%M").to_string(),
            None => data.to_string(),
        },
        // Hides noise like 1180.0000000000002, but never touches long numbers such as phone numbers
        Data::Float(value) if value.fract() != 0.0 && value.abs() < 1e9 => ((value * 1e6).round() / 1e6).to_string(),
        Data::Float(value) => value.to_string(),
        other => other.to_string().trim().replace(['\n', '\r'], " "),
    }
}

/// Groups rows into passages and repeats the header row, so every number keeps its column name.
fn table(rows: impl Iterator<Item = (u32, Vec<String>)>, name: &str) -> Vec<Section> {
    let section = |header: &str, body: &str, first: u32, last: u32| Section {
        page: None,
        label: format!("{name}rows {first} to {last}"),
        text: format!("{header}\n{body}"),
    };
    let mut sections = Vec::new();
    let mut header = String::new();
    let mut body = String::new();
    let (mut first, mut last) = (0, 0);
    for (number, cells) in rows {
        let filled = cells.iter().filter(|c| !c.is_empty()).count();
        if filled == 0 {
            continue;
        }
        let line = cells.join(" | ").trim_end_matches([' ', '|']).to_string();
        // Titles above a table have one cell, a real header has more
        let is_header = header.is_empty() && filled > 1 && line.chars().count() <= PASSAGE / 2;
        if is_header {
            header = line.clone();
        }
        if !body.is_empty() && header.chars().count() + body.chars().count() + line.chars().count() > PASSAGE {
            sections.push(section(&header, &body, first, last));
            body.clear();
        }
        if body.is_empty() {
            first = number;
        }
        last = number;
        if !is_header {
            body.push_str(&line);
            body.push('\n');
        }
    }
    if !body.is_empty() || (sections.is_empty() && !header.is_empty()) {
        sections.push(section(&header, &body, first, last));
    }
    sections
}

fn sheets(path: &Path) -> Result<Vec<Section>> {
    let mut book = open_workbook_auto(path).map_err(|_| anyhow!("The spreadsheet is damaged or locked"))?;
    let mut sections = Vec::new();
    for name in book.sheet_names().to_vec() {
        let Ok(range) = book.worksheet_range(&name) else { continue };
        let start = range.start().map_or(0, |(row, _)| row);
        let rows = range.rows().enumerate().map(|(i, row)| (start + i as u32 + 1, row.iter().map(cell).collect()));
        sections.extend(table(rows, &format!("Sheet {name}, ")));
    }
    Ok(sections)
}

fn csv_rows(path: &Path) -> Result<Vec<Section>> {
    let text = read_text(path)?;
    let tabs = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tsv"));
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(if tabs { b'\t' } else { b',' })
        .from_reader(text.as_bytes());
    let rows = reader.records().flatten().map(|record| {
        let line = record.position().map_or(1, |p| p.line()) as u32;
        (line, record.iter().map(|c| c.trim().replace('\n', " ")).collect())
    });
    let mut sections = table(rows, "");
    for section in &mut sections {
        section.label = section.label.replacen("rows", "Rows", 1);
    }
    Ok(sections)
}

fn read_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(&bytes) {
        return Ok(encoding.decode(&bytes).0.into_owned());
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => encoding_rs::WINDOWS_1252.decode(error.as_bytes()).0.into_owned(),
    })
}

// ---------- Splitting ----------

fn clean(text: &str) -> String {
    let joined = join_hyphens(&text.replace("\r\n", "\n"));
    let mut out = String::with_capacity(joined.len());
    let mut blank = 0;
    for line in joined.split(['\n', '\r']) {
        let line = line.replace(['\u{ad}', '\u{feff}', '\0'], "");
        let line = line.trim();
        blank = if line.is_empty() { blank + 1 } else { 0 };
        if blank < 2 {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_string()
}

/// PDFs mark a hyphen at the end of a line with \u{2}. Puts broken words together, keeps ranges like 2024-25.
fn join_hyphens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '\u{2}' {
            out.push(c);
            continue;
        }
        while rest.next_if_eq(&'\n').is_some() {}
        if !(out.ends_with(char::is_lowercase) && rest.peek().is_some_and(|next| next.is_lowercase())) {
            out.push('-');
        }
    }
    out
}

fn split(section: Section) -> Vec<Section> {
    let text: Vec<char> = clean(&section.text).chars().collect();
    if !text.iter().any(|c| c.is_alphanumeric()) {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let mut start = 0;
    // A little slack avoids a tiny leftover passage at the end
    while text.len() - start > PASSAGE + PASSAGE / 4 {
        let end = break_point(&text, start + PASSAGE / 2, start + PASSAGE);
        parts.push(text[start..end].iter().collect::<String>());
        let back = end.saturating_sub(OVERLAP).max(start + 1);
        start = (back..end).find(|i| text[i - 1].is_whitespace()).unwrap_or(end);
    }
    parts.push(text[start..].iter().collect());
    parts
        .into_iter()
        .map(|text| Section { page: section.page, label: section.label.clone(), text: text.trim().to_string() })
        .filter(|s| !s.text.is_empty())
        .collect()
}

/// The best place to cut between `low` and `high`: paragraph, line, sentence, then word.
fn break_point(text: &[char], low: usize, high: usize) -> usize {
    let find = |ok: &dyn Fn(usize) -> bool| (low..high).rev().find(|i| ok(*i)).map(|i| i + 1);
    find(&|i| text[i] == '\n' && text[i - 1] == '\n')
        .or_else(|| find(&|i| text[i] == '\n'))
        .or_else(|| find(&|i| text[i] == ' ' && matches!(text[i - 1], '.' | '?' | '!' | '।')))
        .or_else(|| find(&|i| text[i].is_whitespace()))
        .unwrap_or(high)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_broken_across_lines_are_joined() {
        assert_eq!(clean("an imple\u{2}mentation of the agree\u{2}\r\nment"), "an implementation of the agreement");
        assert_eq!(clean("year 2024\u{2}25, FB\u{2}\n1041"), "year 2024-25, FB-1041");
    }
}
