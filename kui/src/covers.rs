use image::imageops::{resize, FilterType};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const CACHE_DIR: &str = "/mnt/us/apps/kui/covers";

pub struct CoverImage {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct EpubMeta {
    pub series: Option<String>,
    pub series_index: Option<String>,
}

fn fnv1a_hex(s: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn cache_path(book_path: &Path, w: u32, h: u32) -> PathBuf {
    let key = fnv1a_hex(&book_path.to_string_lossy());
    Path::new(CACHE_DIR).join(format!("{key}_{w}x{h}.y8"))
}

fn meta_cache_path(book_path: &Path) -> PathBuf {
    let key = fnv1a_hex(&book_path.to_string_lossy());
    Path::new(CACHE_DIR).join(format!("{key}.meta"))
}

fn extract_attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    for quote in ['"', '\''] {
        let pat = format!("{attr}={quote}");
        if let Some(pos) = tag.find(&pat) {
            let rest = &tag[pos + pat.len()..];
            if let Some(end) = rest.find(quote) {
                return Some(&rest[..end]);
            }
        }
    }
    None
}

fn resolve_zip_path(opf_path: &str, href: &str) -> String {
    let clean_href = href.split('#').next().unwrap_or(href).trim_start_matches('/');
    let decoded = clean_href.replace("%20", " ");
    let base = match opf_path.rfind('/') {
        Some(idx) => &opf_path[..=idx],
        None => "",
    };
    let combined = format!("{base}{decoded}");
    let mut parts: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jpg") || lower.ends_with(".jpeg") || lower.ends_with(".png")
}

fn find_opf_path(zip: &mut ZipArchive<File>) -> Option<String> {
    if let Ok(mut container) = zip.by_name("META-INF/container.xml") {
        let mut xml = String::new();
        let _ = container.read_to_string(&mut xml);
        if let Some(fp) = extract_attr(&xml, "full-path") {
            return Some(fp.to_string());
        }
    }
    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            if entry.name().to_ascii_lowercase().ends_with(".opf") {
                return Some(entry.name().to_string());
            }
        }
    }
    None
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .trim()
        .to_string()
}

/// Extract series name & index from EPUB OPF (supports both Calibre EPUB2 meta and EPUB3 belongs-to-collection).
pub fn load_epub_meta(book_path: &Path) -> EpubMeta {
    let ext = match book_path.extension().and_then(|s| s.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("epub") => e,
        _ => return EpubMeta::default(),
    };
    let _ = ext;

    let mpath = meta_cache_path(book_path);
    if let Ok(text) = fs::read_to_string(&mpath) {
        let mut lines = text.lines();
        let series = lines.next().filter(|s| !s.is_empty()).map(|s| s.to_string());
        let series_index = lines.next().filter(|s| !s.is_empty()).map(|s| s.to_string());
        return EpubMeta { series, series_index };
    }

    let mut meta = EpubMeta::default();
    if let Ok(file) = File::open(book_path) {
        if let Ok(mut zip) = ZipArchive::new(file) {
            if let Some(opf) = find_opf_path(&mut zip) {
                if let Ok(mut f) = zip.by_name(&opf) {
                    let mut xml = String::new();
                    let _ = f.read_to_string(&mut xml);

                    let mut pos = 0;
                    while let Some(rel) = xml[pos..].find("<meta") {
                        let start = pos + rel;
                        let rest = &xml[start..];
                        let gt = match rest.find('>') {
                            Some(g) => g,
                            None => break,
                        };
                        let tag = &rest[..=gt];
                        let after = &rest[gt + 1..];

                        // EPUB2 / Calibre: <meta name="calibre:series" content="..."/>
                        if let Some(name) = extract_attr(tag, "name") {
                            if name == "calibre:series" {
                                if let Some(c) = extract_attr(tag, "content") {
                                    let val = xml_unescape(c);
                                    if !val.is_empty() {
                                        meta.series = Some(val);
                                    }
                                }
                            } else if name == "calibre:series_index" {
                                if let Some(c) = extract_attr(tag, "content") {
                                    let val = xml_unescape(c);
                                    if !val.is_empty() {
                                        meta.series_index = Some(val);
                                    }
                                }
                            }
                        }

                        // EPUB3: <meta property="belongs-to-collection">...</meta>
                        if let Some(prop) = extract_attr(tag, "property") {
                            if !tag.ends_with("/>") {
                                if let Some(close) = after.find("</meta>") {
                                    let inner = xml_unescape(&after[..close]);
                                    if prop == "belongs-to-collection" && meta.series.is_none() && !inner.is_empty() {
                                        meta.series = Some(inner);
                                    } else if prop == "group-position" && meta.series_index.is_none() && !inner.is_empty() {
                                        meta.series_index = Some(inner);
                                    }
                                }
                            }
                        }
                        pos = start + gt + 1;
                    }
                }
            }
        }
    }

    // Normalize index like "1.0" -> "1"
    if let Some(ref idx) = meta.series_index {
        if let Some(stripped) = idx.strip_suffix(".0") {
            meta.series_index = Some(stripped.to_string());
        }
    }

    let _ = fs::create_dir_all(CACHE_DIR);
    let cache_txt = format!(
        "{}\n{}\n",
        meta.series.as_deref().unwrap_or(""),
        meta.series_index.as_deref().unwrap_or("")
    );
    let _ = fs::write(&mpath, cache_txt);
    meta
}

