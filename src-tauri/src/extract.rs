use crate::ocr;
use anyhow::{Context, Result, anyhow, bail};
use calamine::{Data, Ods, Reader as _, Xls, Xlsb, Xlsx, open_workbook};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use image::DynamicImage;
use ocr::Piece;
use pdfium_render::prelude::*;
use quick_xml::events::{BytesRef, BytesStart, Event};
use std::collections::{HashMap, HashSet};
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
/// Plain text this long is a log or a data dump, not something people ask about
const MAX_TEXT: u64 = 50 * 1024 * 1024;
const MAX_XML: u64 = 100 * 1024 * 1024;
/// What an office file may unpack to. Real ones stay far below, zip bombs do not.
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
const MAX_CELLS: usize = 2_000_000;
/// Target size of one searchable passage, in characters
const PASSAGE: usize = 1000;
const OVERLAP: usize = 150;
/// Marks a line as a heading until the text is split
const HEADING: char = '\u{1}';

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Pdf,
    Image,
    Word,
    OldWord,
    OpenText,
    Rtf,
    Slides,
    Sheet,
    Csv,
    Text,
    Html,
    Mail,
    Chat,
    ChatList,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "pdf" => Kind::Pdf,
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" => Kind::Image,
        "docx" | "docm" => Kind::Word,
        "doc" => Kind::OldWord,
        "odt" => Kind::OpenText,
        "rtf" => Kind::Rtf,
        "pptx" | "pptm" | "ppsx" => Kind::Slides,
        "xlsx" | "xlsm" | "xls" | "xlsb" | "ods" => Kind::Sheet,
        "csv" | "tsv" => Kind::Csv,
        "txt" | "md" | "markdown" => Kind::Text,
        "html" | "htm" => Kind::Html,
        "eml" => Kind::Mail,
        // Other zip files are not documents
        "zip" if chat_name(path).is_some() => Kind::Chat,
        // What Telegram and Instagram call the chats they hand out
        "json" if is_chat_list(path) => Kind::ChatList,
        _ => return None,
    })
}

/// What the file really is. Banks send web pages called .xls, and people rename files.
fn real_kind(path: &Path) -> Result<Kind> {
    let named = kind_of(path).context("This file type is not supported")?;
    if matches!(named, Kind::Csv | Kind::Text | Kind::Html | Kind::Mail | Kind::Chat | Kind::ChatList) {
        return Ok(named);
    }
    let mut start = Vec::new();
    std::fs::File::open(path)?.take(4096).read_to_end(&mut start)?;
    if start.is_empty() {
        bail!("The file is empty");
    }
    if start.windows(5).take(1024).any(|w| w == b"%PDF-") {
        return Ok(Kind::Pdf);
    }
    if start.starts_with(b"PK") {
        // A cut off zip has no list of names, its own reader explains that
        let Ok(archive) = open_archive(path) else { return Ok(named) };
        let names = names(&archive);
        let has = |folder: &str| names.iter().any(|name| name.starts_with(folder));
        return Ok(match () {
            _ if has("word/") => Kind::Word,
            _ if has("ppt/") => Kind::Slides,
            _ if has("xl/") => Kind::Sheet,
            _ => named,
        });
    }
    if start.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        let file = cfb::open(path).map_err(|_| anyhow!("The file is damaged"))?;
        return match () {
            _ if file.exists("/EncryptedPackage") => bail!("The file is locked with a password"),
            _ if file.exists("/WordDocument") => Ok(Kind::OldWord),
            _ if file.exists("/Workbook") || file.exists("/Book") => Ok(Kind::Sheet),
            _ => bail!("This old file format cannot be read. Save it in the newer format first"),
        };
    }
    if start.starts_with(b"{\\rtf") {
        return Ok(Kind::Rtf);
    }
    if image::guess_format(&start).is_ok() {
        return Ok(Kind::Image);
    }
    if matches!(named, Kind::Word | Kind::OldWord | Kind::Sheet) {
        let text = decode(&start).trim_start().to_ascii_lowercase();
        let old = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("doc") || e.eq_ignore_ascii_case("xls"));
        let web = ["<html", "<!doctype html", "<table", "<head", "<meta", "<style", "<?xml", "<div"];
        return Ok(match () {
            _ if text.starts_with("mime-version") => Kind::Mail,
            _ if web.iter().any(|tag| text.starts_with(tag)) => Kind::Html,
            _ if text.contains('\0') || !old => named,
            _ if named == Kind::Sheet => Kind::Csv,
            _ => Kind::Text,
        });
    }
    Ok(named)
}

/// Reads a file and splits it into passages that are small enough to search.
pub fn passages(path: &Path, pdfium: &Path) -> Result<Vec<Section>> {
    let size = path.metadata().context("The file could not be opened")?.len();
    if size > MAX_FILE {
        bail!("The file is bigger than 200 MB");
    }
    let whole = |text: String| vec![Section { page: None, label: String::new(), text }];
    let sections = match real_kind(path)? {
        Kind::Pdf => pdf(path, pdfium)?,
        Kind::Image => {
            vec![Section { page: None, label: "Picture".into(), text: picture_text(&open_image(path)?)? }]
        }
        Kind::Word => whole(word(path)?),
        Kind::OldWord => whole(old_word(path)?),
        Kind::OpenText => whole(open_text(path)?),
        Kind::Rtf => whole(rtf(&std::fs::read(path)?)),
        Kind::Slides => slides(path)?,
        Kind::Sheet => sheets(path)?,
        Kind::Csv => csv_rows(path)?,
        Kind::Text => {
            let text = read_text(path)?;
            match chat(&text, &chat_name(path).unwrap_or_default()) {
                Some(messages) => messages,
                None => whole(mark_headings(path, text)),
            }
        }
        Kind::Html => whole(html(&read_text(path)?)),
        Kind::Mail => whole(mail(&std::fs::read(path)?)?),
        Kind::Chat => zipped_chat(path)?,
        Kind::ChatList => chat_list(&read_text(path)?)?,
    };
    Ok(sections.into_iter().flat_map(split).collect())
}

/// How a document starts. Later pages rarely say which contract or client they belong to, the start does.
pub fn opening(path: &Path, sections: &[Section]) -> String {
    let prose = !matches!(kind_of(path), None | Some(Kind::Image | Kind::Sheet | Kind::Csv | Kind::Chat | Kind::ChatList));
    match sections {
        // Every part of a chat already says whose it is
        [first, _, ..] if prose && !first.text.starts_with(CHAT) => {
            let flat: Vec<&str> = first.text.split_whitespace().collect();
            flat.join(" ").chars().take(200).collect()
        }
        _ => String::new(),
    }
}

fn open_image(path: &Path) -> Result<DynamicImage> {
    decode_image(image::ImageReader::open(path)?)
}

fn decode_image<R: std::io::BufRead + std::io::Seek>(reader: image::ImageReader<R>) -> Result<DynamicImage> {
    use image::ImageDecoder;
    let damaged = "The picture is damaged";
    let mut decoder = reader.with_guessed_format()?.into_decoder().ok().context(damaged)?;
    // Phone photos are often stored sideways with a rotation note
    if decoder.total_bytes() > 512 * 1024 * 1024 {
        bail!("The picture is too large");
    }
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder).ok().context(damaged)?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Reads a picture. Scans that lie on their side come out as a few stray letters, so those get turned.
fn picture_text(image: &DynamicImage) -> Result<String> {
    let text = layout(ocr::read(image)?);
    let count = letters(&text);
    // Photos without any text at all are common and not worth three more tries
    if !(1..100).contains(&count) {
        return Ok(text);
    }
    let mut best = text;
    for turned in [image.rotate90(), image.rotate270(), image.rotate180()] {
        let text = layout(ocr::read(&turned)?);
        if letters(&text) > letters(&best).max(count * 7 / 5) {
            best = text;
        }
    }
    Ok(best)
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

fn has_digit(text: &str) -> bool {
    text.contains(|c: char| c.is_numeric())
}

/// Short and mostly digits, like an amount, a date or a number of something.
fn is_value(text: &str) -> bool {
    let digits = text.chars().filter(|c| c.is_numeric()).count();
    digits > 0 && digits * 3 >= letters(text) && text.chars().count() <= 22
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
    drop_repeats(&mut sections);
    match problem {
        Some(error) if sections.iter().all(|s| s.text.trim().is_empty()) => Err(error),
        _ => Ok(sections),
    }
}

/// A page's text, and what went wrong if its picture could not be read.
fn pdf_page(page: &PdfPage) -> (String, Option<anyhow::Error>) {
    let text = page.text().map(|t| pdf_text(&t)).unwrap_or_default();
    // Some fonts do not say which letters they show, then only the picture can be read
    let unknown = text.chars().filter(|c| matches!(c, '\u{fffd}' | '\u{e000}'..='\u{f8ff}')).count();
    let known = if unknown * 3 > letters(&text) { 0 } else { letters(&text) };
    let scan = match known {
        // Scans have a picture and little or no real text
        0..50 => page.objects().iter().any(|o| o.object_type() != PdfPageObjectType::Text),
        // A stamp or a digital signature on top of a scan
        50..300 => page.objects().iter().any(|o| covers(&o, page)),
        _ => false,
    };
    if !scan {
        return (text, None);
    }
    match render(page, 1700).and_then(|picture| picture_text(&picture)) {
        // The stamp itself is exact, the picture of it is not
        Ok(read) if letters(&read) > known && known >= 50 => (format!("{read}\n\n{text}"), None),
        Ok(read) if letters(&read) > known => (read, None),
        Ok(_) => (text, None),
        Err(error) => (text, Some(error)),
    }
}

/// Whether this is a picture as big as the page.
fn covers(object: &PdfPageObject, page: &PdfPage) -> bool {
    object.object_type() == PdfPageObjectType::Image
        && object.bounds().is_ok_and(|b| {
            b.width().value * b.height().value > 0.6 * page.width().value * page.height().value
        })
}

/// The text of a page, with every letter's place used to keep rows and columns apart.
fn pdf_text(text: &PdfPageText) -> String {
    // One set for each way text can be turned, and one for slanted stamps
    let mut sides: [Vec<Piece>; 5] = Default::default();
    let mut units: Vec<u16> = Vec::new();
    let mut open: Option<Run> = None;
    let mut space = Space::None;
    for character in text.chars().iter() {
        let value = character.unicode_value();
        if matches!(value, 9 | 10 | 13 | 32 | 160) {
            // Some spaces are in the file, others are only guessed from a gap
            if space != Space::Real {
                space = if character.is_generated().unwrap_or(true) { Space::Guessed } else { Space::Real };
            }
            continue;
        }
        if let Ok(bounds) = character.loose_bounds() {
            // Asking for the angle of every letter is slow, so only do it where a run ends
            let goes_on = open.as_mut().is_some_and(|run| run.take(&bounds, &space));
            if !goes_on {
                if let Some(run) = open.replace(Run::new(&character, &bounds)) {
                    sides[run.side].push(Piece { text: String::from_utf16_lossy(&units), ..run.piece });
                }
                units.clear();
            }
        }
        if std::mem::replace(&mut space, Space::None) != Space::None && !units.is_empty() {
            units.push(32);
        }
        match u16::try_from(value) {
            Ok(0) => units.push(0xfffd),
            Ok(unit) => units.push(unit),
            Err(_) => units.extend(char::from_u32(value).unwrap_or(' ').encode_utf16(&mut [0; 2]).iter()),
        }
    }
    if let Some(run) = open {
        sides[run.side].push(Piece { text: String::from_utf16_lossy(&units), ..run.piece });
    }
    let slanted: Vec<String> = std::mem::take(&mut sides[SLANTED]).into_iter().map(|p| p.text).collect();
    // Notes along the edge come after the page itself
    sides.sort_by_key(|side| std::cmp::Reverse(side.iter().map(|p| p.text.len()).sum::<usize>()));
    let mut parts: Vec<String> = sides.into_iter().map(layout).collect();
    parts.push(slanted.join("\n"));
    parts.retain(|part| !part.is_empty());
    parts.join("\n\n")
}

#[derive(PartialEq)]
enum Space {
    None,
    Guessed,
    Real,
}

const SLANTED: usize = 4;

/// Letters that follow each other on one line.
struct Run {
    /// How many quarter turns the text is rotated
    side: usize,
    piece: Piece,
    /// The lower edge of the letters
    bottom: f32,
}

impl Run {
    fn new(first: &PdfPageTextChar, bounds: &PdfRect) -> Self {
        let degrees = first.angle_degrees().unwrap_or(0.0);
        let turns = (degrees / 90.0).round();
        let side = if (degrees - turns * 90.0).abs() > 10.0 { SLANTED } else { (turns as i32).rem_euclid(4) as usize };
        let (left, right, bottom, mut height) = Self::place(side, bounds);
        if height < 2.0 {
            height = first.scaled_font_size().value.max(4.0);
        }
        let y = first.origin().map_or(bottom, |(x, y)| Self::turn(side, x.value, y.value).1);
        Run { side, piece: Piece { text: String::new(), left, right, y, height }, bottom }
    }

    /// Turns the page so that the text runs from left to right and downwards.
    fn turn(side: usize, x: f32, y: f32) -> (f32, f32) {
        match side {
            1 => (y, x),
            2 => (-x, y),
            3 => (-y, -x),
            _ => (x, -y),
        }
    }

    fn place(side: usize, bounds: &PdfRect) -> (f32, f32, f32, f32) {
        let (a, b) = Self::turn(side, bounds.left().value, bounds.bottom().value);
        let (c, d) = Self::turn(side, bounds.right().value, bounds.top().value);
        (a.min(c), a.max(c), b.max(d), (b - d).abs())
    }

    /// Adds the next letter if it belongs to this run. A wide gap starts a new column.
    fn take(&mut self, bounds: &PdfRect, space: &Space) -> bool {
        let (left, right, bottom, height) = Self::place(self.side, bounds);
        let height = self.piece.height.max(height);
        let widest = if *space == Space::Guessed { 0.55 } else { 1.0 };
        let ahead = (-1.5 * height..widest * height).contains(&(left - self.piece.right));
        // Arabic and Urdu run the other way
        let back = (-0.5 * height..0.5 * height).contains(&(self.piece.left - right));
        let goes_on = self.side == SLANTED || (bottom - self.bottom).abs() < 0.5 * height && (ahead || back);
        if goes_on {
            self.piece.left = self.piece.left.min(left);
            self.piece.right = self.piece.right.max(right);
        }
        goes_on
    }
}

/// Headers and footers that come back on every page drown what the page is about. The first one stays.
fn drop_repeats(pages: &mut [Section]) {
    if pages.len() < 3 {
        return;
    }
    // The lines at both ends of a page, with the page number taken out
    let edges = |page: &Section| {
        let lines: Vec<(usize, &str)> = page.text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()).collect();
        let count = lines.len();
        let number = page.page.unwrap_or(0).to_string();
        let ends = lines.into_iter().enumerate().filter(move |(i, _)| *i < 2 || i + 2 >= count);
        ends.filter_map(|(_, (index, line))| {
            let cells: Vec<&str> = line.split(" | ").collect();
            // Totals and column names look alike on every page too, but they are what people ask about
            let table = cells.len() > 1 && cells.last().is_some_and(|c| is_value(c) && *c != number)
                || cells.len() > 2 && !has_digit(line);
            // On the last page both numbers in "4 of 4" are the same, the second one stays
            let mut words: Vec<&str> = line.split_whitespace().collect();
            if let Some(place) = words.iter().position(|w| *w == number) {
                words[place] = "#";
            }
            (!table).then(|| (index, words.join(" ")))
        })
        .collect::<Vec<_>>()
    };
    let all: Vec<Vec<(usize, String)>> = pages.iter().map(edges).collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for page in &all {
        for line in page.iter().map(|(_, line)| line.as_str()).collect::<HashSet<_>>() {
            *counts.entry(line).or_default() += 1;
        }
    }
    let often = (pages.len() * 3).div_ceil(5).max(3);
    let mut seen = HashSet::new();
    for (page, edges) in pages.iter_mut().zip(&all) {
        let extra: Vec<usize> = edges
            .iter()
            .filter(|(_, line)| counts[line.as_str()] >= often && !seen.insert(line.as_str()))
            .map(|(index, _)| *index)
            .collect();
        if !extra.is_empty() {
            let kept = page.text.lines().enumerate().filter(|(i, _)| !extra.contains(i)).map(|(_, line)| line);
            page.text = kept.collect::<Vec<_>>().join("\n");
        }
    }
}

