use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

pub(crate) const BUILT_IN_SPEED_TEST_SITES: usize = 8;
// Preserve all 14 custom slots from the previous two-default / 16-total format.
pub(crate) const MAX_SPEED_TEST_SITES: usize = BUILT_IN_SPEED_TEST_SITES + 14;
pub(crate) const MAX_LATENCY_TEST_SITES: usize = 16;
pub(crate) const MAX_SITE_NAME_CHARS: usize = 40;
pub(crate) const MAX_SITE_URL_CHARS: usize = 512;
pub(crate) const MAX_ICON_URL_CHARS: usize = 512;
pub(crate) const MAX_SVG_PATH_CHARS: usize = 1_024;

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAdapterSnapshot {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: NetworkAdapterKind,
    pub status: NetworkAdapterStatus,
    pub is_primary: bool,
    pub addresses: Vec<String>,
    pub gateways: Vec<String>,
    pub mac_address: Option<String>,
    pub mtu: u64,
    pub receive_link_speed_bps: Option<u64>,
    pub transmit_link_speed_bps: Option<u64>,
    pub dhcp_enabled: Option<bool>,
    pub upload_bytes_per_second: u64,
    pub download_bytes_per_second: u64,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum NetworkAdapterKind {
    Ethernet,
    Wifi,
    Virtual,
    Tunnel,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum NetworkAdapterStatus {
    Up,
    Down,
    Dormant,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkTrafficSnapshot {
    pub sampled_at: String,
    pub upload_bytes_per_second: u64,
    pub download_bytes_per_second: u64,
    pub active_connections: u32,
    pub uploaded_bytes: u64,
    pub downloaded_bytes: u64,
    pub adapters: Vec<NetworkAdapterSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProxySnapshot {
    pub enabled: bool,
    pub source: String,
    pub server: Option<String>,
    pub auto_config_url: Option<String>,
    pub bypass: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDetailsSnapshot {
    pub egress: Option<NetworkEgressSnapshot>,
    pub egress_message: Option<String>,
    pub proxy: NetworkProxySnapshot,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum NetworkEgressSource {
    #[default]
    Automatic,
    IpPure,
    Cloudflare,
    Ipwhois,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetNetworkDetailsRequest {
    #[serde(default)]
    pub source: NetworkEgressSource,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkEgressSnapshot {
    pub address: String,
    pub asn: Option<u64>,
    pub organization: Option<String>,
    pub country: Option<String>,
    pub country_code: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub timezone: Option<String>,
    pub latitude: Option<String>,
    pub longitude: Option<String>,
    pub risk_score: Option<u8>,
    pub is_residential: Option<bool>,
    pub is_broadcast: Option<bool>,
    pub network_type: Option<String>,
    pub network_type_source: Option<String>,
    pub risk_source: Option<String>,
    pub risk_message: Option<String>,
    pub isp: Option<String>,
    pub connection_domain: Option<String>,
    pub continent: Option<String>,
    pub postal_code: Option<String>,
    pub prefix: Option<String>,
    pub edge_location: Option<String>,
    pub http_protocol: Option<String>,
    pub tls_version: Option<String>,
    pub warp: Option<String>,
    pub observations: Vec<NetworkEgressObservation>,
    pub messages: Vec<String>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkEgressObservation {
    pub source: String,
    pub address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLatencyResult {
    pub timed_out: bool,
    pub id: String,
    pub name: String,
    pub tested_at: String,
    pub success: bool,
    pub latency_ms: Option<u64>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NetworkLatencySite {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Official HTTPS SVG served by the target organization's own domain or CDN.
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Legacy fallback label for configurations saved before official SVG URLs.
    pub icon_name: String,
    pub built_in: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveNetworkLatencySiteRequest {
    pub id: Option<String>,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    pub icon_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteNetworkLatencySiteRequest {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunNetworkLatencyTestsRequest {
    #[serde(default)]
    pub site_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestSite {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Icon URL; built-in sites use bundled official favicons.
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Legacy path retained only to read existing custom site configurations.
    #[serde(default)]
    pub svg_path: String,
    pub built_in: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveSpeedTestSiteRequest {
    pub id: Option<String>,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    pub svg_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSpeedTestSiteRequest {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunSpeedTestsRequest {
    pub site_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SpeedTestResult {
    pub site_id: String,
    pub tested_at: String,
    pub success: bool,
    pub latency_ms: Option<u64>,
    pub timed_out: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedWifiProfile {
    pub profile_id: String,
    pub name: String,
    pub adapter_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ShowWifiPasswordRequest {
    pub profile_id: String,
    pub acknowledged: bool,
}

pub(crate) fn validated_site_input(
    request: SaveSpeedTestSiteRequest,
) -> AppResult<SaveSpeedTestSiteRequest> {
    let name = request.name.trim().to_string();
    if name.is_empty() || name.chars().count() > MAX_SITE_NAME_CHARS {
        return Err(
            AppErrorDto::new("network.invalid_site_name", "站点名称须为 1–40 个字符")
                .with_field("name"),
        );
    }

    let url = request.url.trim().to_string();
    if url.len() > MAX_SITE_URL_CHARS {
        return Err(
            AppErrorDto::new("network.invalid_site_url", "测速网址不能超过 512 个字符")
                .with_field("url"),
        );
    }
    let parsed = reqwest::Url::parse(&url).map_err(|_| {
        AppErrorDto::new("network.invalid_site_url", "测速网址格式无效").with_field("url")
    })?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(AppErrorDto::new(
            "network.invalid_site_url",
            "测速网址必须是无凭据、无片段的 HTTPS 地址",
        )
        .with_field("url"));
    }

    let icon_url = match request.icon_url {
        Some(value)
            if matches!(
                value.trim(),
                "/network-sites/deepseek.ico"
                    | "/network-sites/douyin.ico"
                    | "/network-sites/bilibili.ico"
                    | "/network-sites/jd.ico"
                    | "/network-sites/qq.ico"
                    | "/network-sites/wechat.png"
                    | "/network-sites/feishu.ico"
                    | "/network-sites/xiaohongshu.ico"
            ) =>
        {
            Some(value.trim().to_string())
        }
        value => validated_icon_url(value)?,
    };
    let svg_path = request.svg_path.trim().to_string();
    if !valid_svg_path(&svg_path) {
        return Err(AppErrorDto::new(
            "network.invalid_svg_path",
            "SVG 图标只接受长度不超过 1024 的 path 路径数据",
        )
        .with_field("svgPath"));
    }

    Ok(SaveSpeedTestSiteRequest {
        id: request.id,
        name,
        url: parsed.to_string(),
        icon_url,
        svg_path,
    })
}

pub(crate) fn validated_latency_site_input(
    request: SaveNetworkLatencySiteRequest,
) -> AppResult<SaveNetworkLatencySiteRequest> {
    let name = request.name.trim().to_string();
    if name.is_empty() || name.chars().count() > MAX_SITE_NAME_CHARS {
        return Err(AppErrorDto::new(
            "network.invalid_latency_site_name",
            "站点名称须为 1–40 个字符",
        )
        .with_field("name"));
    }

    let url = request.url.trim().to_string();
    if url.len() > MAX_SITE_URL_CHARS {
        return Err(AppErrorDto::new(
            "network.invalid_latency_site_url",
            "延迟检测网址不能超过 512 个字符",
        )
        .with_field("url"));
    }
    let parsed = reqwest::Url::parse(&url).map_err(|_| {
        AppErrorDto::new("network.invalid_latency_site_url", "延迟检测网址格式无效")
            .with_field("url")
    })?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(AppErrorDto::new(
            "network.invalid_latency_site_url",
            "延迟检测网址必须是无凭据、无片段的 HTTPS 地址",
        )
        .with_field("url"));
    }

    let icon_url = validated_icon_url(request.icon_url)?;
    let icon_name = request.icon_name.trim().to_string();
    if icon_name.is_empty() || icon_name.chars().count() > MAX_SITE_NAME_CHARS {
        return Err(AppErrorDto::new(
            "network.invalid_latency_icon_name",
            "图标名称须为 1–40 个字符",
        )
        .with_field("iconName"));
    }

    Ok(SaveNetworkLatencySiteRequest {
        id: request.id,
        name,
        url: parsed.to_string(),
        icon_url,
        icon_name,
    })
}

fn validated_icon_url(value: Option<String>) -> AppResult<Option<String>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > MAX_ICON_URL_CHARS {
        return Err(AppErrorDto::new(
            "network.invalid_icon_url",
            "SVG 图标网址不能超过 512 个字符",
        )
        .with_field("iconUrl"));
    }
    let parsed = reqwest::Url::parse(value).map_err(|_| {
        AppErrorDto::new("network.invalid_icon_url", "SVG 图标网址格式无效").with_field("iconUrl")
    })?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
        || !parsed.path().to_ascii_lowercase().ends_with(".svg")
    {
        return Err(AppErrorDto::new(
            "network.invalid_icon_url",
            "图标必须是无凭据、无片段的 HTTPS SVG 地址",
        )
        .with_field("iconUrl"));
    }
    Ok(Some(parsed.to_string()))
}

pub(crate) fn valid_svg_path(value: &str) -> bool {
    !value.is_empty()
        && value.chars().count() <= MAX_SVG_PATH_CHARS
        && value.chars().all(|character| {
            character.is_ascii_digit()
                || character.is_ascii_whitespace()
                || matches!(
                    character,
                    'M' | 'm'
                        | 'L'
                        | 'l'
                        | 'H'
                        | 'h'
                        | 'V'
                        | 'v'
                        | 'C'
                        | 'c'
                        | 'S'
                        | 's'
                        | 'Q'
                        | 'q'
                        | 'T'
                        | 't'
                        | 'A'
                        | 'a'
                        | 'Z'
                        | 'z'
                        | '.'
                        | ','
                        | '-'
                        | '+'
                        | 'e'
                        | 'E'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_safe_svg_path_and_https_url() {
        let request = validated_site_input(SaveSpeedTestSiteRequest {
            id: None,
            name: " Example ".to_string(),
            url: "https://example.com/test?bytes=1000".to_string(),
            icon_url: Some("https://example.com/logo.svg".to_string()),
            svg_path: "M12 2a10 10 0 1 0 0 20Z".to_string(),
        })
        .expect("valid site");

        assert_eq!(request.name, "Example");
        assert!(request.url.starts_with("https://example.com/"));
    }

    #[test]
    fn rejects_svg_markup_and_non_https_urls() {
        for svg_path in ["<svg><script /></svg>", "M0 0 url(javascript:alert(1))"] {
            let error = validated_site_input(SaveSpeedTestSiteRequest {
                id: None,
                name: "Example".to_string(),
                url: "https://example.com".to_string(),
                icon_url: None,
                svg_path: svg_path.to_string(),
            })
            .expect_err("unsafe svg should fail");
            assert_eq!(error.code, "network.invalid_svg_path");
        }

        let error = validated_site_input(SaveSpeedTestSiteRequest {
            id: None,
            name: "Example".to_string(),
            url: "http://127.0.0.1".to_string(),
            icon_url: None,
            svg_path: "M0 0Z".to_string(),
        })
        .expect_err("http should fail");
        assert_eq!(error.code, "network.invalid_site_url");

        let error = validated_site_input(SaveSpeedTestSiteRequest {
            id: None,
            name: "Example".to_string(),
            url: "https://example.com".to_string(),
            icon_url: Some("https://example.com/logo.png".to_string()),
            svg_path: "M0 0Z".to_string(),
        })
        .expect_err("non-SVG icon should fail");
        assert_eq!(error.code, "network.invalid_icon_url");
    }

    #[test]
    fn accepts_a_public_latency_site_label() {
        let request = validated_latency_site_input(SaveNetworkLatencySiteRequest {
            id: None,
            name: "Example".to_string(),
            url: "https://example.com/health".to_string(),
            icon_url: Some("https://example.com/logo.svg".to_string()),
            icon_name: "Example".to_string(),
        })
        .expect("valid latency site");

        assert_eq!(request.icon_name, "Example");
        assert!(request.url.starts_with("https://example.com/"));
    }
}
