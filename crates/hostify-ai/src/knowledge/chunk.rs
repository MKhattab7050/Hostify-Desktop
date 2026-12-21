use super::KnowledgeError;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeChunk {
    pub ordinal: usize,
    pub text: String,
    pub page: Option<usize>,
    pub heading: Option<String>,
    pub line_start: Option<usize>,
    pub line_end: Option<usize>,
}
// Split large spans at progressively finer boundaries, retaining their separators.
fn split_span(
    chars: &[char],
    start: usize,
    end: usize,
    level: u8,
    spans: &mut Vec<(usize, usize)>,
) {
    if end - start <= 800 {
        spans.push((start, end));
        return;
    }
    if level == 3 {
        let mut pos = start;
        while pos < end {
            let next = (pos + 800).min(end);
            spans.push((pos, next));
            pos = next;
        }
        return;
    }
    let mut boundaries = Vec::new();
    for i in start..end {
        let boundary = match level {
            0 => {
                chars[i] == '\n' && {
                    let mut j = i + 1;
                    while j < end && matches!(chars[j], ' ' | '\t' | '\r') {
                        j += 1;
                    }
                    j < end && chars[j] == '\n'
                }
            }
            1 => {
                matches!(chars[i], '.' | '!' | '?' | '\u{061f}' | '\u{06d4}')
                    && (i + 1 == end || chars[i + 1].is_whitespace())
            }
            _ => chars[i].is_whitespace(),
        };
        if boundary {
            boundaries.push(i + 1);
        }
    }
    let mut pos = start;
    for next in boundaries.into_iter().chain(std::iter::once(end)) {
        if next > pos {
            split_span(chars, pos, next, level + 1, spans);
        }
        pos = next;
    }
}

pub fn chunk_pages(
    pages: &[String],
    markdown: bool,
    pdf: bool,
) -> Result<Vec<KnowledgeChunk>, KnowledgeError> {
    let mut out = Vec::new();
    let mut heading: Option<String> = None;
    let mut fence: Option<&str> = None;
    for (pi, page) in pages.iter().enumerate() {
        let chars: Vec<char> = page.chars().collect();
        let mut regions = Vec::new();
        let mut region_start = 0;
        let mut region_heading = heading.clone();
        let mut offset = 0;
        for line in page.split_inclusive('\n') {
            let trimmed = line.trim_start();
            let marker = if trimmed.starts_with("```") {
                Some("```")
            } else if trimmed.starts_with("~~~") {
                Some("~~~")
            } else {
                None
            };
            if markdown {
                if let Some(open) = fence {
                    if marker == Some(open) {
                        fence = None;
                    }
                } else if let Some(marker) = marker {
                    fence = Some(marker);
                } else if trimmed.starts_with('#')
                    && trimmed.trim_start_matches('#').starts_with(' ')
                {
                    if offset > region_start {
                        regions.push((region_start, offset, region_heading));
                    }
                    heading = Some(trimmed.trim_start_matches('#').trim().to_owned());
                    region_heading = heading.clone();
                    region_start = offset;
                }
            }
            offset += line.chars().count();
        }
        if region_start < chars.len() {
            regions.push((region_start, chars.len(), region_heading));
        }
        let mut line_at = Vec::with_capacity(chars.len() + 1);
        let mut line = 1;
        for &ch in &chars {
            line_at.push(line);
            if ch == '\n' {
                line += 1;
            }
        }
        line_at.push(line);
        for (start, end, region_heading) in regions {
            let mut spans = Vec::new();
            // Always start with paragraph boundaries, even for a short region.
            let mut paragraph_start = start;
            for i in start..end {
                if chars[i] == '\n' {
                    let mut j = i + 1;
                    while j < end && matches!(chars[j], ' ' | '\t' | '\r') {
                        j += 1;
                    }
                    if j < end && chars[j] == '\n' {
                        split_span(&chars, paragraph_start, i + 1, 1, &mut spans);
                        paragraph_start = i + 1;
                    }
                }
            }
            if paragraph_start < end {
                split_span(&chars, paragraph_start, end, 1, &mut spans);
            }
            let mut pending: Option<(usize, usize)> = None;
            for (a, b) in spans.into_iter().chain(std::iter::once((end, end))) {
                if let Some((first, last)) = pending
                    && (b - first > 800 || a == end)
                {
                    let mut left = first;
                    let mut right = last;
                    while left < right && chars[left].is_whitespace() {
                        left += 1;
                    }
                    while right > left && chars[right - 1].is_whitespace() {
                        right -= 1;
                    }
                    if left < right {
                        if out.len() >= 20_000 {
                            return Err(KnowledgeError::new(
                                "content_too_large",
                                "The document has too many chunks.",
                            ));
                        }
                        out.push(KnowledgeChunk {
                            ordinal: out.len(),
                            text: chars[left..right].iter().collect(),
                            page: pdf.then_some(pi + 1),
                            heading: region_heading.clone(),
                            line_start: (!pdf).then_some(line_at[left]),
                            line_end: (!pdf).then_some(line_at[right - 1]),
                        });
                    }
                    pending = None;
                }
                if a < b {
                    pending = Some(match pending {
                        Some((first, _)) => (first, b),
                        None => (a, b),
                    });
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paragraphs_lines_and_arabic_limit() {
        let page = format!(
            "First line\nsecond line\n\n{}\nlast",
            "\u{0643}".repeat(1601)
        );
        let chunks = chunk_pages(&[page], false, false).unwrap();
        assert!(chunks.iter().all(|c| c.text.chars().count() <= 800));
        assert!(chunks[0].text.contains("First line\nsecond line"));
        assert_eq!(
            (chunks[0].line_start, chunks[0].line_end),
            (Some(1), Some(2))
        );
        assert_eq!(chunks.last().unwrap().line_end, Some(5));
    }
    #[test]
    fn fenced_heading_is_ignored() {
        let text = "# Real\n```\n~~~\n# Fake\n```\ncontent";
        let chunks = chunk_pages(&[text.into()], true, false).unwrap();
        assert!(chunks.iter().all(|c| c.heading.as_deref() == Some("Real")));
    }
}