fn render(page: &PdfPage, width: i32) -> Result<DynamicImage> {
    // The height cap keeps very long pages from eating all the memory
    let config = PdfRenderConfig::new().set_target_width(width).set_maximum_height(width * 3);
    Ok(page.render_with_config(&config)?.as_image()?)
}

/// A picture of the page or image a passage came from, at most `longest` on its longer side.
pub fn page_picture(path: &Path, page: Option<u32>, longest: u32, library: &Path) -> Result<Vec<u8>> {
    let image = match real_kind(path)? {
        Kind::Pdf => {
            let document = open_pdf(path, library)?;
            let index = page.unwrap_or(1).saturating_sub(1);
            let page = document.pages().get(index as _).map_err(|_| anyhow!("That page is gone"))?;
            render(&page, longest.min(1400) as i32)?
        }
        Kind::Image => {
            let image = open_image(path)?;
            if image.width().max(image.height()) > longest { image.thumbnail(longest, longest) } else { image }
        }
        _ => bail!("This file has no picture"),
    };
    as_jpeg(image)
}

/// A picture that came as bytes, as a JPEG that is not longer than `longest`.
pub fn smaller_picture(bytes: &[u8], longest: u32) -> Result<Vec<u8>> {
    let image = decode_image(image::ImageReader::new(std::io::Cursor::new(bytes)))?;
    as_jpeg(if image.width().max(image.height()) > longest { image.thumbnail(longest, longest) } else { image })
}

fn as_jpeg(image: DynamicImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(on_white(image)).write_to(&mut out, image::ImageFormat::Jpeg)?;
    Ok(out.into_inner())
}

/// JPEG has no see-through parts. Dropping them would turn most logos black.
fn on_white(image: DynamicImage) -> image::RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let image = image.into_rgba8();
    image::RgbImage::from_fn(image.width(), image.height(), |x, y| {
        let [r, g, b, a] = image.get_pixel(x, y).0.map(u32::from);
        image::Rgb([r, g, b].map(|c| ((c * a + 255 * (255 - a)) / 255) as u8))
    })
}

// ---------- Page layout ----------

/// Lines that stand right below each other, like a paragraph or a table cell.
struct Block {
    lines: Vec<Piece>,
    left: f32,
    right: f32,
}

impl Block {
    fn new(line: Piece) -> Self {
        Block { left: line.left, right: line.right, lines: vec![line] }
    }

    fn top(&self) -> f32 {
        self.lines[0].y
    }

    fn bottom(&self) -> f32 {
        self.lines[self.lines.len() - 1].y
    }

    /// The whole block as one table cell.
    fn cell(self) -> Piece {
        let first = &self.lines[0];
        let (y, height) = (first.y, first.height);
        let text = self.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        Piece { text, left: self.left, right: self.right, y, height }
    }
}

fn same_row(a: &Piece, b: &Piece) -> bool {
    (a.y - b.y).abs() < 0.4 * a.height.max(b.height)
}

/// Puts the pieces of a page into reading order. Each table row becomes one line, with " | " between its cells.
fn layout(pieces: Vec<Piece>) -> String {
    let pieces: Vec<Piece> = pieces.into_iter().filter(|p| !p.text.trim().is_empty()).collect();
    if pieces.is_empty() {
        return String::new();
    }
    let groups = groups(pieces);
    let rows = if is_scattered(&groups) {
        by_position(groups.into_iter().flatten().flat_map(|b| b.lines).collect())
    } else {
        groups.into_iter().flat_map(rows_of).collect()
    };
    write_rows(align(columns(rows)))
}

/// Blocks in the order they were drawn, together with the ones drawn next to them.
fn groups(pieces: Vec<Piece>) -> Vec<Vec<Block>> {
    let mut blocks: Vec<Block> = Vec::new();
    for piece in pieces {
        if let Some(block) = blocks.last_mut() {
            let last = &block.lines[block.lines.len() - 1];
            let height = last.height.max(piece.height);
            let below = (0.5 * height..2.0 * height).contains(&(piece.y - last.y));
            // A big title is no part of the small text below it
            let alike = last.height.min(piece.height) > 0.85 * height;
            if below && alike && piece.left < block.right && piece.right > block.left {
                block.left = block.left.min(piece.left);
                block.right = block.right.max(piece.right);
                block.lines.push(piece);
                continue;
            }
            // Something next to the last line only, like a date on the right
            if block.lines.len() > 1 && same_row(last, &piece) {
                let line = block.lines.pop().expect("it has two lines");
                block.left = block.lines.iter().map(|l| l.left).fold(f32::MAX, f32::min);
                block.right = block.lines.iter().map(|l| l.right).fold(f32::MIN, f32::max);
                blocks.push(Block::new(line));
            }
        }
        blocks.push(Block::new(piece));
    }
    let mut groups: Vec<Vec<Block>> = Vec::new();
    let (mut right, mut top, mut bottom) = (0.0f32, 0.0f32, 0.0f32);
    for block in blocks {
        let slack = 0.4 * block.lines[0].height;
        let beside = block.left >= right - slack && block.top() <= bottom + slack && block.bottom() >= top - slack;
        match groups.last_mut() {
            Some(group) if beside => {
                right = right.max(block.right);
                top = top.min(block.top());
                bottom = bottom.max(block.bottom());
                group.push(block);
            }
            _ => {
                (right, top, bottom) = (block.right, block.top(), block.bottom());
                groups.push(vec![block]);
            }
        }
    }
    groups
}

/// Some programs draw all labels first and all amounts later. Then only the place says what belongs together.
fn is_scattered(groups: &[Vec<Block>]) -> bool {
    let mut lines: Vec<(usize, &Piece)> =
        groups.iter().enumerate().flat_map(|(i, g)| g.iter().flat_map(move |b| b.lines.iter().map(move |l| (i, l)))).collect();
    lines.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let (mut split, mut values) = (0, 0);
    for row in lines.chunk_by(|a, b| same_row(a.1, b.1)) {
        if row.iter().any(|(group, _)| *group != row[0].0) {
            split += 1;
            let left = row.iter().min_by(|a, b| a.1.left.total_cmp(&b.1.left)).expect("rows have pieces");
            let right = row.iter().max_by(|a, b| a.1.left.total_cmp(&b.1.left)).expect("rows have pieces");
            if is_value(&right.1.text) || left.1.text.ends_with([':', '-']) {
                values += 1;
            }
        }
    }
    values >= 2 && values * 2 >= split
}

