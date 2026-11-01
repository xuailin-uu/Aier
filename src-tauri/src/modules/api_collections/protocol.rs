//! Shared wire semantics for collection request preparation and protocol selection.
use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::{AppErrorDto, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "UPPERCASE")]
pub enum CollectionHttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Head,
    Options,
    Connect,
    Trace,
}

impl CollectionHttpMethod {
    pub fn wire_method(self) -> reqwest::Method {
        match self {
            Self::Get => reqwest::Method::GET,
            Self::Post => reqwest::Method::POST,
            Self::Put => reqwest::Method::PUT,
            Self::Patch => reqwest::Method::PATCH,
            Self::Delete => reqwest::Method::DELETE,
            Self::Head => reqwest::Method::HEAD,
            Self::Options => reqwest::Method::OPTIONS,
            Self::Connect => reqwest::Method::CONNECT,
            Self::Trace => reqwest::Method::TRACE,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CollectionProtocol {
    #[default]
    Auto,
    Http11,
    Http2,
    Http3,
}

/// The capture proxy currently negotiates HTTP/1.1 with its client. A forced
/// protocol must never be presented as successful after falling back to that hop.
pub fn validate_capture_protocol(protocol: CollectionProtocol, follow: bool) -> AppResult<()> {
    if follow
        && matches!(
            protocol,
            CollectionProtocol::Http2 | CollectionProtocol::Http3
        )
    {
        return Err(AppErrorDto::new(
            "collection.capture_protocol_incompatible",
            "当前调试代理仅支持客户端 HTTP/1.1，请关闭跟随调试或选择自动/HTTP/1.1",
        ));
    }
    Ok(())
}

pub fn validate_target(value: &str, websocket: bool) -> AppResult<reqwest::Url> {
    let invalid = || AppErrorDto::new("collection.invalid_url", "请输入有效的接口地址");
    if value.len() > 8192 || value.chars().any(char::is_control) {
        return Err(invalid());
    }
    let mut url = reqwest::Url::parse(value).map_err(|_| invalid())?;
    let allowed = if websocket {
        ["ws", "wss"]
    } else {
        ["http", "https"]
    };
    if !allowed.contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid());
    }
    url.set_fragment(None);
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn target_rejects_credentials_control_bytes_and_wrong_scheme() {
        for value in [
            "file:///c:/secret",
            "http://u:p@localhost",
            "http://localhost/\r\nx:1",
            "not a url",
        ] {
            assert_eq!(
                validate_target(value, false).unwrap_err().code,
                "collection.invalid_url"
            );
        }
        assert!(validate_target("ws://localhost/a", true).is_ok());
        assert!(validate_target("https://localhost/a", true).is_err());
        assert_eq!(
            validate_target("https://localhost/a?q=1#fragment", false)
                .unwrap()
                .as_str(),
            "https://localhost/a?q=1"
        );
    }

    #[test]
    fn explicit_protocol_does_not_silently_fall_back_when_following_capture() {
        for protocol in [CollectionProtocol::Auto, CollectionProtocol::Http11] {
            assert!(validate_capture_protocol(protocol, true).is_ok());
        }
        for protocol in [CollectionProtocol::Http2, CollectionProtocol::Http3] {
            assert!(validate_capture_protocol(protocol, false).is_ok());
            assert_eq!(
                validate_capture_protocol(protocol, true).unwrap_err().code,
                "collection.capture_protocol_incompatible"
            );
        }
    }

    #[tokio::test]
    async fn nine_methods_use_real_http11_and_connect_authority_form() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let methods = [
            CollectionHttpMethod::Get,
            CollectionHttpMethod::Post,
            CollectionHttpMethod::Put,
            CollectionHttpMethod::Patch,
            CollectionHttpMethod::Delete,
            CollectionHttpMethod::Head,
            CollectionHttpMethod::Options,
            CollectionHttpMethod::Connect,
            CollectionHttpMethod::Trace,
        ];
        let server = tokio::spawn(async move {
            let mut lines = Vec::new();
            for _ in 0..9 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    socket.read_exact(&mut byte).await.unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 32 * 1024);
                }
                lines.push(
                    String::from_utf8(request)
                        .unwrap()
                        .lines()
                        .next()
                        .unwrap()
                        .to_owned(),
                );
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
            lines
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .http1_only()
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap();
        for method in methods {
            let response = client
                .request(method.wire_method(), format!("http://{address}/probe"))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.version(), reqwest::Version::HTTP_11);
        }
        let lines = tokio::time::timeout(Duration::from_secs(5), server)
            .await
            .unwrap()
            .unwrap();
        for (method, line) in methods.into_iter().zip(lines) {
            let target = if method == CollectionHttpMethod::Connect {
                address.to_string()
            } else {
                "/probe".into()
            };
            assert_eq!(line, format!("{} {target} HTTP/1.1", method.wire_method()));
        }
        // The fixture is joined and its listener dropped before returning.
        assert!(tokio::net::TcpListener::bind(address).await.is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn windows_job_budget_can_terminate_and_reap_owned_process() {
        use crate::infrastructure::process_job::ProcessJob;
        use std::process::{Command, Stdio};
        let system = std::env::var_os("SystemRoot").unwrap();
        let executable = std::path::PathBuf::from(system)
            .join("System32")
            .join("ping.exe");
        let mut child = Command::new(executable)
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let job =
            ProcessJob::attach_with_process_budget(Some(child.id()), Some((4, 256 * 1024 * 1024)))
                .unwrap();
        job.terminate_and_wait(Duration::from_secs(2)).unwrap();
        assert!(child.wait().is_ok());
    }
}
