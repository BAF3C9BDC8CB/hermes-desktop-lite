use std::time::Duration;

use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::{
    encode_path,
    gateway::{Gateway, missing_rest_method},
    i18n::text as tr,
};

#[path = "mcp_local.rs"]
pub(crate) mod local;

const SERVERS: &str = "api/mcp/servers";

#[derive(Clone)]
pub(super) struct Scope {
    pub gateway: Gateway,
    pub local: bool,
    pub profile: String,
}

// The list is a summary. In particular, its env values are masked and it
// omits headers and advanced settings. Never use it as a config to save.
#[derive(Deserialize)]
pub(super) struct Server {
    pub name: String,
    pub enabled: bool,
    pub transport: String,
    pub auth: Option<String>,
    pub source: Option<String>,
    pub plugin: Option<String>,
    #[serde(default)]
    pub tools: Value,
}

impl Server {
    pub fn editable(&self) -> bool {
        self.source.as_deref() != Some("plugin") && self.plugin.is_none()
    }

    pub fn addressable(&self) -> bool {
        segment(&self.name).is_ok()
    }

    pub fn supports_oauth(&self) -> bool {
        self.transport == "http" && matches!(self.auth.as_deref(), None | Some("oauth" | "none"))
    }
}

#[derive(Deserialize)]
pub(super) struct Probe {
    pub ok: bool,
    pub error: Option<String>,
    pub tools: Vec<Tool>,
}

#[derive(Deserialize)]
pub(super) struct Tool {
    pub name: String,
    pub description: Option<String>,
}

// An explicit empty include means block all. Preserve the mode and entries
// for tools that were not advertised by the current probe.
pub(super) struct ToolFilter {
    include: bool,
    names: Vec<String>,
    wildcards: regex::RegexSet,
}

impl ToolFilter {
    pub fn read(filter: &Value) -> Option<Self> {
        if !filter.is_null() && !filter.is_object() {
            return None;
        }
        let include = !filter["include"].is_null();
        let key = if include { "include" } else { "exclude" };
        let names: Vec<String> = match &filter[key] {
            Value::Null => Vec::new(),
            Value::String(name) => vec![name.clone()],
            list => serde_json::from_value(list.clone()).ok()?,
        };
        // The runtime uses fnmatch. Leave more complex character classes
        // alone instead of guessing which tools they authorize.
        if names.iter().any(|name| name.contains('[')) {
            return None;
        }
        let patterns = names.iter().filter(|n| n.contains(['*', '?'])).map(|n| {
            let escaped = regex::escape(n).replace(r"\*", ".*").replace(r"\?", ".");
            format!("^{escaped}$")
        });
        let wildcards = regex::RegexSet::new(patterns).ok()?;
        Some(Self { include, names, wildcards })
    }

    pub fn state(&self, name: &str) -> (bool, bool) {
        let matched = self.wildcards.is_match(name);
        let listed = matched || self.names.iter().any(|n| n == name);
        let editable = !matched && !name.contains(['*', '?', '[']);
        (listed == self.include, editable)
    }

