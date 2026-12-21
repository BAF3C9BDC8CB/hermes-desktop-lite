use crate::i18n::text as tr;

use crate::{auth::Tokens, local_gateway::LocalTickets, settings::RemoteAuth};
use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::{io::AsyncWriteExt, sync::Mutex};

use anyhow::{Context, Result, bail};
use futures_util::{SinkExt, StreamExt};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{runtime::Handle, sync::mpsc, time};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WebSocketError, Message, client::IntoClientRequest, protocol::CloseFrame},
};
use url::Url;

pub(crate) fn download_percentage(bytes: u64, total: Option<u64>) -> Option<f32> {
    total.filter(|n| *n > 0).map(|n| (bytes as f64 * 100. / n as f64).clamp(0., 100.).floor() as f32)
}

pub(crate) fn report_download_progress(
    updates: &tokio::sync::watch::Sender<Option<f32>>, bytes: u64, total: Option<u64>,
) {
    let percent = download_percentage(bytes, total);
    updates.send_if_modified(|old| {
        if *old == percent { return false; }
        *old = percent;
        true
    });
}

const TIMEOUT: Duration = Duration::from_secs(15);
const SIDEBAR_HIDDEN_SOURCES: &str = "acp,cron,kanban,oneshot,subagent,tool";

#[derive(Debug)]
struct HttpFailure {
    status: StatusCode,
    reason: Option<String>,
}

impl fmt::Display for HttpFailure {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.reason.as_deref() {
            Some("revision_conflict" | "stale_generation") => {
                write!(output, "{}", tr("会话状态已变化，请重试"))
            }
            Some("session_busy") => write!(output, "{}", tr("会话正在运行，请稍后重试")),
            Some("not_found") => write!(output, "{}", tr("找不到这段会话")),
            _ => write!(
                output,
                "{}",
                crate::i18n::format_text!(
                    "网关请求失败（HTTP {}）",
                    "Gateway request failed (HTTP {})",
                    self.status
                )
            ),
        }
    }
}

impl std::error::Error for HttpFailure {}

pub(crate) fn missing_api_endpoint(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HttpFailure>()
        .is_some_and(HttpFailure::missing_endpoint)
}

/// Older dashboards return FastAPI's generic 404/405 for an absent skills
/// editor; a missing named skill has its own 404 detail and can be created.
pub(crate) fn missing_skill_api(error: &anyhow::Error) -> bool {
    missing_rest_method(error)
}

pub(crate) fn missing_rest_method(error: &anyhow::Error) -> bool {
    error.downcast_ref::<HttpFailure>().is_some_and(|failure| {
        failure.missing_endpoint() || failure.status==StatusCode::METHOD_NOT_ALLOWED
            || failure.status==StatusCode::NOT_IMPLEMENTED
            || failure.status==StatusCode::NOT_FOUND && failure.reason.as_deref()==Some("Not Found")
    })
}

pub(crate) fn managed_upload_unavailable(error: &anyhow::Error) -> bool {
    error.downcast_ref::<HttpFailure>().is_some_and(|failure| matches!(
        failure.status,
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED | StatusCode::NOT_IMPLEMENTED | StatusCode::PAYLOAD_TOO_LARGE
    ))
}

/// The gateway answered that the file or folder doesn't exist (a missing
/// API endpoint is something else).
pub(crate) fn is_not_found(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HttpFailure>()
        .is_some_and(|failure| matches!(failure.status, StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST) && !failure.missing_endpoint())
}

pub(crate) fn missing_stored_session(error: &anyhow::Error) -> bool {
    error.downcast_ref::<HttpFailure>().is_some_and(|failure| {
        failure.status == StatusCode::NOT_FOUND
            && matches!(failure.reason.as_deref(), Some("Session not found" | "not_found"))
    })
}

impl HttpFailure {
    fn missing_endpoint(&self) -> bool {
        self.status == StatusCode::NOT_FOUND
            && self.reason.as_deref().is_some_and(|reason| {
                reason.starts_with("No such API endpoint:")
                    || reason.starts_with("Headless backend (hermes serve): web UI disabled")
            })
    }

    fn rejected_mutation(&self) -> bool {
        matches!(self.status.as_u16(), 400 | 401 | 403 | 404 | 422)
            || matches!(
                self.reason.as_deref(),
                Some(
                    "revision_conflict"
                        | "stale_generation"
                        | "admission_conflict"
                        | "session_busy"
                        | "retained_receipts"
                        | "runtime_coordination_required"
                        | "unknown_execution"
                        | "mutation_identity_required"
                )
            )
    }
}

#[derive(Clone)]
struct MutationIdentity {
    request_id: String,
    revision: u64,
    generation: u64,
}

#[derive(Clone, PartialEq)]
enum SessionEdit {
    Patch(Value),
    Delete,
}

type SessionEdits = Arc<Mutex<Vec<(SessionEdit, MutationIdentity)>>>;
type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

#[derive(Debug)]
struct ConnectionRefused(&'static str);

impl fmt::Display for ConnectionRefused {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "{}", self.0)
    }
}

impl std::error::Error for ConnectionRefused {}

fn check_close(frame: Option<CloseFrame>) -> Result<()> {
    if frame.is_some_and(|f| matches!(u16::from(f.code), 1008 | 4401 | 4403)) {
        return Err(ConnectionRefused(tr("网关拒绝了此认证")).into());
    }
    Ok(())
}

#[derive(Default)]
struct Reconnect {
    online_once: bool,
    failures: u32,
}

impl Reconnect {
    fn connected(&mut self) {
        self.online_once = true;
        self.failures = 0;
    }

    fn next_delay(&mut self, local: bool) -> Option<Duration> {
        self.failures = self.failures.saturating_add(1);
        // A local ticket broker pins one process and loopback port. A replacement
        // instance must be discovered by a new local connection.
        if local && self.failures >= 7 {
            return None;
        }
        // A new address may be wrong. Give a cold gateway two minutes to start.
        if !self.online_once && self.failures >= 14 {
            return None;
        }
        let seconds = match self.failures {
            1..=4 => 1 << (self.failures - 1),
            5..=13 => 12,
            14..=19 => 30,
            _ => 60,
        };
        Some(Duration::from_secs(seconds))
    }
}

#[derive(Clone)]
pub struct Gateway {
    pub url: Url,
    transport: Url,
    token: String,
    pub auth: RemoteAuth,
    pub(crate) http: reqwest::Client,
    pub(crate) oauth: Arc<Mutex<Option<Tokens>>>,
    pub(crate) renew: Arc<Mutex<()>>,
    local: Option<Arc<LocalTickets>>,
    pub(crate) attachment_cache_origin: [u8; 32],
    session_edits: Arc<Mutex<HashMap<(String, String), SessionEdits>>>,
}

const NATIVE_HTTP: &str = "native-http";

