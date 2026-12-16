use anyhow::{Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

const LIMIT: usize = 4 * 1024 * 1024;
const VERSION: &str = "2025-06-18";
type Env = BTreeMap<String, String>;
pub(super) enum Transport {
    Pipe {
        _child: Child,
        writer: ChildStdin,
        reader: BufReader<ChildStdout>,
    },
    Http {
        client: reqwest::Client,
        url: String,
        token: Option<String>,
        headers: reqwest::header::HeaderMap,
        session: Option<String>,
        version: String,
    },
}
pub(super) struct Client {
    transport: Transport,
    seq: u64,
    pub tools: Vec<Value>,
    last_image: Option<Vec<u8>>,
}
impl Transport {
    pub fn pipe(mut cmd: Command) -> Result<Self> {
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        let mut child = cmd
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self::Pipe {
            writer: child.stdin.take().unwrap(),
            reader: BufReader::new(child.stdout.take().unwrap()),
            _child: child,
        })
    }
    pub fn configured(cfg: &Value) -> Result<Self> {
        if let Some(url) = cfg["url"].as_str() {
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()?;
            let mut headers = reqwest::header::HeaderMap::new();
            if let Some(h) = cfg.get("headers") {
                for (k, v) in serde_json::from_value::<Env>(h.clone())? {
                    let key = reqwest::header::HeaderName::from_bytes(k.as_bytes())?;
                    ensure!(
                        !matches!(
                            key.as_str(),
                            "host"
                                | "content-length"
                                | "transfer-encoding"
                                | "connection"
                                | "mcp-session-id"
                                | "mcp-protocol-version"
                                | "accept"
                                | "content-type"
                        ),
                        "Reserved header"
                    );
                    let mut value = reqwest::header::HeaderValue::from_str(&v)?;
                    value.set_sensitive(true);
                    headers.insert(key, value);
                }
            }
            return Ok(Self::Http {
                headers,
                client,
                url: url.into(),
                token: cfg["bearer_token"].as_str().map(String::from),
                session: None,
                version: String::new(),
            });
        }
        let mut cmd = Command::new(
            cfg["command"]
                .as_str()
                .ok_or_else(|| anyhow!("missing command"))?,
        );
        cmd.args(serde_json::from_value::<Vec<String>>(cfg["args"].clone())?);
        if let Some(env) = cfg.get("env") {
            cmd.envs(serde_json::from_value::<Env>(env.clone())?);
        }
        Self::pipe(cmd)
    }
    async fn exchange(&mut self, frame: Value) -> Result<Value> {
        let wanted = &frame["id"];
        match self {
            Self::Pipe { writer, reader, .. } => {
                let mut data = serde_json::to_vec(&frame)?;
                data.push(b'\n');
                writer.write_all(&data).await?;
                if wanted.is_null() {
                    return Ok(Value::Null);
                }
                for _ in 0..128 {
                    let mut line = Vec::new();
                    let n = (&mut *reader)
                        .take(LIMIT as u64 + 1)
                        .read_until(b'\n', &mut line)
                        .await?;
                    ensure!(n > 0 && n <= LIMIT, "MCP stdio closed or oversized");
                    let response: Value = serde_json::from_slice(&line)?;
                    if let Some(method) = response["method"].as_str() {
                        if let Some(id) = response.get("id") {
                            let mut reply = json!({"jsonrpc":"2.0","id":id});
                            if method == "ping" {
                                reply["result"] = json!({})
                            } else {
                                reply["error"] =
                                    json!({"code":-32601,"message":"Unsupported request"})
                            }
                            writer.write_all(format!("{reply}\n").as_bytes()).await?;
                        }
                    } else if &response["id"] == wanted {
                        return Ok(response);
                    }
                }
                bail!("too many notifications")
            }
            Self::Http {
                client,
                url,
                token,
                headers,
                session,
                version,
            } => {
                let mut req = client
                    .post(url.as_str())
                    .headers(headers.clone())
                    .header("Accept", "application/json, text/event-stream")
                    .json(&frame);
                if let Some(token) = token {
                    req = req.bearer_auth(token)
                }
                if let Some(id) = session {
                    req = req.header("Mcp-Session-Id", id.as_str())
                }
                if !version.is_empty() {
                    req = req.header("MCP-Protocol-Version", version.as_str())
                }
                let mut resp = req.send().await?;
                ensure!(resp.status().is_success(), "MCP HTTP request failed");
                if frame["method"] == "initialize" {
                    *session = resp
                        .headers()
                        .get("Mcp-Session-Id")
                        .map(|v| v.to_str().map(String::from))
                        .transpose()?;
                }
                if wanted.is_null() {
                    return Ok(Value::Null);
                }
                let sse = resp
                    .headers()
                    .get("content-type")
                    .is_some_and(|v| v.as_bytes().starts_with(b"text/event-stream"));
                let mut buf = vec![];
                let mut offset = 0;
                let mut event = vec![];
                while let Some(chunk) = resp.chunk().await? {
                    ensure!(buf.len() + chunk.len() <= LIMIT, "MCP response too large");
                    buf.extend_from_slice(&chunk);
                    if !sse {
                        continue;
                    }
                    while let Some(n) = buf[offset..].iter().position(|&b| b == b'\n') {
                        let raw = &buf[offset..offset + n];
                        offset += n + 1;
                        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
                        if let Some(part) = line.strip_prefix(b"data:") {
                            event.extend_from_slice(part);
                            event.push(b'\n');
                        } else if line.is_empty() && !event.is_empty() {
                            let v: Value = serde_json::from_slice(&event)?;
                            if &v["id"] == wanted && v.get("method").is_none() {
                                return Ok(v);
                            }
                            event.clear();
                        }
                    }
                }
                let v: Value = serde_json::from_slice(&buf)?;
                ensure!(
                    &v["id"] == wanted && v.get("method").is_none(),
                    "MCP response mismatch"
                );
                Ok(v)
            }
        }
    }
}
impl Client {
    async fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.seq += 1;
        let mut v = self
            .transport
            .exchange(json!({"jsonrpc":"2.0","id":self.seq,"method":method,"params":params}))
            .await?;
        v.get_mut("result")
            .map(Value::take)
            .ok_or_else(|| anyhow!("MCP request failed"))
    }
    pub async fn connect(transport: Transport) -> Result<Self> {
        let mut client = Self {
            transport,
            seq: 0,
            tools: vec![],
            last_image: None,
        };
        let result=client.rpc("initialize",json!({"protocolVersion":VERSION,"clientInfo":{"name":"Hermes Desktop Lite","version":env!("CARGO_PKG_VERSION")},"capabilities":{}})).await?;
        let protocol = result["protocolVersion"]
            .as_str()
            .ok_or_else(|| anyhow!("MCP initialize failed"))?;
        if let Transport::Http { version, .. } = &mut client.transport {
            *version = protocol.into()
        }
        client
            .transport
            .exchange(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        let mut params = json!({});
        for _ in 0..32 {
            let page = client.rpc("tools/list", params).await?;
            let tools = page["tools"]
                .as_array()
                .ok_or_else(|| anyhow!("invalid tools"))?;
            ensure!(client.tools.len() + tools.len() <= 2048, "too many tools");
            for t in tools {
                ensure!(
                    t["name"].is_string() && t["inputSchema"].is_object(),
                    "invalid tool"
                );
                client.tools.push(json!({"name":t["name"],"description":t["description"],"inputSchema":t["inputSchema"]}));
            }
            let Some(cursor) = page["nextCursor"].as_str().filter(|s| !s.is_empty()) else {
                return Ok(client);
            };
            params = json!({"cursor":cursor});
        }
        bail!("too many tool pages")
    }
    pub fn compress_frame(&mut self, args: &Value, reply: &mut Value) {
        use sha2::{Digest, Sha256};
        let Some(blocks) = reply["content"].as_array_mut() else {
            return;
        };
        if blocks.len() != 2 || blocks[1]["type"] != "image" {
            return;
        }
        let Some(img) = blocks[1]["data"].as_str() else {
            return;
        };
        let Ok(mut meta) = serde_json::from_str::<Value>(blocks[0]["text"].as_str().unwrap_or(""))
        else {
            return;
        };
        let mut hasher = Sha256::new();
        hasher.update(
            json!([
                args["window"],
                args["display"],
                meta["image_region"],
                meta["frame"]["window"]
            ])
            .to_string()
            .as_bytes(),
        );
        hasher.update(img.as_bytes());
        let digest = hasher.finalize().to_vec();
        if self.last_image.as_ref() == Some(&digest)
            && args["after"].is_string()
            && meta.is_object()
        {
            blocks.truncate(1);
            meta["image_unchanged"] = json!(true);
            blocks[0]["text"] = json!(meta.to_string());
        }
        self.last_image = Some(digest);
    }
    pub fn alive(&mut self) -> bool {
        match &mut self.transport {
            Transport::Pipe { _child, .. } => matches!(_child.try_wait(), Ok(None)),
            Transport::Http { .. } => true,
        }
    }
    pub async fn call(&mut self, name: &str, args: &Value) -> Result<Value> {
        ensure!(
            args.is_object() && self.tools.iter().any(|t| t["name"] == name),
            "unknown tool"
        );
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
            .await
    }
}