fn find_epub_cover_bytes(book_path: &Path) -> Option<Vec<u8>> {
    let ext = book_path.extension()?.to_str()?.to_ascii_lowercase();
    if ext != "epub" {
        return None;
    }
    let file = File::open(book_path).ok()?;
    let mut zip = ZipArchive::new(file).ok()?;

    let opf_path = find_opf_path(&mut zip);

    let mut candidates: Vec<String> = Vec::new();
    if let Some(ref opf) = opf_path {
        if let Ok(mut f) = zip.by_name(opf) {
            let mut xml = String::new();
            let _ = f.read_to_string(&mut xml);

            let mut meta_cover_id: Option<String> = None;
            for chunk in xml.split('<') {
                let tag = chunk.split('>').next().unwrap_or("");
                let trimmed = tag.trim_start();
                if trimmed.starts_with("meta ") || trimmed.starts_with("meta\n") || trimmed.starts_with("meta\t") {
                    if extract_attr(trimmed, "name") == Some("cover") {
                        if let Some(content) = extract_attr(trimmed, "content") {
                            meta_cover_id = Some(content.to_string());
                        }
                    }
                }
            }

            for chunk in xml.split('<') {
                let tag = chunk.split('>').next().unwrap_or("");
                let trimmed = tag.trim_start();
                if !(trimmed.starts_with("item ") || trimmed.starts_with("item\n") || trimmed.starts_with("item\t")) {
                    continue;
                }
                let href = match extract_attr(trimmed, "href") {
                    Some(h) if is_image_name(h) => h,
                    _ => continue,
                };
                let props = extract_attr(trimmed, "properties").unwrap_or("");
                let id = extract_attr(trimmed, "id").unwrap_or("");
                if props.split_whitespace().any(|p| p == "cover-image") {
                    candidates.insert(0, resolve_zip_path(opf, href));
                } else if meta_cover_id.as_deref() == Some(id) {
                    candidates.push(resolve_zip_path(opf, href));
                } else if id.to_ascii_lowercase().contains("cover")
                    || href.to_ascii_lowercase().contains("cover")
                {
                    candidates.push(resolve_zip_path(opf, href));
                }
            }
        }
    }

    for i in 0..zip.len() {
        if let Ok(entry) = zip.by_index(i) {
            let name = entry.name();
            if is_image_name(name) && name.to_ascii_lowercase().contains("cover") {
                candidates.push(name.to_string());
            }
        }
    }

    for cand in candidates {
        if let Ok(mut entry) = zip.by_name(&cand) {
            if entry.size() > 8 * 1024 * 1024 {
                continue;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            if entry.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
                return Some(buf);
            }
        }
    }
    None
}

/// Floyd-Steinberg dither to 16 crisp grayscale e-ink levels (0, 17, 34, ..., 255).
fn dither_eink_16(mut img: Vec<u8>, w: usize, h: usize) -> Vec<u8> {
    let mut err_buf: Vec<i16> = img.iter().map(|&v| v as i16).collect();
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let old = err_buf[idx].clamp(0, 255);
            let q = ((old + 8) / 17) * 17;
            let new_val = q.clamp(0, 255);
            img[idx] = new_val as u8;
            let err = old - new_val;
            if x + 1 < w {
                err_buf[idx + 1] += (err * 7) / 16;
            }
            if y + 1 < h {
                if x > 0 {
                    err_buf[idx + w - 1] += (err * 3) / 16;
                }
                err_buf[idx + w] += (err * 5) / 16;
                if x + 1 < w {
                    err_buf[idx + w + 1] += err / 16;
                }
            }
        }
    }
    img
}