fn by_position(mut pieces: Vec<Piece>) -> Vec<Vec<Piece>> {
    pieces.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut rows: Vec<Vec<Piece>> = Vec::new();
    for piece in pieces {
        match rows.last_mut() {
            Some(row) if same_row(&row[0], &piece) => row.push(piece),
            _ => rows.push(vec![piece]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
    }
    rows
}

/// Decides what blocks next to each other are: the cells of one row, a table drawn column by column, or text columns.
fn rows_of(group: Vec<Block>) -> Vec<Vec<Piece>> {
    if group.len() == 1 {
        return group.into_iter().flat_map(|b| b.lines).map(|line| vec![line]).collect();
    }
    let longest = group.iter().max_by_key(|b| b.lines.len()).expect("a group has blocks");
    let most = longest.lines.len();
    if most > 1 {
        let level = |b: &Block| {
            b.lines.iter().filter(|l| longest.lines.iter().any(|o| same_row(l, o))).count() * 5 >= b.lines.len() * 4
        };
        let values = |b: &Block| b.lines.len() > 1 && b.lines.iter().filter(|l| is_value(&l.text)).count() * 5 >= b.lines.len() * 3;
        let short = |b: &Block| b.lines.iter().map(|l| l.text.chars().count()).sum::<usize>() < 25 * b.lines.len();
        let table = (most > 2 || group.len() == 2) && group.iter().any(values) || most > 4 && group.iter().all(short);
        if table && group.iter().filter(|b| b.lines.len() > 1).count() > 1 && group.iter().all(level) {
            return by_position(group.into_iter().flat_map(|b| b.lines).collect());
        }
        if most > 8 {
            return group.into_iter().flat_map(|b| b.lines).map(|line| vec![line]).collect();
        }
    }
    vec![group.into_iter().map(Block::cell).collect()]
}

/// Two columns of running text drawn line by line are read one column after the other.
fn columns(rows: Vec<Vec<Piece>>) -> Vec<Vec<Piece>> {
    // Lines of running text are long and end at about the same place
    let running = |lines: &[&Piece]| {
        let widest = lines.iter().map(|l| l.right - l.left).fold(0.0, f32::max);
        let full = lines.iter().filter(|l| l.right - l.left > 0.8 * widest).count();
        let long = lines.iter().map(|l| l.text.chars().count()).sum::<usize>() >= 25 * lines.len();
        long && full * 5 >= lines.len() * 3
    };
    let mut out = Vec::with_capacity(rows.len());
    let mut rows = rows.into_iter().peekable();
    while let Some(row) = rows.next() {
        if row.len() != 2 {
            out.push(row);
            continue;
        }
        let (edge, slack) = (row[1].left, 1.5 * row[1].height);
        let mut run = vec![row];
        while let Some(next) = rows.next_if(|r| match r.as_slice() {
            [left, right] => (right.left - edge).abs() < slack && left.right < edge,
            [only] => only.right < edge || (only.left - edge).abs() < slack,
            _ => false,
        }) {
            run.push(next);
        }
        let pairs: Vec<&Vec<Piece>> = run.iter().filter(|r| r.len() == 2).collect();
        let side = |i: usize| pairs.iter().map(|r| &r[i]).collect::<Vec<_>>();
        if pairs.len() >= 6 && running(&side(0)) && running(&side(1)) {
            let (left, right): (Vec<Piece>, Vec<Piece>) = run.into_iter().flatten().partition(|p| p.left < edge - slack);
            out.extend(left.into_iter().chain(right).map(|line| vec![line]));
        } else {
            out.extend(run);
        }
    }
    out
}

/// Puts empty cells where a table row has nothing, so an amount stays under Debit or Credit.
fn align(mut rows: Vec<Vec<Piece>>) -> Vec<Vec<Piece>> {
    let mut header: Vec<(f32, f32)> = Vec::new();
    let mut alone = 0;
    for row in &mut rows {
        alone = if row.len() == 1 { alone + 1 } else { 0 };
        if alone > 2 {
            header.clear();
        }
        if row.len() > 2 && row.len() >= header.len() && !row.iter().any(|c| has_digit(&c.text)) {
            header = row.iter().map(|c| (c.left, c.right)).collect();
        }
        // Totals with only a name and an amount are clear as they are
        if row.len() < 2 || row.len() >= header.len() || row.len() * 2 < header.len() {
            continue;
        }
        // Columns line up on the left, on the right or in the middle
        let column = |cell: &Piece| {
            let distance = |(left, right): (f32, f32)| {
                let middle = (left + right - cell.left - cell.right).abs() / 2.0;
                (left - cell.left).abs().min((right - cell.right).abs()).min(middle)
            };
            (0..header.len()).min_by(|a, b| distance(header[*a]).total_cmp(&distance(header[*b]))).unwrap_or(0)
        };
        let places: Vec<usize> = row.iter().map(column).collect();
        if places[0] == 0 && places.is_sorted_by(|a, b| a < b) {
            let mut filled: Vec<Piece> = Vec::new();
            for (cell, place) in std::mem::take(row).into_iter().zip(places) {
                filled.resize_with(place, || Piece { text: String::new(), ..cell.clone() });
                filled.push(cell);
            }
            *row = filled;
        }
    }
    rows
}

fn write_rows(rows: Vec<Vec<Piece>>) -> String {
    let mut steps: Vec<f32> = rows.windows(2).map(|pair| pair[1][0].y - pair[0][0].y).filter(|step| *step > 0.0).collect();
    steps.sort_by(f32::total_cmp);
    let usual = steps.get(steps.len() / 2).copied().unwrap_or(0.0);
    let mut out = String::new();
    let mut before: Option<f32> = None;
    for row in rows {
        let (y, height) = (row[0].y, row[0].height);
        if let Some(before) = before {
            out.push('\n');
            // A gap or a jump to the next column ends a paragraph
            let step = y - before;
            if row.len() == 1 && (step < -0.5 * height || step > (1.4 * usual).max(1.5 * height)) {
                out.push('\n');
            }
        }
        for (index, cell) in row.iter().enumerate() {
            if index > 0 {
                let last = &row[index - 1];
                let near = cell.left - last.right < 0.5 * height && !last.text.is_empty() && !cell.text.is_empty();
                out.push_str(if near { " " } else { " | " });
            }
            out.push_str(&cell.text);
        }
        before = Some(y);
    }
    out
}

// ---------- Documents with tables ----------

/// Collects the text of Word files, slides and web pages. Each table row becomes one line.
struct Flow {
    /// The page itself and every table cell that is open inside it
    open: Vec<String>,
    tables: Vec<Table>,
}

#[derive(Default)]
struct Table {
    above: Vec<String>,
    row: Vec<String>,
    in_cell: bool,
    /// The cell continues the one above it
    merged: bool,
    /// How many columns the cell covers
    span: usize,
}

impl Flow {
    fn new() -> Self {
        Flow { open: vec![String::new()], tables: Vec::new() }
    }

    fn text(&mut self) -> &mut String {
        self.open.last_mut().expect("the page itself is never closed")
    }

    fn new_line(&mut self) {
        let text = self.text();
        if !text.is_empty() && !text.ends_with(['\n', HEADING]) {
            text.push('\n');
        }
    }

    fn cell(&mut self) {
        self.end_cell();
        if self.tables.is_empty() {
            self.tables.push(Table::default());
        }
        let table = self.tables.last_mut().expect("there is one now");
        (table.in_cell, table.merged, table.span) = (true, false, 1);
        self.open.push(String::new());
    }

    fn end_cell(&mut self) {
        let Some(table) = self.tables.last_mut().filter(|t| t.in_cell) else { return };
        table.in_cell = false;
        let mut text = self.open.pop().unwrap_or_default().trim().to_string();
        // Whole pages can sit inside one cell, those keep their lines
        if text.chars().count() <= 300 {
            text = text.replace(HEADING, "").split_whitespace().collect::<Vec<_>>().join(" ");
        }
        if table.merged && text.is_empty() {
            text = table.above.get(table.row.len()).filter(|t| t.chars().count() <= 60).cloned().unwrap_or_default();
        }
        table.row.push(text);
        let width = table.row.len() + table.span.clamp(1, 50) - 1;
        table.row.resize(width, String::new());
    }

    fn end_row(&mut self) {
        self.end_cell();
        let Some(table) = self.tables.last_mut() else { return };
        table.above = std::mem::take(&mut table.row);
        let line = table.above.join(" | ").trim_end_matches([' ', '|']).to_string();
        if !line.is_empty() {
            self.new_line();
            self.text().push_str(&line);
            self.text().push('\n');
        }
    }

    fn end_table(&mut self) {
        self.end_row();
        if self.tables.pop().is_some() {
            self.text().push('\n');
        }
    }

    fn finish(mut self) -> String {
        while !self.tables.is_empty() {
            self.end_table();
        }
        self.open.concat()
    }
}

// ---------- Word and PowerPoint ----------

type Archive = zip::ZipArchive<std::io::BufReader<std::fs::File>>;

fn open_archive(path: &Path) -> Result<Archive> {
    let file = std::io::BufReader::new(std::fs::File::open(path)?);
    let archive = zip::ZipArchive::new(file).map_err(|_| anyhow!("The file is damaged or was not fully downloaded"))?;
    if archive.decompressed_size().is_some_and(|size| size > MAX_UNPACKED as u128) {
        bail!("The file unpacks to more than 1 GB");
    }
    Ok(archive)
}

fn names(archive: &Archive) -> Vec<String> {
    archive.file_names().flatten().map(|name| name.into_owned()).collect()
}

fn part(archive: &mut Archive, name: &str) -> Result<String> {
    let mut bytes = Vec::new();
    let damaged = "The file is damaged";
    archive.by_name(name).ok().context(damaged)?.take(MAX_XML + 1).read_to_end(&mut bytes).ok().context(damaged)?;
    if bytes.len() as u64 > MAX_XML {
        bail!("The file has too much text in it");
    }
    Ok(decode(&bytes))
}

/// The main part of an office file. Word on the web does not always call it document.xml.
fn main_part(archive: &mut Archive, usual: &str) -> Result<(String, String)> {
    let names = names(archive);
    let links = part(archive, "_rels/.rels").unwrap_or_default();
    let mut found = attributes(&links, "Relationship", "Type", "Target").into_iter();
    let named = found.find(|(kind, _)| kind.ends_with("/officeDocument"));
    let name = named.map(|(_, target)| target.trim_start_matches('/').to_string()).filter(|n| names.contains(n));
    let name = name.unwrap_or(usual.to_string());
    if !names.contains(&name) {
        bail!("This is not a normal Office file");
    }
    Ok((name.clone(), part(archive, &name)?))
}

fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    let found = tag.attributes().flatten().find(|a| a.key.local_name().as_ref() == name)?;
    Some(found.value.to_string())
}

fn number<T: std::str::FromStr>(tag: &BytesStart, name: &str) -> Option<T> {
    attribute(tag, name)?.parse().ok()
}

fn symbol(reference: &BytesRef) -> String {
    match reference.resolve_char_ref() {
        Ok(Some(c)) => c.to_string(),
        _ => match reference.xml10_content().as_ref() {
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" => "'",
            _ => "",
        }
        .into(),
    }
}

/// Every value of `attribute` on tags called `tag`, with a second attribute next to it.
fn attributes(xml: &str, tag: &str, first: &str, second: &str) -> Vec<(String, String)> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == tag => {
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
            Ok(Event::Eof) | Err(_) => return found,
            _ => {}
        }
    }
}

/// What a Word document keeps outside of its text.
#[derive(Default)]
struct Extras {
    /// Footnotes and comments by kind and id
    notes: HashMap<(String, String), String>,
    styles: HashMap<String, Style>,
    lists: HashMap<String, List>,
}

#[derive(Default, Clone)]
struct Style {
    heading: bool,
    list: Option<String>,
    level: usize,
    parent: String,
}

/// How the points of a numbered list look, by level.
#[derive(Default, Clone)]
struct List {
    /// Lists with the same counter go on counting
    counter: String,
    levels: Vec<Level>,
}

#[derive(Clone)]
struct Level {
    start: u32,
    format: String,
    /// Like "%1.%2)"
    text: String,
}

impl Default for Level {
    fn default() -> Self {
        Level { start: 1, format: "decimal".into(), text: String::new() }
    }
}

#[derive(Default)]
struct Paragraph {
    start: usize,
    style: String,
    list: Option<String>,
    level: Option<usize>,
    /// Text boxes that hang on the paragraph
    boxes: String,
}

