//! Streaming against a local stand-in for the node gateway: text deltas,
//! usage with cache reads, stop (cancel) mid-stream, refusals.
use ow_chat::gateway::{Gateway, GatewayEnv, GwError, Route};
use ow_chat::llm::{Prompt, StreamEvent, Turn};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zeroize::Zeroizing;

async fn serve(responses: Vec<(u16, String, u64)>) -> (u16, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        for (status, body, delay_ms) in responses {
            let (mut s, _) = l.accept().await.unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 65536];
            loop {
                let n = s.read(&mut buf).await.unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(i) = text.find("\r\n\r\n") {
                    let len = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if req.len() >= i + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            tx.send(String::from_utf8_lossy(&req).to_string()).unwrap();
            let head = format!("HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
            let _ = s.write_all(head.as_bytes()).await;
            for chunk in body.as_bytes().chunks(17) {
                if s.write_all(chunk).await.is_err() {
                    break;
                }
                let _ = s.flush().await;
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
        }
    });
    (port, rx)
}

fn prompt(n: usize) -> Prompt {
    Prompt { turns: vec![Turn { role: "user".into(), text: "hello ".repeat(n), parts: vec![] }], ..Default::default() }
}

const SSE: &str = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"cache_read_input_tokens\":4000,\"cache_creation_input_tokens\":0,\"output_tokens\":1}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello \"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"there\"}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":3}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

#[tokio::test]
async fn stream_text_usage_and_cache_markers() {
    let (port, mut reqs) = serve(vec![(200, SSE.into(), 1)]).await;
    let env = GatewayEnv { anthropic_base: format!("http://127.0.0.1:{port}"), openai_base: format!("http://127.0.0.1:{port}/v1") };
    let gw = Gateway::new(env, Zeroizing::new("seat-key".into()), Route::Port(format!("127.0.0.1:{port}").parse().unwrap())).unwrap();
    let (_tx, rx) = tokio::sync::watch::channel(false);
    let mut seen = String::new();
    let out = gw.stream("claude-test", &prompt(3000), true, |e| if let StreamEvent::Text(t) = e { seen.push_str(t) }, rx).await.unwrap();
    assert_eq!(out.text, "Hello there");
    assert_eq!(seen, "Hello there");
    assert_eq!(out.stop, "end_turn");
    assert_eq!(out.usage.cache_read, 4000);
    assert_eq!(out.usage.output, 3);
    let req = reqs.recv().await.unwrap();
    assert!(req.starts_with("POST /v1/messages "));
    assert!(req.to_ascii_lowercase().contains("x-api-key: seat-key"));
    assert!(req.contains("\"cache_control\":{\"type\":\"ephemeral\"}"));
}

#[tokio::test]
async fn stop_mid_stream_keeps_partial_text() {
    let (port, _reqs) = serve(vec![(200, SSE.into(), 60)]).await;
    let env = GatewayEnv { anthropic_base: format!("http://127.0.0.1:{port}"), openai_base: format!("http://127.0.0.1:{port}/v1") };
    let gw = Gateway::new(env, Zeroizing::new("k".into()), Route::Port(format!("127.0.0.1:{port}").parse().unwrap())).unwrap();
    let (tx, rx) = tokio::sync::watch::channel(false);
    let mut first = true;
    let out = gw
        .stream("claude-test", &prompt(1), false, |e| {
            if let StreamEvent::Text(_) = e {
                if first {
                    first = false;
                    let _ = tx.send(true);
                }
            }
        }, rx)
        .await
        .unwrap();
    assert!(out.stopped_by_user);
    assert_eq!(out.text, "Hello ");
}

#[tokio::test]
async fn refusals_and_responses_wire() {
    let resp = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":9,\"output_tokens\":1}}}\n\n";
    let (port, mut reqs) = serve(vec![(401, "{\"error\":{\"message\":\"Invalid API key.\"}}".into(), 0), (429, "{\"error\":{\"message\":\"limit\"}}".into(), 0), (200, resp.into(), 0)]).await;
    let env = GatewayEnv { anthropic_base: format!("http://127.0.0.1:{port}"), openai_base: format!("http://127.0.0.1:{port}/v1") };
    let gw = Gateway::new(env, Zeroizing::new("k".into()), Route::Port(format!("127.0.0.1:{port}").parse().unwrap())).unwrap();
    let (_tx, rx) = tokio::sync::watch::channel(false);
    assert!(matches!(gw.stream("claude-x", &prompt(1), false, |_| {}, rx.clone()).await, Err(GwError::Refused(401, _))));
    assert!(matches!(gw.stream("claude-x", &prompt(1), false, |_| {}, rx.clone()).await, Err(GwError::Limited(_))));
    let out = gw.stream("gpt-5", &prompt(1), false, |_| {}, rx).await.unwrap();
    assert_eq!(out.text, "ok");
    let _ = reqs.recv().await;
    let _ = reqs.recv().await;
    let r3 = reqs.recv().await.unwrap();
    assert!(r3.starts_with("POST /v1/responses "));
    assert!(r3.to_ascii_lowercase().contains("authorization: bearer k"));
}

/// Minimal SOCKS5 relay standing in for `ssh -D`: records the requested host
/// name (resolved "in the workspace") and connects to the test gateway.
async fn socks(target_port: u16) -> (u16, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut b = [0u8; 2];
        s.read_exact(&mut b).await.unwrap();
        let mut m = vec![0u8; b[1] as usize];
        s.read_exact(&mut m).await.unwrap();
        s.write_all(&[5, 0]).await.unwrap();
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await.unwrap();
        assert_eq!(h[3], 3, "domain name, resolved remotely");
        let mut n = [0u8; 1];
        s.read_exact(&mut n).await.unwrap();
        let mut name = vec![0u8; n[0] as usize];
        s.read_exact(&mut name).await.unwrap();
        let mut p = [0u8; 2];
        s.read_exact(&mut p).await.unwrap();
        tx.send(format!("{}:{}", String::from_utf8_lossy(&name), u16::from_be_bytes(p))).unwrap();
        let mut up = tokio::net::TcpStream::connect(("127.0.0.1", target_port)).await.unwrap();
        s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]).await.unwrap();
        let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
    });
    (port, rx)
}

#[tokio::test]
async fn host_names_go_through_the_workspace_socks_forward() {
    let (gport, mut reqs) = serve(vec![(200, SSE.into(), 0)]).await;
    let (sport, mut asked) = socks(gport).await;
    let env = GatewayEnv { anthropic_base: "http://gateway.node.internal:8080".into(), openai_base: "http://gateway.node.internal:8080/v1".into() };
    let gw = Gateway::new(env, Zeroizing::new("k".into()), Route::Socks(format!("127.0.0.1:{sport}").parse().unwrap())).unwrap();
    let (_tx, rx) = tokio::sync::watch::channel(false);
    let out = gw.stream("claude-x", &prompt(1), false, |_| {}, rx).await.unwrap();
    assert_eq!(out.text, "Hello there");
    assert_eq!(asked.recv().await.unwrap(), "gateway.node.internal:8080");
    let req = reqs.recv().await.unwrap();
    assert!(req.to_ascii_lowercase().contains("host: gateway.node.internal:8080"));
    assert!(ow_chat::gateway::needs_port_forward("http://127.0.0.1:3427"));
    assert!(!ow_chat::gateway::needs_port_forward("https://api.node.example"));
}
