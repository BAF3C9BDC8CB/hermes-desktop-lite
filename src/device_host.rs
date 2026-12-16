use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

pub(crate) struct Host {
    pub shell: Option<PathBuf>,
    pub engine: Option<PathBuf>,
    pub home: PathBuf,
    gateway_cli: Option<PathBuf>,
    #[cfg(windows)]
    independent_pointer: bool,
    #[cfg(windows)]
    runtime_dir: PathBuf,
    #[cfg(windows)]
    ready: tokio::sync::OnceCell<()>,
}

fn path_entries() -> impl Iterator<Item = PathBuf> {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>()
        .into_iter()
}

#[cfg(not(windows))]
fn locate_driver(home: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &PathBuf| path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    let tools = env::var_os("HERMES_HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".hermes")).join("tools");
    let binary = if cfg!(target_os = "macos") { "CuaDriver.app/Contents/MacOS/cua-driver" } else { "cua-driver" };
    std::fs::read_dir(tools).into_iter().flatten().flatten().filter_map(|entry| {
        let name = entry.file_name();
        let version = name.to_str()?.strip_prefix("cua-driver-")?.split('-').next()?
            .split('.').map(str::parse::<u32>).collect::<Result<Vec<_>, _>>().ok()?;
        let file = entry.path().join(binary);
        executable(&file).then_some((version, file))
    }).max_by_key(|(v,_)| v.clone()).map(|(_,file)| file)
    .or_else(|| path_entries().chain([home.join(".local/bin"), PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin")]).map(|dir| dir.join("cua-driver")).find(executable))
}

/// The engine built into Lite, written out once per version next to the
/// Windows runtime.
#[cfg(not(windows))]
fn bundled_litecua() -> Option<PathBuf> {
    #[cfg(lite_engine_embedded)]
    {
        use std::os::unix::fs::PermissionsExt;
        static ENGINE: &[u8] = include_bytes!(env!("LITE_UNIX_ENGINE_FILE"));
        let dir = dirs::data_local_dir()?.join("HermesDesktopLite/runtime").join(env!("LITE_UNIX_ENGINE_ID"));
        let file = dir.join("lite-control");
        if file.metadata().is_ok_and(|m| m.len() == ENGINE.len() as u64) {
            return Some(file);
        }
        std::fs::create_dir_all(&dir).ok()?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir).ok()?;
        std::io::Write::write_all(&mut tmp, ENGINE).ok()?;
        tmp.as_file().set_permissions(std::fs::Permissions::from_mode(0o755)).ok()?;
        tmp.persist(&file).ok()?;
        return Some(file);
    }
    #[allow(unreachable_code)]
    None
}

/// LiteCUA's Linux and macOS engine. It speaks the cua-driver command line,
/// so the gateway reaches it through the same adapter name.
#[cfg(not(windows))]
fn locate_litecua() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let executable = |path: &PathBuf| path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    env::var_os("HERMES_LITE_UNIX_ENGINE").map(PathBuf::from).filter(|p| p.is_absolute()).into_iter()
        .chain(bundled_litecua())
        .chain(env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("lite-control"))))
        .chain(dirs::data_local_dir().map(|d| d.join("HermesDesktopLite/litecua/lite-control")))
        .find(executable)
}

/// Write the cua-driver adapter for the LiteCUA engine. Gateway shell
/// snapshots keep the path, so it lives outside the temporary directory.
#[cfg(not(windows))]
fn unix_gateway_cli() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let dir = dirs::data_local_dir()?.join("HermesDesktopLite").join("device-tools");
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join("cua-driver");
    let script = include_str!("device_cua_unix.sh");
    let current = std::fs::read(&file).ok();
    if current.as_deref() != Some(script.as_bytes())
        || file.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 == 0)
    {
        use std::io::Write;
        let mut staged = tempfile::NamedTempFile::new_in(&dir).ok()?;
        staged.write_all(script.as_bytes()).ok()?;
        staged.as_file().set_permissions(std::fs::Permissions::from_mode(0o755)).ok()?;
        staged.persist(&file).ok()?;
    }
    Some(dir)
}