/// The local ticket purpose a request needs: `POST api/profiles` creates a
/// profile and `PATCH`/`DELETE api/profiles/<name>` renames or removes one,
/// which the gateway only accepts with their own grants.
fn local_ticket_purpose(method: &reqwest::Method, path: &str) -> &'static str {
    let path = path.trim_matches('/');
    if *method == reqwest::Method::POST && path == "api/profiles" {
        return "native-profile-create";
    }
    let named = path
        .strip_prefix("api/profiles/")
        .is_some_and(|name| !name.is_empty() && !name.contains('/'));
    if named && matches!(*method, reqwest::Method::PATCH | reqwest::Method::DELETE) {
        return "native-profile-registry";
    }
    NATIVE_HTTP
}

pub(crate) const WRITE_TEXT: &str = "api/fs/write-text";

fn write_text_body(path: &str, content: &str, session: &str) -> Value {
    let mut body = json!({"path": path, "content": content});
    if !session.is_empty() {
        body["session_id"] = json!(session);
    }
    body
}

#[test]
fn workspace_writes_keep_session_ownership_and_exact_text() {
    assert_eq!(write_text_body("/x", "", ""), json!({"path": "/x", "content": ""}));
    assert_eq!(
        write_text_body("/workspace/x", "  文件\r\n", "chat"),
        json!({"path": "/workspace/x", "content": "  文件\r\n", "session_id": "chat"})
    );
}

