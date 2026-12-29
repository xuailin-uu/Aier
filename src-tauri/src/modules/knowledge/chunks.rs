//! Byte ranges always refer to the parsed source. Do not reconstruct boundaries from returned
//! text: repeated paragraphs and overlapping chunks can otherwise resolve to the wrong section.
use super::{
    documents::document_error,
    settings::{KnowledgeChunkSettings, KnowledgeChunkStrategy},
};
use crate::error::AppResult;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Markdown<'a> {
    headings: Vec<(usize, usize, &'a str)>,
    blocks: Vec<(Range<usize>, &'a str)>,
}

impl<'a> Markdown<'a> {
    pub fn scan(text: &'a str) -> Self {
        let mut outline = Self::default();
        let mut offset = 0;
        let mut fence = None;
        let mut table = false;
        for line in text.split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            let line = line.trim();
            if let Some(marker) = fence {
                if line.starts_with(marker) {
                    fence = None;
                    if let Some((block, _)) = outline.blocks.last_mut() {
                        block.end = offset;
                    }
                }
                continue;
            }
            if line.starts_with('|') && line[1..].contains('|') {
                if table {
                    if let Some((block, _)) = outline.blocks.last_mut() {
                        block.end = offset;
                    }
                } else {
                    outline.blocks.push((start..offset, line));
                }
                table = true;
                continue;
            }
            table = false;
            if let Some(marker) = ["```", "~~~"].into_iter().find(|m| line.starts_with(m)) {
                fence = Some(marker);
                outline.blocks.push((start..text.len(), line));
                continue;
            }
            let level = line.bytes().take_while(|b| *b == b'#').count();
            if (1..=6).contains(&level) && line[level..].starts_with(char::is_whitespace) {
                let title = line[level..].trim();
                if !title.is_empty() {
                    outline.headings.push((start, level, title));
                }
            }
        }
        outline
    }

    fn block(&self, offset: usize) -> Option<&(Range<usize>, &'a str)> {
        let i = self
            .blocks
            .partition_point(|(range, _)| range.start <= offset);
        self.blocks
            .get(i.checked_sub(1)?)
            .filter(|(r, _)| r.contains(&offset))
    }

    pub fn heading(&self, start: usize, end: usize) -> String {
        let mut path = Vec::new();
        let mut depth = 7;
        let last = self
            .headings
            .partition_point(|(offset, _, _)| *offset < end);
        for (_, level, name) in self.headings[..last].iter().rev() {
            if *level < depth {
                // A single, pathological heading can span an entire document.
                // Keep the label local to this chunk; the full line stays in the source.
                if name.len() <= end - start {
                    path.push(*name);
                }
                depth = *level;
                if depth == 1 {
                    break;
                }
            }
        }
        path.reverse();
        if let Some((block, header)) = self.block(start)
            && start > block.start
            && header.len() <= end - start
        {
            path.push(header);
        }
        path.join(" › ")
    }

    pub fn indexed_window(
        &self,
        text: &str,
        child: &Range<usize>,
        offsets: &[Range<usize>],
    ) -> Range<usize> {
        let mut window = self.sentence_window(text, child);
        let divided = |block: &Range<usize>| {
            !offsets
                .iter()
                .any(|r| r.start <= block.start && block.end <= r.end)
        };
        if let Some((block, _)) = self.block(child.start)
            && divided(block)
        {
            window.start = text[..child.start].rfind('\n').map_or(0, |i| i + 1);
        }
        if let Some((block, _)) = self.block(child.end - 1)
            && divided(block)
        {
            window.end = if text[..child.end].ends_with('\n') {
                child.end
            } else {
                text[child.end..]
                    .find('\n')
                    .map_or(block.end, |i| child.end + i + 1)
            };
        }
        window
    }

    pub fn sentence_window(&self, text: &str, child: &Range<usize>) -> Range<usize> {
        let previous = |end: usize| {
            let prefix = text[..end].trim_end_matches([' ', '\t', '\r']);
            prefix
                .char_indices()
                .rev()
                .find_map(|(i, c)| boundary(text, i, c).then_some(i + c.len_utf8()))
                .unwrap_or(0)
        };
        let next = |start: usize| {
            text[start..]
                .char_indices()
                .find_map(|(i, c)| boundary(text, start + i, c).then_some(start + i + c.len_utf8()))
                .unwrap_or(text.len())
        };
        let mut start = previous(child.start);
        let mut end = child.end;
        if let Some((block, _)) = self.block(child.start) {
            start = block.start;
        } else {
            while start > 0 {
                let before = text[..start].trim_end();
                let content = before.trim_end_matches(['。', '！', '？', '!', '?', '.']);
                if content.is_empty() || self.block(content.len() - 1).is_some() {
                    break;
                }
                let from = previous(content.len());
                let prior = before[from..].trim_start();
                if prior.starts_with('#')
                    || !(depends_on_previous(&text[start..])
                        || prior.ends_with(['：', ':'])
                        || ["如果", "仅当", "只要", "前提是"]
                            .iter()
                            .any(|p| prior.starts_with(p)))
                {
                    break;
                }
                start = from;
            }
        }
        if let Some((block, _)) = self.block(child.end - 1) {
            end = block.end;
        } else {
            if let Some((i, c)) = text[..end]
                .trim_end_matches([' ', '\t', '\r'])
                .char_indices()
                .next_back()
                && !boundary(text, i, c)
            {
                end = next(end);
            }
            while end < text.len() {
                let tail = &text[end..];
                let rest = tail.trim_start();
                if rest.is_empty() || !depends_on_previous(rest) {
                    break;
                }
                end = next(text.len() - rest.len());
            }
        }
        start..end
    }

    fn cut(
        &self,
        text: &str,
        start: usize,
        limit: usize,
        suggested: usize,
        minimum: usize,
    ) -> usize {
        let i = self
            .headings
            .partition_point(|(offset, _, _)| *offset <= limit);
        if i > 0 && self.headings[i - 1].0 >= minimum {
            return self.headings[i - 1].0;
        }
        if let Some((block, _)) = self.block(suggested) {
            if block.end <= limit {
                return block.end;
            }
            if block.start >= minimum {
                return block.start;
            }
            // A longer-than-window table or fence may span chunks, but prefer complete rows.
            if let Some(line) = text[start..limit].rfind('\n') {
                let boundary = start + line + 1;
                if boundary >= minimum {
                    return boundary;
                }
            }
        }
        suggested
    }
}

