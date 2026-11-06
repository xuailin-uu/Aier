use std::net::IpAddr;

use serde_json::Value;

use crate::error::{AppErrorDto, AppResult};

use super::domain::{NetworkEgressObservation, NetworkEgressSnapshot};
use super::service::is_public_ip;

fn invalid() -> AppErrorDto {
    AppErrorDto::new("network.egress_invalid", "出口数据服务返回了无效信息")
}

fn text(value: &Value, max: usize) -> Option<String> {
    let value = match value {
        Value::String(value) => value.trim().to_string(),
        Value::Number(value) => value.to_string(),
        _ => return None,
    };
    (!value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control))
        .then_some(value)
}

fn number(value: &Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().trim_start_matches("AS").parse().ok())
}

fn boolean(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| match value.as_str()? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    })
}

fn coordinate(value: &Value, limit: f64) -> Option<String> {
    let value = text(value, 32)?;
    let parsed = value.parse::<f64>().ok()?;
    (parsed.is_finite() && parsed.abs() <= limit).then_some(value)
}

fn snapshot(address: &str, source: &str) -> AppResult<NetworkEgressSnapshot> {
    let address = address
        .trim()
        .parse::<IpAddr>()
        .ok()
        .filter(is_public_ip)
        .ok_or_else(invalid)?
        .to_string();
    Ok(NetworkEgressSnapshot {
        observations: vec![NetworkEgressObservation {
            source: source.to_string(),
            address: address.clone(),
        }],
        address,
        source: source.to_string(),
        ..NetworkEgressSnapshot::default()
    })
}

pub(super) fn parse_ipify(body: &[u8]) -> AppResult<NetworkEgressSnapshot> {
    snapshot(std::str::from_utf8(body).map_err(|_| invalid())?, "ipify")
}

pub(super) fn parse_ippure_response(body: &[u8]) -> AppResult<NetworkEgressSnapshot> {
    let data: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let mut result = snapshot(data["ip"].as_str().ok_or_else(invalid)?, "IPPure")?;
    result.asn = number(&data["asn"]);
    result.organization = text(&data["asOrganization"], 160);
    result.country = text(&data["country"], 80);
    result.country_code = text(&data["countryCode"], 8);
    result.region = text(&data["region"], 80);
    result.city = text(&data["city"], 80);
    result.timezone = text(&data["timezone"], 80);
    result.latitude = coordinate(&data["latitude"], 90.0);
    result.longitude = coordinate(&data["longitude"], 180.0);
    result.postal_code = text(&data["postalCode"], 24);
    result.risk_score = number(&data["fraudScore"])
        .filter(|score| *score <= 100)
        .map(|score| score as u8);
    result.risk_source = result.risk_score.map(|_| "IPPure".to_string());
    result.is_residential = boolean(&data["isResidential"]);
    result.is_broadcast = boolean(&data["isBroadcast"]);
    // Classifications are provider assertions. ASN/ISP names alone cannot establish a residential IP.
    result.network_type = result.is_residential.map(|residential| {
        if residential {
            "住宅网络"
        } else {
            "非住宅网络"
        }
        .to_string()
    });
    result.network_type_source = result.network_type.as_ref().map(|_| "IPPure".to_string());
    Ok(result)
}

pub(super) fn parse_cloudflare(body: &[u8]) -> AppResult<NetworkEgressSnapshot> {
    let body = std::str::from_utf8(body).map_err(|_| invalid())?;
    let fields = body
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect::<std::collections::HashMap<_, _>>();
    let mut result = snapshot(fields.get("ip").copied().ok_or_else(invalid)?, "Cloudflare")?;
    let field = |name: &str, max| {
        fields
            .get(name)
            .and_then(|value| text(&Value::String((*value).to_string()), max))
    };
    result.country_code = field("loc", 8);
    result.edge_location = field("colo", 16);
    result.http_protocol = field("http", 32);
    result.tls_version = field("tls", 32);
    result.warp = field("warp", 16);
    Ok(result)
}

pub(super) fn parse_ipwhois(body: &[u8]) -> AppResult<NetworkEgressSnapshot> {
    let data: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    if data["success"].as_bool() != Some(true) {
        return Err(invalid());
    }
    let mut result = snapshot(data["ip"].as_str().ok_or_else(invalid)?, "ipwho.is")?;
    result.asn = number(&data["connection"]["asn"]);
    result.organization = text(&data["connection"]["org"], 160);
    result.isp = text(&data["connection"]["isp"], 160);
    result.connection_domain = text(&data["connection"]["domain"], 160);
    result.country = text(&data["country"], 80);
    result.country_code = text(&data["country_code"], 8);
    result.region = text(&data["region"], 80);
    result.city = text(&data["city"], 80);
    result.continent = text(&data["continent"], 80);
    result.timezone = text(&data["timezone"]["id"], 80);
    result.latitude = coordinate(&data["latitude"], 90.0);
    result.longitude = coordinate(&data["longitude"], 180.0);
    result.postal_code = text(&data["postal"], 24);
    // Optional paid/provider-specific fields are consumed only when explicitly present.
    result.network_type = if boolean(&data["security"]["hosting"]) == Some(true) {
        Some("机房 / 托管网络".to_string())
    } else if boolean(&data["security"]["mobile"]) == Some(true) {
        Some("移动网络".to_string())
    } else {
        None
    };
    result.network_type_source = result.network_type.as_ref().map(|_| "ipwho.is".to_string());
    Ok(result)
}