fn locate_shell() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let installed = [
            "ProgramW6432",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "LOCALAPPDATA",
        ]
        .into_iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .flat_map(|p| {
            [
                p.join("Git/bin/bash.exe"),
                p.join("Programs/Git/bin/bash.exe"),
            ]
        });
        installed
            .chain(
                path_entries()
                    .filter(|dir| dir.join("git.exe").is_file())
                    .filter_map(|dir| Some(dir.parent()?.join("bin/bash.exe"))),
            )
            .find(|p| p.is_file())
    }
    #[cfg(not(windows))]
    {
        ["/bin/bash", "/usr/bin/bash"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }
}

pub(crate) fn shell_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    if !cfg!(windows) {
        return path.into_owned();
    }
    let path = path.replace('\\', "/");
    if let Some(unc) = path.strip_prefix("//?/UNC/") {
        return format!("//{unc}");
    }
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    if matches!(path.as_bytes(), [b'A'..=b'Z' | b'a'..=b'z', b':', b'/', ..]) {
        return format!(
            "/{}{}",
            path[..1].to_ascii_lowercase(),
            &path[2..]
        );
    }
    path.to_owned()
}

impl Host {
    pub fn detect(_independent_pointer: bool) -> Option<Self> {
        let home = dirs::home_dir()?;
        // Prefer LiteCUA. Keep the official driver as the fallback.
        #[cfg(not(windows))]
        let (engine, gateway_cli) = match locate_litecua().and_then(|e| Some((e, unix_gateway_cli()?))) {
            Some((engine, cli)) => (Some(engine), Some(cli)),
            None => (locate_driver(&home), None),
        };
        #[cfg(windows)]
        let runtime_dir = crate::device_runtime::directory()?;
        #[cfg(windows)]
        let engine = Some(runtime_dir.join("lite-control.exe"));
        let shell = locate_shell();
        #[cfg(windows)]
        let shell = shell.or_else(|| Some(runtime_dir.join("shell/usr/bin/bash.exe")));
        #[cfg(windows)]
        let gateway_cli = engine.as_ref().and_then(|_| {
            // Gateway shell snapshots survive disconnects and application restarts.
            let dir = dirs::data_local_dir()?
                .join("HermesDesktopLite")
                .join("device-tools");
            std::fs::create_dir_all(&dir).ok()?;
            let file = dir.join("cua-driver");
            let script = include_str!("device_cua_windows.sh")
                .replace("\r\n", "\n")
                .replace("@bundle-id@", &env!("LITE_DEVICE_RUNTIME_ID")[..16]);
            if std::fs::read(&file).ok().as_deref() != Some(script.as_bytes()) {
                use std::io::Write;
                let mut staged = tempfile::NamedTempFile::new_in(&dir).ok()?;
                staged.write_all(script.as_bytes()).ok()?;
                staged.persist(&file).ok()?;
            }
            Some(dir)
        });
        #[cfg(windows)]
        let engine = engine.filter(|_| gateway_cli.is_some());
        Some(Self {
            #[cfg(windows)]
            independent_pointer: _independent_pointer,
            #[cfg(windows)]
            runtime_dir,
            #[cfg(windows)]
            ready: Default::default(),
            gateway_cli,
            shell,
            engine,
            home,
        })
    }

    pub fn declaration(&self, id: &str, mode: &str) -> Value {
        #[cfg(windows)]
        let hostname = {
            use windows_sys::Win32::System::SystemInformation::{ComputerNameNetBIOS, GetComputerNameExW};
            // Launchers may supply a minimal environment. Use the OS identity in that case too.
            let mut buf = [0_u16; 256];
            let mut len = buf.len() as u32;
            if unsafe { GetComputerNameExW(ComputerNameNetBIOS, buf.as_mut_ptr(), &mut len) } != 0 && len > 0 {
                String::from_utf16_lossy(&buf[..len as usize])
            } else {
                env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".into())
            }
        };
        #[cfg(not(windows))]
        let hostname = env::var("COMPUTERNAME")
            .or_else(|_| env::var("HOSTNAME"))
            .ok()
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
            .unwrap_or_else(|| "localhost".into());
        // The gateway accepts only slash-rooted paths for device background logs.
        let temp = shell_path(&env::temp_dir());
        json!({"device_id":id,"mode":mode,"os":env::consts::OS,"arch":env::consts::ARCH,
            "os_version":env::consts::OS,"hostname":hostname.trim(),"username":env::var("USERNAME").or_else(|_|env::var("USER")).unwrap_or_else(|_|"user".into()),
            "home":self.home,"cwd":shell_path(&self.home),"temp_dir":temp,
            "shell":self.shell.as_deref().and_then(Path::to_str).unwrap_or("bash"),
            "shell_available": self.shell.is_some(), "computer_use": self.shell.is_some() && self.engine.is_some(),
            "app_version":env!("CARGO_PKG_VERSION")})
    }