fn boundary(text: &str, offset: usize, ch: char) -> bool {
    matches!(ch, '。' | '？' | '！' | '?' | '!' | '\n')
        || (ch == '.' && text[offset + 1..].starts_with(char::is_whitespace))
}

fn depends_on_previous(sentence: &str) -> bool {
    let sentence = sentence.trim_start();
    [
        "该",
        "它",
        "此",
        "这",
        "其",
        "上述",
        "其中",
        "但",
        "除非",
        "否则",
        "例外",
        "仅限",
        "不适用",
        "不得",
        "不能",
        "也不",
        "若",
        "如果",
        "前提是",
        "注意",
    ]
    .iter()
    .any(|p| sentence.starts_with(p))
}

pub(super) struct ChunkPlan {
    pub offsets: Vec<Range<usize>>,
    pub parents: Vec<Range<usize>>,
}

fn check_count(count: usize) -> AppResult<()> {
    if count > 1024 {
        return Err(document_error(
            "chunk_limit",
            "单份文档最多 1024 个分块，请增加分块大小",
        ));
    }
    Ok(())
}

pub(super) fn index_plan(text: &str, settings: &KnowledgeChunkSettings) -> AppResult<ChunkPlan> {
    if !settings.parent_child {
        return Ok(ChunkPlan {
            offsets: split(text, settings, true)?,
            parents: Vec::new(),
        });
    }
    let parent_settings = KnowledgeChunkSettings {
        chunk_size: settings.parent_size,
        ..settings.clone()
    };
    let child_settings = KnowledgeChunkSettings {
        chunk_size: settings.child_size,
        overlap: 0,
        ..settings.clone()
    };
    let mut links = Vec::new();
    for parent in split(text, &parent_settings, true)? {
        for local in split(&text[parent.clone()], &child_settings, true)? {
            check_count(links.len() + 1)?;
            let child = parent.start + local.start..parent.start + local.end;
            links.push((child, parent.clone()));
        }
    }
    links.sort_by_key(|(r, _)| (r.start, r.end));
    let (offsets, parents) = links.into_iter().unzip();
    Ok(ChunkPlan { offsets, parents })
}

