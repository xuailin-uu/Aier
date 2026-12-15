use std::{
    borrow::Cow,
    collections::HashMap,
    pin::Pin,
    sync::Arc,
    task::{Poll, ready},
};

use bytes::Bytes;
use futures::{Stream, StreamExt, stream::BoxStream};
use http::{HeaderName, HeaderValue, header::WWW_AUTHENTICATE};
use reqwest::header::ACCEPT;
use rmcp::{
    model::{ClientJsonRpcMessage, ServerJsonRpcMessage},
    transport::streamable_http_client::{
        AuthRequiredError, InsufficientScopeError, SseError, StreamableHttpClient,
        StreamableHttpError, StreamableHttpPostResponse,
    },
};
use sse_stream::{Sse, SseStream};

const EVENT_STREAM_MIME_TYPE: &str = "text/event-stream";
const JSON_MIME_TYPE: &str = "application/json";
const HEADER_SESSION_ID: &str = "mcp-session-id";
const HEADER_LAST_EVENT_ID: &str = "last-event-id";

#[derive(Clone)]
pub(crate) struct BoundedStreamableHttpClient {
    inner: reqwest::Client,
    pub(super) challenge: Arc<parking_lot::Mutex<Option<String>>>,
    max_response_bytes: usize,
}

impl BoundedStreamableHttpClient {
    pub(crate) fn new(inner: reqwest::Client, max_response_bytes: usize) -> Self {
        Self {
            inner,
            challenge: Default::default(),
            max_response_bytes,
        }
    }
}