/// Pulls the readable text out of Word and PowerPoint XML.
fn office_text(xml: &str, extras: &Extras) -> String {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut flow = Flow::new();
    let mut paragraphs: Vec<Paragraph> = Vec::new();
    let mut counters: HashMap<String, Vec<u32>> = HashMap::new();
    let mut in_text = false;
    let mut title = false;
    let (mut skip, mut settings) = (0, 0);
    loop {
        // What comes before a broken spot is still worth reading
        let event = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => event,
        };
        // Copies for old programs, deleted text, old formatting and slide numbers
        const HIDDEN: &[&str] = &["Fallback", "del", "moveFrom", "pPrChange", "rPrChange", "tcPrChange", "fld"];
        match &event {
            Event::Start(e) if HIDDEN.contains(&e.local_name().as_ref()) => skip += 1,
            Event::End(e) if HIDDEN.contains(&e.local_name().as_ref()) => skip -= 1,
            _ => {}
        }
        if skip > 0 {
            continue;
        }
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "t" => in_text = !empty,
                "p" if !empty => paragraphs.push(Paragraph { start: flow.text().len(), ..Default::default() }),
                "pPr" | "rPr" if !empty => settings += 1,
                "tab" | "ptab" if settings == 0 => flow.text().push('\t'),
                "br" | "cr" => flow.text().push('\n'),
                "noBreakHyphen" => flow.text().push('-'),
                "tbl" if !empty => {
                    flow.new_line();
                    flow.tables.push(Table::default());
                }
                "tc" if !empty => {
                    flow.cell();
                    if let Some(table) = flow.tables.last_mut() {
                        table.merged = attribute(&e, "vMerge").is_some_and(|v| v == "1" || v == "true");
                    }
                }
                "vMerge" => {
                    if let Some(table) = flow.tables.last_mut() {
                        table.merged = attribute(&e, "val").is_none_or(|v| v == "continue");
                    }
                }
                "gridSpan" => {
                    if let Some(table) = flow.tables.last_mut() {
                        table.span = number(&e, "val").unwrap_or(1);
                    }
                }
                "pStyle" => {
                    if let Some(paragraph) = paragraphs.last_mut() {
                        paragraph.style = attribute(&e, "val").unwrap_or_default();
                    }
                }
                "numId" => {
                    if let Some(paragraph) = paragraphs.last_mut() {
                        paragraph.list = attribute(&e, "val");
                    }
                }
                "ilvl" => {
                    if let Some(paragraph) = paragraphs.last_mut() {
                        paragraph.level = number(&e, "val");
                    }
                }
                "ph" => title = attribute(&e, "type").is_some_and(|t| t == "title" || t == "ctrTitle"),
                "txbxContent" if !empty => flow.open.push(String::new()),
                name @ ("footnoteReference" | "endnoteReference" | "commentReference") => {
                    let key = (name.replace("Reference", ""), attribute(&e, "id").unwrap_or_default());
                    if let Some(note) = extras.notes.get(&key) {
                        flow.text().push_str(&format!(" ({}: {note})", if key.0 == "comment" { "comment" } else { "note" }));
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "t" => in_text = false,
                "pPr" | "rPr" => settings -= 1,
                "p" => {
                    let Some(paragraph) = paragraphs.pop() else { continue };
                    let style = extras.styles.get(&paragraph.style);
                    let list = paragraph.list.clone().or_else(|| style.and_then(|s| s.list.clone()));
                    let level = paragraph.level.unwrap_or(style.map_or(0, |s| s.level));
                    let mut mark = String::new();
                    if title || style.is_some_and(|s| s.heading) {
                        mark.push(HEADING);
                    }
                    if let Some(list) = list.and_then(|id| extras.lists.get(&id)) {
                        mark.push_str(&next_number(list, level, &mut counters));
                    }
                    let text = flow.text();
                    if text[paragraph.start..].contains(|c: char| !c.is_whitespace()) {
                        text.insert_str(paragraph.start, &mark);
                    }
                    text.push('\n');
                    text.push_str(&paragraph.boxes);
                }
                "txbxContent" => {
                    let text = flow.open.pop().unwrap_or_default();
                    match paragraphs.last_mut() {
                        Some(paragraph) => paragraph.boxes.push_str(&text),
                        None => flow.text().push_str(&text),
                    }
                }
                "tc" => flow.end_cell(),
                "tr" => flow.end_row(),
                "tbl" => flow.end_table(),
                "sp" => title = false,
                _ => {}
            },
            Event::Text(e) if in_text => flow.text().push_str(&e.xml10_content()),
            Event::CData(e) if in_text => flow.text().push_str(&e.xml10_content()),
            Event::GeneralRef(e) if in_text => flow.text().push_str(&symbol(&e)),
            _ => {}
        }
    }
    flow.finish()
}

/// The number Word shows in front of the next point. People ask for "clause 7" even if no 7 is typed anywhere.
fn next_number(list: &List, level: usize, counters: &mut HashMap<String, Vec<u32>>) -> String {
    let Some(look) = list.levels.get(level) else { return String::new() };
    let counts = counters.entry(list.counter.clone()).or_default();
    counts.truncate(level + 1);
    while counts.len() <= level {
        // A level that was skipped counts as started
        let start = list.levels[counts.len()].start;
        counts.push(if counts.len() == level { start.saturating_sub(1) } else { start });
    }
    counts[level] = counts[level].saturating_add(1);
    if look.format == "bullet" {
        return "- ".into();
    }
    if look.format == "none" || look.text.is_empty() {
        return String::new();
    }
    let mut text = look.text.clone();
    for (index, count) in counts.iter().enumerate() {
        text = text.replace(&format!("%{}", index + 1), &spell(*count, &list.levels[index].format));
    }
    text + " "
}

fn spell(count: u32, format: &str) -> String {
    let letter = || char::from(b'a' + ((count.max(1) - 1) % 26) as u8).to_string();
    let roman = || {
        const SIGNS: &[(u32, &str)] = &[(100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
        let mut left = count.min(399);
        let mut text = String::new();
        for (value, sign) in SIGNS {
            text.push_str(&sign.repeat((left / value) as usize));
            left %= value;
        }
        text
    };
    match format {
        "lowerLetter" => letter(),
        "upperLetter" => letter().to_uppercase(),
        "lowerRoman" => roman(),
        "upperRoman" => roman().to_uppercase(),
        _ => count.to_string(),
    }
}

fn word(path: &Path) -> Result<String> {
    let mut archive = open_archive(path)?;
    let (_, xml) = main_part(&mut archive, "word/document.xml")?;
    let mut extras = Extras {
        styles: part(&mut archive, "word/styles.xml").map(|xml| styles(&xml)).unwrap_or_default(),
        lists: part(&mut archive, "word/numbering.xml").map(|xml| lists(&xml)).unwrap_or_default(),
        ..Default::default()
    };
    for kind in ["footnote", "endnote", "comment"] {
        if let Ok(xml) = part(&mut archive, &format!("word/{kind}s.xml")) {
            for note in xml.split(&format!("<w:{kind} ")).skip(1) {
                let id = note.split("w:id=\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or_default();
                let body = note.split_once('>').map_or("", |(_, body)| body);
                let text = office_text(body, &Extras::default()).split_whitespace().collect::<Vec<_>>().join(" ");
                if !text.is_empty() {
                    extras.notes.insert((kind.into(), id.into()), text);
                }
            }
        }
    }
    let mut text = office_text(&xml, &extras);
    if letters(&text) < 50 {
        text.push_str(&pictures(&mut archive, |name| name.starts_with("word/media/")));
    }
    // Letterheads often hold the company name and its tax number
    let mut edges = |start: &str| {
        let mut names = names(&archive);
        names.retain(|name| name.starts_with(start));
        names.sort();
        let mut lines: Vec<String> = Vec::new();
        for name in names {
            for line in office_text(&part(&mut archive, &name).unwrap_or_default(), &extras).lines() {
                if !line.trim().is_empty() && !lines.iter().any(|l| l == line) {
                    lines.push(line.to_string());
                }
            }
        }
        lines.join("\n")
    };
    let (header, footer) = (edges("word/header"), edges("word/footer"));
    Ok(format!("{header}\n{text}\n{footer}"))
}

fn styles(xml: &str) -> HashMap<String, Style> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found: HashMap<String, Style> = HashMap::new();
    let mut id = String::new();
    while let Ok(event) = reader.read_event() {
        let (Event::Start(e) | Event::Empty(e)) = event else {
            if matches!(event, Event::Eof) { break } else { continue }
        };
        if e.local_name().as_ref() == "style" {
            id = attribute(&e, "styleId").unwrap_or_default();
            found.insert(id.clone(), Style { heading: id == "Title", ..Default::default() });
        }
        let Some(style) = found.get_mut(&id) else { continue };
        match e.local_name().as_ref() {
            "basedOn" => style.parent = attribute(&e, "val").unwrap_or_default(),
            "outlineLvl" => style.heading = number::<u8>(&e, "val").is_some_and(|level| level < 4),
            "numId" => style.list = attribute(&e, "val"),
            "ilvl" => style.level = number(&e, "val").unwrap_or(0),
            _ => {}
        }
    }
    // A style can take its list from the style it builds on
    let complete = found.iter().map(|(id, style)| {
        let mut style = style.clone();
        let mut parent = found.get(&style.parent);
        for _ in 0..5 {
            let Some(above) = parent else { break };
            style.heading |= above.heading;
            if style.list.is_none() && above.list.is_some() {
                style.list = above.list.clone();
                style.level = above.level;
            }
            parent = found.get(&above.parent);
        }
        (id.clone(), style)
    });
    complete.collect()
}

fn lists(xml: &str) -> HashMap<String, List> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut shapes: HashMap<String, List> = HashMap::new();
    let mut found: HashMap<String, List> = HashMap::new();
    let (mut shape, mut id, mut level) = (String::new(), String::new(), 0);
    while let Ok(event) = reader.read_event() {
        let (Event::Start(e) | Event::Empty(e)) = event else {
            if matches!(event, Event::Eof) { break } else { continue }
        };
        let value = attribute(&e, "val");
        match e.local_name().as_ref() {
            "abstractNum" => {
                shape = attribute(&e, "abstractNumId").unwrap_or_default();
                shapes.insert(shape.clone(), List { counter: shape.clone(), levels: vec![Level::default(); 9] });
            }
            "num" => id = attribute(&e, "numId").unwrap_or_default(),
            "abstractNumId" => {
                if let Some(list) = value.and_then(|v| shapes.get(&v)) {
                    found.insert(id.clone(), list.clone());
                }
            }
            "lvl" | "lvlOverride" => level = number(&e, "ilvl").unwrap_or(0).min(8),
            "startOverride" => {
                if let Some(list) = found.get_mut(&id) {
                    list.counter = format!("restart {id}");
                    list.levels[level].start = number(&e, "val").unwrap_or(1);
                }
            }
            name @ ("start" | "numFmt" | "lvlText") => {
                // After the shapes come lists that may replace single levels
                let list = if id.is_empty() { shapes.get_mut(&shape) } else { found.get_mut(&id) };
                if let (Some(list), Some(value)) = (list, value) {
                    match name {
                        "start" => list.levels[level].start = value.parse().unwrap_or(1),
                        "numFmt" => list.levels[level].format = value,
                        _ => list.levels[level].text = value,
                    }
                }
            }
            _ => {}
        }
    }
    found
}

/// Reads the pictures in a file that has hardly any text, like pasted scans.
fn pictures(archive: &mut Archive, wanted: impl Fn(&str) -> bool) -> String {
    let picture = |n: &str| matches!(kind_of(Path::new(n)), Some(Kind::Image));
    let mut names = names(archive);
    names.retain(|name| picture(name) && wanted(name));
    names.sort_by_key(|name| (name.len(), name.clone()));
    let mut text = String::new();
    for name in names.iter().take(30) {
        let mut bytes = Vec::new();
        let Ok(file) = archive.by_name(name) else { continue };
        // Tiny ones are logos and bullets
        if file.size() < 5_000 || file.take(MAX_XML).read_to_end(&mut bytes).is_err() {
            continue;
        }
        if let Ok(read) = image::load_from_memory(&bytes).map_err(anyhow::Error::from).and_then(|i| picture_text(&i)) {
            text.push_str(&format!("\n{read}\n"));
        }
    }
    text
}

fn slides(path: &Path) -> Result<Vec<Section>> {
    let mut archive = open_archive(path)?;
    let (name, deck) = main_part(&mut archive, "ppt/presentation.xml")?;
    let targets: HashMap<String, String> = links(&mut archive, &name).into_iter().collect();
    let mut sections = Vec::new();
    // File names do not follow the slide order, the deck's own list does
    for (index, (id, _)) in attributes(&deck, "sldId", "r:id", "").into_iter().enumerate() {
        let Some(name) = targets.get(&id) else { continue };
        let number = index as u32 + 1;
        // One bad slide must not cost the user the rest of the deck
        let Ok(xml) = part(&mut archive, name) else { continue };
        let mut text = office_text(&xml, &Extras::default());
        let linked: Vec<String> = links(&mut archive, name).into_iter().map(|(_, target)| target).collect();
        for diagram in linked.iter().filter(|t| t.contains("diagrams/data")) {
            text.push_str(&part(&mut archive, diagram).map(|x| office_text(&x, &Extras::default())).unwrap_or_default());
        }
        if letters(&text) < 30 {
            text.push_str(&pictures(&mut archive, |name| linked.iter().any(|l| l == name)));
        }
        for notes in linked.iter().filter(|t| t.contains("notesSlides/")) {
            let notes = part(&mut archive, notes).map(|x| office_text(&x, &Extras::default())).unwrap_or_default();
            if !notes.trim().is_empty() {
                text.push_str(&format!("\nSpeaker notes: {}", notes.trim()));
            }
        }
        sections.push(Section { page: Some(number), label: format!("Slide {number}"), text });
    }
    Ok(sections)
}

/// The files that a part of an office file points to, by id.
fn links(archive: &mut Archive, name: &str) -> Vec<(String, String)> {
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
    let list = part(archive, &format!("{folder}/_rels/{file}.rels")).unwrap_or_default();
    let full = |target: String| match target.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None => {
            let mut path: Vec<&str> = folder.split('/').collect();
            for step in target.split('/') {
                if step == ".." {
                    path.pop();
                } else {
                    path.push(step);
                }
            }
            path.join("/")
        }
    };
    attributes(&list, "Relationship", "Id", "Target").into_iter().map(|(id, target)| (id, full(target))).collect()
}

