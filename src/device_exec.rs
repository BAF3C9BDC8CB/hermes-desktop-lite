use crate::device_host::Host;
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::oneshot,
};

#[derive(Deserialize)]
pub(crate) struct Script {
    pub command: String,
    pub cwd: Option<String>,
    pub stdin: Option<String>,
    #[serde(default)]
    pub login: bool,
    pub timeout_s: Option<f64>,
}

#[cfg(windows)]
mod tree {
    use anyhow::Result;
    use std::{io, mem, ptr};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
    };

    pub struct Tree(usize);
    impl Tree {
        pub fn attach(child: &tokio::process::Child) -> Result<Self> {
            let process = child
                .raw_handle()
                .ok_or_else(|| io::Error::other("Process has exited"))?;
            unsafe {
                let job = CreateJobObjectW(ptr::null(), ptr::null());
                if job.is_null() {
                    return Err(io::Error::last_os_error().into());
                }
                let tree = Tree(job as usize);
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    mem::size_of_val(&limits) as u32,
                ) == 0
                    || AssignProcessToJobObject(job, process as HANDLE) == 0
                {
                    return Err(io::Error::last_os_error().into());
                }
                Ok(tree)
            }
        }

        pub fn release(self) -> Result<()> {
            // A successfully launched application may outlive its shell.
            unsafe {
                let limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
                if SetInformationJobObject(
                    self.0 as HANDLE,
                    JobObjectExtendedLimitInformation,
                    (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    mem::size_of_val(&limits) as u32,
                ) == 0
                {
                    return Err(io::Error::last_os_error().into());
                }
            }
            Ok(())
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0 as HANDLE);
            }
        }
    }
}

#[cfg(unix)]
mod tree {
    use anyhow::{Context, Result};
    pub struct Tree(i32);
    impl Tree {
        pub fn attach(child: &tokio::process::Child) -> Result<Self> {
            Ok(Self(child.id().context("Process has exited")? as i32))
        }
        pub fn release(mut self) -> Result<()> {
            self.0 = 0;
            Ok(())
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            unsafe {
                if self.0 > 0 {
                    kill(-self.0, 9);
                }
            }
        }
    }
}