impl StreamableHttpClient for BoundedStreamableHttpClient {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_token: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        self.post_message_with_max_sse_event_size(
            uri,
            message,
            session_id,
            auth_token,
            custom_headers,
            self.max_response_bytes,
        )
        .await
    }

    async fn post_message_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_token: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<StreamableHttpPostResponse, StreamableHttpError<Self::Error>> {
        let session_was_attached = session_id.is_some();
        let mut request = self.inner.post(uri.as_ref()).header(
            ACCEPT,
            format!("{EVENT_STREAM_MIME_TYPE}, {JSON_MIME_TYPE}"),
        );
        request = apply_custom_headers(request, custom_headers)?;
        if let Some(session_id) = session_id {
            request = request.header(HEADER_SESSION_ID, session_id.as_ref());
        }
        if let Some(token) = auth_token {
            request = request.bearer_auth(token);
        }
        let response = request
            .json(&message)
            .send()
            .await
            .map_err(StreamableHttpError::Client)?;
        let status = response.status();
        if matches!(
            status,
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN
        ) {
            let header = response
                .headers()
                .get(WWW_AUTHENTICATE)
                .and_then(|header| header.to_str().ok())
                .filter(|value| value.len() <= 8192)
                .unwrap_or_default();
            *self.challenge.lock() = Some(header.to_owned());
        }
        if status == reqwest::StatusCode::UNAUTHORIZED
            && let Some(challenge) = response.headers().get(WWW_AUTHENTICATE)
        {
            let challenge = challenge
                .to_str()
                .map_err(|_| unexpected("invalid authorization challenge"))?
                .to_owned();
            return Err(StreamableHttpError::AuthRequired(AuthRequiredError::new(
                challenge,
            )));
        }
        if status == reqwest::StatusCode::FORBIDDEN
            && let Some(challenge) = response.headers().get(WWW_AUTHENTICATE)
        {
            let challenge = challenge
                .to_str()
                .map_err(|_| unexpected("invalid authorization challenge"))?
                .to_owned();
            return Err(StreamableHttpError::InsufficientScope(
                InsufficientScopeError::new(challenge, None),
            ));
        }
        if matches!(
            status,
            reqwest::StatusCode::ACCEPTED | reqwest::StatusCode::NO_CONTENT
        ) {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        if status == reqwest::StatusCode::NOT_FOUND && session_was_attached {
            return Err(StreamableHttpError::SessionExpired);
        }
        reject_declared_oversize(&response, self.max_response_bytes)?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let response_session = response
            .headers()
            .get(HEADER_SESSION_ID)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if status.is_success()
            && response.content_length() == Some(0)
            && !matches!(message, ClientJsonRpcMessage::Request(_))
        {
            return Ok(StreamableHttpPostResponse::Accepted);
        }
        if !status.is_success() {
            // Drain only a bounded body. It is intentionally omitted from diagnostics.
            let _ = read_bounded(response, self.max_response_bytes).await?;
            return Err(StreamableHttpError::UnexpectedServerResponse(Cow::Owned(
                format!("HTTP {status}"),
            )));
        }
        match content_type.as_deref() {
            Some(value)
                if value
                    .as_bytes()
                    .starts_with(EVENT_STREAM_MIME_TYPE.as_bytes()) =>
            {
                let stream = bounded_sse_stream(
                    response.bytes_stream(),
                    max_sse_event_size.min(self.max_response_bytes),
                );
                Ok(StreamableHttpPostResponse::Sse(stream, response_session))
            }
            Some(value) if value.as_bytes().starts_with(JSON_MIME_TYPE.as_bytes()) => {
                let bytes = read_bounded(response, self.max_response_bytes).await?;
                let parsed = serde_json::from_slice::<ServerJsonRpcMessage>(&bytes)
                    .map_err(StreamableHttpError::Deserialize)?;
                Ok(StreamableHttpPostResponse::Json(parsed, response_session))
            }
            _ => Err(StreamableHttpError::UnexpectedContentType(content_type)),
        }
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_token: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<(), StreamableHttpError<Self::Error>> {
        let mut request = self.inner.delete(uri.as_ref());
        request = apply_custom_headers(request, custom_headers)?;
        request = request.header(HEADER_SESSION_ID, session_id.as_ref());
        if let Some(token) = auth_token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.map_err(StreamableHttpError::Client)?;
        if response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Ok(());
        }
        reject_declared_oversize(&response, self.max_response_bytes)?;
        response
            .error_for_status()
            .map(|_| ())
            .map_err(StreamableHttpError::Client)
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_token: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, StreamableHttpError<Self::Error>> {
        self.get_stream_with_max_sse_event_size(
            uri,
            session_id,
            last_event_id,
            auth_token,
            custom_headers,
            self.max_response_bytes,
        )
        .await
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_token: Option<String>,
        custom_headers: HashMap<HeaderName, HeaderValue>,
        max_sse_event_size: usize,
    ) -> Result<BoxStream<'static, Result<Sse, SseError>>, StreamableHttpError<Self::Error>> {
        let mut request = self.inner.get(uri.as_ref()).header(
            ACCEPT,
            format!("{EVENT_STREAM_MIME_TYPE}, {JSON_MIME_TYPE}"),
        );
        request = apply_custom_headers(request, custom_headers)?;
        if let Some(session_id) = session_id {
            request = request.header(HEADER_SESSION_ID, session_id.as_ref());
        }
        if let Some(last_event_id) = last_event_id {
            request = request.header(HEADER_LAST_EVENT_ID, last_event_id);
        }
        if let Some(token) = auth_token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.map_err(StreamableHttpError::Client)?;
        if response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED {
            return Err(StreamableHttpError::ServerDoesNotSupportSse);
        }
        if response.status() == reqwest::StatusCode::UNAUTHORIZED
            && let Some(challenge) = response.headers().get(WWW_AUTHENTICATE)
        {
            let challenge = challenge
                .to_str()
                .map_err(|_| unexpected("invalid authorization challenge"))?
                .to_owned();
            return Err(StreamableHttpError::AuthRequired(AuthRequiredError::new(
                challenge,
            )));
        }
        let response = response
            .error_for_status()
            .map_err(StreamableHttpError::Client)?;
        reject_declared_oversize(&response, self.max_response_bytes)?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if !content_type.as_deref().is_some_and(|value| {
            value
                .as_bytes()
                .starts_with(EVENT_STREAM_MIME_TYPE.as_bytes())
        }) {
            return Err(StreamableHttpError::UnexpectedContentType(content_type));
        }
        Ok(bounded_sse_stream(
            response.bytes_stream(),
            max_sse_event_size.min(self.max_response_bytes),
        ))
    }
}

fn apply_custom_headers(
    mut request: reqwest::RequestBuilder,
    headers: HashMap<HeaderName, HeaderValue>,
) -> Result<reqwest::RequestBuilder, StreamableHttpError<reqwest::Error>> {
    for (name, value) in headers {
        if matches!(
            name.as_str(),
            "host"
                | "accept"
                | "content-type"
                | "content-length"
                | "connection"
                | "transfer-encoding"
                | "proxy-authorization"
                | "proxy-connection"
                | "upgrade"
                | "te"
                | HEADER_SESSION_ID
                | HEADER_LAST_EVENT_ID
        ) {
            return Err(StreamableHttpError::ReservedHeaderConflict(
                name.to_string(),
            ));
        }
        request = request.header(name, value);
    }
    Ok(request)
}

fn reject_declared_oversize(
    response: &reqwest::Response,
    max_bytes: usize,
) -> Result<(), StreamableHttpError<reqwest::Error>> {
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        Err(unexpected(
            "MCP response exceeded the configured size limit",
        ))
    } else {
        Ok(())
    }
}

