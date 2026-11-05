/** Existing file-manager preview policy: no scripts, network resources or forms. */
export function sandboxedHtmlDocument(content: string): string {
  const policy = ["default-src 'none'", "img-src data: blob:", "media-src data: blob:", "style-src 'unsafe-inline'", "font-src data:", "form-action 'none'", "base-uri 'none'"].join("; ");
  const meta = `<meta http-equiv="Content-Security-Policy" content="${policy}">`;
  const head = /<head(?:\s[^>]*)?>/i;
  return head.test(content) ? content.replace(head, match => `${match}${meta}`) : `${meta}${content}`;
}