    #[cfg(windows)]
    pub async fn prepare(self: &std::sync::Arc<Self>) -> anyhow::Result<()> {
        let host = self.clone();
        self.ready.get_or_try_init(|| async move {
            tokio::task::spawn_blocking(move || crate::device_runtime::prepare(&host.runtime_dir)).await?
        }).await?;
        Ok(())
    }

    #[cfg(windows)]
    pub fn control(&self) -> PathBuf { self.runtime_dir.join("lite-control.exe") }

    /// The LiteCUA engine on Linux and macOS, when Lite found one.
    #[cfg(not(windows))]
    pub fn litecua(&self) -> Option<&Path> {
        self.gateway_cli.as_ref().and(self.engine.as_deref())
    }

    pub fn environment(&self, command: &mut tokio::process::Command) {
        command.env_clear();
        for key in [
            "HOME",
            "USER",
            "LOGNAME",
            "USERNAME",
            "COMPUTERNAME",
            "USERPROFILE",
            "SYSTEMROOT",
            "WINDIR",
            "SYSTEMDRIVE",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "TMPDIR",
            "LOCALAPPDATA",
            "APPDATA",
            "PROGRAMDATA",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XDG_SESSION_TYPE",
            "XAUTHORITY",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
            "AT_SPI_BUS_ADDRESS",
        ] {
            if let Some(v) = env::var_os(key) {
                command.env(key, v);
            }
        }
        let paths = self
            .engine
            .as_deref()
            .and_then(Path::parent)
            .into_iter()
            .map(Path::to_owned)
            .chain(path_entries());
        #[cfg(windows)]
        let paths = self.gateway_cli.iter().cloned()
            .chain(self.shell.as_deref().filter(|p| p.starts_with(&self.runtime_dir))
                .and_then(Path::parent).map(Path::to_owned))
            .chain(paths);
        #[cfg(windows)]
        if let Some(engine) = &self.engine {
            command.env("HERMES_LITE_ENGINE", shell_path(engine));
            command.env("LITE_GATEWAY_SHARED_POINTER", if self.independent_pointer { "0" } else { "1" });
            command.env("DOTNET_DISABLE_GUI_ERRORS", "1");
            if let Some(dir) = &self.gateway_cli {
                command.env("HERMES_LITE_GATEWAY_CLI", shell_path(&dir.join("cua-driver")));
            }
            if let Ok(exe) = env::current_exe() {
                command.env("HERMES_LITE_HELPER", shell_path(&exe));
                command.env("HERMES_LITE_OWNER", std::process::id().to_string());
            }
        }
        #[cfg(not(windows))]
        let paths = self.gateway_cli.iter().cloned().chain(paths);
        #[cfg(not(windows))]
        if let (Some(engine), Some(dir)) = (self.litecua(), &self.gateway_cli) {
            command.env("HERMES_LITE_ENGINE", engine);
            command.env("HERMES_LITE_GATEWAY_CLI", dir.join("cua-driver"));
            command.env("LITE_CONTROL_BIN", engine);
            command.env("HERMES_LITE_OWNER", std::process::id().to_string());
        }
        if let Ok(path) = env::join_paths(paths) {
            command.env("PATH", path);
        }
        command
            .env("HOME", &self.home)
            .env("BASH_ENV", OsStr::new(""))
            .current_dir(&self.home);
        #[cfg(windows)]
        command.env("MSYS2_ARG_CONV_EXCL", "*");
    }
}
