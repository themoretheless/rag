//! Text chunking: trait, factory, and fixed-size implementation.

pub mod code_structure;
pub mod fixed;

pub use code_structure::{StructuralChunk, is_structural_language, structural_code_chunks};
pub use fixed::FixedChunker;

/// Splits document text into content windows with character offsets.
pub trait Chunker {
    /// Split `text` into chunks.
    ///
    /// Each item is `(content, char_start, char_end)` where offsets are
    /// relative to the original `text` (half-open range semantics:
    /// `content` equals `text[char_start as usize..char_end as usize]`
    /// for the underlying char-index mapping used by the implementation).
    fn chunk(&self, text: &str) -> Vec<(String, i32, i32)>;
}

/// Build a fixed-size char chunker from configuration values.
pub fn from_config(chunk_size: usize, overlap: usize) -> FixedChunker {
    FixedChunker::new(chunk_size, overlap)
}

/// Split source code while preferring line and block boundaries near the end
/// of each configured window. Offsets retain the existing character semantics.
pub fn code_chunks(text: &str, chunk_size: usize, overlap: usize) -> Vec<(String, i32, i32)> {
    if text.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut chunks = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let ideal_end = (start + chunk_size.max(1)).min(chars.len());
        let mut end = ideal_end;
        if ideal_end < chars.len() {
            let search_from = start + ((ideal_end - start) * 60 / 100);
            if let Some(relative) = chars[search_from..ideal_end]
                .windows(2)
                .rposition(|pair| pair == ['\n', '\n'] || pair == ['}', '\n'])
            {
                end = search_from + relative + 2;
            } else if let Some(relative) = chars[search_from..ideal_end]
                .iter()
                .rposition(|c| *c == '\n')
            {
                end = search_from + relative + 1;
            }
        }
        let content = chars[start..end].iter().collect();
        chunks.push((content, start as i32, end as i32));
        if end == chars.len() {
            break;
        }
        let next = end.saturating_sub(overlap.min(end - start - 1));
        start = next.max(start + 1);
    }
    chunks
}

/// Return Markdown heading metadata active at each chunk start offset.
///
/// The result follows the input chunk order. Each item is `(heading_path, section)`,
/// where `section` is the leaf heading and unheaded chunks have empty metadata.
fn strip_commonmark_closing_hashes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return trimmed;
    }
    let without_hashes = trimmed.trim_end_matches('#');
    if without_hashes.is_empty() {
        // Heading consisted solely of `#` characters -> empty title per CommonMark.
        ""
    } else if without_hashes.len() < trimmed.len()
        && without_hashes
            .chars()
            .last()
            .is_some_and(|c| c == ' ' || c == '\t')
    {
        without_hashes.trim_end()
    } else {
        trimmed
    }
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    let info = &trimmed[first.len_utf8() * count..];
    if first == '`' && info.contains('`') {
        return None;
    }
    Some((first, count))
}

fn is_fence_close(trimmed: &str, ch: char, open_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    if count < open_len {
        return false;
    }
    trimmed[ch.len_utf8() * count..].trim().is_empty()
}

pub fn markdown_sections(
    text: &str,
    chunks: &[(String, i32, i32)],
) -> Vec<(Vec<String>, Option<String>)> {
    let mut headings: Vec<(i32, usize, String)> = Vec::new();
    let mut char_offset = 0i32;
    let mut active_fence: Option<(char, usize)> = None;
    for line in text.split_inclusive('\n') {
        let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
        let trimmed = line.trim_start();
        if let Some((fence_ch, fence_len)) = active_fence {
            if leading_spaces <= 3 && is_fence_close(trimmed, fence_ch, fence_len) {
                active_fence = None;
            }
            char_offset += line.chars().count() as i32;
            continue;
        }
        if leading_spaces <= 3
            && let Some(fence) = parse_fence_open(trimmed)
        {
            active_fence = Some(fence);
            char_offset += line.chars().count() as i32;
            continue;
        }
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&hashes)
            && trimmed
                .as_bytes()
                .get(hashes)
                .is_some_and(|b| b.is_ascii_whitespace())
        {
            let title = strip_commonmark_closing_hashes(&trimmed[hashes..]);
            if !title.is_empty() {
                headings.push((char_offset, hashes, title.to_string()));
            }
        }
        char_offset += line.chars().count() as i32;
    }

    let mut path: Vec<String> = Vec::new();
    let mut next_heading = 0usize;
    chunks
        .iter()
        .map(|(_, start, _)| {
            while let Some((offset, level, title)) = headings.get(next_heading) {
                if offset > start {
                    break;
                }
                path.truncate(level.saturating_sub(1));
                while path.len() < level.saturating_sub(1) {
                    path.push(String::new());
                }
                path.push(title.clone());
                next_heading += 1;
            }
            let clean: Vec<String> = path.iter().filter(|s| !s.is_empty()).cloned().collect();
            (clean.clone(), clean.last().cloned())
        })
        .collect()
}

/// Encode Markdown section metadata using the existing JSON metadata convention.
pub fn markdown_section_metadata(text: &str, chunks: &[(String, i32, i32)]) -> Vec<String> {
    markdown_sections(text, chunks)
        .into_iter()
        .map(|(heading_path, section)| {
            if heading_path.is_empty() {
                "{}".into()
            } else {
                serde_json::json!({
                    "heading_path": heading_path,
                    "section": section,
                })
                .to_string()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