/// Word files from before 2007. The text is stored in pieces, and a table says where each one is.
fn old_word(path: &Path) -> Result<String> {
    let mut file = cfb::open(path).map_err(|_| anyhow!("The file is damaged or not really a Word file"))?;
    let mut stream = |name: &str| -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        file.open_stream(name)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let data = stream("/WordDocument").context("This is not a normal Word file")?;
    let short = |bytes: &[u8], at: usize| bytes.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
    let long = |bytes: &[u8], at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let flags = short(&data, 0x0a);
    if flags & 0x0100 != 0 {
        bail!("The file is locked with a password");
    }
    if short(&data, 2) < 0x00c1 {
        bail!("This Word file is too old to read. Save it as .docx first");
    }
    let table = stream(if flags & 0x0200 != 0 { "/1Table" } else { "/0Table" })?;
    // The main text and then the footnotes
    let wanted = long(&data, 0x4c) + long(&data, 0x50);
    let mut at = long(&data, 0x01a2);
    while table.get(at) == Some(&1) {
        at += 3 + short(&table, at + 1) as usize;
    }
    let count = (long(&table, at + 1).saturating_sub(4) / 12).min(table.len() / 12);
    let start = at + 5;
    let mut text = String::new();
    for index in 0..count {
        let from = long(&table, start + index * 4);
        let to = long(&table, start + index * 4 + 4).min(wanted);
        let place = long(&table, start + (count + 1) * 4 + index * 8 + 2);
        let length = to.saturating_sub(from);
        if place & 0x4000_0000 != 0 {
            let place = (place & 0x3fff_ffff) / 2;
            let bytes = data.get(place..place + length).unwrap_or_default();
            text.push_str(&encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0);
        } else {
            let bytes = data.get(place..place + length * 2).unwrap_or_default();
            text.push_str(&encoding_rs::UTF_16LE.decode_without_bom_handling(bytes).0);
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut before = ' ';
    // Fields hold their instructions first and then what people see
    let mut instructions = 0;
    for c in text.chars() {
        match c {
            '\u{13}' => instructions += 1,
            '\u{14}' | '\u{15}' => instructions = if c == '\u{14}' || instructions > 0 { (instructions - 1).max(0) } else { 0 },
            _ if instructions > 0 => {}
            // A cell ends with one of these, a row with one more
            '\u{7}' if before == '\u{7}' => out.push('\n'),
            '\u{7}' => out.push_str(" | "),
            '\r' | '\u{b}' | '\u{c}' => out.push('\n'),
            '\u{1e}' => out.push('-'),
            '\t' => out.push(c),
            _ if c.is_control() => {}
            _ => out.push(c),
        }
        before = c;
    }
    Ok(out.replace(" | \n", "\n"))
}

fn open_text(path: &Path) -> Result<String> {
    let xml = part(&mut open_archive(path)?, "content.xml").map_err(|_| anyhow!("The file is damaged or locked with a password"))?;
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut flow = Flow::new();
    let (mut skip, mut inside) = (0, 0);
    loop {
        let event = match reader.read_event() {
            Ok(Event::Eof) | Err(_) => break,
            Ok(event) => event,
        };
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                "tracked-changes" if !empty => skip += 1,
                "p" | "h" if !empty => {
                    inside += 1;
                    flow.new_line();
                    if e.local_name().as_ref() == "h" {
                        flow.text().push(HEADING);
                    }
                }
                "tab" | "s" => flow.text().push(' '),
                "line-break" => flow.text().push('\n'),
                "table" if !empty => {
                    flow.new_line();
                    flow.tables.push(Table::default());
                }
                "table-cell" | "covered-table-cell" => {
                    flow.cell();
                    if empty {
                        flow.end_cell();
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "tracked-changes" => skip -= 1,
                "p" | "h" => {
                    inside -= 1;
                    flow.text().push('\n');
                }
                "table-cell" | "covered-table-cell" => flow.end_cell(),
                "table-row" => flow.end_row(),
                "table" => flow.end_table(),
                _ => {}
            },
            Event::Text(e) if skip == 0 && inside > 0 => flow.text().push_str(&e.xml10_content()),
            Event::GeneralRef(e) if skip == 0 && inside > 0 => flow.text().push_str(&symbol(&e)),
            _ => {}
        }
    }
    Ok(flow.finish())
}

// ---------- RTF, web pages, mail and chats ----------

fn rtf(bytes: &[u8]) -> String {
    /// Parts that hold settings and pictures instead of text
    const SKIPPED: &[&str] = &[
        "fonttbl", "colortbl", "stylesheet", "info", "pict", "themedata", "colorschememapping", "latentstyles",
        "listtable", "listoverridetable", "rsidtbl", "generator", "datastore", "xmlnstbl", "fldinst", "objdata",
        "nonshppict", "listtext", "pgdsctbl", "filetbl", "revtbl",
    ];
    let mut out: Vec<u16> = Vec::new();
    let mut page = encoding_rs::WINDOWS_1252;
    // Whether the group is skipped, and how many plain letters follow each Unicode one
    let mut groups: Vec<(bool, usize)> = Vec::new();
    let (mut skip, mut plain, mut pending) = (false, 1, 0);
    let mut in_table = false;
    let mut encoded: Vec<u8> = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        let hex = byte == b'\\' && bytes.get(at) == Some(&b'\'');
        if !hex && !encoded.is_empty() {
            out.extend(page.decode_without_bom_handling(&std::mem::take(&mut encoded)).0.encode_utf16());
        }
        match byte {
            b'{' => groups.push((skip, plain)),
            b'}' => (skip, plain) = groups.pop().unwrap_or((false, 1)),
            b'\r' | b'\n' => {}
            b'\\' if hex => {
                let digits = bytes.get(at + 1..at + 3).and_then(|d| std::str::from_utf8(d).ok());
                at += 3;
                if pending > 0 {
                    pending -= 1;
                } else if let (false, Some(value)) = (skip, digits.and_then(|d| u8::from_str_radix(d, 16).ok())) {
                    encoded.push(value);
                }
            }
            b'\\' => {
                let word = bytes[at..].iter().take_while(|b| b.is_ascii_alphabetic()).count();
                if word == 0 {
                    let sign = bytes.get(at).copied().unwrap_or(b' ');
                    at += 1;
                    match sign {
                        b'*' => skip = true,
                        _ if skip => {}
                        b'\\' | b'{' | b'}' => out.push(sign as u16),
                        b'~' => out.push(32),
                        b'_' => out.push(b'-' as u16),
                        b'\r' | b'\n' => out.push(10),
                        _ => {}
                    }
                    continue;
                }
                let name = std::str::from_utf8(&bytes[at..at + word]).unwrap_or_default();
                at += word;
                let digits = bytes[at..].iter().take_while(|b| b.is_ascii_digit() || **b == b'-').count();
                let value: i64 = std::str::from_utf8(&bytes[at..at + digits]).ok().and_then(|d| d.parse().ok()).unwrap_or(0);
                at += digits;
                if bytes.get(at) == Some(&b' ') {
                    at += 1;
                }
                match name {
                    "ansicpg" => {
                        page = encoding_rs::Encoding::for_label(format!("windows-{value}").as_bytes()).unwrap_or(page);
                    }
                    "uc" => plain = value.clamp(0, 8) as usize,
                    "bin" => at = at.saturating_add(value.max(0) as usize),
                    _ if SKIPPED.contains(&name) => skip = true,
                    _ if skip => {}
                    "u" => {
                        out.push(value as u16);
                        pending = plain;
                    }
                    "intbl" => in_table = true,
                    "pard" => in_table = false,
                    "par" | "line" if in_table => out.push(32),
                    "par" | "line" | "sect" | "page" | "row" | "nestrow" => out.push(10),
                    "cell" | "nestcell" => out.extend(" | ".encode_utf16()),
                    "tab" => out.push(9),
                    "emdash" | "endash" => out.push(0x2013),
                    "lquote" | "rquote" => out.push(b'\'' as u16),
                    "ldblquote" | "rdblquote" => out.push(b'"' as u16),
                    "bullet" => out.push(b'-' as u16),
                    _ => {}
                }
            }
            _ if pending > 0 => pending -= 1,
            _ if skip => {}
            _ if byte.is_ascii() => out.push(byte as u16),
            _ => encoded.push(byte),
        }
    }
    String::from_utf16_lossy(&out).replace(" | \n", "\n")
}

/// The readable text of a web page. Also takes the tables that banks and billing programs save as .xls.
pub(crate) fn html(source: &str) -> String {
    let mut flow = Flow::new();
    let mut rest = source;
    let mut exact = false;
    while !rest.is_empty() {
        let end = rest.find('<').unwrap_or(rest.len());
        let words = entities(&rest[..end]);
        if exact {
            flow.text().push_str(&words);
        } else {
            let text = flow.text();
            if words.starts_with(char::is_whitespace) && !text.is_empty() && !text.ends_with(char::is_whitespace) {
                text.push(' ');
            }
            text.push_str(&words.split_whitespace().collect::<Vec<_>>().join(" "));
            if words.ends_with(char::is_whitespace) && !text.is_empty() && !text.ends_with(char::is_whitespace) {
                text.push(' ');
            }
        }
        rest = &rest[end..];
        if rest.is_empty() {
            break;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let (tag, after) = rest[1..].split_once('>').unwrap_or((&rest[1..], ""));
        rest = after;
        let closing = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_alphanumeric() || *c == ':').collect();
        let name = name.rsplit(':').next().unwrap_or_default().to_ascii_lowercase();
        match (name.as_str(), closing) {
            ("script" | "style" | "svg" | "template", false) if !tag.ends_with('/') => {
                let close = format!("</{name}");
                let bytes = rest.as_bytes();
                let found = (0..bytes.len()).find(|i| {
                    bytes[*i] == b'<' && bytes.get(*i..i + close.len()).is_some_and(|b| b.eq_ignore_ascii_case(close.as_bytes()))
                });
                rest = found.map_or("", |i| &rest[i..]);
            }
            ("pre", _) => exact = !closing,
            ("table", false) => {
                flow.new_line();
                flow.tables.push(Table::default());
            }
            ("table", true) => flow.end_table(),
            // Many pages leave out the closing tags
            ("tr" | "row", _) => flow.end_row(),
            ("td" | "th" | "cell", false) => {
                flow.cell();
                if tag.ends_with('/') {
                    flow.end_cell();
                }
            }
            ("td" | "th" | "cell", true) => flow.end_cell(),
            ("title" | "h1" | "h2" | "h3", false) => {
                flow.new_line();
                flow.text().push(HEADING);
            }
            ("li", false) => {
                flow.new_line();
                flow.text().push_str("- ");
            }
            ("p", _) => {
                flow.new_line();
                flow.text().push('\n');
            }
            ("br", _) => flow.text().push('\n'),
            (
                "div" | "li" | "title" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "section" | "article"
                | "header" | "footer" | "nav" | "hr" | "dt" | "dd" | "blockquote" | "form" | "option",
                _,
            ) => flow.new_line(),
            _ => {}
        }
    }
    flow.finish()
}

fn entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let length = rest.bytes().take(12).take_while(|b| b.is_ascii_alphanumeric() || *b == b'#').count();
        let name = &rest[..length];
        let code = name.strip_prefix('#').and_then(|n| match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => n.parse().ok(),
        });
        let sign = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" | "ldquo" | "rdquo" => Some('"'),
            "apos" | "lsquo" | "rsquo" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" | "mdash" => Some('–'),
            "hellip" => Some('…'),
            "bull" | "middot" => Some('•'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "times" => Some('×'),
            "euro" => Some('€'),
            "pound" => Some('£'),
            _ => code.and_then(char::from_u32),
        };
        match sign {
            Some(sign) => {
                out.push(sign);
                rest = rest[length..].strip_prefix(';').unwrap_or(&rest[length..]);
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

fn mail(bytes: &[u8]) -> Result<String> {
    use mailparse::MailHeaderMap;
    let message = mailparse::parse_mail(bytes).map_err(|_| anyhow!("The mail is damaged"))?;
    let mut out = String::new();
    // The subject comes back in every passage of a long mail
    for (name, mark) in [("Subject", "\u{1}"), ("From", ""), ("To", ""), ("Cc", ""), ("Date", "")] {
        if let Some(value) = message.headers.get_first_value(name) {
            out.push_str(&format!("{mark}{name}: {value}\n"));
        }
    }
    let (mut plain, mut web, mut files) = (String::new(), String::new(), Vec::new());
    for part in message.parts() {
        let name = part.get_content_disposition().params.get("filename").or(part.ctype.params.get("name")).cloned();
        match (part.ctype.mimetype.as_str(), name) {
            (_, Some(name)) => files.push(name),
            ("text/plain", _) => plain.push_str(&part.get_body().unwrap_or_default()),
            ("text/html", _) => web.push_str(&part.get_body().unwrap_or_default()),
            _ => {}
        }
    }
    if !files.is_empty() {
        out.push_str(&format!("Attachments: {}\n", files.join(", ")));
    }
    let body = if plain.trim().is_empty() { html(&web) } else { plain };
    Ok(format!("{out}\n{body}"))
}

/// How every passage of an exported chat starts
const CHAT: &str = "WhatsApp chat";

/// The chat a file was exported from, if WhatsApp named it.
fn chat_name(path: &Path) -> Option<String> {
    let name = path.file_stem()?.to_str()?;
    let start = name.get(..CHAT.len()).filter(|start| start.eq_ignore_ascii_case(CHAT))?;
    let rest = name[start.len()..].trim_start();
    Some(rest.strip_prefix("with ").or(rest.strip_prefix("- ")).unwrap_or(rest).trim().to_string())
}

fn zipped_chat(path: &Path) -> Result<Vec<Section>> {
    let mut archive = open_archive(path)?;
    let found = names(&archive).into_iter().find(|name| name.ends_with(".txt"));
    let text = part(&mut archive, &found.context("There is no chat in this zip file")?)?;
    chat(&text, &chat_name(path).unwrap_or_default()).context("There is no chat in this zip file")
}

/// Splits a WhatsApp export into passages where each message keeps its sender and time.
fn chat(text: &str, name: &str) -> Option<Vec<Section>> {
    let strip = |line: &str| line.replace(['\u{200e}', '\u{200f}', '\u{feff}'], "").replace(['\u{202f}', '\u{a0}'], " ");
    let mut lines = text.lines().map(strip).skip_while(|line| line.trim().is_empty()).peekable();
    chat_line(lines.peek()?)?;
    let mut messages: Vec<([u32; 3], NaiveTime, String)> = Vec::new();
    for line in lines {
        match (chat_line(&line), messages.last_mut()) {
            (Some(message), _) => messages.push(message),
            (None, Some((_, _, text))) => {
                text.push('\n');
                text.push_str(&line);
            }
            _ => {}
        }
    }
    // Most phones write the day first, American ones the month
    let month_first = messages.iter().any(|(d, _, _)| d[1] > 12) && !messages.iter().any(|(d, _, _)| d[0] > 12);
    let heading = format!("{HEADING}{CHAT} {}", if name.is_empty() { String::new() } else { format!("with {name}") });
    let mut sections: Vec<Section> = Vec::new();
    for (date, time, text) in messages {
        let noise = text.contains("end-to-end encrypted")
            || text.ends_with("<Media omitted>")
            || text.ends_with(" omitted") && text.chars().count() < 60
            || text.ends_with("message was deleted") || text.ends_with("You deleted this message");
        let day = match date {
            [year, month, day] if year > 31 => NaiveDate::from_ymd_opt(year as i32, month, day),
            [a, b, year] => {
                let year = if year < 100 { year + 2000 } else { year };
                let (day, month) = if month_first { (b, a) } else { (a, b) };
                NaiveDate::from_ymd_opt(year as i32, month, day)
            }
        };
        let Some(day) = day.filter(|_| !noise) else { continue };
        add_message(&mut sections, &heading, day.and_time(time), &text);
    }
    Some(sections)
}

fn add_message(sections: &mut Vec<Section>, heading: &str, at: chrono::NaiveDateTime, text: &str) {
    let line = format!("[{}] {}", at.format("%-d %b %Y, %H:%M"), text.trim());
    match sections.last_mut() {
        Some(last) if last.text.starts_with(heading) && last.text.chars().count() + line.chars().count() < PASSAGE => {
            last.text.push('\n');
            last.text.push_str(&line);
        }
        _ => {
            let label = at.format("%-d %B %Y, %H:%M").to_string();
            sections.push(Section { page: None, label, text: format!("{heading}\n{line}") });
        }
    }
}

/// `result.json` from Telegram and `message_1.json` from Instagram. Other files like that belong to programs.
fn is_chat_list(path: &Path) -> bool {
    let Some(name) = path.file_stem().and_then(|n| n.to_str()) else { return false };
    let is_numbered = name.strip_prefix("message_").is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    name == "result" || is_numbered
}

/// The chats that Telegram Desktop or Instagram gave the user as a file.
fn chat_list(file: &str) -> Result<Vec<Section>> {
    const NONE: &str = "There are no chats in this file";
    let file: serde_json::Value = serde_json::from_str(file.trim_start_matches('\u{feff}')).context(NONE)?;
    let mut sections = Vec::new();
    if let Some(messages) = file["messages"].as_array().filter(|_| file["participants"].is_array()) {
        let heading = format!("{HEADING}Instagram chat with {}", mended(file["title"].as_str().unwrap_or("someone")));
        // The newest comes first there
        for message in messages.iter().rev() {
            let at = message["timestamp_ms"].as_i64().and_then(chrono::DateTime::from_timestamp_millis);
            let (Some(at), Some(text)) = (at, message["content"].as_str()) else { continue };
            let line = format!("{}: {}", mended(message["sender_name"].as_str().unwrap_or("Someone")), mended(text));
            add_message(&mut sections, &heading, at.with_timezone(&chrono::Local).naive_local(), &line);
        }
        return Ok(sections);
    }
    // Everything at once has a list, one chat stands alone
    let one = std::slice::from_ref(&file);
    let chats = file["chats"]["list"].as_array().map_or(one, Vec::as_slice);
    if !chats.iter().any(|c| c["messages"].is_array()) {
        bail!(NONE);
    }
    for chat in chats {
        let heading = format!("{HEADING}Telegram chat with {}", chat["name"].as_str().unwrap_or("someone"));
        for message in chat["messages"].as_array().into_iter().flatten().filter(|m| m["type"] == "message") {
            // A text with a link in it comes in pieces
            let text = match &message["text"] {
                serde_json::Value::Array(pieces) => {
                    pieces.iter().filter_map(|p| p.as_str().or(p["text"].as_str())).collect::<String>()
                }
                text => text.as_str().unwrap_or_default().to_string(),
            };
            let at = message["date"].as_str().and_then(|d| chrono::NaiveDateTime::parse_from_str(d, "%Y-%m-%dT%H:%M:%S").ok());
            let Some(at) = at.filter(|_| !text.trim().is_empty()) else { continue };
            let line = format!("{}: {text}", message["from"].as_str().unwrap_or("Someone"));
            add_message(&mut sections, &heading, at, &line);
        }
    }
    Ok(sections)
}

/// Instagram writes every byte of an emoji as a letter of its own.
fn mended(text: &str) -> String {
    let bytes: Option<Vec<u8>> = text.chars().map(|c| u8::try_from(c as u32).ok()).collect();
    bytes.and_then(|b| String::from_utf8(b).ok()).unwrap_or_else(|| text.to_string())
}

/// Reads "12/03/26, 9:41 pm - Name: text" and "[12/03/26, 9:41:05 PM] Name: text".
fn chat_line(line: &str) -> Option<([u32; 3], NaiveTime, String)> {
    let (stamp, text) = match line.trim_start().strip_prefix('[') {
        Some(rest) => rest.split_once("] ")?,
        None => line.split_once(" - ")?,
    };
    let (date, time) = stamp.split_once(", ").or_else(|| stamp.split_once(' '))?;
    let numbers: Vec<u32> = date.split(['/', '.', '-']).map(|n| n.trim().parse().ok()).collect::<Option<_>>()?;
    let time = time.trim().to_lowercase().replace('.', ":");
    let (clock, half) = time.split_once(' ').unwrap_or((&time, ""));
    let mut clock = clock.split(':').map(|n| n.parse::<u32>().ok());
    let (hour, minute) = (clock.next()??, clock.next()??);
    let hour = match half.chars().next() {
        Some('p') => hour % 12 + 12,
        Some('a') => hour % 12,
        _ => hour,
    };
    Some((numbers.try_into().ok()?, NaiveTime::from_hms_opt(hour, minute, 0)?, text.trim_start_matches("~ ").to_string()))
}

// ---------- Spreadsheets and text ----------

/// How a cell shows its number. 0.18 can mean 18%, and 500 can mean ₹500.
enum Look {
    Plain,
    Percent,
    Unit(String, String),
}

fn look(code: &str) -> Look {
    if code == "General" || code == "@" {
        return Look::Plain;
    }
    let (mut before, mut after) = (String::new(), String::new());
    let mut digits = false;
    // Only the part for positive numbers counts
    let mut signs = code.chars();
    while let Some(sign) = signs.next() {
        let mut add = |text: &str| if digits { after.push_str(text) } else { before.push_str(text) };
        match sign {
            ';' => break,
            '%' => return Look::Percent,
            '0' | '#' | '?' => digits = true,
            '"' => add(&signs.by_ref().take_while(|c| *c != '"').collect::<String>()),
            // Like [$₹-4009]
            '[' => {
                let inside: String = signs.by_ref().take_while(|c| *c != ']').collect();
                if let Some(currency) = inside.strip_prefix('$') {
                    add(currency.split('-').next().unwrap_or_default());
                }
            }
            '\\' | '_' | '*' => _ = signs.next(),
            '$' | '€' | '£' | '₹' | '¥' => add(&sign.to_string()),
            _ => {}
        }
    }
    let word = |text: String| if text.contains(|c: char| !c.is_ascii() || c.is_alphabetic() || c == '$') { text.trim().into() } else { String::new() };
    match (word(before), word(after)) {
        (before, after) if before.is_empty() && after.is_empty() => Look::Plain,
        (before, after) => Look::Unit(before, after),
    }
}

fn cell(data: Data, look: &Look) -> String {
    // Hides noise like 1180.0000000000002, but never touches long numbers such as phone numbers
    let tidy = |value: f64| if value.fract() != 0.0 && value.abs() < 1e9 { (value * 1e6).round() / 1e6 } else { value };
    let shown = |value: f64| match look {
        Look::Percent => format!("{}%", tidy(value * 100.0)),
        Look::Unit(before, after) => {
            let gap = if before.ends_with(|c: char| c.is_ascii_alphabetic() || c == '.') { " " } else { "" };
            format!("{before}{gap}{} {after}", tidy(value)).trim_end().to_string()
        }
        Look::Plain => tidy(value).to_string(),
    };
    let moment = |time: NaiveDateTime| match time.time() {
        NaiveTime::MIN => time.format("%d %b %Y").to_string(),
        _ => time.format("%d %b %Y %H:%M").to_string(),
    };
    let hours = |days: f64| {
        let minutes = (days * 1440.0).round() as i64;
        format!("{}:{:02}", minutes / 60, (minutes % 60).abs())
    };
    match data {
        Data::Empty => String::new(),
        Data::String(text) if text.contains(['\n', '\r']) => text.trim().replace(['\n', '\r'], " "),
        Data::String(text) => text.trim().to_string(),
        Data::DateTime(value) if value.is_datetime() => match value.as_datetime() {
            // A time without a day, like in an attendance register
            Some(d) if value.as_f64() < 1.0 => d.format("%H:%M").to_string(),
            Some(d) => moment(d),
            None => value.as_f64().to_string(),
        },
        Data::DateTime(value) => hours(value.as_f64()),
        // The way OpenOffice writes them
        Data::DateTimeIso(text) => match (text.parse::<NaiveDateTime>(), text.parse::<NaiveDate>()) {
            (Ok(time), _) => moment(time),
            (_, Ok(day)) => moment(day.into()),
            _ => text,
        },
        Data::DurationIso(text) => {
            let parts: Vec<f64> = text.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
            match parts[..] {
                [h, m, ..] if text.starts_with("PT") && text.contains('H') => hours((h * 60.0 + m) / 1440.0),
                _ => text,
            }
        }
        Data::Int(value) => shown(value as f64),
        Data::Float(value) => shown(value),
        other => other.to_string(),
    }
}

/// The filled cells of a row with their column.
type Row = Vec<(u32, String)>;

/// Writes a row with empty cells where it has nothing.
fn line(row: &Row, from: u32) -> String {
    let mut out = String::new();
    let mut at = from;
    for (column, text) in row {
        // A cell that got lost far to the right needs no hundreds of bars
        out.push_str(&" | ".repeat(column.saturating_sub(at).min(8) as usize));
        out.push_str(text);
        at = *column;
    }
    out
}

/// Turns the rows of a sheet into passages. A sheet can hold several tables with empty rows between them.
fn table(rows: Vec<(u32, Row)>, name: &str) -> Vec<Section> {
    // Column names without numbers, right above a row with numbers
    let begins = |rows: &[(u32, Row)]| {
        rows.windows(2).take(3).find(|pair| pair[0].1.len() > 1).is_some_and(|pair| {
            let digits = |row: &Row| row.iter().any(|(_, text)| has_digit(text));
            pair[1].0 == pair[0].0 + 1 && pair[1].1.len() > 1 && !digits(&pair[0].1) && digits(&pair[1].1)
        })
    };
    let mut sections = Vec::new();
    let mut start = 0;
    for end in 1..=rows.len() {
        if end == rows.len() || (rows[end].0 > rows[end - 1].0 + 1 && begins(&rows[end..])) {
            one_table(&rows[start..end], name, &mut sections);
            start = end;
        }
    }
    sections
}

/// Groups rows into passages and repeats the header row, so every number keeps its column name.
fn one_table(rows: &[(u32, Row)], name: &str, sections: &mut Vec<Section>) {
    // Titles and addresses above a table have fewer cells than its header
    let most = rows.iter().take(15).map(|(_, row)| row.len()).max().unwrap_or(0);
    let found = rows.iter().take(15).position(|(_, row)| row.len() > 1 && row.len() * 2 >= most);
    let amount = |text: &str| {
        let value: Option<f64> = text.trim_start_matches(['₹', '$', '€', '£', ' ']).replace(',', "").parse().ok();
        // Days and years are fine as column names
        value.is_some_and(|v| v.fract() != 0.0 || !(0.0..=31.0).contains(&v) && !(1900.0..=2100.0).contains(&v))
    };
    let found = found.filter(|index| !rows[*index].1.iter().any(|(_, text)| amount(text)));
    let from = rows.iter().take(15).filter_map(|(_, row)| row.first()).map(|(column, _)| *column).min().unwrap_or(0);
    let mut names: Row = found.map(|index| rows[index].1.clone()).unwrap_or_default();
    let mut body_start = found.map_or(0, |index| index + 1);
    // "Week 1" above "In" and "Out" becomes "Week 1 In" and "Week 1 Out"
    if let (Some(index), Some((_, below))) = (found, rows.get(body_start)) {
        let gaps = names.windows(2).any(|pair| pair[1].0 > pair[0].0 + 1) || names[0].0 > from;
        if gaps && below.len() >= names.len() && !below.iter().any(|(_, text)| has_digit(text)) && rows.len() > index + 2 {
            let mut both = names.clone();
            both.retain(|(column, _)| !below.iter().any(|(c, _)| c == column));
            for (column, text) in below {
                let group = names.iter().rfind(|(c, _)| c <= column).map_or(String::new(), |(_, t)| format!("{t} "));
                both.push((*column, format!("{group}{text}")));
            }
            both.sort_by_key(|(column, _)| *column);
            names = both;
            body_start += 1;
        }
    }
    let header = line(&names, from);
    let above: Vec<String> = rows[..found.unwrap_or(0)].iter().map(|(_, row)| line(row, from)).collect();
    let title: String = above.first().map(|t| t.chars().take(100).collect::<String>() + "\n").unwrap_or_default();
    // With very many columns the names go next to the values
    let wide = header.chars().count() > PASSAGE / 2;
    let header = if wide || header.is_empty() { String::new() } else { header + "\n" };
    // The names come first, the search looks for them there
    let mut top = header.clone() + &above.iter().map(|line| format!("{line}\n")).collect::<String>();
    let mut body = String::new();
    let mut size = top.chars().count();
    // The first passage also covers the rows above the table
    let (mut first, mut last) = (Some(rows[0].0), rows[body_start.max(1) - 1].0);
    let mut finish = |top: &str, body: &str, first: Option<u32>, last: u32| {
        let label = format!("{name}rows {} to {last}", first.unwrap_or(last));
        sections.push(Section { page: None, label, text: format!("{top}{body}") });
    };
    for (number, row) in &rows[body_start..] {
        let parts = if wide { pairs(row, &names) } else { vec![line(row, from)] };
        for part in parts {
            let length = part.chars().count() + 1;
            if !body.is_empty() && size + length > PASSAGE {
                finish(&top, &body, first, last);
                top = format!("{header}{title}");
                size = top.chars().count();
                body.clear();
                first = None;
            }
            first.get_or_insert(*number);
            last = *number;
            size += length;
            body.push_str(&part);
            body.push('\n');
        }
    }
    if !body.is_empty() || body_start == rows.len() {
        finish(&top, &body, first, last);
    }
}

/// A row as "Name: value" pairs in passages that all start with its first cell.
fn pairs(row: &Row, names: &Row) -> Vec<String> {
    let mut named = row.iter().map(|(column, text)| match names.binary_search_by_key(column, |(c, _)| *c) {
        Ok(index) => format!("{}: {text}", names[index].1.chars().take(60).collect::<String>()),
        Err(_) => text.clone(),
    });
    let first = named.next().unwrap_or_default();
    let mut parts = vec![first.clone()];
    for pair in named {
        let last = parts.last_mut().expect("it starts with one");
        if last.chars().count() + pair.chars().count() > PASSAGE * 9 / 10 {
            parts.push(format!("{first}, {pair}"));
        } else {
            last.push_str(", ");
            last.push_str(&pair);
        }
    }
    parts
}

fn sheets(path: &Path) -> Result<Vec<Section>> {
    let mut start = [0; 2];
    std::fs::File::open(path)?.read_exact(&mut start)?;
    let mut rows_by_name = Vec::new();
    if &start == b"PK" {
        // Also stops zip bombs before the sheet reader unpacks them
        let names = names(&open_archive(path)?);
        let has = |name: &str| names.iter().any(|n| n == name);
        if has("xl/workbook.bin") {
            all_rows(open_workbook::<Xlsb<_>, _>(path).map_err(unreadable)?, &mut rows_by_name)?;
        } else if has("content.xml") {
            all_rows(open_workbook::<Ods<_>, _>(path).map_err(unreadable)?, &mut rows_by_name)?;
        } else {
            modern_rows(open_workbook::<Xlsx<_>, _>(path).map_err(unreadable)?, &mut rows_by_name)?;
        }
    } else {
        all_rows(open_workbook::<Xls<_>, _>(path).map_err(unreadable)?, &mut rows_by_name)?;
    }
    let passages = |(name, rows)| table(rows, &format!("Sheet {name}, "));
    Ok(rows_by_name.into_iter().flat_map(passages).collect())
}

type Sheets = Vec<(String, Vec<(u32, Row)>)>;

fn unreadable(error: impl std::fmt::Display) -> anyhow::Error {
    if error.to_string().contains("password") {
        anyhow!("The spreadsheet is locked with a password")
    } else {
        anyhow!("The spreadsheet is damaged or not really a spreadsheet")
    }
}

/// Reads cell by cell. One stray cell in the last row must not fill the memory with a million empty rows.
fn modern_rows(mut book: Xlsx<std::io::BufReader<std::fs::File>>, sheets: &mut Sheets) -> Result<()> {
    let mut count = 0;
    for name in book.sheet_names().to_vec() {
        let Ok(mut reader) = book.worksheet_cells_reader(&name) else { continue };
        let code = |style: &calamine::Style| style.number_format.as_ref().map_or(Look::Plain, |f| look(&f.format_code));
        let looks: Vec<Look> = reader.styles().iter().map(code).collect();
        let mut rows: Vec<(u32, Row)> = Vec::new();
        // What comes before a broken spot is still worth reading
        while let Ok(Some((found, style))) = reader.next_cell_with_style_id() {
            count += 1;
            if count > MAX_CELLS {
                bail!("The spreadsheet has more than 2 million cells");
            }
            let (row, column) = found.get_position();
            let text = cell(found.get_value().clone().into(), looks.get(style).unwrap_or(&Look::Plain));
            if text.is_empty() {
                continue;
            }
            match rows.last_mut() {
                Some((number, cells)) if *number == row + 1 => cells.push((column, text)),
                _ => rows.push((row + 1, vec![(column, text)])),
            }
        }
        sheets.push((name, rows));
    }
    Ok(())
}

fn all_rows<B: calamine::Reader<std::io::BufReader<std::fs::File>>>(mut book: B, sheets: &mut Sheets) -> Result<()> {
    for name in book.sheet_names().to_vec() {
        let Ok(range) = book.worksheet_range(&name) else { continue };
        let (top, left) = range.start().unwrap_or_default();
        let filled = |row: &[Data]| -> Row {
            let cells = row.iter().zip(left..).filter(|(data, _)| **data != Data::Empty);
            cells.map(|(data, column)| (column, cell(data.clone(), &Look::Plain))).filter(|(_, t)| !t.is_empty()).collect()
        };
        let rows = range.rows().zip(top + 1..).map(|(row, number)| (number, filled(row)));
        sheets.push((name, rows.filter(|(_, row)| !row.is_empty()).collect()));
    }
    Ok(())
}

fn csv_rows(path: &Path) -> Result<Vec<Section>> {
    let text = read_text(path)?;
    // Excel puts the separator on top of some files
    let (separator, text) = match text.strip_prefix("sep=").and_then(|rest| rest.split_once('\n')) {
        Some((sign, rest)) if sign.trim_end_matches('\r').len() == 1 => (sign.as_bytes()[0], rest),
        _ => (separator(&text), text.as_str()),
    };
    let mut reader =
        csv::ReaderBuilder::new().has_headers(false).flexible(true).delimiter(separator).from_reader(text.as_bytes());
    let mut rows = Vec::new();
    for record in reader.records().flatten() {
        let number = record.position().map_or(1, |p| p.line()) as u32;
        let cells = (0..).zip(record.iter()).filter(|(_, c)| !c.trim().is_empty());
        let row: Row = cells.map(|(column, c)| (column, c.trim().replace(['\n', '\r'], " "))).collect();
        if !row.is_empty() {
            rows.push((number, row));
        }
    }
    let mut sections = table(rows, "");
    for section in &mut sections {
        section.label = section.label.replacen("rows", "Rows", 1);
    }
    Ok(sections)
}

/// The sign that splits most lines into the same number of parts.
fn separator(text: &str) -> u8 {
    let score = |sign: u8| {
        let count = |line: &str| {
            let mut quoted = false;
            let signs = line.bytes().filter(|b| {
                quoted ^= *b == b'"';
                *b == sign && !quoted
            });
            signs.count()
        };
        let counts: Vec<usize> = text.lines().filter(|l| !l.trim().is_empty()).take(20).map(count).collect();
        let same = |n: usize| counts.iter().filter(|c| **c == n).count();
        counts.iter().filter(|n| **n > 0).map(|n| (same(*n), *n)).max().unwrap_or_default()
    };
    // The last one wins a tie
    *b"|\t;,".iter().max_by_key(|sign| score(**sign)).expect("there are four")
}

fn read_text(path: &Path) -> Result<String> {
    if path.metadata()?.len() > MAX_TEXT {
        bail!("The text is longer than 50 MB");
    }
    let text = decode(&std::fs::read(path)?);
    let start = || text.chars().take(4000);
    let odd = start().filter(|c| (c.is_control() && !c.is_whitespace()) || *c == '\u{fffd}').count();
    if odd * 20 > start().count() {
        bail!("This is not a text file");
    }
    Ok(text)
}

fn decode(bytes: &[u8]) -> String {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode(bytes).0.into_owned();
    }
    // Windows programs sometimes save UTF-16 without saying so. Every second byte is then zero.
    let start = &bytes[..bytes.len().min(2000)];
    let zeros = |side: usize| start.iter().skip(side).step_by(2).filter(|b| **b == 0).count() * 5 > start.len();
    let encoding = match (zeros(0), zeros(1)) {
        (false, true) => encoding_rs::UTF_16LE,
        (true, false) => encoding_rs::UTF_16BE,
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => return text.to_string(),
            // The end was cut off inside a letter
            Err(error) if error.error_len().is_none() => return String::from_utf8_lossy(bytes).into_owned(),
            Err(_) => {
                // Old web pages name their encoding
                let start = String::from_utf8_lossy(start).to_ascii_lowercase();
                let label = start.split_once("charset=").map(|(_, rest)| rest.trim_start_matches(['"', '\'']));
                let label = label.and_then(|l| l.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').next());
                match label.and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes())) {
                    Some(encoding) if encoding != encoding_rs::UTF_8 => encoding,
                    _ => encoding_rs::WINDOWS_1252,
                }
            }
        },
    };
    encoding.decode_without_bom_handling(bytes).0.into_owned()
}

