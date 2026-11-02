//! Bound HTTP upgrade input before the WebSocket parser, and adapt HTTP proxy
//! absolute-form without changing any WebSocket frame bytes.
use super::http_connection::Transport;
use std::{
    io,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

const HEADER_LIMIT: usize = 32 * 1024;
const REQUEST_LIMIT: usize = 64 * 1024;
pub(super) struct HandshakeIo {
    inner: Box<dyn Transport>,
    absolute: Option<String>,
    prefix: Vec<u8>,
    pending: Vec<u8>,
    written: usize,
    original: usize,
    header_bytes: usize,
    delimiter: usize,
    header_done: bool,
}
impl HandshakeIo {
    pub fn new(inner: Box<dyn Transport>, absolute: Option<String>) -> Self {
        Self {
            inner,
            absolute,
            prefix: Vec::new(),
            pending: Vec::new(),
            written: 0,
            original: 0,
            header_bytes: 0,
            delimiter: 0,
            header_done: false,
        }
    }
    fn drain(&mut self, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while self.written < self.pending.len() {
            match Pin::new(&mut self.inner).poll_write(cx, &self.pending[self.written..]) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(error)) => return Poll::Ready(Err(error)),
                Poll::Ready(Ok(0)) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Poll::Ready(Ok(count)) => self.written += count,
            }
        }
        Poll::Ready(Ok(()))
    }
}
impl AsyncRead for HandshakeIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        output: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if output.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        if self.header_done {
            return Pin::new(&mut self.inner).poll_read(cx, output);
        }
        let remaining = HEADER_LIMIT.saturating_sub(self.header_bytes);
        if remaining == 0 {
            return Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ws.handshake_header_limit",
            )));
        }
        let mut bytes = [0; 8192];
        let count = remaining.min(bytes.len()).min(output.remaining());
        let mut buffer = ReadBuf::new(&mut bytes[..count]);
        match Pin::new(&mut self.inner).poll_read(cx, &mut buffer) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                for byte in buffer.filled() {
                    self.header_bytes += 1;
                    self.delimiter = if *byte == b"\r\n\r\n"[self.delimiter] {
                        self.delimiter + 1
                    } else if *byte == b'\r' {
                        1
                    } else {
                        0
                    };
                    if self.delimiter == 4 {
                        self.header_done = true;
                        break;
                    }
                }
                output.put_slice(buffer.filled());
                Poll::Ready(Ok(()))
            }
        }
    }
}
impl AsyncWrite for HandshakeIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        input: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.absolute.is_none() && self.pending.is_empty() {
            return Pin::new(&mut self.inner).poll_write(cx, input);
        }
        if self.pending.is_empty() {
            if input.len() > REQUEST_LIMIT.saturating_sub(self.prefix.len()) {
                return Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "ws.handshake_request_limit",
                )));
            }
            self.prefix.extend_from_slice(input);
            let Some(line) = self.prefix.windows(2).position(|bytes| bytes == b"\r\n") else {
                return Poll::Ready(Ok(input.len()));
            };
            if !self.prefix.starts_with(b"GET ") || !self.prefix[..line].ends_with(b" HTTP/1.1") {
                return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
            }
            let Some(target) = self.absolute.take() else {
                return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
            };
            if target.len() + 15 + self.prefix.len() - line - 2 > REQUEST_LIMIT {
                return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
            }
            self.pending = format!("GET {target} HTTP/1.1\r\n").into_bytes();
            let tail = self.prefix[line + 2..].to_vec();
            self.pending.extend_from_slice(&tail);
            self.prefix = Vec::new();
            self.original = input.len();
            self.written = 0;
        }
        match self.drain(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => {
                let consumed = self.original;
                self.pending = Vec::new();
                self.original = 0;
                self.written = 0;
                Poll::Ready(Ok(consumed))
            }
        }
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.drain(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => Poll::Ready(Err(error)),
            Poll::Ready(Ok(())) => Pin::new(&mut self.inner).poll_flush(cx),
        }
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[tokio::test]
    async fn fragmented_proxy_request_rewrites_only_the_first_line() {
        let (client, mut peer) = tokio::io::duplex(32);
        let mut stream =
            HandshakeIo::new(Box::new(client), Some("http://example.test/ws?q=1".into()));
        let receiver = tokio::spawn(async move {
            let mut data = Vec::new();
            peer.read_to_end(&mut data).await.unwrap();
            data
        });
        stream.write_all(b"GE").await.unwrap();
        stream
            .write_all(b"T /ws?q=1 HTTP/1.1\r\nHost: example.test\r\n\r\n")
            .await
            .unwrap();
        stream.write_all(b"frame").await.unwrap();
        stream.shutdown().await.unwrap();
        assert_eq!(
            receiver.await.unwrap(),
            b"GET http://example.test/ws?q=1 HTTP/1.1\r\nHost: example.test\r\n\r\nframe"
        );
    }
    #[tokio::test]
    async fn upgrade_headers_are_bounded_before_frames_and_delimiter_can_cross_reads() {
        let (client, mut peer) = tokio::io::duplex(64);
        let mut stream = HandshakeIo::new(Box::new(client), None);
        let sender = tokio::spawn(async move {
            peer.write_all(&vec![b'x'; HEADER_LIMIT + 1]).await.ok();
        });
        let mut bytes = Vec::new();
        assert!(stream.read_to_end(&mut bytes).await.is_err());
        assert_eq!(bytes.len(), HEADER_LIMIT);
        drop(stream);
        sender.await.unwrap();
        let (client, mut peer) = tokio::io::duplex(1);
        let mut stream = HandshakeIo::new(Box::new(client), None);
        let sender = tokio::spawn(async move {
            peer.write_all(b"HTTP/1.1 101\r\n\r\nbody").await.unwrap();
        });
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        sender.await.unwrap();
        assert!(bytes.ends_with(b"body"));
    }
}
