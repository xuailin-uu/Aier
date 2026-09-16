import DOMPurify from "dompurify";
import { marked } from "marked";
import TurndownService from "turndown";
import { gfm } from "turndown-plugin-gfm";

const EMPTY_EDITOR_HTML = "<p><br></p>";
const allowedInlineStyleProperties = new Set([
  "background-color",
  "color",
  "font-family",
  "font-size",
  "height",
  "line-height",
  "text-align",
  "width",
]);
const unsafeInlineStyleValue = /(?:expression|javascript:|url\s*\(|@import|var\s*\()/iu;

const turndown = new TurndownService({
  bulletListMarker: "-",
  codeBlockStyle: "fenced",
  emDelimiter: "*",
  fence: "```",
  headingStyle: "atx",
  strongDelimiter: "**",
});

turndown.use(gfm);
// wangEditor uses styled spans for font, color and line-height features. Keeping
// these nodes as raw HTML lets those rich-text features survive in a valid .md file.
turndown.keep(["span", "video", "source"]);
turndown.remove(["script", "style", "object", "embed", "form"]);

function normalizeMarkdown(markdown: string): string {
  return markdown.replace(/\r\n?/g, "\n").replace(/\n{3,}/g, "\n\n").trimEnd();
}

function restrictInlineStyles(html: string): string {
  const template = document.createElement("template");
  template.innerHTML = html;
  template.content.querySelectorAll<HTMLElement>("[style]").forEach((element) => {
    for (const property of Array.from(element.style)) {
      const value = element.style.getPropertyValue(property);
      if (!allowedInlineStyleProperties.has(property) || unsafeInlineStyleValue.test(value)) {
        element.style.removeProperty(property);
      }
    }
    if (!element.getAttribute("style")?.trim()) element.removeAttribute("style");
  });
  return template.innerHTML;
}

export function markdownToWangEditorHtml(markdown: string): string {
  const rendered = marked.parse(markdown, {
    async: false,
    breaks: false,
    gfm: true,
  });
  const sanitizedHtml = DOMPurify.sanitize(rendered, {
    ADD_ATTR: ["controls", "poster", "target"],
    FORBID_TAGS: ["script", "style", "iframe", "object", "embed", "form"],
  });
  const safeHtml = restrictInlineStyles(sanitizedHtml).trim();
  return safeHtml || EMPTY_EDITOR_HTML;
}

export function wangEditorHtmlToMarkdown(html: string): string {
  if (!html.trim() || /^(?:<p><br><\/p>\s*)+$/u.test(html.trim())) return "";
  return normalizeMarkdown(turndown.turndown(html));
}