const OUTPUT_LIMIT: usize = 1024 * 1024;
async fn collect(
    mut pipe: tokio::process::ChildStdout,
    shell_done: oneshot::Receiver<()>,
) -> std::io::Result<(Vec<u8>, bool)> {
    let drain = async {
        let _ = shell_done.await;
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    tokio::pin!(drain);
    let mut tail = std::collections::VecDeque::new();
    let mut truncated = false;
    let mut buffer = [0u8; 16384];
    loop {
        let n = tokio::select! {
            biased;
            _ = &mut drain => return Ok((tail.into(), truncated)),
            n = pipe.read(&mut buffer) => n?,
        };
        if n == 0 {
            return Ok((tail.into(), truncated));
        }
        let remove = (tail.len() + n).saturating_sub(OUTPUT_LIMIT);
        if remove > 0 {
            tail.drain(..remove);
            truncated = true;
        }
        tail.extend(&buffer[..n]);
    }
}

/// How a LiteCUA call on Linux or macOS is bound: the chat that owns the
/// screen, the control mode, and the work screen's display variables.
#[cfg(not(windows))]
pub(crate) struct Binding {
    pub mode: &'static str,
    pub session: String,
    pub display: Vec<(String, String)>,
}

pub(crate) async fn run(
    host: std::sync::Arc<Host>,
    script: Script,
    #[cfg(windows)] endpoint: Option<String>,
    #[cfg(windows)] route: Option<crate::device_workspace::Route>,
    #[cfg(not(windows))] binding: Option<Binding>,
    mut cancel: oneshot::Receiver<()>,
) -> Result<Value> {
    let shell = host
        .shell
        .as_ref()
        .context("Bash is unavailable on this computer")?;
    let seconds = script.timeout_s.unwrap_or(180.);
    if !seconds.is_finite() || script.command.is_empty() {
        bail!("Invalid device command");
    }
    #[cfg(windows)]
    host.prepare().await?;
    let mut cmd = Command::new(shell);
    host.environment(&mut cmd);
    #[cfg(windows)]
    if let Some(id) = endpoint {
        cmd.env(crate::local_events::ENV, id);
        cmd.env("HERMES_LITE_EVENT_CLIENT", std::env::current_exe()?);
    }
    #[cfg(windows)]
    if let Some(route) = route {
        cmd.env("HERMES_LITE_SCOPED_CONTROL", &route.exe);
        route.configure(&mut cmd);
    }
    #[cfg(not(windows))]
    if let Some(binding) = binding {
        cmd.env("LITE_CONTROL_SESSION", &binding.session)
            .env("LITE_CONTROL_SCOPED", "1")
            .env("LITE_CONTROL_PARENT", std::process::id().to_string())
            .env("LITE_CONTROL_MODE", binding.mode);
        let work = !binding.display.is_empty();
        for (key, value) in binding.display {
            // Programs started here open on the work screen. The engine keeps
            // the user's own display as its main screen.
            if let Some(own) = std::env::var_os(&key) {
                cmd.env(format!("LITECUA_HOST_{key}"), own);
            }
            cmd.env(key, value);
        }
        if work {
            // The work screen is an X display. Under Wayland, toolkits would
            // otherwise open on the user's Wayland screen, so point them at X.
            for key in ["WAYLAND_DISPLAY", "XDG_SESSION_TYPE"] {
                if let Some(own) = std::env::var_os(key) {
                    cmd.env(format!("LITECUA_HOST_{key}"), own);
                }
            }
            cmd.env_remove("WAYLAND_DISPLAY")
                .env("XDG_SESSION_TYPE", "x11")
                .env("GDK_BACKEND", "x11")
                .env("QT_QPA_PLATFORM", "xcb")
                .env("SDL_VIDEODRIVER", "x11");
        }
    }
    // Stage the shell before attaching its process tree. No requested code runs before the gate opens.
    const GATE: &str = r#"IFS= read -r gate && [ "$gate" = start ] || exit 126
exec 2>&1
[ -z "$1" ] || cd -- "$1" || exit 126
shift
# pyenv-win passes inline Python through cmd.exe. Resolve the selected
# interpreter in the caller's cwd before passing code with shell metacharacters.
if [[ "$OSTYPE" == msys* && "$(type -P python)" == */pyenv-win/shims/python ]]; then
    function python {
        local shim exe
        if [[ "${1-}" == -c ]] && shim=$(type -P python) && [[ "$shim" == */pyenv-win/shims/python ]] &&
            exe=$("${shim%/shims/python}/bin/pyenv" which python 2>/dev/null); then
            exe=${exe%$'\r'}
            if [[ "$exe" == *python.exe && -f "$exe" ]]; then
                "$exe" "$@"
                return $?
            fi
        fi
        command python "$@"
    }
    export -f python
fi
# Old session snapshots can replace PATH with an expired adapter directory.
# Export the override so the driver's nested watchdog shell uses it as well.
if [ -n "${HERMES_LITE_GATEWAY_CLI:-}" ]; then
    function cua-driver { "$HERMES_LITE_GATEWAY_CLI" "$@"; }
    export -f cua-driver
fi
if [ -n "${LITE_CONTROL_BIN:-}" ]; then
    function lite-control { "$LITE_CONTROL_BIN" "$@"; }
    export -f lite-control
fi
# The gateway can source an older terminal snapshot in its command.
if [ -n "${HERMES_LITE_EVENT_ENDPOINT:-}" ]; then
    function lite-event { "$HERMES_LITE_EVENT_CLIENT" --lite-event "$@"; }
    export -f lite-event
fi
readonly HERMES_LITE_EVENT_CLIENT HERMES_LITE_EVENT_ENDPOINT HERMES_LITE_SCOPED_CONTROL
# This execution's binding must survive it, including a change back to main mode.
if [ -n "${HERMES_LITE_GATEWAY_CLI:-}" ]; then
    readonly LITE_CONTROL_SESSION LITE_CONTROL_SCOPED LITE_CONTROL_PARENT LITE_CONTROL_BIN LITE_CONTROL_MODE
    readonly HERMES_LITE_GATEWAY_CLI HERMES_LITE_ENGINE HERMES_LITE_HELPER HERMES_LITE_OWNER LITE_GATEWAY_SHARED_POINTER
fi
unset gate
"#;
    cmd.args(["--noprofile", "--norc", "-c"]);
    if script.login {
        // Evaluate login startup files only after the process tree is attached.
        cmd.arg(format!("{GATE}exec \"$@\""))
            .arg(shell)
            .arg(script.cwd.as_deref().unwrap_or(""))
            .arg(shell)
            .arg("-lc")
            .arg(&script.command);
    } else {
        cmd.arg(format!("{GATE}{}", script.command))
            .arg(shell)
            .arg(script.cwd.as_deref().unwrap_or(""));
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn()?;
    let tree = tree::Tree::attach(&child)?;
    let mut input = child.stdin.take().context("Missing input pipe")?;
    let pipe = child.stdout.take().context("Missing output pipe")?;
    let feed = async move {
        input.write_all(b"start\n").await?;
        if let Some(text) = script.stdin {
            input.write_all(text.as_bytes()).await?;
        }
        input.shutdown().await
    };
    let execute = async {
        let (done, closed) = oneshot::channel();
        let wait = async {
            let status = tokio::select! {
                status = child.wait() => status,
                _ = feed => child.wait().await,
            };
            let _ = done.send(());
            status
        };
        let (status, output) = tokio::join!(wait, collect(pipe, closed));
        let (output, truncated) = output?;
        Ok::<_, anyhow::Error>(
            json!({"output":String::from_utf8_lossy(&output),"truncated":truncated,
            "exit_code":status?.code().unwrap_or(1)}),
        )
    };
    let result = tokio::select! {
        biased;
        _ = &mut cancel => Ok(json!({"output":"[Cancelled]","exit_code":130,"truncated":false})),
        _ = tokio::time::sleep(Duration::from_secs_f64(seconds.clamp(1.,86400.))) =>
            Ok(json!({"output":"[Timed out]","exit_code":124,"truncated":false})),
        result = execute => {
            let value = result?;
            tree.release()?;
            return Ok(value);
        },
    };
    drop(tree);
    result
}