    pub fn toggle(mut self, name: &str) -> Value {
        let key = if self.include { "include" } else { "exclude" };
        if self.names.iter().any(|n| n == name) {
            self.names.retain(|n| n != name);
        } else {
            self.names.push(name.to_owned());
        }
        json!({(key): self.names})
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Op {
    Import,
    List,
    Read,
    Add,
    Edit,
    Remove,
    Enabled,
    Test,
    Tools,
    Auth,
    Poll,
}

#[derive(Debug, PartialEq)]
pub(super) enum Failure {
    Missing,
    Invalid,
    Changed,
    Failed,
    Denied,
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        if missing_rest_method(&error) { Self::Missing } else { Self::Failed }
    }
}

pub(super) enum Reply {
    List(Vec<Server>),
    Entry(Value),
    Probe(Probe),
    Filter(Value),
    Login(Login),
    Pending(Option<Url>),
    Done,
}

fn segment(name: &str) -> Result<String, Failure> {
    if matches!(name.trim(), "" | "." | "..") || name.contains('/') || name.chars().any(char::is_control) {
        return Err(Failure::Failed);
    }
    Ok(encode_path(name))
}

impl Op {
    fn route(self, name: &str) -> Result<(Method, String), Failure> {
        Ok(match self {
            Self::Import => return Err(Failure::Denied),
            Self::List => (Method::GET, SERVERS.into()),
            Self::Read => (Method::GET, "api/config".into()),
            Self::Add => (Method::POST, SERVERS.into()),
            Self::Edit => (Method::PUT, SERVERS.into()),
            Self::Remove => (Method::DELETE, format!("{SERVERS}/{}", segment(name)?)),
            Self::Enabled => (Method::PUT, format!("{SERVERS}/{}/enabled", segment(name)?)),
            Self::Test => (Method::POST, format!("{SERVERS}/{}/test", segment(name)?)),
            Self::Tools => (Method::PUT, format!("{SERVERS}/{}/tools", segment(name)?)),
            // Only this route accepts a path-valued server name.
            Self::Auth if name.split('/').all(|part| segment(part).is_ok()) => {
                (Method::POST, format!("{SERVERS}/{}/auth", encode_path(name)))
            }
            Self::Auth => return Err(Failure::Failed),
            Self::Poll => (Method::GET, format!("api/mcp/oauth/flows/{}", segment(name)?)),
        })
    }
}

impl Scope {
    async fn send(&self, op: Op, key: &str, body: Option<Value>) -> Result<Value, Failure> {
        let (method, path) = op.route(key)?;
        let mut query = Vec::new();
        if !self.profile.is_empty() {
            query.push(("profile", self.profile.clone()));
        }
        match op {
            Op::Read => query.push(("include_defaults", "false".into())),
            Op::Test => query.push(("refresh", "true".into())),
            _ => {}
        }
        let response = self
            .gateway
            .api_request_builder(method, &path, &query, body)
            .await?
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|_| Failure::Failed)?;
        Ok(Gateway::api_response(response).await?)
    }

    pub async fn run(
        self,
        op: Op,
        key: &str,
        mut body: Option<Value>,
        original: Option<Value>,
    ) -> Result<Reply, Failure> {
        if self.local { return local::run(&self,op,key,body,original).await; }
        if op == Op::Edit {
            let config = self.send(Op::Read, "", None).await?;
            body = Some(replacement(
                config,
                key,
                original.ok_or(Failure::Failed)?,
                body.take().ok_or(Failure::Failed)?,
            )?);
        }
        let enabled = body.as_ref().and_then(|b| b["enabled"].as_bool());
        let mut value = self.send(op, key, body).await?;
        match op {
            Op::List => serde_json::from_value(value.get_mut("servers").ok_or(Failure::Failed)?.take())
                .map(Reply::List)
                .map_err(|_| Failure::Failed),
            Op::Read if value["mcp_servers"][key].is_object() => {
                Ok(Reply::Entry(value["mcp_servers"][key].take()))
            }
            Op::Test => serde_json::from_value(value).map(Reply::Probe).map_err(|_| Failure::Failed),
            Op::Auth if value["server_name"] == key => {
                let id = value["flow_id"].as_str().ok_or(Failure::Failed)?;
                let (_, path) = Op::Poll.route(id)?;
                let mut login = Login {
                    id: id.into(),
                    name: key.into(),
                    url: None,
                    cancel: Some((self, path, tokio::runtime::Handle::current())),
                };
                match oauth_status(&value)? {
                    Reply::Pending(url) => {
                        login.url = url;
                        Ok(Reply::Login(login))
                    }
                    done => {
                        login.cancel = None;
                        Ok(done)
                    }
                }
            }
            Op::Poll if value["flow_id"] == key => oauth_status(&value),
            Op::Add if value["name"] == key => Ok(Reply::Done),
            Op::Enabled
                if enabled.is_some()
                    && value["ok"] == true
                    && value["name"] == key
                    && value["enabled"].as_bool() == enabled =>
            {
                Ok(Reply::Done)
            }
            Op::Tools if value["ok"] == true && value["name"] == key && value.get("tools").is_some() => {
                Ok(Reply::Filter(value["tools"].take()))
            }
            Op::Edit | Op::Remove if value["ok"] == true => Ok(Reply::Done),
            _ => Err(Failure::Failed),
        }
    }
}