pub(super) fn split(
    text: &str,
    settings: &KnowledgeChunkSettings,
    structured: bool,
) -> AppResult<Vec<Range<usize>>> {
    let size = settings.chunk_size as usize;
    let overlap = settings.overlap as usize;
    if size == 0 || overlap >= size {
        return Err(document_error("invalid_chunks", "分块大小与重叠无效"));
    }
    let use_separators = settings.strategy != KnowledgeChunkStrategy::Length;
    let outline = (structured && use_separators).then(|| Markdown::scan(text));
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = text[start..]
            .char_indices()
            .nth(size)
            .map_or(text.len(), |(i, _)| start + i);
        if end < text.len() && use_separators {
            let segment = &text[start..end];
            let minimum = segment
                .char_indices()
                .nth(overlap)
                .map_or(end, |(i, ch)| start + i + ch.len_utf8());
            let mut cut = end;
            for separator in &settings.separators {
                if let Some(index) = segment.rfind(separator) {
                    let boundary = index + separator.len();
                    if start + boundary >= minimum && segment[..boundary].chars().count() > size / 2
                    {
                        cut = start + boundary;
                        break;
                    }
                }
            }
            end = outline
                .as_ref()
                .map_or(cut, |md| md.cut(text, start, end, cut, minimum));
        }
        if !text[start..end].trim().is_empty() {
            chunks.push(start..end);
        }
        check_count(chunks.len())?;
        if end == text.len() {
            break;
        }
        start = if overlap == 0 {
            end
        } else {
            text[start..end]
                .char_indices()
                .rev()
                .nth(overlap - 1)
                .map_or(end, |(i, _)| start + i)
        };
    }
    if chunks.is_empty() {
        return Err(document_error("empty_document", "文档没有可向量化的内容"));
    }
    Ok(chunks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_blocks_and_nested_headings_resolve_to_real_source_positions() {
        let table = "| 区域 | 天数 |\n| --- | --- |\n| 高湿 | 15 |\n| 日常 | 45 |\n";
        let fence = "```bash\n# 只是注释\necho hello\n```\n";
        let text = format!(
            "# 制度\n## 巡检\n{}\n{table}\n{fence}{}",
            "注意".repeat(25),
            "结束".repeat(55)
        );
        let settings = KnowledgeChunkSettings {
            chunk_size: 100,
            overlap: 0,
            ..Default::default()
        };
        let chunks = split(&text, &settings, true).unwrap();
        for block in [table, fence] {
            assert!(
                chunks
                    .iter()
                    .any(|range| text[range.clone()].contains(block))
            );
        }
        let joined = chunks.iter().map(|r| &text[r.clone()]).collect::<String>();
        assert_eq!(joined, text);
        let last = chunks.last().unwrap();
        assert!(
            Markdown::scan(&text)
                .heading(last.start, last.end)
                .starts_with("制度 › 巡检")
        );
    }

    #[test]
    fn oversized_tables_keep_header_context_and_utf8_safe_overlap() {
        let text = format!(
            "# 记录\n| 地点 | 次数 |\n| --- | --- |\n{}",
            "| 上海🚆 | 20 |\n".repeat(36)
        );
        let settings = KnowledgeChunkSettings {
            chunk_size: 100,
            overlap: 10,
            ..Default::default()
        };
        let chunks = split(&text, &settings, true).unwrap();
        let outline = Markdown::scan(&text);
        let last = chunks.last().unwrap();
        assert!(
            outline
                .heading(last.start, last.end)
                .contains("| 地点 | 次数 |")
        );
        for pair in chunks.windows(2) {
            assert_eq!(text[pair[1].start..pair[0].end].chars().count(), 10);
            assert!(text[pair[0].clone()].chars().count() <= 100);
        }
        assert_eq!(last.end, text.len());
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;

    #[test]
    fn children_obey_both_lengths_even_if_overlap_exceeds_child_size() {
        let text = "🧪信息".repeat(370);
        let settings = KnowledgeChunkSettings {
            strategy: KnowledgeChunkStrategy::Length,
            parent_child: true,
            parent_size: 512,
            child_size: 64,
            overlap: 80,
            ..Default::default()
        };
        let layout = index_plan(&text, &settings).unwrap();
        assert_eq!(layout.offsets.len(), layout.parents.len());
        assert!(layout.offsets.windows(2).all(|w| w[0].start <= w[1].start));
        assert_eq!(text[layout.parents[0].clone()].chars().count(), 512);
        assert_eq!(text[layout.offsets[0].clone()].chars().count(), 64);
        let mut end = 0;
        for (child, parent) in layout.offsets.iter().zip(layout.parents) {
            assert!(parent.start <= child.start && child.end <= parent.end);
            assert!(text[child.clone()].chars().count() <= 64);
            assert!(text[parent].chars().count() <= 512);
            assert!(child.start <= end);
            end = end.max(child.end);
        }
        assert_eq!(end, text.len());
        let plain = KnowledgeChunkSettings::default();
        let plan = index_plan(&text, &plain).unwrap();
        assert!(plan.parents.is_empty());
        assert_eq!(plan.offsets, split(&text, &plain, true).unwrap());
    }

    #[test]
    fn a_split_table_restores_only_the_clipped_rows_and_keeps_the_header_in_the_locator() {
        let source = "|城市|颜色|\n|---|---|\n|甲地|红色|\n|乙地|橙色|\n|丙地|蓝色|\n|丁地|紫色|\n";
        let i = source.find("乙地").unwrap();
        let j = source.find("蓝色").unwrap();
        let child = i..j;
        let outline = Markdown::scan(source);
        let offsets = [0..i, child.clone(), j..source.len()];
        let range = outline.indexed_window(source, &child, &offsets);
        assert_eq!(&source[range.clone()], "|乙地|橙色|\n|丙地|蓝色|\n");
        assert_eq!(outline.indexed_window(source, &range, &offsets), range);
        assert!(outline.heading(range.start, range.end).contains("城市"));
    }

    #[test]
    fn anchored_window_keeps_exceptions_and_respects_blocks() {
        let text = "🚗\n# 提醒\n入口在东侧。夜班另有约定。该时段只能刷卡。但周日不能进入。西门有车位。\n# 其他\n";
        let i = text.find("只能").unwrap();
        let range = Markdown::scan(text).sentence_window(text, &(i..i + "只能".len()));
        assert_eq!(
            &text[range.clone()],
            "夜班另有约定。该时段只能刷卡。但周日不能进入。"
        );
        assert_eq!(text[..range.start].encode_utf16().count(), 14);
        for block in [
            "|地点|状态|\n|---|---|\n|东门|关门|\n",
            "~~~plain\n# 不是标题\n东门关门。\n~~~\n",
        ] {
            let source = format!("# 记录\n{block}后记");
            let i = source.find("东门").unwrap();
            let window = Markdown::scan(&source).sentence_window(&source, &(i..i + "东门".len()));
            assert_eq!(&source[window], block);
        }
    }
}