pub(super) fn merge(base: &mut NetworkEgressSnapshot, supplement: NetworkEgressSnapshot) {
    if base.address != supplement.address {
        if base.observations.len() < 4
            && !base
                .observations
                .iter()
                .any(|item| item.source == supplement.source && item.address == supplement.address)
        {
            base.observations.push(NetworkEgressObservation {
                source: supplement.source,
                address: supplement.address,
            });
        }
        if base.messages.len() < 4
            && !base
                .messages
                .iter()
                .any(|message| message.contains("不同出口"))
        {
            base.messages.push(
                "检测服务观察到不同出口，已分别保留地址；未混合不同 IP 的归属、位置和风险数据。"
                    .to_string(),
            );
        }
        return;
    }
    macro_rules! fill { ($($field:ident),*) => { $(if base.$field.is_none() { base.$field = supplement.$field; })* }; }
    fill!(
        asn,
        organization,
        country,
        country_code,
        region,
        city,
        timezone,
        latitude,
        longitude,
        risk_score,
        risk_source,
        is_residential,
        is_broadcast,
        network_type,
        network_type_source,
        isp,
        connection_domain,
        continent,
        postal_code,
        prefix,
        edge_location,
        http_protocol,
        tls_version,
        warp
    );
    if !base
        .source
        .split(" + ")
        .any(|source| source == supplement.source)
    {
        base.source.push_str(" + ");
        base.source.push_str(&supplement.source);
    }
}

pub(super) fn apply_ripe(base: &mut NetworkEgressSnapshot, body: &[u8]) -> AppResult<()> {
    let data: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    if data["status"].as_str() != Some("ok") || data["data"]["announced"].as_bool() != Some(true) {
        return Err(invalid());
    }
    let prefix = text(&data["data"]["resource"], 64).ok_or_else(invalid)?;
    if !prefix_contains(&prefix, &base.address) {
        return Err(invalid());
    }
    base.prefix = Some(prefix);
    if let Some(first) = data["data"]["asns"]
        .as_array()
        .and_then(|values| values.first())
    {
        let asn = number(&first["asn"]);
        if base.asn.is_none() {
            base.asn = asn;
        }
        if base.organization.is_none() && base.asn == asn {
            base.organization = text(&first["holder"], 160);
        }
    }
    base.source.push_str(" + RIPE NCC");
    Ok(())
}

fn prefix_contains(prefix: &str, address: &str) -> bool {
    let Some((network, bits)) = prefix.split_once('/') else {
        return false;
    };
    let (Ok(network), Ok(address), Ok(bits)) = (
        network.parse::<IpAddr>(),
        address.parse::<IpAddr>(),
        bits.parse::<u32>(),
    ) else {
        return false;
    };
    match (network, address) {
        (IpAddr::V4(network), IpAddr::V4(address)) if bits <= 32 => {
            bits == 0 || u32::from(network) >> (32 - bits) == u32::from(address) >> (32 - bits)
        }
        (IpAddr::V6(network), IpAddr::V6(address)) if bits <= 128 => {
            bits == 0 || u128::from(network) >> (128 - bits) == u128::from(address) >> (128 - bits)
        }
        _ => false,
    }
}