// PUT replaces the entire map. Re-read just before writing so unrelated
// changes survive and a concurrently changed/deleted server isn't overwritten.
fn replacement(mut config: Value, name: &str, original: Value, entry: Value) -> Result<Value, Failure> {
    let servers = config.get_mut("mcp_servers").ok_or(Failure::Changed)?;
    if !original.is_object() || servers.get(name) != Some(&original) {
        return Err(Failure::Changed);
    }
    servers[name] = entry;
    Ok(json!({"servers": servers}))
}

fn http_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

// Only edit the fields owned by this form. Keep existing auth settings,
// tool filters, and any advanced transport options intact.
pub(super) fn entry(
    original: Option<&Value>,
    name: &str,
    http: bool,
    address: &str,
    args: &str,
    secret: &str,
    oauth: bool,
) -> Result<Value, &'static str> {
    if original.is_none() && segment(name).is_err() {
        return Err(tr("请输入有效的 MCP 服务名称，不能包含斜杠"));
    }
    let mut entry = original.cloned().unwrap_or_else(|| json!({"name":name}));
    if http {
        if http_url(address).is_none() && entry["url"] != address {
            return Err(tr("请输入有效的 HTTP 或 HTTPS 服务地址"));
        }
        entry["url"] = json!(address);
        if original.is_none() && !secret.is_empty() && !oauth {
            entry["auth"] = json!("header");
            entry["bearer_token"] = json!(secret);
        } else if oauth {
            entry["auth"] = json!("oauth");
        } else if entry["auth"] == "oauth" {
            entry.as_object_mut().expect("server entry").remove("auth");
        }
    } else {
        if address.is_empty() {
            return Err(tr("请输入启动命令"));
        }
        entry["command"] = json!(address);
        let args = if args.is_empty() { "[]" } else { args };
        entry["args"] =
            json!(serde_json::from_str::<Vec<String>>(args).map_err(|_| tr("参数必须是 JSON 字符串数组"))?);
        if !secret.is_empty() {
            entry["env"] = json!(
                serde_json::from_str::<std::collections::BTreeMap<String, String>>(secret)
                    .map_err(|_| tr("环境变量必须是键和值均为字符串的 JSON 对象"))?
            );
        }
    }
    Ok(entry)
}

fn oauth_status(value: &Value) -> Result<Reply, Failure> {
    match value["status"].as_str() {
        Some("starting") => Ok(Reply::Pending(None)),
        Some("authorization_required") => {
            let url = value["authorization_url"].as_str().and_then(http_url).ok_or(Failure::Failed)?;
            Ok(Reply::Pending(Some(url)))
        }
        Some("approved") => Ok(Reply::Done),
        Some("error") => Err(Failure::Denied),
        _ => Err(Failure::Failed),
    }
}

pub(super) struct Login {
    pub id: String,
    pub name: String,
    pub url: Option<Url>,
    cancel: Option<(Scope, String, tokio::runtime::Handle)>,
}

impl Login {
    pub fn settled(&mut self) {
        self.cancel = None;
    }
}

