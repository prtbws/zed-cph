use std::net::SocketAddr;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};

use crate::error::{CphError, Result};

/// Raw JSON payload received from the Competitive Companion browser extension.
#[derive(Debug, Clone)]
pub struct IncomingPayload {
    pub port: u16,
    pub body: String,
}

/// Starts local HTTP listeners on the configured ports to accept Competitive Companion POST requests.
/// Returns the bound addresses and a channel receiver that yields incoming problem payloads.
pub async fn start_listeners(
    ports: &[u16],
) -> Result<(Vec<SocketAddr>, mpsc::Receiver<IncomingPayload>)> {
    if ports.is_empty() {
        return Err(CphError::Config(
            "At least one listening port must be configured.".to_string(),
        ));
    }

    let (tx, rx) = mpsc::channel::<IncomingPayload>(32);
    let mut bound_addrs = Vec::with_capacity(ports.len());

    for &port in ports {
        let addr: SocketAddr = ([127, 0, 0, 1], port).into();
        let listener = TcpListener::bind(addr).await?;
        let local_addr = listener.local_addr()?;
        bound_addrs.push(local_addr);
        info!(
            "Listening for Competitive Companion on http://{}",
            local_addr
        );

        let port_tx = tx.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _peer)) => {
                        let conn_tx = port_tx.clone();
                        let bound_port = local_addr.port();
                        tokio::spawn(async move {
                            if let Err(err) = handle_connection(stream, bound_port, conn_tx).await {
                                warn!("HTTP connection error on port {}: {}", bound_port, err);
                            }
                        });
                    }
                    Err(err) => {
                        error!("Accept error on port {}: {}", local_addr.port(), err);
                        break;
                    }
                }
            }
        });
    }

    Ok((bound_addrs, rx))
}

/// Parses a single HTTP/1.1 request, handles CORS/OPTIONS and POST bodies, and forwards payloads to the app.
async fn handle_connection(
    stream: TcpStream,
    port: u16,
    tx: mpsc::Sender<IncomingPayload>,
) -> Result<()> {
    let (read_half, mut write_half) = stream.into_split();
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        send_response(&mut write_half, 400, "Bad Request").await?;
        return Ok(());
    }
    let method = parts[0];

    // Read HTTP headers to extract Content-Length and 100-Continue expectations.
    let mut content_length: usize = 0;
    let mut expect_continue = false;
    loop {
        let mut header_line = String::new();
        let bytes = reader.read_line(&mut header_line).await?;
        if bytes == 0 || header_line == "\r\n" || header_line == "\n" {
            break;
        }
        if let Some((name, value)) = header_line.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "content-length" {
                content_length = value.parse::<usize>().unwrap_or(0);
            } else if name == "expect" && value.eq_ignore_ascii_case("100-continue") {
                expect_continue = true;
            }
        }
    }

    if expect_continue {
        write_half
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
            .await?;
    }

    if method.eq_ignore_ascii_case("OPTIONS") {
        send_response(&mut write_half, 200, "OK").await?;
        return Ok(());
    }

    if !method.eq_ignore_ascii_case("POST") {
        send_response(&mut write_half, 405, "Method Not Allowed").await?;
        return Ok(());
    }

    // Guard against unexpectedly large payloads.
    const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
    if content_length > MAX_BODY_BYTES {
        send_response(&mut write_half, 413, "Payload Too Large").await?;
        return Ok(());
    }

    let mut body_buf = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body_buf).await?;
    }

    let body = String::from_utf8_lossy(&body_buf).into_owned();
    debug!("Received {} bytes on port {}", body.len(), port);

    if tx.send(IncomingPayload { port, body }).await.is_err() {
        send_response(&mut write_half, 503, "Service Unavailable").await?;
        return Ok(());
    }

    send_response(&mut write_half, 200, "OK").await?;
    Ok(())
}

/// Sends a minimal plain-text HTTP/1.1 response and closes the connection.
async fn send_response<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
) -> Result<()> {
    let response = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{}",
        status,
        reason,
        reason.len(),
        reason
    );
    writer.write_all(response.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn receives_post_payload_from_competitive_companion() {
        let (addrs, mut rx) = start_listeners(&[0]).await.unwrap();
        let addr = addrs[0];

        let sample_json = r#"{"name":"A. Watermelon","group":"Codeforces","url":"https://codeforces.com/problemset/problem/4/A","memoryLimit":64,"timeLimit":1000,"tests":[{"input":"8\n","output":"YES\n"}]}"#;

        let mut client = TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST / HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sample_json.len(),
            sample_json
        );
        client.write_all(req.as_bytes()).await.unwrap();

        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"));

        let received = rx.recv().await.unwrap();
        assert_eq!(received.port, addr.port());
        assert_eq!(received.body, sample_json);
    }

    #[tokio::test]
    async fn rejects_non_post_methods() {
        let (addrs, _rx) = start_listeners(&[0]).await.unwrap();
        let addr = addrs[0];

        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();

        let mut resp = String::new();
        client.read_to_string(&mut resp).await.unwrap();
        assert!(resp.starts_with("HTTP/1.1 405 Method Not Allowed"));
    }
}
