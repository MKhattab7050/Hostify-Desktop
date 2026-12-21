use super::KnowledgeError;
use std::path::{Component, Path, PathBuf};
const MAX_FILE: u64 = 25 * 1024 * 1024;
const MAX_CHARS: usize = 2_000_000;
fn err(code: &'static str, message: &str) -> KnowledgeError {
    KnowledgeError::new(code, message)
}
pub fn safe_display_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && !matches!(*c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .take(200)
        .collect();
    if cleaned.trim().is_empty() {
        "Untitled".into()
    } else {
        cleaned
    }
}
pub fn check_import_path(path: &Path) -> Result<PathBuf, KnowledgeError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(err("unsafe_path", "The file path is unsafe."));
        }
        current.push(component.as_os_str());
        let meta = std::fs::symlink_metadata(&current)
            .map_err(|_| err("unsafe_path", "The file path cannot be accessed."))?;
        if meta.file_type().is_symlink() {
            return Err(err(
                "unsafe_path",
                "This file is a link or a cloud placeholder, such as an online-only OneDrive file. Copy it to a regular folder and try again.",
            ));
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(err(
                    "unsafe_path",
                    "This file is a link or a cloud placeholder, such as an online-only OneDrive file. Copy it to a regular folder and try again.",
                ));
            }
        }
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| err("unsafe_path", "The file path cannot be accessed."))?;
    let meta = std::fs::metadata(&canonical)
        .map_err(|_| err("unsafe_path", "The file cannot be accessed."))?;
    if !meta.is_file() {
        return Err(err("unsafe_path", "Choose a regular file."));
    }
    let ext = canonical
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "txt" | "md" | "pdf") {
        return Err(err(
            "unsupported_format",
            "Choose a TXT, Markdown, or PDF file.",
        ));
    }
    if meta.len() > MAX_FILE {
        return Err(err("file_too_large", "The file exceeds 25 MiB."));
    }
    Ok(canonical)
}
fn check_size(path: &Path) -> Result<(), KnowledgeError> {
    let size = std::fs::metadata(path)
        .map_err(|_| err("extraction_failed", "The file could not be read."))?
        .len();
    if size > MAX_FILE {
        return Err(err("file_too_large", "The file exceeds 25 MiB."));
    }
    Ok(())
}
fn validate(pages: Vec<String>) -> Result<Vec<String>, KnowledgeError> {
    if pages.iter().map(|p| p.chars().count()).sum::<usize>() > MAX_CHARS {
        return Err(err("content_too_large", "The extracted text is too large."));
    }
    if pages.iter().all(|p| p.trim().is_empty()) {
        return Err(err(
            "no_text",
            "No text was found. Scanned PDFs need OCR, which is unsupported.",
        ));
    }
    Ok(pages)
}
pub fn extract_text(path: &Path) -> Result<String, KnowledgeError> {
    check_size(path)?;
    let bytes =
        std::fs::read(path).map_err(|_| err("extraction_failed", "The file could not be read."))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| err("extraction_failed", "Text files must be UTF-8."))?;
    Ok(validate(vec![text.trim_start_matches('\u{feff}').to_owned()])?.remove(0))
}
pub fn extract_pdf_pages(path: &Path) -> Result<Vec<String>, KnowledgeError> {
    check_size(path)?;
    let bytes =
        std::fs::read(path).map_err(|_| err("extraction_failed", "The file could not be read."))?;
    let doc = lopdf::Document::load_mem(&bytes).map_err(|_| {
        if bytes
            .windows(b"/Encrypt".len())
            .any(|window| window == b"/Encrypt")
        {
            err("encrypted_pdf", "Encrypted PDFs are not supported.")
        } else {
            err("extraction_failed", "The PDF could not be read.")
        }
    })?;
    if doc.is_encrypted() || doc.was_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err(err("encrypted_pdf", "Encrypted PDFs are not supported."));
    }
    if doc.get_pages().len() > 2000 {
        return Err(err("too_many_pages", "The PDF exceeds 2,000 pages."));
    }
    let pages = pdf_extract::extract_text_by_pages(path)
        .map_err(|_| err("extraction_failed", "The PDF text could not be extracted."))?;
    validate(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::content::{Content, Operation};
    use lopdf::{Document, Object, Stream, dictionary};
    fn pdf(path: &Path, text: bool) {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(
            dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
        );
        let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
        let ops = if text {
            vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 12.into()]),
                Operation::new("Td", vec![20.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal("Hello PDF")]),
                Operation::new("ET", vec![]),
            ]
        } else {
            vec![]
        };
        let content = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode().unwrap(),
        ));
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()], "Contents" => content, "Resources" => resources });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(
                dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 },
            ),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        doc.save(path).unwrap();
    }
    #[test]
    fn extracts_text_and_generated_pdfs() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["txt", "md"] {
            let path = dir.path().join(format!("input.{ext}"));
            std::fs::write(&path, "Hello\nworld").unwrap();
            assert_eq!(extract_text(&path).unwrap(), "Hello\nworld");
        }
        let path = dir.path().join("text.pdf");
        pdf(&path, true);
        assert!(extract_pdf_pages(&path).unwrap()[0].contains("Hello PDF"));
        pdf(&path, false);
        assert_eq!(extract_pdf_pages(&path).unwrap_err().code, "no_text");
        std::fs::write(&path, b"invalid /Encrypt bytes").unwrap();
        assert_eq!(extract_pdf_pages(&path).unwrap_err().code, "encrypted_pdf");
    }
}
