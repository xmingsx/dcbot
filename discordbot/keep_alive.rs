use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Starts a lightweight HTTP keep-alive server on `0.0.0.0:8080` (or `PORT` env var),
/// matching the original `keep_alive.py` Flask endpoint.
pub fn spawn_keep_alive() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".to_string());
    let addr = format!("0.0.0.0:{port}");

    tokio::spawn(async move {
        let listener = match TcpListener::bind(&addr).await {
            Ok(l) => {
                println!("Keep-alive server listening on http://{addr}");
                l
            }
            Err(err) => {
                eprintln!("Không thể mở keep-alive server trên {addr}: {err}");
                return;
            }
        };

        const BODY: &[u8] = b"Bot is alive!";

        loop {
            let (mut socket, _) = match listener.accept().await {
                Ok(conn) => conn,
                Err(err) => {
                    eprintln!("Lỗi accept keep-alive connection: {err}");
                    continue;
                }
            };

            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;

                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    BODY.len()
                );

                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.write_all(BODY).await;
                let _ = socket.shutdown().await;
            });
        }
    });
}