impl Gateway {
    pub fn normalize_address(address: &str) -> Result<Url> {
        let address = address.trim();
        let address = if address.contains("://") {
            address.to_string()
        } else {
            format!("http://{address}")
        };
        let mut url = Url::parse(&address).context(tr("网关地址无效"))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            bail!(tr("请输入 HTTP 或 HTTPS 网关地址"));
        }
        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(&path);
        Ok(url)
    }

    pub fn new(address: &str, auth: RemoteAuth, token: String) -> Result<Self> {
        Self::with_target(Self::normalize_address(address)?, auth, token, None)
    }

    pub fn new_ssh(address: &str) -> Result<Self> {
        let target = crate::ssh::Target::parse(address)?;
        let url = target.url.clone();
        let (transport, tickets) = LocalTickets::ssh(target)?;
        let mut gateway = Self::with_target(url, RemoteAuth::Token, String::new(), Some(Arc::new(tickets)))?;
        gateway.transport = transport;
        Ok(gateway)
    }

    pub fn ssh_target(&self) -> Option<&crate::ssh::Target> {
        self.local.as_ref()?.ssh_target()
    }

    pub fn new_local(url: Url, tickets: LocalTickets) -> Result<Self> {
        Self::with_target(
            url,
            RemoteAuth::Token,
            String::new(),
            Some(Arc::new(tickets)),
        )
    }

    fn with_target(
        url: Url,
        auth: RemoteAuth,
        token: String,
        local: Option<Arc<LocalTickets>>,
    ) -> Result<Self> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT);
        let http = if local.is_some() { builder.no_proxy() } else { builder }.build()?;
        let mut cache_origin = Sha256::new();
        if local.is_some() && url.scheme() != "ssh" {
            cache_origin.update(b"local");
        } else {
            cache_origin.update(match auth {
                RemoteAuth::Password => b"password\0".as_slice(),
                RemoteAuth::Token => b"token\0".as_slice(),
            });
            cache_origin.update(url.as_str());
            cache_origin.update([0]);
            cache_origin.update(token.as_bytes());
        }
        Ok(Self {
            transport: url.clone(),
            url,
            token,
            auth,
            http,
            oauth: Default::default(),
            renew: Default::default(),
            local,
            attachment_cache_origin: cache_origin.finalize().into(),
            session_edits: Default::default(),
        })
    }

    pub(crate) fn uses_same_connection(&self, other: &Self) -> bool {
        self.url == other.url
            && self.auth == other.auth
            && self.token == other.token
            && self.local.is_some() == other.local.is_some()
    }

    pub(crate) fn device_key(&self) -> &str {
        if self.is_local() { "local" } else if let Some(target)=self.ssh_target(){ target.url.as_str() } else { self.url.as_str() }
    }

    pub fn is_local(&self) -> bool {
        self.local.is_some() && self.ssh_target().is_none()
    }

    pub(crate) fn endpoint(&self, path: &str) -> Url {
        self.transport
            .join(&format!(
                "{}/{}",
                self.transport.path().trim_end_matches('/'),
                path.trim_start_matches('/')
            ))
            .expect("validated gateway URL")
    }

    async fn api_request(
        &self,
        method: reqwest::Method,
        path: &str,
        params: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<reqwest::Response> {
        self.api_request_builder(method, path, params, body)
            .await?
            .send()
            .await
            .map_err(|error| error.without_url().into())
    }

    pub(crate) async fn api_request_builder(
        &self,
        method: reqwest::Method,
        path: &str,
        params: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<reqwest::RequestBuilder> {
        let purpose = local_ticket_purpose(&method, path);
        let request = self.http.request(method, self.endpoint(path)).query(params);
        let profile = params
            .iter()
            .find(|(name, _)| *name == "profile")
            .map(|(_, value)| value.as_str());
        let mut request = self.authorize_as(request, profile, purpose).await?;
        if let Some(body) = body {
            request = request.json(&body);
        }
        Ok(request)
    }

    async fn authorize(
        &self,
        request: reqwest::RequestBuilder,
        profile: Option<&str>,
    ) -> Result<reqwest::RequestBuilder> {
        self.authorize_as(request, profile, NATIVE_HTTP).await
    }

    /// Like `authorize`, with the local ticket minted for `purpose`. Creating,
    /// renaming or deleting a profile needs its own grant on a local gateway;
    /// a gateway that doesn't issue that purpose gets the plain one instead.
    async fn authorize_as(
        &self,
        request: reqwest::RequestBuilder,
        profile: Option<&str>,
        purpose: &str,
    ) -> Result<reqwest::RequestBuilder> {
        if let Some(local) = &self.local {
            let ticket = match local.mint(purpose, profile).await {
                Err(_) if purpose != NATIVE_HTTP => local.mint(NATIVE_HTTP, profile).await?,
                minted => minted?,
            };
            Ok(request.header("X-Hermes-Gateway-Ticket", ticket))
        } else if self.auth == RemoteAuth::Password {
            Ok(request.bearer_auth(self.bearer().await?.context(tr("请重新登录网关"))?))
        } else if !self.token.is_empty() {
            Ok(request.header("X-Hermes-Session-Token", &self.token))
        } else {
            Ok(request)
        }
    }

    async fn workspace_file_response(
        &self,
        method: reqwest::Method,
        path: &str,
        session: &str,
        profile: &str,
    ) -> Result<reqwest::Response> {
        let builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(TIMEOUT)
            .read_timeout(TIMEOUT);
        let client = if self.local.is_some() { builder.no_proxy() } else { builder }.build()?;
        let mut query = vec![("path", path)];
        if !session.is_empty() {
            query.push(("session_id", session));
        }
        if !profile.is_empty() {
            query.push(("profile", profile));
        }
        let request = client.request(method, self.endpoint("api/fs/download")).query(&query);
        self
            .authorize(request, Some(profile))
            .await?
            .send()
            .await
            .map_err(|error| error.without_url().into())
    }

    pub(crate) async fn workspace_file_size(&self, path: &str, session: &str, profile: &str) -> Option<u64> {
        let response = self.workspace_file_response(reqwest::Method::HEAD, path, session, profile).await.ok()?;
        (response.status() == StatusCode::OK).then_some(())?;
        response.headers().get(reqwest::header::CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
    }

    pub(crate) async fn save_workspace_file(
        &self,
        path: &str,
        session: &str,
        profile: &str,
        destination: PathBuf,
    ) -> Result<()> {
        self.save_workspace_file_progress(path, session, profile, destination, |_, _| {}).await
    }

    pub(crate) async fn save_workspace_file_progress(
        &self, path: &str, session: &str, profile: &str, destination: PathBuf,
        progress: impl FnMut(u64, Option<u64>),
    ) -> Result<()> {
        let response = self.workspace_file_response(reqwest::Method::GET, path, session, profile).await?;
        Self::save_download(response, destination, progress).await
    }

    pub(crate) async fn save_download(
        mut response: reqwest::Response,
        destination: PathBuf,
        mut progress: impl FnMut(u64, Option<u64>),
    ) -> Result<()> {
        if response.status() != StatusCode::OK {
            let status = response.status();
            return Err(anyhow::Error::new(HttpFailure { status, reason: None })
                .context(crate::i18n::format_text!("下载失败（HTTP {}）", "Download failed (HTTP {})", status.as_u16())));
        }
        let total = response.content_length();
        progress(0, total);
        let directory = destination
            .parent()
            .context(tr("没有可用的保存目录"))?
            .to_owned();
        let (temporary, file) = tokio::task::spawn_blocking(move || {
            let temporary = tempfile::Builder::new()
                .prefix(".hermes-download-")
                .tempfile_in(directory)?;
            let file = temporary.as_file().try_clone()?;
            Ok::<_, std::io::Error>((temporary, file))
        })
        .await??;
        let mut file = tokio::fs::File::from_std(file);
        let mut received = 0u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| error.without_url())?
        {
            file.write_all(&chunk).await?;
            received += chunk.len() as u64;
            progress(received, total);
        }
        if total.is_some_and(|size| received != size) {
            bail!(tr("下载不完整，请重试"));
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        tokio::task::spawn_blocking(move || {
            temporary
                .persist(destination)
                .map(drop)
                .context(tr("无法保存下载文件"))
        })
        .await?
    }

    pub(crate) async fn workspace_preview_bytes(
        &self,
        path: &str,
        session: &str,
        profile: &str,
        limit: usize,
        mut progress: impl FnMut(usize, Option<u64>),
    ) -> Result<Vec<u8>> {
        let mut response = self.workspace_file_response(reqwest::Method::GET, path, session, profile).await?;
        if response.status() != StatusCode::OK {
            bail!(crate::i18n::format_text!(
                "无法读取文件（HTTP {}）",
                "Could not read file (HTTP {})",
                response.status().as_u16()
            ));
        }
        let declared = response.content_length();
        if declared.is_some_and(|size| size > limit as u64) {
            bail!(tr("此文件超过预览大小限制，请下载查看"));
        }
        progress(0, declared);
        let mut last_update = time::Instant::now();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| {
                let message = if error.is_timeout() {
                    tr("读取文件超时，请重试")
                } else {
                    tr("文件未完整读取，请重试")
                };
                anyhow::Error::new(error.without_url()).context(message)
            })?
        {
            if chunk.len() > limit - bytes.len() {
                bail!(tr("此文件超过预览大小限制，请下载查看"));
            }
            bytes.extend_from_slice(&chunk);
            if last_update.elapsed() >= Duration::from_millis(100) {
                progress(bytes.len(), declared);
                last_update = time::Instant::now();
            }
        }
        if declared.is_some_and(|size| size != bytes.len() as u64) {
            bail!(tr("文件未完整读取，请重试"));
        }
        Ok(bytes)
    }

    pub async fn api(
        &self,
        method: reqwest::Method,
        path: &str,
        params: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Value> {
        let response = self.api_request(method, path, params, body).await?;
        Self::api_response(response).await
    }

    pub(crate) async fn model_options(&self, profile: &str, refresh: bool) -> Result<Value> {
        let mut request = self
            .http
            .get(self.endpoint("api/model/options"))
            .query(&[("explicit_only", true), ("refresh", refresh)]);
        let profile = Some(profile).filter(|profile| !profile.is_empty());
        if let Some(profile) = profile {
            request = request.query(&[("profile", profile)]);
        }
        if refresh {
            // Live probes can run sequentially across multiple providers.
            request = request.timeout(Duration::from_secs(120));
        }
        let response = self
            .authorize(request, profile)
            .await?
            .send()
            .await
            .map_err(|error| error.without_url())?;
        Self::api_response(response).await
    }

    pub async fn trigger_cron_job(&self, id: &str, profile: &str) -> Result<Value> {
        let path = format!("api/cron/jobs/{}/trigger", crate::encode_path(id));
        let request = self
            .http
            .post(self.endpoint(&path))
            .query(&[("profile", profile)])
            .timeout(Duration::from_secs(24 * 60 * 60));
        let response = self
            .authorize(request, Some(profile))
            .await?
            .send()
            .await
            .map_err(|error| error.without_url())?;
        Self::api_response(response).await
    }

    pub(crate) async fn api_response(response: reqwest::Response) -> Result<Value> {
        if !response.status().is_success() {
            let status = response.status();
            let reason = response.json::<Value>().await.ok().and_then(|body| {
                body["detail"]
                    .as_str()
                    .or_else(|| body["error"].as_str())
                    .filter(|detail| detail.len() <= 128)
                    .map(str::to_owned)
            });
            return Err(HttpFailure { status, reason }.into());
        }
        Ok(response.json().await.map_err(|e| e.without_url())?)
    }

    pub(crate) async fn image_data_url(
        &self,
        path: &str,
        session: &str,
        profile: &str,
    ) -> Result<gpui::SharedString> {
        use crate::media::IMAGE_RESPONSE_LIMIT;
        let mut query = vec![("path", path.to_owned())];
        if !session.is_empty() {
            query.push(("session_id", session.to_owned()));
        }
        if !profile.is_empty() {
            query.push(("profile", profile.to_owned()));
        }
        let mut response = self
            .api_request(reqwest::Method::GET, "api/fs/read-data-url", &query, None)
            .await?;
        if !response.status().is_success() {
            bail!(crate::i18n::format_text!(
                "读取图片失败（HTTP {}）",
                "Could not read image (HTTP {})",
                response.status().as_u16()
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length > IMAGE_RESPONSE_LIMIT as u64)
        {
            bail!(tr("图片大小超过 16 MB"));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| error.without_url())?
        {
            if bytes.len() + chunk.len() > IMAGE_RESPONSE_LIMIT {
                bail!(tr("图片大小超过 16 MB"));
            }
            bytes.extend_from_slice(&chunk);
        }
        #[derive(serde::Deserialize)]
        struct Payload {
            #[serde(rename = "dataUrl")]
            data_url: String,
        }
        let payload: Payload = serde_json::from_slice(&bytes).context(tr("无效的图片响应"))?;
        Ok(payload.data_url.into())
    }

    /// A small text file on the gateway host; None when it doesn't exist.
    pub(crate) async fn read_text(&self, path: &str, profile: &str) -> Result<Option<String>> {
        let mut query = vec![("path", path.to_owned())];
        if !profile.is_empty() {
            query.push(("profile", profile.to_owned()));
        }
        let response = self.api_request(reqwest::Method::GET, "api/fs/read-data-url", &query, None).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            bail!("HTTP {}", response.status().as_u16());
        }
        #[derive(serde::Deserialize)]
        struct Payload {
            #[serde(rename = "dataUrl")]
            data_url: String,
        }
        let payload: Payload = response.json().await.map_err(|error| error.without_url())?;
        let bytes = crate::pet::data_uri_bytes(&payload.data_url).context("bad data URL")?;
        Ok(Some(String::from_utf8(bytes).context("not UTF-8 text")?))
    }

    /// Create or replace a small text file on the gateway host (its folder
    /// must exist).
    pub(crate) async fn write_text(&self, path: &str, content: &str, profile: &str) -> Result<()> {
        let response = self.write_text_request(path, content, profile, "").await?;
        if !response.status().is_success() {
            bail!("HTTP {}", response.status().as_u16());
        }
        Ok(())
    }

    pub(crate) async fn write_session_text(
        &self,
        path: &str,
        content: &str,
        profile: &str,
        session: &str,
    ) -> Result<()> {
        let response = self.write_text_request(path, content, profile, session).await?;
        let reply = Self::api_response(response).await?;
        anyhow::ensure!(reply["ok"] == true, tr("未收到网关确认"));
        Ok(())
    }

    async fn write_text_request(
        &self,
        path: &str,
        content: &str,
        profile: &str,
        session: &str,
    ) -> Result<reqwest::Response> {
        let mut query = Vec::new();
        if !profile.is_empty() {
            query.push(("profile", profile.to_owned()));
        }
        self.api_request(
            reqwest::Method::POST,
            WRITE_TEXT,
            &query,
            Some(write_text_body(path, content, session)),
        )
        .await
    }

    /// Create or replace a file on the gateway host, making its folders.
    pub(crate) async fn write_file(&self, path: &str, bytes: &[u8], profile: &str) -> Result<()> {
        let boundary = format!("hermes-lite-{}", uuid::Uuid::new_v4());
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"path\"\r\n\r\n{path}\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\ntrue\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"upload\"\r\nContent-Type: application/octet-stream\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut query = Vec::new();
        if !profile.is_empty() {
            query.push(("profile", profile.to_owned()));
        }
        let response = self
            .api_request_builder(reqwest::Method::POST, "api/files/upload-stream", &query, None)
            .await?
            .timeout(std::time::Duration::from_secs(300))
            .header(reqwest::header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(body)
            .send()
            .await
            .map_err(|error| error.without_url())?;
        let result = Self::api_response(response).await?;
        anyhow::ensure!(result["ok"] == true, "upload not confirmed");
        Ok(())
    }

    pub async fn patch_session(&self, id: &str, profile: &str, payload: Value) -> Result<Value> {
        self.mutate_session(id, profile, SessionEdit::Patch(payload)).await
    }

    pub async fn delete_session(&self, id: &str, profile: &str) -> Result<Vec<String>> {
        let result = self.mutate_session(id, profile, SessionEdit::Delete).await?;
        deleted_session_ids(id, &result)
    }

    // Serialize edits to the same session and reuse the receipt identity on retry.
    async fn mutate_session(&self, id: &str, profile: &str, edit: SessionEdit) -> Result<Value> {
        let path = format!("api/sessions/{}", crate::encode_path(id));
        let edits = self
            .session_edits
            .lock()
            .await
            .entry((profile.to_owned(), id.to_owned()))
            .or_default()
            .clone();
        let mut pending = edits.lock().await;
        let identity = match pending.iter().find(|(change, _)| change == &edit) {
            Some((_, identity)) => Some(identity.clone()),
            None => self.session_version(id, profile).await?.map(|(revision, generation)| {
                let identity = MutationIdentity {
                    request_id: uuid::Uuid::new_v4().to_string(),
                    revision,
                    generation,
                };
                pending.push((edit.clone(), identity.clone()));
                identity
            }),
        };
        let result = match &edit {
            SessionEdit::Delete => {
                let query = delete_query(profile, identity.as_ref());
                self.api(reqwest::Method::DELETE, &path, &query, None).await
            }
            SessionEdit::Patch(payload) => {
                let mut body = payload.clone();
                if !profile.is_empty() {
                    body["profile"] = json!(profile);
                }
                if let Some(identity) = identity {
                    body["request_id"] = json!(identity.request_id);
                    body["expected_revision"] = json!(identity.revision);
                    body["expected_generation"] = json!(identity.generation);
                }
                self.api(reqwest::Method::PATCH, &path, &[], Some(body)).await
            }
        };
        match &result {
            Ok(_) => pending.clear(),
            Err(error)
                if error
                    .downcast_ref::<HttpFailure>()
                    .is_some_and(HttpFailure::rejected_mutation) =>
            {
                pending.retain(|(change, _)| change != &edit);
            }
            _ => {}
        }
        result
    }

    pub async fn session_version(&self, id: &str, profile: &str) -> Result<Option<(u64, u64)>> {
        let mut query = Vec::new();
        if !profile.is_empty() {
            query.push(("profile", profile.to_owned()));
        }
        let path = format!("api/sessions/{}/mutation-snapshot", crate::encode_path(id));
        let snapshot = match self.api(reqwest::Method::GET, &path, &query, None).await {
            Ok(snapshot) => snapshot,
            Err(error)
                if error
                    .downcast_ref::<HttpFailure>()
                    .is_some_and(HttpFailure::missing_endpoint) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if snapshot["session_id"] != id || snapshot["exists"] != true {
            bail!(tr("找不到要修改的会话"));
        }
        let revision = snapshot["runtime_revision"]
            .as_u64()
            .context(tr("无法读取会话版本"))?;
        let generation = snapshot["runtime_generation"]
            .as_u64()
            .context(tr("无法读取会话执行版本"))?;
        Ok(Some((revision, generation)))
    }

    pub async fn session_transcript(&self, id: &str, profile: &str) -> Result<Vec<Value>> {
        const MAX_TRANSCRIPT_BYTES: usize = 32_000_000;
        let path = format!("api/sessions/{}/messages", crate::encode_path(id));
        let mut messages = Vec::new();
        let mut bytes = 0;
        let mut target = None;
        let mut offset = 0usize;
        let mut page_starts = std::collections::HashSet::new();
        loop {
            let mut query = vec![
                ("limit", "500".to_owned()),
                ("offset", offset.to_string()),
                ("order", "oldest".to_owned()),
                ("include_compacted", "true".to_owned()),
            ];
            if !profile.is_empty() {
                query.push(("profile", profile.to_owned()));
            }
            let mut page = self.api(reqwest::Method::GET, &path, &query, None).await?;
            if let Some(resolved) = page["session_id"].as_str() {
                if target.as_deref().is_some_and(|known| known != resolved) {
                    bail!(tr("导出期间会话发生变化，请重试"));
                }
                target.get_or_insert_with(|| resolved.to_owned());
            }
            let Value::Array(mut records) = page["messages"].take() else {
                bail!(tr("网关返回了无法读取的会话记录"));
            };
            if let Some(id) = records
                .first()
                .and_then(|row| row["id"].as_u64().or_else(|| row["row_id"].as_u64()))
                && !page_starts.insert(id)
            {
                bail!(tr("网关重复返回同一页历史，请重新导出"));
            }
            if let Some(actual) = page["pagination"]["offset"].as_u64()
                && actual != offset as u64
            {
                bail!(tr("网关返回的历史分页位置不一致"));
            }
            bytes += serde_json::to_vec(&records)?.len();
            if bytes > MAX_TRANSCRIPT_BYTES {
                bail!(tr("会话记录超过 32 MB，可使用网关管理界面导出"));
            }
            let page_size = page["pagination"]["limit"]
                .as_u64()
                .and_then(|limit| usize::try_from(limit).ok());
            let next = page_size
                .filter(|limit| *limit > 0 && records.len() >= *limit)
                .and_then(|limit| offset.checked_add(limit));
            messages.append(&mut records);
            if let Some(next) = next {
                offset = next;
            } else {
                return Ok(messages);
            }
        }
    }

    pub async fn recent_history_page(
        &self,
        id: &str,
        profile: &str,
        offset: usize,
    ) -> Result<HistoryPage> {
        self.history_page(id, profile, offset, 80).await
    }

    pub async fn history_page(
        &self,
        id: &str,
        profile: &str,
        offset: usize,
        limit: usize,
    ) -> Result<HistoryPage> {
        let path = format!("api/sessions/{}/messages", crate::encode_path(id));
        let mut query = vec![
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
            ("order", "latest".to_owned()),
            ("include_compacted", "true".to_owned()),
        ];
        if limit == 1 {
            query.push(("inline_images", "false".to_owned()));
        }
        if !profile.is_empty() {
            query.push(("profile", profile.to_owned()));
        }
        let mut page = self.api(reqwest::Method::GET, &path, &query, None).await?;
        let resolved = page["session_id"].as_str().unwrap_or(id).to_owned();
        if let Some(owner) = page["profile"].as_str()
            && !profile.is_empty()
            && owner != profile
        {
            bail!(tr("网关返回的历史所属配置档案不一致"));
        }
        if let Some(actual) = page["pagination"]["offset"].as_u64()
            && actual != offset as u64
        {
            bail!(tr("网关返回的历史分页位置不一致"));
        }
        let Value::Array(rows) = page["messages"].take() else {
            bail!(tr("网关返回了无法读取的会话记录"));
        };
        let limit = page["pagination"]["limit"]
            .as_u64()
            .and_then(|value| usize::try_from(value).ok());
        let next = limit
            .filter(|limit| *limit > 0 && rows.len() >= *limit)
            .and_then(|limit| offset.checked_add(limit));
        Ok(HistoryPage {
            resolved,
            rows,
            next,
        })
    }

    pub async fn stored_tool_result(
        &self,
        id: &str,
        profile: &str,
        tool: &str,
    ) -> Result<Option<gpui::SharedString>> {
        const PAGE_SIZE: usize = 160;
        const PAGE_LIMIT: usize = 64;
        let path = format!("api/sessions/{}/messages", crate::encode_path(id));
        let mut observed = None;
        for index in 0..PAGE_LIMIT {
            let mut query = vec![
                ("limit", PAGE_SIZE.to_string()),
                ("offset", (index * PAGE_SIZE).to_string()),
                ("order", "latest".to_owned()),
                ("include_compacted", "true".to_owned()),
                ("inline_images", "false".to_owned()),
            ];
            if !profile.is_empty() {
                query.push(("profile", profile.to_owned()));
            }
            let page = self.api(reqwest::Method::GET, &path, &query, None).await?;
            if let Some(session) = page["session_id"].as_str() {
                if observed
                    .as_deref()
                    .is_some_and(|previous| previous != session)
                {
                    bail!(tr("会话已更新，请重新读取工具结果"));
                }
                observed.get_or_insert_with(|| session.to_owned());
            }
            let Some(messages) = page["messages"].as_array() else {
                bail!(tr("网关返回了无法读取的会话记录"));
            };
            if let Some(record) = messages
                .iter()
                .find(|row| row["role"] == "tool" && row["tool_call_id"] == tool)
            {
                let result = ["content", "result", "result_text"]
                    .into_iter()
                    .map(|field| crate::session::text(&record[field]))
                    .find(|text| !text.is_empty());
                return Ok(result.map(Into::into));
            }
            if messages.is_empty() || page["pagination"]["limit"].as_u64().is_none() {
                return Ok(None);
            }
        }
        bail!(tr("工具记录超出可读取的历史范围"))
    }

    pub async fn search_sessions(
        &self,
        query: &str,
        profile: &str,
        limit: usize,
    ) -> Result<Vec<Value>> {
        let path = "api/sessions/search";
        let mut params = vec![
            ("q", query.to_owned()),
            ("limit", limit.to_string()),
            ("min_messages", "1".to_owned()),
        ];
        if !profile.is_empty() {
            params.push(("profile", profile.to_owned()));
        }
        let response = self.api(reqwest::Method::GET, path, &params, None).await;
        let needs_fallback = match &response {
            Ok(value) => value["results"].as_array().is_some_and(Vec::is_empty),
            Err(error) => error.downcast_ref::<HttpFailure>().is_some_and(|error| {
                matches!(
                    error.status,
                    StatusCode::BAD_REQUEST
                        | StatusCode::UNPROCESSABLE_ENTITY
                        | StatusCode::INTERNAL_SERVER_ERROR
                )
            }),
        };
        let mut response = if needs_fallback
            && query
                .chars()
                .any(|ch| !ch.is_alphanumeric() && !ch.is_whitespace())
        {
            // Older gateways can reject a filename or path as FTS syntax.
            // Give their tokenizer the same terms without the separators.
            let normalized = query
                .split(|ch: char| !ch.is_alphanumeric())
                .filter(|term| !term.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if normalized.is_empty() {
                return Ok(Vec::new());
            }
            params[0].1 = normalized;
            self.api(reqwest::Method::GET, path, &params, None).await?
        } else {
            response?
        };
        check_session_storage(&response)?;
        let Value::Array(results) = response["results"].take() else {
            bail!(tr("网关返回了无法读取的会话搜索结果"));
        };
        Ok(results)
    }

    pub async fn sessions(
        &self,
        query: &str,
        offset: usize,
        profile: &str,
        archived: bool,
    ) -> Result<SessionPage> {
        if !query.is_empty() {
            let mut rows = self.search_sessions(query, profile, 60).await?;
            rows.retain(|row| (row["archived"] == true) == archived);
            return Ok(SessionPage { rows, next: None });
        }
        let mut page = self
            .session_page(offset, profile, if archived { "only" } else { "exclude" })
            .await?;
        page.rows.retain(|row| (row["archived"] == true) == archived);
        Ok(page)
    }

    pub(crate) async fn session_page(
        &self,
        offset: usize,
        profile: &str,
        archived: &str,
    ) -> Result<SessionPage> {
        let mut params = vec![
            ("limit", "60".to_owned()),
            ("min_messages", "1".to_owned()),
            ("order", "recent".to_owned()),
            ("offset", offset.to_string()),
        ];
        if !profile.is_empty() {
            params.push(("profile", profile.to_owned()));
        }
        if archived != "exclude" {
            params.push(("archived", archived.to_owned()));
        }
        params.push(("exclude_sources", SIDEBAR_HIDDEN_SOURCES.to_owned()));
        let mut response = self
            .api(reqwest::Method::GET, "api/sessions", &params, None)
            .await?;
        let next = offset + 60;
        let next = (response["total"].as_u64().unwrap_or(0) > next as u64).then_some(next);
        check_session_storage(&response)?;
        let Value::Array(rows) = response["sessions"].take() else {
            bail!(tr("网关返回了无法读取的会话列表"));
        };
        Ok(SessionPage { rows, next })
    }

    pub async fn unread_recent_sessions(&self, profile: &str) -> Result<HashMap<String, bool>> {
        let mut params = vec![
            ("limit", "100".to_owned()),
            ("min_messages", "1".to_owned()),
            ("order", "recent".to_owned()),
            ("exclude_sources", SIDEBAR_HIDDEN_SOURCES.to_owned()),
        ];
        if !profile.is_empty() {
            params.push(("profile", profile.to_owned()));
        }
        let response = self
            .api(reqwest::Method::GET, "api/sessions", &params, None)
            .await?;
        check_session_storage(&response)?;
        let rows = response["sessions"]
            .as_array()
            .context(tr("网关返回了无法读取的会话列表"))?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                if !profile.is_empty()
                    && row["profile"]
                        .as_str()
                        .is_some_and(|name| !name.is_empty() && name != profile)
                {
                    return None;
                }
                let id = row["id"].as_str().or_else(|| row["session_id"].as_str())?;
                (!id.is_empty()).then(|| {
                    (
                        id.to_owned(),
                        row["unread"] == true && row["archived"] != true,
                    )
                })
            })
            .collect())
    }

    pub fn start(&self, runtime: &Handle) -> Connection {
        let (tx, rx) = mpsc::unbounded_channel();
        let gateway = self.clone();
        let task = runtime.spawn(gateway.run(tx));
        Connection { inbox: rx, task }
    }

    async fn run(self, tx: mpsc::UnboundedSender<Update>) {
        let mut reconnect = Reconnect::default();
        loop {
            let result = self.socket(&tx, &mut reconnect).await;
            let (reason, denied) = match result {
                Ok(false) => return,
                Ok(true) => (tr("连接已断开").to_owned(), false),
                Err(error) => {
                    let denied = error.is::<ConnectionRefused>()
                        || error.downcast_ref::<reqwest::Error>().is_some_and(|err| {
                            matches!(err.status(), Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN))
                        });
                    (error.to_string(), denied)
                }
            };
            let delay = if denied { None } else { reconnect.next_delay(self.is_local()) };
            // Offline tears down active device calls and resets the UI. Only report
            // a transition, including a terminal failure after a period of retries.
            if (!reconnect.online_once || reconnect.failures == 1 || delay.is_none())
                && tx.send(Update::Offline { reason, retry: delay.is_some() }).is_err()
            {
                return;
            }
            let Some(delay) = delay else { return };
            time::sleep(delay).await;
        }
    }

    async fn open_socket(
        &self,
        sign_in: Option<&mpsc::UnboundedSender<Update>>,
    ) -> Result<(Socket, Value, Option<String>)> {
        let mut ws = self.endpoint("api/ws");
        ws.set_scheme(if self.transport.scheme() == "https" {
            "wss"
        } else {
            "ws"
        })
        .expect("HTTP and WS URL schemes are compatible");
        let status: Value = if self.local.is_some() {
            self.api(reqwest::Method::GET, "api/status", &[], None)
                .await?
        } else {
            self.http
                .get(self.endpoint("api/status"))
                .send()
                .await
                .map_err(|error| error.without_url())?
                .error_for_status()
                .map_err(|error| error.without_url())?
                .json()
                .await
                .map_err(|error| error.without_url())?
        };
        let protocols = if let Some(local) = &self.local {
            Some(local.socket_protocols().await?)
        } else {
            match self.auth {
                RemoteAuth::Password => {
                    if status["auth_required"] == false {
                        return Err(
                            ConnectionRefused(tr("该网关使用访问令牌，请切换认证方式")).into()
                        );
                    }
                    let ticket = self.password_socket_ticket(sign_in).await?;
                    ws.query_pairs_mut().append_pair("ticket", &ticket);
                }
                RemoteAuth::Token => {
                    if self.token.is_empty() {
                        return Err(ConnectionRefused(tr("请输入此网关的访问令牌")).into());
                    }
                    ws.query_pairs_mut().append_pair("token", &self.token);
                }
            }
            None
        };
        let mut request = ws
            .as_str()
            .into_client_request()
            .context(tr("网关连接地址无效"))?;
        if let Some(protocols) = protocols {
            request.headers_mut().insert(
                "Sec-WebSocket-Protocol",
                protocols.parse().context(tr("本地网关票据无效"))?,
            );
        }
        let (mut socket, _) = time::timeout(TIMEOUT, connect_async(request))
            .await
            .context(tr("连接网关超时"))?
            .map_err(websocket_failure)?;

        let ready = time::timeout(TIMEOUT, async {
            while let Some(frame) = socket.next().await {
                match frame.map_err(websocket_failure)? {
                    Message::Text(text) => {
                        let value: Value = serde_json::from_str(&text)?;
                        if value["params"]["type"] == "gateway.ready" {
                            return Ok(value["params"]["payload"].clone());
                        }
                    }
                    Message::Close(close) => {
                        check_close(close)?;
                        break;
                    }
                    Message::Ping(_) => socket.flush().await.map_err(websocket_failure)?,
                    _ => {}
                }
            }
            bail!(tr("网关在就绪前断开"))
        })
        .await
        .context(tr("等待网关就绪超时"))??;

        let version = status["version"]
            .as_str()
            .filter(|version| !version.is_empty())
            .map(str::to_owned);
        Ok((socket, ready, version))
    }

    // Installation can involve a Git fetch and a dependency sync. Use the
    // existing login on a separate socket so chat, cancellation and device
    // replies keep flowing during a slow install. Never open a login dialog.
    pub(crate) async fn manage_desktop_plugin(&self, params: Value) -> Result<Value> {
        let (mut ws, _, _) = self.open_socket(None).await?;
        let request=json!({"jsonrpc":"2.0","id":1,"method":"plugins.manage","params":params});
        ws.send(Message::Text(request.to_string().into())).await?;
        while let Some(message) = ws.next().await {
            match message? {
                Message::Text(text) => {
                    let frame: Value = serde_json::from_str(&text)?;
                    if frame["id"] == 1 && frame["method"].is_null() {
                        let _ = ws.close(None).await;
                        return Ok(frame);
                    }
                }
                Message::Ping(_) => ws.flush().await?,
                Message::Close(_) => break,
                _ => {}
            }
        }
        bail!("Plugin management connection closed")
    }

    async fn password_socket_ticket(
        &self,
        sign_in: Option<&mpsc::UnboundedSender<Update>>,
    ) -> Result<String> {
        let bearer = match (self.bearer().await?, sign_in) {
            (Some(bearer), _) => bearer,
            (None, Some(tx)) => self.interactive_login(tx).await?,
            (None, None) => return Err(ConnectionRefused(tr("请先在浏览器完成网关登录")).into()),
        };
        let mut response = self.request_ws_ticket(&bearer).await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            let next = match (self.refresh_bearer(Some(&bearer)).await?, sign_in) {
                (Some(bearer), _) => bearer,
                (None, Some(tx)) => self.interactive_login(tx).await?,
                (None, None) => {
                    return Err(ConnectionRefused(tr("远程登录已过期，请重新登录")).into());
                }
            };
            response = self.request_ws_ticket(&next).await?;
        }
        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err(ConnectionRefused(tr("网关拒绝了登录凭据，请重新登录")).into());
        }
        let reply: Value = response
            .error_for_status()
            .map_err(|error| error.without_url())?
            .json()
            .await
            .map_err(|error| error.without_url())?;
        reply["ticket"]
            .as_str()
            .filter(|ticket| !ticket.is_empty())
            .map(str::to_owned)
            .context(tr("网关未返回连接票据"))
    }

    async fn interactive_login(&self, tx: &mpsc::UnboundedSender<Update>) -> Result<String> {
        self.login(tx).await.map_err(|err| {
            anyhow::Error::new(ConnectionRefused(tr("登录未获授权"))).context(err.to_string())
        })
    }

    async fn request_ws_ticket(&self, bearer: &str) -> Result<reqwest::Response> {
        Ok(self
            .http
            .post(self.endpoint("api/auth/ws-ticket"))
            .bearer_auth(bearer)
            .send()
            .await
            .map_err(|error| error.without_url())?)
    }

    pub async fn test_remote(&self) -> Result<Option<String>> {
        let (mut socket, _, version) = self.open_socket(None).await?;
        let _ = time::timeout(Duration::from_secs(1), socket.close(None)).await;
        self.api(
            reqwest::Method::GET,
            "api/sessions",
            &[("limit", "1".into())],
            None,
        )
        .await?;
        Ok(version)
    }

    async fn socket(&self, tx: &mpsc::UnboundedSender<Update>, reconnect: &mut Reconnect) -> Result<bool> {
        // Silent renewals are fine; only an initial connection may request a browser login.
        let sign_in = (!reconnect.online_once).then_some(tx);
        let (mut socket, ready, version) = self.open_socket(sign_in).await?;
        let capability_id = "lite-capabilities";
        let capabilities = json!({"jsonrpc":"2.0", "id":capability_id,
            "method":"client.capabilities", "params":{"server_requests":true}});
        time::timeout(
            TIMEOUT,
            socket.send(Message::Text(capabilities.to_string().into())),
        )
        .await??;
        let mut early_frames = Vec::new();
        let (clarify_batch, device_bridge, project_sessions_paging) = time::timeout(Duration::from_secs(3), async {
            while let Some(frame) = socket.next().await {
                match frame? {
                    Message::Text(text) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else {
                            continue;
                        };
                        if value["id"] == capability_id && value["method"].is_null() {
                            let result = &value["result"];
                            return Ok((
                                result["canonical_clarify_batch"] == true,
                                result["device_bridge"] == true,
                                result["project_sessions_paging"] == true,
                            ));
                        }
                        early_frames.push(value);
                    }
                    Message::Close(close) => {
                        check_close(close)?;
                        break;
                    }
                    Message::Ping(_) => socket.flush().await?,
                    _ => {}
                }
            }
            bail!(tr("网关在协商客户端能力时断开"))
        })
        .await
        .unwrap_or(Ok((false, false, false)))?;

        if self.is_local() {
            // A native ticket can continue finished inbox runs as a desktop client.
            // Send this separately so older gateways keep their server-request negotiation.
            let desktop = json!({"jsonrpc":"2.0","id":"lite-local-desktop",
                "method":"client.capabilities","params":{"desktop_local":true}});
            time::timeout(TIMEOUT, socket.send(Message::Text(desktop.to_string().into()))).await??;
        }
        let (out, mut outgoing) = mpsc::unbounded_channel::<Outgoing>();
        let epoch = ready["replay_epoch"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let canonical = ready["session_authority"] == true;
        let heartbeat = ready["heartbeat"] == true;
        reconnect.connected();
        if tx
            .send(Update::Online {
                out,
                canonical,
                clarify_batch: canonical && clarify_batch,
                device_bridge,
                project_sessions_paging,
                epoch,
                version,
            })
            .is_err()
        {
            return Ok(false);
        }
        for frame in early_frames {
            if tx.send(Update::Frame(frame)).is_err() {
                return Ok(false);
            }
        }

        let (mut writer, mut reader) = socket.split();
        let mut interval = time::interval_at(time::Instant::now() + TIMEOUT, TIMEOUT);
        let mut last_frame = time::Instant::now();
        let mut deadlines = BTreeMap::new();
        loop {
            tokio::select! {
                cmd = outgoing.recv() => {
                    let Some(Outgoing { message: frame, attachment }) = cmd else { return Ok(false) };
                    if let Some(file) = attachment {
                        let id = frame["id"].as_u64().context("file.attach request ID is missing")?;
                        let crate::file_upload::Attachment { file, total, mut progress, cancel } = file;
                        if cancel.is_cancelled() {
                            if tx.send(Update::AttachmentCancelled(id)).is_err() { return Ok(false); }
                            continue;
                        }
                        let (upload_acks, ack) = tokio::sync::watch::channel(0);
                        let upload = crate::file_upload::send(&mut writer, id, &frame["params"], file, Some(ack), |sent, finished| {
                            if finished { progress.awaiting(sent); } else { progress.sending(sent, total); }
                        });
                        tokio::pin!(upload);
                        // The reader must keep polling during a fragmented message so tungstenite
                        // can answer WebSocket pings and dispatch replies on the same connection.
                        loop {
                            tokio::select! {
                                biased;
                                // Dropping the connection discards the unfinished WebSocket message.
                                // The next connection resumes the session without that attachment.
                                _ = cancel.cancelled() => return Ok(true),
                                result = &mut upload => { result?; break; }
                                received = reader.next() => match received.transpose()? {
                                    Some(Message::Text(text)) => {
                                        if !forward_ws_text(&text, tx, &mut deadlines) {
                                            return Ok(false);
                                        }
                                    }
                                    Some(Message::Pong(token)) => {
                                        if let Some(offset) = crate::file_upload::upload_ack(id, &token) {
                                            upload_acks.send_replace(offset);
                                        }
                                    }
                                    Some(Message::Close(close)) => {
                                        check_close(close)?;
                                        return Ok(true);
                                    }
                                    None => return Ok(true),
                                    _ => {}
                                }
                            }
                        }
                        // A streamed transfer may take longer than the idle threshold.
                        last_frame = time::Instant::now();
                    } else {
                        time::timeout(TIMEOUT, writer.send(Message::Text(frame.to_string().into()))).await??;
                    }
                    if let Some(id) = frame["id"].as_u64().filter(|_| frame["method"].is_string()) {
                        let seconds = match frame["method"].as_str() {
                            Some("approval.respond" | "clarify.respond") => 300,
                            // Image generation fans out many model calls; progress events keep the UI live.
                            Some("pet.generate" | "pet.hatch") => 900,
                            // Manual compression is LLM-bound; the gateway waits up to ~630s.
                            Some("session.compress") => 660,
                            // Wake-word startup may install/load a model on first use.
                            Some("wake.start") => 180,
                            _ => 120,
                        };
                        deadlines.insert(id, time::Instant::now() + Duration::from_secs(seconds));
                    }
                }
                frame = reader.next() => {
                    let Some(frame) = frame else { return Ok(true) };
                    last_frame = time::Instant::now();
                    match frame? {
                        Message::Text(text) => {
                            if !forward_ws_text(&text, tx, &mut deadlines) {
                                return Ok(false);
                            }
                        }
                        Message::Close(close) => {
                            check_close(close)?;
                            return Ok(true);
                        }
                        Message::Ping(_) => writer.flush().await?,
                        _ => {}
                    }
                }
                _ = interval.tick() => {
                    if last_frame.elapsed() >= TIMEOUT * 3 {
                        bail!(tr("网关连接超时"));
                    }
                    if heartbeat {
                        let ping = json!({"jsonrpc":"2.0","id":"lite-heartbeat","method":"gateway.ping","params":{}});
                        time::timeout(TIMEOUT, writer.send(Message::Text(ping.to_string().into()))).await??;
                    } else {
                        writer.send(Message::Ping(Vec::new().into())).await?;
                    }
                    let now = time::Instant::now();
                    deadlines.retain(|id, deadline| {
                        if *deadline > now { return true }
                        let _ = tx.send(Update::Timeout(*id));
                        false
                    });
                }
            }
        }
    }
}