// Includes switching profiles, closing settings, or abandoning the start
// request before it returns. Cancel on the connection that owns the flow.
impl Drop for Login {
    fn drop(&mut self) {
        if let Some((scope, path, runtime)) = self.cancel.take() {
            runtime.spawn(async move {
                let profile = (!scope.profile.is_empty()).then_some(("profile", scope.profile));
                let _ = scope.gateway.api(Method::DELETE, &path, profile.as_slice(), None).await;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_keep_server_names_in_one_path_segment() {
        for (op, method, suffix) in [
            (Op::Remove, Method::DELETE, ""),
            (Op::Test, Method::POST, "/test"),
            (Op::Enabled, Method::PUT, "/enabled"),
            (Op::Tools, Method::PUT, "/tools"),
            (Op::Auth, Method::POST, "/auth"),
        ] {
            assert_eq!(op.route("a ?#").unwrap(), (method, format!("{SERVERS}/a%20%3F%23{suffix}")));
            assert!(op.route("..").is_err());
        }
        assert!(Op::Test.route("team/work").is_err());
        assert_eq!(Op::Auth.route("team/work").unwrap().1, "api/mcp/servers/team%2Fwork/auth");
        assert_eq!(Op::Add.route("").unwrap(), (Method::POST, SERVERS.into()));
        assert_eq!(Op::Edit.route("").unwrap(), (Method::PUT, SERVERS.into()));
        assert_eq!(Op::Poll.route("flow").unwrap(), (Method::GET, "api/mcp/oauth/flows/flow".into()));
    }

    #[test]
    fn creates_only_send_the_chosen_transport_and_auth() {
        let http = entry(None, "work", true, "https://example.org/mcp", "bad", "key", true).unwrap();
        assert_eq!(http, json!({"name":"work","url":"https://example.org/mcp","auth":"oauth"}));
        let token = entry(None, "work", true, "https://example.org", "", "key", false).unwrap();
        assert_eq!(token["auth"], "header");
        assert_eq!(token["bearer_token"], "key");
        let local = entry(None, "local", false, "node", r#"["a b","--flag"]"#, r#"{"X":"1"}"#, true).unwrap();
        assert_eq!(local, json!({"name":"local","command":"node","args":["a b","--flag"],"env":{"X":"1"}}));
        assert!(entry(None, "local", false, "node", "[1]", "", false).is_err());
        assert!(entry(None, "local", false, "node", "", "[]", false).is_err());
        assert!(entry(None, "work", true, "file:///test", "", "", false).is_err());
    }

    #[test]
    fn editing_only_replaces_the_unchanged_target_in_the_latest_map() {
        let original = json!({"command":"old","env":{"X":"${KEY}"},"tools":{"include":[]},"enabled":false});
        let edit = entry(Some(&original), "work", false, "new", "", "", false).unwrap();
        assert_eq!(edit["env"], original["env"]);
        assert_eq!(edit["tools"], original["tools"]);
        assert_eq!(edit["enabled"], false);
        let other = json!({"url":"https://example.org","headers":{"Authorization":"Bearer ${TOKEN}"}});
        let config = json!({"model":"unrelated","mcp_servers":{"work":original,"other":other}});
        assert_eq!(
            replacement(config, "work", original.clone(), edit.clone()).unwrap(),
            json!({"servers":{"work":edit,"other":other}})
        );
        for changed in [json!({}), json!({"mcp_servers":{"work":{"command":"updated"}}})] {
            assert_eq!(replacement(changed, "work", original.clone(), edit.clone()), Err(Failure::Changed));
        }
    }

    #[test]
    fn plugin_and_header_servers_do_not_offer_inapplicable_operations() {
        let mut server: Server = serde_json::from_value(json!({
            "name":"work","transport":"http","enabled":false,"source":"plugin","auth":"oauth"
        }))
        .unwrap();
        assert!(!server.editable());
        assert!(server.supports_oauth());
        server.auth = Some("header".into());
        assert!(!server.supports_oauth());
        server.auth = None;
        server.transport = "stdio".into();
        assert!(!server.supports_oauth());
    }

    #[test]
    fn toggles_preserve_filter_mode_and_undiscovered_tools() {
        let read = |v| ToolFilter::read(&v).unwrap();
        let none = read(Value::Null);
        assert_eq!(none.state("one"), (true, true));
        assert_eq!(none.toggle("one"), json!({"exclude":["one"]}));
        let one = read(json!({"include":["one"], "exclude":["one"]}));
        assert_eq!(one.state("one"), (true, true));
        let empty = one.toggle("one");
        assert_eq!(empty, json!({"include":[]}));
        assert_eq!(read(empty).state("one"), (false, true));
        let exclude = read(json!({"exclude":["hidden","one","write_*"]}));
        assert_eq!(exclude.state("write_file"), (false, false));
        assert_eq!(exclude.state("one"), (false, true));
        assert_eq!(exclude.toggle("one"), json!({"exclude":["hidden","write_*"]}));
    }

    #[test]
    fn login_only_opens_browser_urls_and_requires_explicit_approval() {
        let pending =
            |url: &str| oauth_status(&json!({"status":"authorization_required","authorization_url":url}));
        assert!(matches!(pending("https://example.org/login?state=a"), Ok(Reply::Pending(Some(_)))));
        assert!(pending("file:///test").is_err());
        assert!(pending("https://user:secret@example.org").is_err());
        assert!(matches!(oauth_status(&json!({"status":"starting"})), Ok(Reply::Pending(None))));
        assert!(matches!(oauth_status(&json!({"status":"approved"})), Ok(Reply::Done)));
        assert!(matches!(oauth_status(&json!({"status":"error"})), Err(Failure::Denied)));
    }
}