fn mark_headings(path: &Path, text: String) -> String {
    let markdown = path.extension().is_some_and(|e| !e.eq_ignore_ascii_case("txt"));
    if !markdown {
        return text;
    }
    let heading = |line: &str| line.starts_with('#') && line.trim_start_matches('#').starts_with(' ');
    let lines = text.lines().map(|line| if heading(line) { format!("{HEADING}{line}\n") } else { format!("{line}\n") });
    lines.collect()
}

// ---------- Splitting ----------

fn clean(text: &str) -> String {
    let joined = join_hyphens(&text.replace("\r\n", "\n"));
    let mut out = String::with_capacity(joined.len());
    let mut blank = 0;
    for line in joined.split(['\n', '\r']) {
        let line = line.replace(['\u{ad}', '\u{feff}', '\u{fffd}', '\0'], "");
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
        while rest.next_if(|next| matches!(next, '\n' | ' ')).is_some() {}
        if !(out.ends_with(char::is_lowercase) && rest.peek().is_some_and(|next| next.is_lowercase())) {
            out.push('-');
        }
    }
    out
}

/// A line of a long text with the heading and the column names above it.
struct Line {
    start: usize,
    heading: Option<(usize, usize)>,
    names: Option<(usize, usize)>,
    in_table: bool,
}

