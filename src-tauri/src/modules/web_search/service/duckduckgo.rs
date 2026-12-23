use std::cell::RefCell;

use html5ever::tokenizer::{
    BufferQueue, CharacterTokens, EndTag, StartTag, Tag, TagToken, Token, TokenSink,
    TokenSinkResult, Tokenizer, states::RawKind,
};
use reqwest::Url;

use crate::error::{AppErrorDto, AppResult};
use crate::modules::web_search::domain::{UnifiedWebSearchResult, WebSearchProviderKind};

use super::result_from_fields;

#[derive(Default)]
struct ResultBlock {
    div_depth: usize,
    href: Option<String>,
    title: String,
    snippet: String,
    capture: Option<TextField>,
}

enum TextField {
    Title,
    Snippet,
}

#[derive(Default)]
struct Page {
    block: Option<ResultBlock>,
    results: Vec<UnifiedWebSearchResult>,
    no_results: bool,
    access_blocked: bool,
}

impl Page {
    fn start_tag(&mut self, tag: Tag) -> TokenSinkResult<()> {
        let attr = |name| {
            tag.attrs
                .iter()
                .find(|attr| attr.name.local.as_ref() == name)
                .map(|attr| attr.value.as_ref())
        };
        let class = |name| {
            attr("class")
                .is_some_and(|classes| classes.split_ascii_whitespace().any(|class| class == name))
        };
        let name = tag.name.as_ref();
        match name {
            "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
            "style" | "noscript" | "template" => {
                return TokenSinkResult::RawData(RawKind::Rawtext);
            }
            "title" | "textarea" => return TokenSinkResult::RawData(RawKind::Rcdata),
            _ => {}
        }
        self.access_blocked |= attr("id") == Some("challenge-form") || class("anomaly-modal");
        self.no_results |= class("result--no-result") || class("no-results");
        if name == "div" {
            if let Some(block) = &mut self.block {
                block.div_depth += 1;
            } else if class("web-result") && !class("result--ad") && !class("result--no-result") {
                self.block = Some(ResultBlock {
                    div_depth: 1,
                    ..Default::default()
                });
            }
        } else if name == "a"
            && let Some(block) = &mut self.block
        {
            if class("result__a") {
                block.href = attr("href").map(str::to_owned);
                block.capture = Some(TextField::Title);
            } else if class("result__snippet") {
                block.capture = Some(TextField::Snippet);
            }
        }
        TokenSinkResult::Continue
    }

    fn end_tag(&mut self, tag: Tag) {
        let Some(block) = &mut self.block else { return };
        match tag.name.as_ref() {
            "a" => block.capture = None,
            "div" => {
                block.div_depth -= 1;
                if block.div_depth == 0
                    && let Some(block) = self.block.take()
                {
                    let url = block.href.as_deref().and_then(destination_url);
                    let title = normalized_text(&block.title);
                    let snippet = normalized_text(&block.snippet);
                    if let Some(result) = result_from_fields(
                        WebSearchProviderKind::DuckDuckGo,
                        self.results.len(),
                        Some(&title),
                        url.as_deref(),
                        Some(&snippet),
                        None,
                        None,
                    ) {
                        self.results.push(result);
                    }
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Sink(RefCell<Page>);

impl TokenSink for Sink {
    type Handle = ();

    fn process_token(&self, token: Token, _: u64) -> TokenSinkResult<()> {
        let mut page = self.0.borrow_mut();
        match token {
            TagToken(tag) if tag.kind == StartTag => return page.start_tag(tag),
            TagToken(tag) if tag.kind == EndTag => page.end_tag(tag),
            CharacterTokens(text) => {
                if let Some(block) = &mut page.block {
                    match block.capture {
                        Some(TextField::Title) => block.title.push_str(&text),
                        Some(TextField::Snippet) => block.snippet.push_str(&text),
                        None => {}
                    }
                }
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

pub(super) fn parse(bytes: &[u8]) -> AppResult<Vec<UnifiedWebSearchResult>> {
    let input = BufferQueue::default();
    input.push_back(String::from_utf8_lossy(bytes).as_ref().into());
    let tokenizer = Tokenizer::new(Sink::default(), Default::default());
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let page = tokenizer.sink.0.into_inner();

    if page.access_blocked {
        return Err(access_blocked());
    }
    if page.results.is_empty() && !page.no_results {
        return Err(AppErrorDto::new(
            "web_search.invalid_response",
            "DuckDuckGo 返回的页面不包含可识别的搜索结果",
        ));
    }
    Ok(page.results)
}

pub(super) fn access_blocked() -> AppErrorDto {
    AppErrorDto::new(
        "web_search.provider_access_blocked",
        "DuckDuckGo 拒绝了请求或要求在浏览器中完成验证",
    )
    .retryable()
}

fn destination_url(href: &str) -> Option<String> {
    let base = Url::parse(super::DUCKDUCKGO_ENDPOINT).ok()?;
    let url = base.join(href).ok()?;
    let url = if matches!(
        url.host_str(),
        Some("duckduckgo.com" | "html.duckduckgo.com")
    ) && url.path() == "/l/"
    {
        let (_, destination) = url.query_pairs().find(|(key, _)| key == "uddg")?;
        Url::parse(&destination).ok()?
    } else if href.trim().starts_with("https://")
        || href.trim().starts_with("http://")
        || href.trim().starts_with("//")
    {
        url
    } else {
        return None;
    };
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url.to_string())
}

fn normalized_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
