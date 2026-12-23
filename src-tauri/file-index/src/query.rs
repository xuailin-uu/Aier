use super::*;
use regex::{Regex, RegexBuilder};

pub struct Query {
    words: Vec<(u64, String)>,
    case: bool,
    regex: Option<Regex>,
    extensions: Vec<String>,
    directory: Option<bool>,
}

#[derive(Debug)]
pub struct Hit {
    pub path: PathBuf,
    pub directory: bool,
    pub size: u64,
    pub modified_ms: i64,
}
#[derive(Default)]
pub struct Page {
    pub total: u64,
    pub hits: Vec<Hit>,
}

impl Query {
    pub fn parse(
        text: &str,
        case: bool,
        regex: bool,
        extensions: Option<&str>,
    ) -> Result<Self, &'static str> {
        let text = text.trim();
        if (text.is_empty() && extensions.is_none()) || text.contains('\0') {
            return Err("搜索词无效");
        }
        let mut q = Self {
            words: vec![],
            case,
            regex: None,
            extensions: vec![],
            directory: None,
        };
        if regex {
            q.regex = Some(
                RegexBuilder::new(text)
                    .case_insensitive(!case)
                    .build()
                    .map_err(|_| "正则表达式无效或过于复杂")?,
            );
        } else {
            let mut quoted = false;
            let mut term = String::new();
            for ch in text.chars().chain([' ']) {
                match ch {
                    '"' => quoted = !quoted,
                    ch if ch.is_whitespace() && !quoted => {
                        if term.is_empty() {
                            continue;
                        }
                        let mut word = term.as_str();
                        if let Some(rest) = word.strip_prefix("folder:") {
                            q.directory = Some(true);
                            word = rest;
                        } else if let Some(rest) = word.strip_prefix("file:") {
                            q.directory = Some(false);
                            word = rest;
                        }
                        if let Some(ext) = word
                            .strip_prefix("ext:")
                            .or_else(|| word.strip_prefix("*."))
                        {
                            if extensions.is_some() || !q.extensions.is_empty() || ext.is_empty() {
                                return Err("请仅使用一个扩展名筛选条件");
                            }
                            q.extensions = ext.split(';').map(str::to_lowercase).collect();
                        } else if word.contains([':', '|', '*', '?', '<', '>', '\\', '/']) {
                            return Err("本地索引暂不支持该搜索语法，可切换到 Everything");
                        } else if !word.is_empty() {
                            let word = if case {
                                word.to_owned()
                            } else {
                                word.to_lowercase()
                            };
                            q.words.push((mask(&word), word));
                        }
                        term.clear();
                    }
                    _ => term.push(ch),
                }
            }
            if quoted {
                return Err("搜索词引号未闭合");
            }
            if q.words.is_empty()
                && q.directory.is_none()
                && q.extensions.is_empty()
                && extensions.is_none()
            {
                return Err("请输入搜索词");
            }
        }
        if let Some(ext) = extensions {
            q.extensions = ext.split(';').map(str::to_lowercase).collect();
        }
        Ok(q)
    }

    fn matches(&self, n: &Name) -> bool {
        if !self.extensions.is_empty()
            && !n
                .lower()
                .rsplit_once('.')
                .is_some_and(|(_, ext)| self.extensions.iter().any(|s| s == ext))
        {
            return false;
        }
        if let Some(re) = &self.regex {
            return re.is_match(&n.raw);
        }
        self.words.iter().all(|(mask, word)| {
            if self.case {
                return n.raw.contains(word);
            }
            n.bits & mask == *mask
                && (n.lower().contains(word)
                    || n.spell.as_ref().is_some_and(|spell| spell.contains(word)))
        })
    }

    /// A page may span several volumes. Evaluate each interned name once and
    /// reconstruct only visible paths, while counting every matching row.
    pub fn append(
        &self,
        index: &Index,
        offset: u64,
        limit: usize,
        page: &mut Page,
        stop: &dyn Fn() -> bool,
    ) -> io::Result<()> {
        let mut matches = Vec::with_capacity(index.names.len());
        for (i, n) in index.names.iter().enumerate() {
            if i % 2048 == 0 && stop() {
                return Err(cancelled());
            }
            matches.push(self.matches(n));
        }
        if !matches.contains(&true) {
            return Ok(());
        }
        for (key, rows) in &index.folders {
            let mut parent = None;
            for chunk in rows.chunks(2048) {
                if stop() {
                    return Err(cancelled());
                }
                for row in chunk {
                    if !matches[row.name() as usize]
                        || (row.directory() && !self.extensions.is_empty())
                        || self.directory.is_some_and(|d| d != row.directory())
                    {
                        continue;
                    }
                    if page.total >= offset && page.hits.len() < limit {
                        let (dir, accessible) = parent.get_or_insert_with(|| {
                            let dir = index.folder_path(key);
                            let accessible = index.check_folder(&dir).is_ok();
                            (dir, accessible)
                        });
                        let path = dir.join(&*index.names[row.name() as usize].raw);
                        let mut size = u64::MAX;
                        let mut modified_ms = -1;
                        if *accessible
                            && let Ok(meta) = fs::symlink_metadata(&path)
                            && !is_link(&meta)
                        {
                            size = meta.len();
                            modified_ms = meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map_or(-1, |v| v.as_millis() as i64);
                        }
                        page.hits.push(Hit {
                            path,
                            directory: row.directory(),
                            size,
                            modified_ms,
                        });
                    }
                    page.total += 1;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_files_by_extension_without_a_name_query() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("folder.csv")).unwrap();
        for name in ["report.CSV", "readme.txt"] {
            fs::write(root.join(name), b"fixture").unwrap();
        }
        let mut index = Index::new(root.into(), root.join(".cache"), 1024 * 1024);
        let mut walk = Walk::new(root.into());
        while walk.step(&mut index, &|| false).unwrap() {}
        let mut page = Page::default();
        Query::parse("", false, false, Some("csv"))
            .unwrap()
            .append(&index, 0, 10, &mut page, &|| false)
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.hits[0].path, root.join("report.CSV"));
        assert!(Query::parse("", false, false, None).is_err());
    }
}