fn lines_of(text: &[char]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    let (mut heading, mut names) = (None, None);
    // Lines since the last table row. One without cells may be the rest of a long cell.
    let mut away = 2;
    for line in text.split(|c| *c == '\n') {
        let range = (start, start + line.len());
        let row = line.windows(3).any(|w| w == [' ', '|', ' ']);
        if row {
            let words = !line.iter().any(|c| c.is_numeric()) && line.len() < 300;
            // The names are not always on top, a letterhead can also have two parts
            if away > 1 {
                names = words.then_some(range);
            } else if names.is_none() && words && line.iter().filter(|c| **c == '|').count() > 1 {
                names = Some(range);
            }
            away = 0;
        } else {
            away = if line.is_empty() { 2 } else { away + 1 };
            if away > 1 {
                names = None;
            }
        }
        if line.first() == Some(&HEADING) {
            heading = (line.len() < 200).then_some(range);
        }
        lines.push(Line { start, heading, names, in_table: row });
        start = range.1 + 1;
    }
    lines
}

/// Cuts a text into passages. Each one repeats the heading and the column names it would otherwise lose.
pub(crate) fn split(section: Section) -> Vec<Section> {
    let text: Vec<char> = clean(&section.text).chars().collect();
    if !text.iter().any(|c| c.is_alphanumeric()) {
        return Vec::new();
    }
    let long = |start: usize| text.len() - start > PASSAGE + PASSAGE / 4;
    let lines = if long(0) { lines_of(&text) } else { Vec::new() };
    let above = |start: usize| {
        let Some(line) = lines.get(lines.partition_point(|l| l.start <= start).wrapping_sub(1)) else { return String::new() };
        let ranges = [line.heading, line.names.filter(|_| line.in_table)].into_iter().flatten();
        ranges.filter(|(_, end)| *end <= start).map(|(from, to)| text[from..to].iter().collect::<String>() + "\n").collect()
    };
    let mut parts = Vec::new();
    let mut start = 0;
    // A little slack avoids a tiny leftover passage at the end
    while long(start) {
        let end = break_point(&text, start + PASSAGE / 2, start + PASSAGE);
        parts.push(above(start) + &text[start..end].iter().collect::<String>());
        let back = end.saturating_sub(OVERLAP).max(start + 1);
        // Half a table row says nothing, so those only start at a new line
        let in_row = lines.get(lines.partition_point(|l| l.start < end).wrapping_sub(1)).is_some_and(|l| l.in_table);
        start = (back..end)
            .find(|i| text[i - 1] == '\n')
            .or_else(|| (back..end).find(|i| text[i - 1].is_whitespace() && !(in_row && text[end - 1] == '\n')))
            .unwrap_or(end);
    }
    parts.push(above(start) + &text[start..].iter().collect::<String>());
    parts
        .into_iter()
        .map(|text| text.replace(HEADING, "").trim().to_string())
        .filter(|text| !text.is_empty())
        .map(|text| Section { page: section.page, label: section.label.clone(), text })
        .collect()
}

