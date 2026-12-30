use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

fn link_path(value: &str) -> Option<String> {
    let raw = value
        .trim()
        .trim_matches(['<', '>'])
        .split(['?', '#'])
        .next()?;
    let raw = raw
        .strip_prefix("sandbox:")
        .or_else(|| raw.strip_prefix("file://"))
        .unwrap_or(raw);
    let mut decoded = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            decoded.push((hi * 16 + lo) as u8);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

pub(in crate::modules::ai::team) fn deliveries(report: &str, files: &[&String]) -> HashSet<String> {
    static REFERENCES: LazyLock<Result<Regex, regex::Error>> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)!?\[[^\]\n]*\]\((?P<link>[^)\n]+)\)|`(?P<code>[^`\n]+)`|https?://\S+|(?P<plain>[^\s"'<>\[\](),;!?`，。；：、【】「」！]+)"#,
        )
    });
    let mut allowed = HashSet::new();
    let Ok(parser) = &*REFERENCES else {
        return allowed;
    };
    let mut names = HashMap::<String, Vec<(&str, String)>>::new();
    for path in files {
        let Some(name) = path.rsplit('/').next() else {
            continue;
        };
        names.entry(name.to_lowercase()).or_default().push((
            path.as_str(),
            format!("/{}", path.trim_start_matches('/').to_lowercase()),
        ));
    }
    for hit in parser.captures_iter(report) {
        let reference = if let Some(link) = hit.name("link") {
            link_path(link.as_str())
        } else {
            hit.name("code").or_else(|| hit.name("plain")).map(|m| {
                let raw = m.as_str().trim_end_matches('.');
                raw.strip_prefix("sandbox:").unwrap_or(raw).to_owned()
            })
        };
        let Some(reference) = reference else { continue };
        let reference = reference.replace('\\', "/").to_lowercase();
        if reference.contains("://") || reference.starts_with("//") || reference.contains(':') {
            continue;
        }
        let parts: Vec<_> = reference
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if parts.contains(&"..") {
            continue;
        }
        if hit.name("link").is_none()
            && !reference.contains('/')
            && !reference.contains('.')
            && !matches!(
                reference.as_str(),
                "readme" | "license" | "makefile" | "dockerfile" | "changelog"
            )
        {
            continue;
        }
        let Some(paths) = parts.last().and_then(|name| names.get(*name)) else {
            continue;
        };
        let suffix = format!("/{}", parts.join("/"));
        let mut matching = paths.iter().filter(|(_, path)| path.ends_with(&suffix));
        if let Some((path, _)) = matching.next()
            && matching.next().is_none()
        {
            allowed.insert((*path).to_owned());
        }
    }
    allowed
}

#[cfg(test)]
mod tests {
    use super::deliveries;

    #[test]
    fn language_names_do_not_publish_tools_but_paths_and_links_still_work() {
        let tool = String::from("/work/sdk/bin/java");
        let readme = String::from("/project/README");
        let files = [&tool, &readme];
        for text in ["Java 21", "使用 Java。", "运行 `java`", "JAVA", "java."] {
            assert!(deliveries(text, &files).is_empty(), "{text}");
        }
        for text in ["[启动器](/work/sdk/bin/java)", "`bin/java`", "[下载](java)"] {
            assert_eq!(deliveries(text, &files), [tool.clone()].into());
        }
        assert_eq!(deliveries("详见 README", &files), [readme].into());
    }

    #[test]
    fn team_file_delivery_requires_an_unambiguous_public_reference() {
        let paths = [
            "/work/output/report.md".to_owned(),
            "/work/private/report.md".to_owned(),
            "/work/成果 42.md".to_owned(),
        ];
        let files = paths.iter().collect::<Vec<_>>();
        for text in [
            "交付 [报告](sandbox:/work/output/report.md)",
            "已交付 `output/report.md`",
            "输出：output/REPORT.md。",
        ] {
            assert_eq!(deliveries(text, &files), [paths[0].clone()].into());
        }
        for text in [
            "交付 [成果](sandbox:/work/%E6%88%90%E6%9E%9C%2042.md#view)",
            "已交付 `成果 42.md`",
        ] {
            assert_eq!(deliveries(text, &files), [paths[2].clone()].into());
        }
        for text in [
            "report.md",
            "https://example.test/work/output/report.md",
            "[output/report.md](https://example.test/download)",
            "私有文件",
            "../private/report.md",
            "[x](sandbox:/work/../private/report.md)",
            "[x](sandbox:/work/%2E%2E/private/report.md)",
            "output/report.md.bak",
        ] {
            assert!(deliveries(text, &files).is_empty(), "{text}");
        }
    }
}