fn forward_ws_text(
    text: &str,
    tx: &mpsc::UnboundedSender<Update>,
    deadlines: &mut BTreeMap<u64, time::Instant>,
) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return true;
    };
    if let Some(id) = value["id"].as_u64().filter(|_| value["method"].is_null()) {
        deadlines.remove(&id);
    }
    tx.send(Update::Frame(value)).is_ok()
}

fn delete_query(profile: &str, identity: Option<&MutationIdentity>) -> Vec<(&'static str, String)> {
    let mut query = Vec::new();
    if !profile.is_empty() {
        query.push(("profile", profile.to_owned()));
    }
    if let Some(identity) = identity {
        query.extend([
            ("request_id", identity.request_id.clone()),
            ("expected_revision", identity.revision.to_string()),
            ("expected_generation", identity.generation.to_string()),
        ]);
    }
    query
}

fn deleted_session_ids(id: &str, response: &Value) -> Result<Vec<String>> {
    anyhow::ensure!(response["ok"] == true, tr("未收到网关确认"));
    if response["already_absent"] == true || response.get("deleted_ids").is_none() {
        return Ok(vec![id.to_owned()]);
    }
    let ids: Vec<String> = serde_json::from_value(response["deleted_ids"].clone())
        .context(tr("未收到网关确认"))?;
    anyhow::ensure!(
        ids.iter().any(|deleted| deleted == id) && ids.iter().all(|id| !id.is_empty()),
        tr("未收到网关确认")
    );
    Ok(ids)
}