/// The best place to cut between `low` and `high`: heading, paragraph, line, sentence, then word.
fn break_point(text: &[char], low: usize, high: usize) -> usize {
    let find = |ok: &dyn Fn(usize) -> bool| (low..high).rev().find(|i| ok(*i)).map(|i| i + 1);
    find(&|i| text[i] == '\n' && text[i + 1] == HEADING)
        .or_else(|| find(&|i| text[i] == '\n' && text[i - 1] == '\n'))
        .or_else(|| find(&|i| text[i] == '\n'))
        .or_else(|| find(&|i| text[i] == ' ' && matches!(text[i - 1], '.' | '?' | '!' | '।')))
        .or_else(|| find(&|i| text[i].is_whitespace()))
        .unwrap_or(high)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chats_handed_out_by_telegram_and_instagram_are_read() {
        let telegram = r#"{"chats":{"list":[{"name":"Tara","type":"personal_chat","messages":[
            {"type":"service","date":"2026-03-05T09:00:00","text":""},
            {"type":"message","date":"2026-03-05T09:14:02","from":"Tara","text":["Rate is on ",{"type":"link","text":"falcon.test"}]}]},
            {"name":"Kiran","messages":[{"type":"message","date":"2026-03-06T10:00:00","from":"Kiran","text":"Paid"}]}]}}"#;
        let found = chat_list(telegram).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found[0].text.ends_with("Telegram chat with Tara\n[5 Mar 2026, 09:14] Tara: Rate is on falcon.test"));
        assert!(found[1].text.ends_with("Telegram chat with Kiran\n[6 Mar 2026, 10:00] Kiran: Paid"));

        let instagram = r#"{"participants":[{"name":"Sana"}],"title":"Sana","messages":[
            {"sender_name":"Dev","timestamp_ms":1772700000000,"content":"Second"},
            {"sender_name":"Sana","timestamp_ms":1772600000000,"content":"First \u00f0\u009f\u0091\u008d"},
            {"sender_name":"Sana","timestamp_ms":1772500000000,"photos":[]}]}"#;
        let found = chat_list(instagram).unwrap();
        assert_eq!(found.len(), 1);
        let text = &found[0].text;
        assert!(text.contains("Instagram chat with Sana") && text.find("Sana: First 👍") < text.find("Dev: Second"));

        assert!(chat_list(r#"{"score": 3}"#).is_err());
        assert!(is_chat_list(Path::new("message_12.json")) && is_chat_list(Path::new("result.json")));
        assert!(!is_chat_list(Path::new("package.json")) && !is_chat_list(Path::new("message_a.json")));
    }

    #[test]
    fn words_broken_across_lines_are_joined() {
        assert_eq!(clean("an imple\u{2}mentation of the agree\u{2}\r\nment"), "an implementation of the agreement");
        assert_eq!(clean("year 2024\u{2}25, FB\u{2}\n1041"), "year 2024-25, FB-1041");
    }
}
