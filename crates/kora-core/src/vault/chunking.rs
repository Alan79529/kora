use rusqlite::{params, Connection};

use crate::embedder::{encode_f32_le, Embedder};
use crate::tokenizer::tokenize_for_fts;
use crate::{KoraError, KoraResult};

use super::markdown::parse_atx_heading_level;

/// Default chunk size in Unicode scalar values.
pub const DEFAULT_CHUNK_CHARS: usize = 900;

/// One Markdown chunk and its byte span in the original body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkDraft {
    pub heading: String,
    pub text: String,
    pub start_byte: usize,
    pub end_byte: usize,
}

struct PlannedChunk {
    heading: String,
    text: String,
    search_tokens: String,
    start_byte: i64,
    end_byte: i64,
    vector: Vec<u8>,
}

pub(crate) struct ChunkPlan {
    title_tokens: String,
    dim: i64,
    model: String,
    chunks: Vec<PlannedChunk>,
}

/// Split Markdown on headings and paragraph boundaries without cutting a UTF-8 scalar.
pub fn chunk_markdown(body: &str, max_chars: usize) -> Vec<ChunkDraft> {
    let max_chars = if max_chars == 0 {
        DEFAULT_CHUNK_CHARS
    } else {
        max_chars
    };
    let mut chunks = Vec::new();
    for section in split_sections(body) {
        pack_section(body, &section, max_chars, &mut chunks);
    }
    chunks
}

pub(super) fn plan_chunks(
    embedder: &dyn Embedder,
    title: &str,
    body: &str,
) -> KoraResult<ChunkPlan> {
    let mut drafts = chunk_markdown(body, DEFAULT_CHUNK_CHARS);
    if drafts.is_empty() {
        drafts.push(ChunkDraft {
            heading: String::new(),
            text: String::new(),
            start_byte: 0,
            end_byte: 0,
        });
    }
    let embed_texts: Vec<String> = drafts
        .iter()
        .map(|draft| embed_text(title, draft))
        .collect();
    let embed_refs: Vec<&str> = embed_texts.iter().map(String::as_str).collect();
    let vectors = embedder.embed_batch(&embed_refs);
    if vectors.len() != drafts.len() {
        return Err(KoraError::invalid(
            "embedder returned a batch size that does not match the chunk count",
        ));
    }
    let mut chunks = Vec::with_capacity(drafts.len());
    for (draft, embedded) in drafts.into_iter().zip(vectors) {
        let search_tokens = tokenize_for_fts(&chunk_index_text(&draft.heading, &draft.text));
        let vector = if embedded.is_empty() {
            Vec::new()
        } else if embedded.len() != embedder.dim() {
            return Err(KoraError::invalid(
                "embedder returned an unexpected dimension",
            ));
        } else {
            encode_f32_le(&embedded)
        };
        chunks.push(PlannedChunk {
            heading: draft.heading,
            text: draft.text,
            search_tokens,
            start_byte: draft.start_byte as i64,
            end_byte: draft.end_byte as i64,
            vector,
        });
    }
    Ok(ChunkPlan {
        title_tokens: tokenize_for_fts(title),
        dim: embedder.dim() as i64,
        model: embedder.model_name().to_string(),
        chunks,
    })
}

pub(super) fn apply_chunk_plan(
    conn: &Connection,
    doc_id: &str,
    space: &str,
    plan: &ChunkPlan,
) -> KoraResult<()> {
    conn.execute("DELETE FROM chunks_fts WHERE doc_id = ?1", [doc_id])?;
    conn.execute("DELETE FROM chunks WHERE doc_id = ?1", [doc_id])?;
    for (chunk_index, chunk) in plan.chunks.iter().enumerate() {
        conn.execute(
            "INSERT INTO chunks (
                doc_id, chunk_index, heading, text, search_tokens, start_byte, end_byte
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                doc_id,
                chunk_index as i64,
                chunk.heading,
                chunk.text,
                chunk.search_tokens,
                chunk.start_byte,
                chunk.end_byte,
            ],
        )?;
        let chunk_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO chunks_fts (chunk_id, doc_id, space, title_tokens, body_tokens)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                chunk_id,
                doc_id,
                space,
                plan.title_tokens,
                chunk.search_tokens
            ],
        )?;
        conn.execute(
            "INSERT INTO chunk_vectors (chunk_id, dim, model, vector) VALUES (?1, ?2, ?3, ?4)",
            params![chunk_id, plan.dim, plan.model, chunk.vector],
        )?;
    }
    Ok(())
}

