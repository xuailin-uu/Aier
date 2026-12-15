//! One bounded, credential-free legacy handshake identifies servers too old for
//! the driver before they reject OP_MSG and appear to be a generic I/O failure.
use crate::error::{AppErrorDto, AppResult};
use mongodb::bson::{Document, doc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

const MAX_REPLY_BYTES: usize = 256 * 1024;
const MIN_WIRE_VERSION: i32 = 9; // mongodb 3.9.1: MongoDB 4.4.

// open_mongo bounds the entire handshake by the configured timeout. A failed
// probe must not fall through to a second attempt by the modern driver.
pub(super) async fn is_legacy_server(host: &str, port: u16) -> AppResult<bool> {
    wire_version(host, port)
        .await
        .map(|version| version < MIN_WIRE_VERSION)
        .ok_or_else(|| {
            AppErrorDto::new(
                "database.connection_failed",
                "MongoDB 握手失败，请检查地址、端口与服务状态",
            )
            .retryable()
        })
}

async fn wire_version(host: &str, port: u16) -> Option<i32> {
    let bson = mongodb::bson::serialize_to_vec(&doc! { "ismaster": 1, "helloOk": true }).ok()?;
    let mut request = vec![0; 16];
    request[4..8].copy_from_slice(&1_i32.to_le_bytes());
    request[12..16].copy_from_slice(&2004_i32.to_le_bytes());
    request.extend_from_slice(&0_i32.to_le_bytes()); // OP_QUERY flags.
    request.extend_from_slice(b"admin.$cmd\0");
    request.extend_from_slice(&0_i32.to_le_bytes());
    request.extend_from_slice(&(-1_i32).to_le_bytes());
    request.extend_from_slice(&bson);
    let length = i32::try_from(request.len()).ok()?;
    request[..4].copy_from_slice(&length.to_le_bytes());
    let mut stream = TcpStream::connect((host, port)).await.ok()?;
    stream.write_all(&request).await.ok()?;
    let mut header = [0; 16];
    stream.read_exact(&mut header).await.ok()?;
    let length = i32::from_le_bytes(header[..4].try_into().ok()?);
    if !(41..=MAX_REPLY_BYTES as i32).contains(&length)
        || i32::from_le_bytes(header[8..12].try_into().ok()?) != 1
        || i32::from_le_bytes(header[12..16].try_into().ok()?) != 1
    {
        return None;
    }
    let mut reply = vec![0; usize::try_from(length).ok()? - 16];
    stream.read_exact(&mut reply).await.ok()?;
    let flags = i32::from_le_bytes(reply[..4].try_into().ok()?);
    if flags & !8 != 0
        || reply[4..16].iter().any(|byte| *byte != 0)
        || i32::from_le_bytes(reply[16..20].try_into().ok()?) != 1
    {
        return None;
    }
    let document: Document = mongodb::bson::deserialize_from_slice(&reply[20..]).ok()?;
    if document.get_f64("ok").ok() != Some(1.0) && document.get_i32("ok").ok() != Some(1) {
        return None;
    }
    document.get_i32("maxWireVersion").ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn probe(max_wire: i32, oversized: bool) -> AppResult<bool> {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("listener");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut header = [0; 16];
            stream.read_exact(&mut header).await.expect("query header");
            assert_eq!(
                i32::from_le_bytes(header[12..16].try_into().expect("opcode")),
                2004
            );
            let length = i32::from_le_bytes(header[..4].try_into().expect("length"));
            assert!((16..1024).contains(&length));
            let mut query = vec![0; length as usize - 16];
            stream.read_exact(&mut query).await.expect("query");
            assert!(!String::from_utf8_lossy(&query).contains("password"));
            let bson = mongodb::bson::serialize_to_vec(
                &doc! { "ok": 1.0, "ismaster": true, "maxWireVersion": max_wire },
            )
            .expect("BSON");
            let mut reply = vec![0; 36];
            if max_wire == 3 {
                reply[16..20].copy_from_slice(&8_i32.to_le_bytes());
            }
            reply[8..12].copy_from_slice(&1_i32.to_le_bytes());
            reply[12..16].copy_from_slice(&1_i32.to_le_bytes());
            reply[32..36].copy_from_slice(&1_i32.to_le_bytes());
            reply.extend_from_slice(&bson);
            let length = if oversized {
                MAX_REPLY_BYTES as i32 + 1
            } else {
                reply.len() as i32
            };
            reply[..4].copy_from_slice(&length.to_le_bytes());
            stream.write_all(&reply).await.expect("reply");
        });
        let result = is_legacy_server("127.0.0.1", address.port()).await;
        server.await.expect("server stopped");
        result
    }

    #[tokio::test]
    async fn selects_a_driver_only_after_a_valid_handshake() {
        assert!(probe(3, false).await.expect("legacy server"));
        assert!(!probe(9, false).await.expect("modern server"));
        assert!(!probe(25, false).await.expect("modern server"));
        assert_eq!(
            probe(3, true).await.expect_err("invalid reply").code,
            "database.connection_failed"
        );
    }
}
