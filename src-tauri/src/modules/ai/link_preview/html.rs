use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, TagToken, Token, TokenSink, TokenSinkResult,
    Tokenizer, states::RawKind,
};
use reqwest::Url;
use std::cell::RefCell;

pub(super) struct Metadata {
    pub title: Option<String>,
    pub description: Option<String>,
    pub image: Option<Url>,
    pub icon: Option<Url>,
}

#[derive(Default)]
struct Head {
    title: String,
    in_title: bool,
    base: Option<String>,
    icon: Option<String>,
    og_title: Option<String>,
    twitter_title: Option<String>,
    og_description: Option<String>,
    twitter_description: Option<String>,
    description: Option<String>,
    og_image: Option<String>,
    twitter_image: Option<String>,
}

#[derive(Default)]
struct Sink(RefCell<Head>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut head = self.0.borrow_mut();
        let tag = match token {
            TagToken(tag) => tag,
            CharacterTokens(text) if head.in_title => {
                head.title.push_str(&text);
                return TokenSinkResult::Continue;
            }
            _ => return TokenSinkResult::Continue,
        };
        let name = tag.name.as_ref();
        if (name == "head" && tag.kind == EndTag) || (name == "body" && tag.kind == StartTag) {
            return TokenSinkResult::Script(()); // Stop at the end of the head.
        }
        if tag.kind == EndTag {
            if name == "title" {
                head.in_title = false;
            }
            return TokenSinkResult::Continue;
        }
        let attr = |key: &str| {
            tag.attrs
                .iter()
                .find(|a| a.name.local.as_ref() == key)
                .map(|a| a.value.trim())
                .filter(|value| !value.is_empty())
        };
        match name {
            "title" => {
                head.in_title = true;
                return TokenSinkResult::RawData(RawKind::Rcdata);
            }
            "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
            "style" | "noscript" | "template" => return TokenSinkResult::RawData(RawKind::Rawtext),
            "base" if head.base.is_none() => head.base = attr("href").map(str::to_owned),
            "link" if head.icon.is_none() => {
                if attr("rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace().any(|part| {
                        part.eq_ignore_ascii_case("icon")
                            || part.eq_ignore_ascii_case("apple-touch-icon")
                    })
                }) && !attr("type")
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("image/svg+xml"))
                    && let Some(href) = attr("href")
                    && !href
                        .split(['?', '#'])
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .ends_with(".svg")
                {
                    head.icon = Some(href.to_owned());
                }
            }
            "meta" => {
                if let (Some(key), Some(value)) =
                    (attr("property").or_else(|| attr("name")), attr("content"))
                {
                    let target = match key.to_ascii_lowercase().as_str() {
                        "og:title" => &mut head.og_title,
                        "twitter:title" => &mut head.twitter_title,
                        "og:description" => &mut head.og_description,
                        "twitter:description" => &mut head.twitter_description,
                        "description" => &mut head.description,
                        "og:image" | "og:image:url" | "og:image:secure_url" => &mut head.og_image,
                        "twitter:image" | "twitter:image:src" => &mut head.twitter_image,
                        _ => return TokenSinkResult::Continue,
                    };
                    target.get_or_insert_with(|| value.to_owned());
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub(super) fn parse(bytes: &[u8], page: &Url) -> Metadata {
    let input = BufferQueue::default();
    input.push_back(String::from_utf8_lossy(bytes).as_ref().into());
    let tokenizer = Tokenizer::new(Sink::default(), Default::default());
    let _ = tokenizer.feed(&input);
    let head = tokenizer.sink.0.into_inner();
    let base = head
        .base
        .and_then(|href| page.join(&href).ok())
        .filter(super::transport::allowed)
        .unwrap_or_else(|| page.clone());
    let absolute = |href: String| base.join(&href).ok().filter(super::transport::allowed);
    let clean = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    Metadata {
        title: head
            .og_title
            .or(head.twitter_title)
            .or(Some(head.title))
            .map(clean)
            .filter(|s| !s.is_empty()),
        description: head
            .og_description
            .or(head.twitter_description)
            .or(head.description)
            .map(clean),
        image: head
            .og_image
            .and_then(absolute)
            .or_else(|| head.twitter_image.and_then(absolute)),
        icon: head
            .icon
            .and_then(absolute)
            .or_else(|| page.join("/favicon.ico").ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(html: &str) -> Metadata {
        parse(
            html.as_bytes(),
            &Url::parse("https://example.org/docs/start").unwrap(),
        )
    }

    #[test]
    fn prefers_open_graph_and_resolves_images_without_running_scripts() {
        let meta = metadata(
            r#"<HEAD><title>fallback</title>
        <script>let x = '<meta property="og:title" content="fake">'</script>
        <meta name='twitter:title' content='tweet'><META content='工具 &amp; 文档' PROPERTY='og:title'>
        <meta name='description' content='fallback'><meta property=og:description content='关于   工具'>
        <base href='/assets/'><link rel='icon' href='favicon.png'>
        <meta property='og:image' content='cover.png?x=1&amp;y=2'>
        <meta property='og:image' content='other.png'></head>"#,
        );
        assert_eq!(meta.title.as_deref(), Some("工具 & 文档"));
        assert_eq!(meta.description.as_deref(), Some("关于 工具"));
        assert_eq!(
            meta.image.unwrap().as_str(),
            "https://example.org/assets/cover.png?x=1&y=2"
        );
        assert_eq!(
            meta.icon.unwrap().as_str(),
            "https://example.org/assets/favicon.png"
        );
    }

    #[test]
    fn ordinary_text_pages_ignore_injected_body_markup_and_invalid_images() {
        let meta = metadata(
            r#"<title>A &lt; B</title><meta name="description" content="Summary">
        <meta property="og:image" content="http://127.0.0.1/a.png"></head>
        <body><meta property="og:title" content="malicious"></body>"#,
        );
        assert_eq!(meta.title.as_deref(), Some("A < B"));
        assert_eq!(meta.description.as_deref(), Some("Summary"));
        assert!(meta.image.is_none());
        assert_eq!(
            meta.icon.unwrap().as_str(),
            "https://example.org/favicon.ico"
        );
    }

    #[test]
    fn uses_twitter_and_cross_origin_cdn_metadata() {
        let meta = metadata(
            r#"<meta name="twitter:title" content="Title">
        <meta name="twitter:image:src" content="//cdn.example.com/cover">
        <meta name="twitter:description" content="Text">"#,
        );
        assert_eq!(meta.title.as_deref(), Some("Title"));
        assert_eq!(meta.description.as_deref(), Some("Text"));
        assert_eq!(
            meta.image.unwrap().as_str(),
            "https://cdn.example.com/cover"
        );
    }
}
