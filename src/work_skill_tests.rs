use super::*;
use crate::settings::RemoteAuth;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn server(steps: Vec<(&'static str, u16, Value)>) -> (Gateway, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let job = tokio::spawn(async move {
        for (expected, code, body) in steps {
            let (mut socket, _) =
                tokio::time::timeout(std::time::Duration::from_secs(8), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
            let mut buffer = Vec::new();
            let mut chunk = [0; 2048];
            let split = loop {
                let n = socket.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                buffer.extend_from_slice(&chunk[..n]);
                if let Some(i) = buffer.windows(4).position(|x| x == b"\r\n\r\n") {
                    break i + 4;
                }
            };
            let raw = std::str::from_utf8(&buffer[..split]).unwrap().to_owned();
            assert!(raw.starts_with(expected), "{raw}");
            assert!(raw.lines().next().unwrap().contains("profile=sample"));
            if expected.starts_with("POST") || expected.starts_with("PUT") {
                let len: usize = raw
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|s| s.parse().ok())
                    })
                    .unwrap();
                let before = buffer.len();
                buffer.resize(split + len, 0);
                socket.read_exact(&mut buffer[before..]).await.unwrap();
                let request: Value = serde_json::from_slice(&buffer[split..]).unwrap();
                assert_eq!(
                    request,
                    json!({"name":SKILL,"profile":"sample","content":CONTENT})
                );
            }
            let json = body.to_string();
            let response = format!(
                "HTTP/1.1 {code} Reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json}",
                json.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        }
    });
    (
        Gateway::new(&url, RemoteAuth::Token, String::new()).unwrap(),
        job,
    )
}

#[tokio::test]
async fn official_create_is_scoped_and_verified() {
    let get = "GET /api/skills/content?name=lite-desktop-control";
    let (gateway, requests) = server(vec![
        (
            get,
            404,
            json!({"detail":"Skill 'lite-desktop-control' not found."}),
        ),
        ("POST /api/skills?", 200, json!({"success":true})),
        (get, 200, json!({"content":CONTENT})),
    ])
    .await;
    assert_eq!(sync(&gateway, "sample").await.unwrap(), State::Ready);
    requests.await.unwrap();
}

#[tokio::test]
async fn missing_skill_endpoint_does_not_trigger_a_write() {
    let (gateway, requests) = server(vec![(
        "GET /api/skills/content?",
        404,
        json!({"detail":"Not Found"}),
    )])
    .await;
    assert_eq!(sync(&gateway, "sample").await.unwrap(), State::Unavailable);
    requests.await.unwrap();
}

#[tokio::test]
async fn disabled_desktop_skill_stays_disabled() {
    let (gateway, requests) = server(vec![
        ("GET /api/skills/content?", 200, json!({"content":CONTENT})),
        (
            "GET /api/skills?",
            200,
            json!([{"name":SKILL,"enabled":false,"locked":false}]),
        ),
    ])
    .await;
    assert_eq!(sync(&gateway, "sample").await.unwrap(), State::Preserved);
    requests.await.unwrap();
}