fn embed_text(title: &str, draft: &ChunkDraft) -> String {
    format!("{title}\n{}", chunk_index_text(&draft.heading, &draft.text))
}

fn chunk_index_text(heading: &str, text: &str) -> String {
    if heading.is_empty() {
        text.to_string()
    } else {
        format!("{heading}\n{text}")
    }
}

struct Section {
    heading: String,
    start: usize,
    end: usize,
}

fn split_sections(body: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut heading = String::new();
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut content_start = 0usize;
    let mut fence: Option<char> = None;
    let mut offset = 0usize;
    for line in body.split_inclusive('\n') {
        let line_start = offset;
        offset += line.len();
        let content = line.trim_end_matches(['\n', '\r']);
        if let Some(marker) = fence_marker(content) {
            match fence {
                None => fence = Some(marker),
                Some(open) if open == marker => fence = None,
                Some(_) => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if let Some((level, title)) = parse_atx_heading_level(content) {
            if line_start > content_start || !heading.is_empty() {
                sections.push(Section {
                    heading: std::mem::take(&mut heading),
                    start: content_start,
                    end: line_start,
                });
            }
            while stack.last().is_some_and(|(open, _)| *open >= level) {
                stack.pop();
            }
            stack.push((level, title));
            heading = heading_breadcrumb(&stack);
            content_start = offset;
        }
    }
    if content_start < body.len() || !heading.is_empty() {
        sections.push(Section {
            heading,
            start: content_start,
            end: body.len(),
        });
    }
    sections
}

fn heading_breadcrumb(stack: &[(usize, String)]) -> String {
    stack
        .iter()
        .map(|(_, title)| title.as_str())
        .filter(|title| !title.is_empty())
        .collect::<Vec<_>>()
        .join(" > ")
}

fn fence_marker(line: &str) -> Option<char> {
    let trimmed = line.trim_start();
    if trimmed.starts_with("```") {
        Some('`')
    } else if trimmed.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

fn pack_section(body: &str, section: &Section, max_chars: usize, out: &mut Vec<ChunkDraft>) {
    let end = section.end.min(body.len());
    let start = section.start.min(end);
    if body
        .get(start..end)
        .is_none_or(|slice| slice.trim().is_empty())
    {
        if !section.heading.is_empty() {
            out.push(ChunkDraft {
                heading: section.heading.clone(),
                text: String::new(),
                start_byte: start,
                end_byte: start,
            });
        }
        return;
    }
    let overlap = if max_chars >= 160 {
        (max_chars / 8).clamp(40, 120)
    } else {
        0
    };
    let mut cursor = start;
    while cursor < end {
        let remaining = body[cursor..end].chars().count();
        if remaining <= max_chars {
            push_slice(body, &section.heading, cursor, end, out);
            break;
        }
        let ideal = add_chars(body, cursor, max_chars).min(end);
        let min_end = add_chars(body, cursor, (max_chars / 2).max(1)).min(ideal);
        let mut split = pick_split(body, ideal, min_end);
        if split <= cursor || split > end {
            split = ideal.max(add_chars(body, cursor, 1)).min(end);
        }
        if split <= cursor {
            break;
        }
        push_slice(body, &section.heading, cursor, split, out);
        cursor = next_cursor(body, cursor, split, overlap);
    }
}

fn next_cursor(body: &str, cursor: usize, split: usize, overlap: usize) -> usize {
    if overlap == 0 {
        return split;
    }
    let retreated = retreat_chars(body, split, overlap);
    if retreated <= cursor {
        split
    } else {
        retreated
    }
}

fn pick_split(body: &str, ideal: usize, min_end: usize) -> usize {
    if ideal <= min_end || min_end > body.len() || ideal > body.len() {
        return ideal;
    }
    let window = &body[min_end..ideal];
    if let Some(pos) = window.rfind("\n\n") {
        return min_end + pos + 2;
    }
    if let Some(pos) = window.rfind('\n') {
        let abs = min_end + pos + 1;
        if body.is_char_boundary(abs) {
            return abs;
        }
    }
    for separator in ["。", ". ", "！", "？", "! ", "? "] {
        if let Some(pos) = window.rfind(separator) {
            let abs = min_end + pos + separator.len();
            if abs <= ideal && body.is_char_boundary(abs) {
                return abs;
            }
        }
    }
    if let Some(pos) = window.rfind(char::is_whitespace) {
        let abs = min_end + pos;
        let width = body[abs..].chars().next().map_or(1, char::len_utf8);
        let next = abs + width;
        if next <= ideal && body.is_char_boundary(next) {
            return next;
        }
    }
    ideal
}

fn push_slice(body: &str, heading: &str, start: usize, end: usize, out: &mut Vec<ChunkDraft>) {
    let start = floor_char_boundary(body, start);
    let end = floor_char_boundary(body, end.min(body.len()));
    if start >= end {
        return;
    }
    let slice = &body[start..end];
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return;
    }
    let lead = slice.len() - slice.trim_start().len();
    let byte_start = start + lead;
    let byte_end = byte_start + trimmed.len();
    out.push(ChunkDraft {
        heading: heading.to_string(),
        text: trimmed.to_string(),
        start_byte: byte_start,
        end_byte: byte_end,
    });
}

fn add_chars(text: &str, start: usize, count: usize) -> usize {
    if count == 0 || start >= text.len() {
        return start.min(text.len());
    }
    for (seen, (offset, _)) in text[start..].char_indices().enumerate() {
        if seen == count {
            return start + offset;
        }
    }
    text.len()
}

fn retreat_chars(text: &str, end: usize, count: usize) -> usize {
    if count == 0 {
        return end.min(text.len());
    }
    let end = end.min(text.len());
    let mut index = end;
    let mut seen = 0usize;
    while index > 0 && seen < count {
        index -= 1;
        while index > 0 && !text.is_char_boundary(index) {
            index -= 1;
        }
        seen += 1;
    }
    index
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    if index >= text.len() {
        return text.len();
    }
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunker_builds_hierarchical_heading_breadcrumbs() {
        let body = "\
# Method

intro

## Reward

dense

### Sparse

penalty

```
# Not A Heading
## Still ignored
```

~~~
# Also ignored
~~~

## Other

tail
";
        let chunks = chunk_markdown(body, 900);
        let headings: Vec<&str> = chunks.iter().map(|chunk| chunk.heading.as_str()).collect();
        assert!(headings.contains(&"Method"), "{headings:?}");
        assert!(headings.contains(&"Method > Reward"), "{headings:?}");
        assert!(
            headings.contains(&"Method > Reward > Sparse"),
            "{headings:?}"
        );
        assert!(headings.contains(&"Method > Other"), "{headings:?}");
        assert!(
            chunks
                .iter()
                .any(|chunk| chunk.text.contains("# Not A Heading")),
            "fenced hashes must stay in chunk text"
        );
        assert!(
            !headings
                .iter()
                .any(|heading| heading.contains("Not A Heading")
                    || heading.contains("Still ignored")
                    || heading.contains("Also ignored")),
            "{headings:?}"
        );
    }

    #[test]
    fn chunker_keeps_utf8_spans() {
        let mut body = String::from("# 标题\n\n无人机轨迹优化\n\n## Detail\n\n");
        body.push_str(&"a".repeat(2000));
        let chunks = chunk_markdown(&body, 900);
        assert!(chunks.len() >= 2);
        assert!(chunks.iter().any(|chunk| chunk.heading == "标题"));
        assert!(chunks.iter().any(|chunk| chunk.heading == "标题 > Detail"));
        for chunk in &chunks {
            assert!(body.is_char_boundary(chunk.start_byte));
            assert!(body.is_char_boundary(chunk.end_byte));
            assert_eq!(&body[chunk.start_byte..chunk.end_byte], chunk.text);
        }
        let short = chunk_markdown("无人机轨迹", 2);
        assert!(!short.is_empty());
        for chunk in &short {
            assert!(chunk.text.chars().count() <= 2);
        }
    }
}
