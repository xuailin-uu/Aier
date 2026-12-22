use crate::modules::network::is_public_ip;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::{Client, Response, Url, header, redirect::Policy};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;
use tokio_util::task::TaskTracker;

// These are budgets for a transient hover only. Opening the original URL is independent.
const HEAD_BYTES: usize = 512 * 1024;
const COVER_BYTES: usize = 2 * 1024 * 1024;
const ICON_BYTES: usize = 128 * 1024;

fn public(ip: IpAddr) -> bool {
    if !is_public_ip(&ip) {
        return false;
    }
    match ip {
        IpAddr::V4(v4) => !matches!(v4.octets(), [192, 88, 99, _] | [168, 63, 129, 16]),
        // Global unicast only. Exclude transition, documentation and special-use ranges.
        IpAddr::V6(v6) => {
            matches!(v6.segments()[0], 0x2000..=0x3fff)
                && !matches!(
                    v6.segments(),
                    [0x2001, 0..=0x1ff, ..] | [0x2002, ..] | [0x3fff, 0..=0x0fff, ..]
                )
        }
    }
}

pub(super) fn allowed(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let name = host.trim_matches(['[', ']']).trim_end_matches('.');
    if let Ok(ip) = name.parse() {
        return public(ip);
    }
    name.contains('.')
        && ![".localhost", ".local", ".internal", ".home.arpa", ".onion"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

fn approved_ips(url: &Url, mut addresses: Vec<SocketAddr>) -> Option<Vec<SocketAddr>> {
    // Local proxy DNS (also used by MCP) may synthesize the benchmark block.
    // Only accept its IPv4 mapping for a registrable HTTPS name with normal TLS.
    let proxy_domain = url.scheme() == "https"
        && url.domain().is_some_and(|host| {
            psl::domain(host.as_bytes()).is_some_and(|name| name.suffix().is_known())
        });
    let fake =
        |ip: IpAddr| matches!(ip, IpAddr::V4(ip) if matches!(ip.octets(), [198,18 | 19, ..]));
    if proxy_domain && addresses.iter().any(|a| fake(a.ip())) {
        // Some resolvers return the matching IPv6 benchmarking prefix too.
        addresses.retain(
            |a| !matches!(a.ip(), IpAddr::V6(v) if matches!(v.segments(), [0x2001,2,0,..])),
        );
    }
    (!addresses.is_empty()
        && addresses
            .iter()
            .all(|a| public(a.ip()) || proxy_domain && fake(a.ip())))
    .then_some(addresses)
}

async fn request(mut url: Url, accept: &str) -> Option<(Url, Response)> {
    // reqwest defaults to 10 redirects. Validate and pin each hop, including CDN images.
    for hop in 0..=10 {
        if !allowed(&url) {
            return None;
        }
        let host = url.host_str()?.trim_matches(['[', ']']);
        let addresses: Vec<SocketAddr> =
            tokio::net::lookup_host((host, url.port_or_known_default()?))
                .await
                .ok()?
                .collect();
        let addresses = approved_ips(&url, addresses)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .referer(false)
            .resolve_to_addrs(host, &addresses)
            .build()
            .ok()?;
        let response = client
            .get(url.clone())
            .header(header::ACCEPT, accept)
            .header(header::ACCEPT_ENCODING, "identity")
            .header(header::USER_AGENT, "DeveloperToolbox/1.0 (link preview)")
            .send()
            .await
            .ok()?;
        if !response.status().is_redirection() {
            return response.status().is_success().then_some((url, response));
        }
        if hop == 10 {
            return None;
        }
        let next = url
            .join(response.headers().get(header::LOCATION)?.to_str().ok()?)
            .ok()?;
        if url.scheme() == "https" && next.scheme() != "https" {
            return None;
        }
        url = next;
    }
    None
}

pub(super) async fn head(url: Url) -> Option<(Url, Vec<u8>)> {
    let (page, mut response) = request(url, "text/html,application/xhtml+xml").await?;
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .split(';')
        .next()?
        .trim();
    if !mime.eq_ignore_ascii_case("text/html")
        && !mime.eq_ignore_ascii_case("application/xhtml+xml")
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        let previous = bytes.len();
        let take = chunk.len().min(HEAD_BYTES - previous);
        bytes.extend_from_slice(&chunk[..take]);
        if bytes.len() == HEAD_BYTES
            || bytes[previous.saturating_sub(6)..]
                .windows(7)
                .any(|w| w.eq_ignore_ascii_case(b"</head>"))
        {
            break;
        }
    }
    Some((page, bytes))
}

pub(super) async fn attachment_image(
    url: Url,
    slots: Arc<Semaphore>,
    tracker: &TaskTracker,
) -> Option<String> {
    use crate::modules::ai::attachments::PAYLOAD_BYTES;
    let limit = PAYLOAD_BYTES / 4 * 3;
    let bytes = tokio::time::timeout(Duration::from_secs(30), async {
        let (_, mut response) = request(url, "image/png,image/jpeg,image/webp,image/gif").await?;
        if response
            .content_length()
            .is_some_and(|size| size > limit as u64)
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > limit - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        Some(bytes)
    })
    .await
    .ok()??;
    let permit = tokio::time::timeout(Duration::from_secs(6), slots.acquire_owned())
        .await
        .ok()?
        .ok()?;
    let token = tracker.token();
    tokio::task::spawn_blocking(move || {
        let _resources = (permit, token);
        let (kind, mime) =
            crate::modules::ai::chat::validate_attachment("application/octet-stream", &bytes)
                .ok()?;
        if kind != crate::modules::ai::chat::AiChatAttachmentKind::Image {
            return None;
        }
        Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
    })
    .await
    .ok()?
}

pub(super) async fn image(
    url: Option<Url>,
    icon: bool,
    slots: Arc<Semaphore>,
    tracker: &TaskTracker,
) -> Option<String> {
    let url = url?;
    let limit = if icon { ICON_BYTES } else { COVER_BYTES };
    let bytes = tokio::time::timeout(Duration::from_secs(4), async {
        let (_, mut response) =
            request(url, "image/png,image/jpeg,image/webp,image/x-icon").await?;
        if response
            .content_length()
            .is_some_and(|size| size > limit as u64)
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > limit - bytes.len() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        Some(bytes)
    })
    .await
    .ok()??;
    let permit = tokio::time::timeout(Duration::from_secs(6), slots.acquire_owned())
        .await
        .ok()?
        .ok()?;
    let token = tracker.token();
    tokio::task::spawn_blocking(move || {
        let _resources = (permit, token);
        data_url(&bytes, icon)
    })
    .await
    .ok()?
}

fn data_url(bytes: &[u8], icon: bool) -> Option<String> {
    use imagesize::ImageType;
    let mime = match imagesize::image_type(bytes).ok()? {
        ImageType::Png => "image/png",
        ImageType::Jpeg => "image/jpeg",
        ImageType::Webp => "image/webp",
        ImageType::Ico if icon => "image/x-icon",
        _ => return None,
    };
    let size = imagesize::blob_size(bytes).ok()?;
    let pixels = size.width.checked_mul(size.height)?;
    // Bound the decoded surface to 4 MiB for an icon or 32 MiB for a cover at RGBA8.
    if pixels == 0 || pixels > (if icon { 1 } else { 8 }) * 1024 * 1024 {
        return None;
    }
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_every_hop_including_ipv6_and_literal_proxy_addresses() {
        for raw in [
            "http://127.1/",
            "http://[::ffff:127.0.0.1]/",
            "https://[2001:2::1]/",
            "https://[fc00::1]/",
            "https://[64:ff9b::7f00:1]/",
            "https://198.18.0.9/",
            "http://localhost/",
            "https://metadata.google.internal/",
            "https://x.local/",
            "https://example.com:1234/",
            "https://user:secret@example.com/",
            "file:///tmp/test",
            "https://10.0.0.4/",
            "https://169.254.169.254/",
            "https://192.168.0.1/",
        ] {
            assert!(!allowed(&Url::parse(raw).unwrap()), "{raw}");
        }
    }

    #[test]
    fn pins_only_approved_dns_and_allows_https_proxy_names_without_accepting_private_answers() {
        let page = Url::parse("https://github.com/").unwrap();
        let fake = SocketAddr::from(([198, 18, 0, 6], 443));
        let v6 = "[2001:2::2]:443".parse().unwrap();
        let local = SocketAddr::from(([127, 0, 0, 1], 443));
        let public = SocketAddr::from(([1, 1, 1, 1], 443));
        assert_eq!(approved_ips(&page, vec![fake, v6]), Some(vec![fake]));
        assert_eq!(approved_ips(&page, vec![public]), Some(vec![public]));
        assert!(approved_ips(&page, vec![local, public]).is_none());
        assert!(approved_ips(&page, vec![fake, local]).is_none());
        assert!(approved_ips(&page, vec![]).is_none());
        for raw in [
            "http://example.org/",
            "https://site.unknownsuffix/",
            "https://1.1.1.1/",
        ] {
            assert!(approved_ips(&Url::parse(raw).unwrap(), vec![fake]).is_none());
        }
    }

    #[test]
    fn only_returns_bounded_raster_data() {
        assert!(data_url(b"<svg><script/></svg>", false).is_none());
        assert!(data_url(b"not an image", true).is_none());
        let mut png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
        assert!(
            data_url(&png, false)
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        png[16..24].fill(255);
        assert!(data_url(&png, false).is_none());
    }
}