pub(super) fn describe_missing(base: &mut NetworkEgressSnapshot) {
    if base.risk_score.is_none() {
        base.risk_message = Some(
            if base.address.contains(':') {
                "当前出口为 IPv6；IPPure 不提供 IPv6 风险评分，注册机构也不发布通用风险分。"
            } else {
                "当前公开数据源未提供风险分；ASN、地理位置及代理状态不能替代风险评分。"
            }
            .to_string(),
        );
    }
    if base.network_type.is_none() && base.messages.len() < 4 {
        base.messages.push(
            "公开数据源未提供网络分类；不能仅凭运营商名称判断住宅、机房或商业网络。".to_string(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ippure_keeps_the_address_when_optional_values_change_shape() {
        let data = parse_ippure_response(br#"{"ip":"1.1.1.1","asn":"AS13335","fraudScore":"12","latitude":0,"longitude":0,"isResidential":"false","isBroadcast":true,"postalCode":"0000"}"#).expect("valid");
        assert_eq!(data.risk_score, Some(12));
        assert_eq!(data.asn, Some(13335));
        assert_eq!(data.latitude.as_deref(), Some("0"));
        assert_eq!(data.network_type.as_deref(), Some("非住宅网络"));
        let data = parse_ippure_response(
            br#"{"ip":"1.1.1.1","fraudScore":999,"isResidential":"unknown","latitude":1234}"#,
        )
        .expect("core remains valid");
        assert!(data.risk_score.is_none());
        assert!(data.is_residential.is_none());
        assert!(data.latitude.is_none());
    }

    #[test]
    fn cloudflare_reports_connection_diagnostics_without_fabricating_risk() {
        let data =
            parse_cloudflare(b"ip=1.1.1.1\nloc=US\ncolo=LAX\nhttp=http/2\ntls=TLSv1.3\nwarp=off\n")
                .expect("valid trace");
        assert_eq!(data.edge_location.as_deref(), Some("LAX"));
        assert_eq!(data.tls_version.as_deref(), Some("TLSv1.3"));
        assert!(data.risk_score.is_none());
        assert!(data.network_type.is_none());
        assert!(parse_cloudflare(b"ip=127.0.0.1").is_err());
        assert!(parse_ippure_response(br#"{"ip":"not-an-ip"}"#).is_err());
    }

    #[test]
    fn anonymous_geo_data_adds_fields_but_does_not_infer_a_network_class() {
        let data = parse_ipwhois(br#"{"success":true,"ip":"1.1.1.1","country":"Australia","latitude":-27.4,"longitude":153,"connection":{"asn":13335,"org":"Cloudflare","isp":"Cloudflare","domain":"cloudflare.com"},"timezone":{"id":"Australia/Brisbane"}}"#).expect("geo");
        assert_eq!(data.isp.as_deref(), Some("Cloudflare"));
        assert_eq!(data.timezone.as_deref(), Some("Australia/Brisbane"));
        assert!(data.network_type.is_none());
        assert!(data.risk_score.is_none());
        assert!(parse_ipwhois(br#"{"success":false,"ip":"1.1.1.1"}"#).is_err());
    }

    #[test]
    fn supplementary_sources_fill_gaps_without_losing_existing_fields() {
        let mut base = parse_ippure_response(
            br#"{"ip":"1.1.1.1","fraudScore":12,"isResidential":false,"country":"Australia"}"#,
        )
        .expect("primary");
        let geo = parse_ipwhois(
            br#"{"success":true,"ip":"1.1.1.1","country":"US","connection":{"isp":"Cloudflare"}}"#,
        )
        .expect("geo");
        merge(&mut base, geo);
        assert_eq!(base.risk_score, Some(12));
        assert_eq!(base.country.as_deref(), Some("Australia"));
        assert_eq!(base.isp.as_deref(), Some("Cloudflare"));
        assert!(base.source.contains("ipwho.is"));
    }

    #[test]
    fn different_outbounds_are_kept_separate() {
        let mut base =
            parse_ippure_response(br#"{"ip":"1.1.1.1","fraudScore":12}"#).expect("primary");
        let other = parse_cloudflare(b"ip=8.8.8.8\nloc=US\ncolo=LAX").expect("different route");
        merge(&mut base, other);
        assert!(base.country_code.is_none());
        assert!(base.edge_location.is_none());
        assert_eq!(base.observations.len(), 2);
        assert_eq!(base.risk_score, Some(12));
        assert_eq!(base.messages.len(), 1);
    }

    #[test]
    fn authoritative_route_must_contain_the_observed_ip() {
        let mut base = parse_ipify(b"1.1.1.1").expect("IP");
        let body = br#"{"status":"ok","data":{"announced":true,"resource":"1.1.1.0/24","asns":[{"asn":13335,"holder":"Cloudflare"}]}}"#;
        apply_ripe(&mut base, body).expect("matching route");
        assert_eq!(base.prefix.as_deref(), Some("1.1.1.0/24"));
        assert_eq!(base.asn, Some(13335));
        assert!(!prefix_contains("8.8.8.0/24", "1.1.1.1"));
        assert!(!prefix_contains("1.1.1.0/33", "1.1.1.1"));
        assert!(prefix_contains("2606:4700::/32", "2606:4700:4700::1111"));
        assert!(!prefix_contains("0.0.0.0/0", "2606:4700:4700::1111"));
    }

    #[test]
    fn ipv6_and_missing_classification_have_specific_explanations() {
        let mut base = parse_ipify(b"2606:4700:4700::1111").expect("IPv6");
        describe_missing(&mut base);
        assert!(
            base.risk_message
                .as_deref()
                .expect("reason")
                .contains("IPv6")
        );
        assert!(base.messages[0].contains("未提供网络分类"));
        assert!(base.is_residential.is_none());
    }
}
