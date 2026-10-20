use sqlx::{
    ConnectOptions,
    mysql::{MySqlConnectOptions, MySqlSslMode},
};
use std::time::Duration;
use tokio::{io::AsyncWriteExt, net::TcpListener};

#[tokio::test]
async fn managed_database_rejects_oversized_headers_without_reading_payload() {
    for size in [2 * 1024 * 1024 + 1, 0xFF_FF_FF] {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("address").port();
        let peer = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let bytes = (size as u32).to_le_bytes();
            socket
                .write_all(&[bytes[0], bytes[1], bytes[2], 0])
                .await
                .expect("header");
            // No body is sent. Reading/reserving the announced payload would hang.
            std::future::pending::<()>().await;
        });
        let result = tokio::time::timeout(
            Duration::from_secs(1),
            MySqlConnectOptions::new()
                .host("127.0.0.1")
                .port(port)
                .ssl_mode(MySqlSslMode::Disabled)
                .connect(),
        )
        .await;
        peer.abort();
        let _ = peer.await;
        assert!(
            matches!(result, Ok(Err(sqlx::Error::Protocol(message))) if message == "toolbox_mysql_receive_limit")
        );
    }
}

#[tokio::test]
async fn managed_database_packet_limit_includes_boundary() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    let peer = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        socket
            .write_all(&[0, 0, 32, 0])
            .await
            .expect("2 MiB header");
        std::future::pending::<()>().await;
    });
    let result = tokio::time::timeout(
        Duration::from_millis(100),
        MySqlConnectOptions::new()
            .host("127.0.0.1")
            .port(port)
            .ssl_mode(MySqlSslMode::Disabled)
            .connect(),
    )
    .await;
    peer.abort();
    let _ = peer.await;
    assert!(
        result.is_err(),
        "exactly 2 MiB is accepted and awaits the body"
    );
}
