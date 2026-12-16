use super::{Failure, Op, Probe, Reply, Scope, Server, Tool, ToolFilter};
use crate::app::mcp_transport::{Client, Transport};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Write, path::PathBuf, time::Duration};

#[path = "mcp_vault.rs"]
mod vault;
static WRITER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
type Config = BTreeMap<String, Value>;
pub(crate) fn path(gateway: &crate::gateway::Gateway, profile: &str) -> Result<PathBuf> {
    let host = gateway.device_key();
    let hash = Sha256::digest(serde_json::to_vec(&(host, profile))?);
    Ok(crate::settings::Settings::config_dir()?
        .join("desktop-mcp")
        .join(format!("{}.json", data_encoding::HEXLOWER.encode(&hash))))
}
fn read(path: &PathBuf) -> Result<Config> {
    match std::fs::read(path) {
        Ok(bytes) => vault::decode(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::new()),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn enabled(path: &PathBuf) -> Result<Config> {
    let mut config = read(path)?;
    config.retain(|_, v| v["enabled"] == true);
    Ok(config)
}
fn save(path: &PathBuf, cfg: &Config) -> Result<()> {
    let dir = path.parent().context("no settings directory")?;
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(&vault::encode(cfg)?)?;
    temp.persist(path)?;
    Ok(())
}
pub(crate) fn retire(g: &crate::gateway::Gateway, old: &str, new: Option<&str>) {
    let Ok(src) = path(g, old) else { return };
    if !src.is_file() {
        return;
    }
    let target = new
        .and_then(|n| path(g, n).ok())
        .filter(|p| !p.exists())
        .unwrap_or_else(|| src.with_extension(format!("{}.inactive", uuid::Uuid::new_v4())));
    if let Err(e) = std::fs::rename(src, target) {
        eprintln!("Could not deactivate MCP configuration ({})", e.kind())
    }
}

fn import(value: &Value, cfg: &mut Config) -> Result<(), Failure> {
    let map = value
        .get("mcpServers")
        .or_else(|| value.get("mcp_servers"))
        .and_then(Value::as_object)
        .filter(|m| !m.is_empty() && m.len() <= 128)
        .ok_or(Failure::Invalid)?;
    for (name, item) in map {
        if cfg.contains_key(name) {
            return Err(Failure::Changed);
        }
        let obj = item.as_object().ok_or(Failure::Invalid)?;
        if super::segment(name).is_err()
            || name.trim() != name
            || name.len() > 128
            || obj.keys().any(|k| {
                !matches!(
                    k.as_str(),
                    "type"
                        | "command"
                        | "args"
                        | "env"
                        | "headers"
                        | "url"
                        | "bearer_token"
                        | "tools"
                        | "enabled"
                        | "disabled"
                )
            })
            || item["url"].is_string() == item["command"].is_string()
            || !item["tools"].is_null() && ToolFilter::read(&item["tools"]).is_none()
        {
            return Err(Failure::Invalid);
        }
        let mut entry = item.clone();
        if let Some(url) = item["url"].as_str() {
            if super::http_url(url).is_none()
                || !matches!(
                    item["type"].as_str(),
                    None | Some("http" | "streamable-http" | "streamableHttp")
                )
            {
                return Err(Failure::Invalid);
            }
        } else {
            if item["command"].as_str().is_none_or(|s| s.trim().is_empty())
                || !matches!(item["type"].as_str(), None | Some("stdio"))
            {
                return Err(Failure::Invalid);
            }
            if item.get("args").is_none() {
                entry["args"] = json!([])
            }
            serde_json::from_value::<Vec<String>>(entry["args"].clone())
                .map_err(|_| Failure::Invalid)?;
        }
        for field in ["env", "headers"] {
            if let Some(v) = item.get(field) {
                serde_json::from_value::<BTreeMap<String, String>>(v.clone())
                    .map_err(|_| Failure::Invalid)?;
            }
        }
        entry["enabled"] = json!(false);
        cfg.insert(name.clone(), entry);
    }
    Ok(())
}
pub(crate) fn allowed(cfg: &Value, tool: &str) -> bool {
    ToolFilter::read(&cfg["tools"]).is_some_and(|filter| filter.state(tool).0)
}
pub(super) async fn run(
    scope: &Scope,
    op: Op,
    key: &str,
    body: Option<Value>,
    original: Option<Value>,
) -> Result<Reply, Failure> {
    let path = path(&scope.gateway, &scope.profile)?;
    if op == Op::Test {
        let config = read(&path)?;
        let entry = config.get(key).ok_or(Failure::Changed)?;
        if let Some(cmd) = entry["command"].as_str()
            && which::which(cmd).is_err()
        {
            return Ok(Reply::Probe(Probe {
                ok: false,
                error: Some(format!("{} · {}", crate::i18n::text("找不到启动程序"), cmd)),
                tools: vec![],
            }));
        }
        let probe = tokio::time::timeout(Duration::from_secs(15), async {
            Client::connect(Transport::configured(entry)?).await
        })
        .await;
        let mut tools = vec![];
        let ok = if let Ok(Ok(client)) = probe {
            tools = client
                .tools
                .iter()
                .map(|v| Tool {
                    name: v["name"].as_str().unwrap().to_owned(),
                    description: v["description"].as_str().map(String::from),
                })
                .collect();
            true
        } else {
            false
        };
        return Ok(Reply::Probe(Probe {
            ok,
            error: (!ok)
                .then(|| crate::i18n::text("无法连接本机 MCP 服务，请检查启动命令或地址。").into()),
            tools,
        }));
    }

    let _lock = WRITER.lock().await;
    let mut cfg = read(&path)?;
    let mut value = body.unwrap_or_default();
    let mut response = Reply::Done;
    match op {
        Op::List => {
            return Ok(Reply::List(
                cfg.into_iter()
                    .map(|(name, mut v)| Server {
                        name,
                        enabled: v["enabled"] == true,
                        transport: if v["url"].is_string() {
                            "http"
                        } else {
                            "stdio"
                        }
                        .into(),
                        tools: v.get_mut("tools").map(Value::take).unwrap_or_default(),
                        auth: Some("local".into()),
                        source: None,
                        plugin: None,
                    })
                    .collect(),
            ));
        }
        Op::Read => return cfg.remove(key).map(Reply::Entry).ok_or(Failure::Changed),
        Op::Add | Op::Edit => {
            if cfg.get(key) != original.as_ref() || (op == Op::Edit) != original.is_some() {
                return Err(Failure::Changed);
            }
            let obj = value.as_object_mut().ok_or(Failure::Failed)?;
            obj.remove("name");
            obj.entry("enabled").or_insert(json!(false));
            if let Some(v) = original.as_ref() {
                if v["url"] != value["url"] {
                    value.as_object_mut().unwrap().remove("bearer_token");
                    value.as_object_mut().unwrap().remove("headers");
                }
                if v["command"] != value["command"] && v["env"] == value["env"] {
                    value.as_object_mut().unwrap().remove("env");
                }
            }
            cfg.insert(key.to_owned(), value);
        }
        Op::Import => import(&value, &mut cfg)?,
        Op::Remove => {
            cfg.remove(key).ok_or(Failure::Changed)?;
        }
        Op::Enabled => {
            cfg.get_mut(key).ok_or(Failure::Changed)?["enabled"] = json!(value["enabled"] == true)
        }
        Op::Tools => {
            if ToolFilter::read(&value).is_none() {
                return Err(Failure::Denied);
            }
            cfg.get_mut(key).ok_or(Failure::Changed)?["tools"] = value.clone();
            response = Reply::Filter(value)
        }
        _ => return Err(Failure::Missing),
    }
    save(&path, &cfg)?;
    Ok(response)
}