/// Load cached cover thumbnail or extract, aspect-fill crop, resize, dither, and cache from EPUB.
pub fn load_cover(book_path: &Path, w: u32, h: u32) -> Option<CoverImage> {
    let cpath = cache_path(book_path, w, h);
    let expected = (w * h) as usize;
    if let Ok(bytes) = fs::read(&cpath) {
        if bytes.len() == expected {
            return Some(CoverImage {
                w,
                h,
                pixels: bytes,
            });
        }
    }

    let raw = find_epub_cover_bytes(book_path)?;
    let decoded = image::load_from_memory(&raw).ok()?;
    let gray = decoded.to_luma8();

    let (gw, gh) = gray.dimensions();
    if gw == 0 || gh == 0 {
        return None;
    }
    let target_ratio = w as f32 / h as f32;
    let src_ratio = gw as f32 / gh as f32;
    let cropped = if src_ratio > target_ratio * 1.05 {
        let new_w = ((gh as f32) * target_ratio).round().max(1.0) as u32;
        let x0 = (gw.saturating_sub(new_w)) / 2;
        image::imageops::crop_imm(&gray, x0, 0, new_w.min(gw), gh).to_image()
    } else if src_ratio < target_ratio * 0.95 {
        let new_h = ((gw as f32) / target_ratio).round().max(1.0) as u32;
        let y0 = (gh.saturating_sub(new_h)) / 2;
        image::imageops::crop_imm(&gray, 0, y0, gw, new_h.min(gh)).to_image()
    } else {
        gray
    };

    let resized = resize(&cropped, w, h, FilterType::Triangle);
    let dithered = dither_eink_16(resized.into_raw(), w as usize, h as usize);

    let _ = fs::create_dir_all(CACHE_DIR);
    let tmp = cpath.with_extension("y8.tmp");
    if fs::write(&tmp, &dithered).is_ok() {
        let _ = fs::rename(&tmp, &cpath);
    }

    Some(CoverImage {
        w,
        h,
        pixels: dithered,
    })
}

#[derive(Clone, Debug, Default)]
pub struct BookDetails {
    pub description: Option<String>,
    pub words: Option<u32>,
}

fn details_cache_path(book_path: &Path) -> PathBuf {
    let key = fnv1a_hex(&book_path.to_string_lossy());
    Path::new(CACHE_DIR).join(format!("{key}.about"))
}

/// The word count, if this book's details have been read before.
pub fn cached_words(book_path: &Path) -> Option<u32> {
    fs::read_to_string(details_cache_path(book_path)).ok()?.lines().next()?.trim().parse().ok()
}

/// Text content of an HTML fragment: tags dropped, common entities decoded, whitespace collapsed.
fn html_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = xml_unescape(&out).replace("&nbsp;", " ").replace("&#160;", " ").replace("&rsquo;", "\u{2019}");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Blurb from the OPF's dc:description and a word count over the book's XHTML.
/// Counting reads the whole EPUB once; the result is cached beside the covers.
pub fn load_book_details(book_path: &Path) -> BookDetails {
    let cpath = details_cache_path(book_path);
    if let Ok(text) = fs::read_to_string(&cpath) {
        let (words, desc) = text.split_once('\n').unwrap_or((text.as_str(), ""));
        return BookDetails {
            words: words.trim().parse().ok(),
            description: Some(desc.trim().to_string()).filter(|d| !d.is_empty()),
        };
    }

    let mut details = BookDetails::default();
    let is_epub = book_path
        .extension()
        .and_then(|e| e.to_str())
        .map_or(false, |e| e.eq_ignore_ascii_case("epub"));
    if !is_epub {
        return details;
    }
    let Ok(file) = File::open(book_path) else { return details };
    let Ok(mut zip) = ZipArchive::new(file) else { return details };

    if let Some(opf) = find_opf_path(&mut zip) {
        if let Ok(mut f) = zip.by_name(&opf) {
            let mut xml = String::new();
            let _ = f.read_to_string(&mut xml);
            if let Some(open) = xml.find("<dc:description") {
                let rest = &xml[open..];
                if let (Some(gt), Some(close)) = (rest.find('>'), rest.find("</dc:description>")) {
                    if gt < close {
                        // Descriptions are often escaped HTML: unescape first, then strip the tags
                        let text = html_text(&xml_unescape(&rest[gt + 1..close]));
                        details.description = Some(text).filter(|t| !t.is_empty());
                    }
                }
            }
        }
    }

    let mut words: u32 = 0;
    for i in 0..zip.len() {
        let Ok(mut entry) = zip.by_index(i) else { continue };
        let name = entry.name().to_ascii_lowercase();
        let page = [".xhtml", ".html", ".htm", ".xml"].iter().any(|e| name.ends_with(e));
        if !page || entry.size() > 16 * 1024 * 1024 {
            continue;
        }
        let mut html = String::new();
        if entry.read_to_string(&mut html).is_err() {
            continue;
        }
        let body = match html.find("<body") {
            Some(b) => &html[b..],
            None if name.ends_with(".xml") => continue,
            None => html.as_str(),
        };
        words += html_text(body)
            .split_whitespace()
            .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
            .count() as u32;
    }
    details.words = Some(words).filter(|&w| w > 0);

    let _ = fs::create_dir_all(CACHE_DIR);
    let body = format!(
        "{}\n{}\n",
        details.words.map(|w| w.to_string()).unwrap_or_default(),
        details.description.as_deref().unwrap_or("")
    );
    let _ = fs::write(&cpath, body);
    details
}
