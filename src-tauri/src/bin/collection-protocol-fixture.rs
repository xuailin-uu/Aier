//! Development-only Windows loopback protocol fixture. Parent stdin EOF or
//! "stop" ends it; a five-minute deadline bounds an abandoned parent pipe.
#[path = "../../../test/fixtures/api_collection_protocol.rs"]
mod fixture;
use std::io::{BufRead, Read, Write};

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let folder = std::env::args()
        .nth(1)
        .ok_or("fixture directory is required")?;
    let folder = std::path::PathBuf::from(folder).canonicalize()?;
    if !folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("api-collections-p7-"))
        || folder.parent() != Some(std::env::temp_dir().canonicalize()?.as_path())
    {
        return Err("fixture directory is outside the owned temp scope".into());
    }
    let mut server = fixture::ProtocolFixture::new().await?;
    std::fs::write(folder.join("server.pem"), &server.server_pem)?;
    std::fs::write(folder.join("server-key.pem"), &server.key_pem)?;
    println!(
        "{}",
        serde_json::json!({"httpPort":server.http_port,"http2Port":server.http2_port,"httpsPort":server.https_port,"http3Port":server.http3_port})
    );
    std::io::stdout().flush()?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let control = std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().lock().take(128).read_line(&mut line);
        let _ = tx.send(());
    });
    let deadline = tokio::time::sleep(std::time::Duration::from_secs(300));
    tokio::pin!(deadline);
    let mut rx = rx;
    let mut stopped = false;
    loop {
        tokio::select! {
            _ = &mut deadline => break,
            _ = &mut rx => { stopped = true; break; },
            wire = server.received.recv() => {let Some(wire)=wire else { break; }; println!("{}",serde_json::json!({"wire":{"protocol":wire.protocol,"method":wire.method,"size":wire.size,"sha256":wire.sha256}}));std::io::stdout().flush()?;}
        }
    }
    server.close().await;
    if stopped {
        let _ = control.join();
    } else {
        std::process::exit(2);
    }
    Ok(())
}