#[cfg(test)]
mod profile_ticket_tests {
    use super::{NATIVE_HTTP, local_ticket_purpose};
    use reqwest::Method;

    #[test]
    fn grants_depend_on_method_even_for_profiles_named_like_collection_routes() {
        for method in [Method::PATCH, Method::DELETE] {
            assert_eq!(
                local_ticket_purpose(&method, "api/profiles/import"),
                "native-profile-registry"
            );
        }
        for path in ["api/profiles/import", "api/profiles/work/export", "api/profiles/work/export/download"] {
            assert_eq!(local_ticket_purpose(&Method::POST, path), NATIVE_HTTP);
        }
    }
}

#[cfg(test)]
mod session_delete_tests {
    use super::*;

    #[test]
    fn delete_sends_profile_and_mutation_identity_in_the_query() {
        let identity = MutationIdentity {
            request_id: "retry".into(),
            revision: 17,
            generation: 2,
        };
        let params: HashMap<_, _> = delete_query("work", Some(&identity)).into_iter().collect();
        assert_eq!(params["profile"], "work");
        assert_eq!(params["request_id"], "retry");
        assert_eq!(params["expected_revision"], "17");
        assert_eq!(params["expected_generation"], "2");
        assert!(delete_query("", None).is_empty());
    }

    #[test]
    fn requires_confirmation_and_keeps_all_retired_segments() {
        let result = json!({"ok":true,"deleted_ids":["root","tip"]});
        assert_eq!(deleted_session_ids("tip", &result).unwrap(), ["root", "tip"]);
        assert!(deleted_session_ids("other", &result).is_err());
        assert!(deleted_session_ids("tip", &json!({"ok":false})).is_err());
        let absent = json!({"ok":true,"already_absent":true});
        assert_eq!(deleted_session_ids("tip", &absent).unwrap(), ["tip"]);
    }
}