async fn read_bounded(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, StreamableHttpError<reqwest::Error>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(StreamableHttpError::Client)?
    {
        if bytes.len().saturating_add(chunk.len()) > max_bytes {
            return Err(unexpected(
                "MCP response exceeded the configured size limit",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn unexpected(message: &'static str) -> StreamableHttpError<reqwest::Error> {
    StreamableHttpError::UnexpectedServerResponse(Cow::Borrowed(message))
}

#[derive(Debug, thiserror::Error)]
enum BoundedSseBodyError {
    #[error(transparent)]
    Source(#[from] reqwest::Error),
    #[error("SSE event exceeded the configured size limit")]
    EventTooLarge,
}

#[derive(Debug)]
struct SseEventLimiter {
    max_size: usize,
    event_size: usize,
    line_size: usize,
    previous_was_cr: bool,
}

impl SseEventLimiter {
    fn observe(&mut self, chunk: &[u8]) -> Result<(), BoundedSseBodyError> {
        for &byte in chunk {
            if self.previous_was_cr {
                self.previous_was_cr = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\r' => {
                    self.finish_line()?;
                    self.previous_was_cr = true;
                }
                b'\n' => self.finish_line()?,
                _ => {
                    self.line_size = self.line_size.saturating_add(1);
                    self.check()?;
                }
            }
        }
        Ok(())
    }

    fn finish_line(&mut self) -> Result<(), BoundedSseBodyError> {
        if self.line_size == 0 {
            self.event_size = 0;
        } else {
            self.event_size = self
                .event_size
                .saturating_add(self.line_size)
                .saturating_add(1);
        }
        self.line_size = 0;
        self.check()
    }

    fn check(&self) -> Result<(), BoundedSseBodyError> {
        if self.event_size.saturating_add(self.line_size) > self.max_size {
            Err(BoundedSseBodyError::EventTooLarge)
        } else {
            Ok(())
        }
    }
}

pin_project_lite::pin_project! {
    struct BoundedSseByteStream<S> {
        #[pin]
        inner: S,
        limiter: SseEventLimiter,
        failed: bool,
    }
}

impl<S> Stream for BoundedSseByteStream<S>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>>,
{
    type Item = Result<Bytes, BoundedSseBodyError>;

    fn poll_next(
        self: Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
    ) -> Poll<Option<Self::Item>> {
        let mut this = self.project();
        if *this.failed {
            return Poll::Ready(None);
        }
        match ready!(this.inner.as_mut().poll_next(context)) {
            Some(Ok(chunk)) => {
                if let Err(error) = this.limiter.observe(&chunk) {
                    *this.failed = true;
                    Poll::Ready(Some(Err(error)))
                } else {
                    Poll::Ready(Some(Ok(chunk)))
                }
            }
            Some(Err(error)) => {
                *this.failed = true;
                Poll::Ready(Some(Err(BoundedSseBodyError::Source(error))))
            }
            None => Poll::Ready(None),
        }
    }
}

fn bounded_sse_stream<S>(
    stream: S,
    max_event_size: usize,
) -> BoxStream<'static, Result<Sse, SseError>>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
{
    let limited = BoundedSseByteStream {
        inner: stream,
        limiter: SseEventLimiter {
            max_size: max_event_size,
            event_size: 0,
            line_size: 0,
            previous_was_cr: false,
        },
        failed: false,
    };
    SseStream::from_bytes_stream(limited).boxed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn sse_event_limit_is_preserved_across_chunks_and_crlf_boundaries() {
        let mut limiter = SseEventLimiter {
            max_size: 8,
            event_size: 0,
            line_size: 0,
            previous_was_cr: false,
        };
        limiter.observe(b"data:").expect("first chunk");
        limiter.observe(b" a\r").expect("CR ends the line");
        limiter
            .observe(b"\n\r\n")
            .expect("blank line ends the event");
        limiter
            .observe(b"data: b")
            .expect("new event resets the limit");
        limiter.observe(b"c").expect("limit is inclusive");
        assert!(limiter.observe(b"d").is_err());
    }

    #[test]
    fn sse_limiter_resets_only_at_an_event_boundary() {
        let mut limiter = SseEventLimiter {
            max_size: 12,
            event_size: 0,
            line_size: 0,
            previous_was_cr: false,
        };
        assert!(limiter.observe(b"data: 123\n\n").is_ok());
        assert!(limiter.observe(b"data: 123456789").is_err());
    }

    #[tokio::test]
    async fn chunked_json_body_is_rejected_after_the_byte_limit() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let address = listener.local_addr().expect("test server address");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept request");
            let mut request = [0_u8; 1024];
            let _ = socket.read(&mut request).await.expect("read request");
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\n1234\r\n4\r\n5678\r\n0\r\n\r\n",
                )
                .await
                .expect("write response");
        });
        let response = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("test client")
            .get(format!("http://{address}"))
            .send()
            .await
            .expect("test response");
        let error = read_bounded(response, 7)
            .await
            .expect_err("chunked body must respect the byte limit");
        assert!(matches!(
            error,
            StreamableHttpError::UnexpectedServerResponse(_)
        ));
        server.await.expect("test server task");
    }
}
