//! SSH gateway connections use the remote CLI's native tickets. The forward
//! lives on the ticket process so an exited tunnel cannot mint more tickets.
use crate::i18n::text as tr;
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{process::Command, time::timeout};
use url::{Host, Url};

#[derive(Clone)]
pub struct Target {
    pub url: Url,
    executable: PathBuf,
}

fn executable() -> Result<PathBuf> {
    #[cfg(windows)]
    let system = std::env::var_os("SystemRoot").map(|p| PathBuf::from(p).join("System32/OpenSSH/ssh.exe"));
    #[cfg(not(windows))]
    let system = Some(PathBuf::from("/usr/bin/ssh"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    system.into_iter()
        .chain(std::env::split_paths(&path).filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(if cfg!(windows) { "ssh.exe" } else { "ssh" })))
        .find(|file| file.is_file())
        .context(tr("请先安装 OpenSSH 客户端"))
}

impl Target {
    pub fn address(input: &str) -> Result<Url> {
        let address = input.trim();
        let raw = address.strip_prefix("ssh://").unwrap_or(address).trim_end_matches('/');
        let error = tr("请输入 SSH 主机别名或 用户@主机:端口");
        ensure!(!raw.is_empty() && raw.bytes().all(|b| b.is_ascii_alphanumeric()
            || b"._-@[]:".contains(&b)), error);
        let url = Url::parse(&format!("ssh://{raw}")).context(error)?;
        let host = url.host_str().context(error)?;
        ensure!(!host.starts_with('-') && !url.username().starts_with('-')
            && url.password().is_none() && !url.username().contains('%')
            && !raw.starts_with('@') && !raw.ends_with(':') && url.port() != Some(0), error);
        Ok(url)
    }

    pub fn parse(input: &str) -> Result<Self> {
        Ok(Self { url: Self::address(input)?, executable: executable()? })
    }

    fn args(&self, interactive: bool) -> Vec<String> {
        let mut args: Vec<String> = [
            "-oBatchMode=yes", "-oStrictHostKeyChecking=yes", "-oConnectTimeout=10",
            "-oServerAliveInterval=15", "-oServerAliveCountMax=3", "-oControlPath=none",
            "-oForwardAgent=no", "-oForwardX11=no", "-oRemoteCommand=none",
            if interactive { "-tt" } else { "-T" },
        ].into_iter().map(String::from).collect();
        if let Some(port) = self.url.port() {
            args.push(format!("-p{port}"));
        }
        if !self.url.username().is_empty() {
            args.push(format!("-l{}", self.url.username()));
        }
        args
    }

    fn host(&self) -> String {
        self.url.host().expect("validated SSH host").to_string().trim_matches(['[', ']']).to_owned()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.executable);
        command.args(self.args(false)).kill_on_drop(true)
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        command
    }

    pub(crate) fn relay_installer(&self) -> Command {
        let mut cmd=self.command();
        cmd.args(["-oClearAllForwardings=yes","--",&self.host(),
            "sh -c 'export PATH=\"$HOME/.local/bin:$PATH\"; exec python3 -'"]);
        cmd
    }

    pub async fn ensure(&self) -> Result<Value> {
        let mut command = self.command();
        command.args(["-oClearAllForwardings=yes", "--", &self.host(),
            "sh -c 'export PATH=\"$HOME/.local/bin:$PATH\"; exec hermes gateway ensure --json --timeout 60'"]);
        let output = timeout(Duration::from_secs(75), command.stderr(Stdio::piped()).output())
            .await.context(tr("等待 SSH 网关就绪超时"))??;
        if !output.status.success() {
            let msg = String::from_utf8_lossy(&output.stderr);
            if output.status.code() == Some(255) {
                bail!("SSH · {}", msg.lines().last().unwrap_or(tr("连接失败")));
            }
            bail!(tr("请确认 SSH 主机已安装 Hermes 且网关可启动"));
        }
        let reply: Value = serde_json::from_slice(&output.stdout)
            .context(tr("SSH 主机未返回有效的 Hermes 网关信息"))?;
        ensure!(reply["state"] == "ready", tr("SSH 网关未就绪"));
        Ok(reply)
    }

    pub fn forward(&self, port: u16, origin: &Url) -> Result<Command> {
        ensure!(origin.scheme() == "http", tr("SSH 网关需要使用远端回环 HTTP 地址"));
        let host = match origin.host() {
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => format!("[{ip}]"),
            _ => bail!("Invalid loopback address"),
        };
        let forward = format!("127.0.0.1:{port}:{host}:{}", origin.port().context("Missing port")?);
        let mut command = self.command();
        command.args(["-oExitOnForwardFailure=yes", "-L", &forward, "--", &self.host(),
            "sh -c 'export PATH=\"$HOME/.local/bin:$PATH\"; exec hermes gateway tickets --serve --json'"]);
        Ok(command)
    }

    pub fn terminal(&self, cwd: &str) -> portable_pty::CommandBuilder {
        let mut cmd = portable_pty::CommandBuilder::new(&self.executable);
        cmd.args(self.args(true));
        cmd.args(["-oClearAllForwardings=yes", "--", &self.host()]);
        // Only interpolate a literal POSIX directory. An untrusted workspace
        // path must never become a command in the remote login shell.
        if cwd.starts_with('/') && !cwd.contains(['\'', '\\']) && !cwd.chars().any(char::is_control) {
            cmd.arg(format!("cd '{cwd}' && exec \"$SHELL\" -l"));
        }
        cmd
    }
}