pub struct SessionPage {
    pub rows: Vec<Value>,
    pub next: Option<usize>,
}

pub struct HistoryPage {
    pub resolved: String,
    pub rows: Vec<Value>,
    pub next: Option<usize>,
}

pub struct Outgoing {
    pub message: Value,
    pub attachment: Option<crate::file_upload::Attachment>,
}

impl From<Value> for Outgoing {
    fn from(message: Value) -> Self {
        Self {
            message,
            attachment: None,
        }
    }
}

pub enum Update {
    SignIn(String),
    Online {
        out: mpsc::UnboundedSender<Outgoing>,
        canonical: bool,
        clarify_batch: bool,
        project_sessions_paging: bool,
        device_bridge: bool,
        epoch: String,
        version: Option<String>,
    },
    Offline {
        reason: String,
        retry: bool,
    },
    Frame(Value),
    Timeout(u64),
    AttachmentCancelled(u64),
}

pub struct Connection {
    pub inbox: mpsc::UnboundedReceiver<Update>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn check_session_storage(response: &Value) -> Result<()> {
    if response["storage"]
        .as_object()
        .is_some_and(|profiles| profiles.values().any(|value| value == "corrupt"))
    {
        bail!(tr("网关报告会话存储已损坏"));
    }
    Ok(())
}

fn websocket_failure(error: WebSocketError) -> anyhow::Error {
    if let WebSocketError::Http(reply) = &error {
        if matches!(reply.status().as_u16(), 401 | 403) {
            return ConnectionRefused(tr("网关拒绝了此认证，请检查访问令牌或登录状态")).into();
        }
        return anyhow::anyhow!(crate::i18n::format_text!(
            "网关拒绝连接（HTTP {}）",
            "The gateway refused the connection (HTTP {})",
            reply.status().as_u16()
        ));
    }
    anyhow::anyhow!(tr("无法连接网关 WebSocket"))
}
