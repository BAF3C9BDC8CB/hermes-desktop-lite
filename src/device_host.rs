use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    path::{Path, PathBuf},
};

pub(crate) struct Host {
    pub shell: Option<PathBuf>,
    pub driver: Option<PathBuf>,
    pub home: PathBuf,
    #[cfg(windows)]
    driver_shim: Option<PathBuf>,
    #[cfg(windows)]
    runtime_dir: PathBuf,
    #[cfg(windows)]
    independent_pointer: bool,
    #[cfg(windows)]
    ready: tokio::sync::OnceCell<bool>,
}

fn path_entries() -> impl Iterator<Item = PathBuf> {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>()
        .into_iter()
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

#[cfg(not(windows))]
fn locate_driver(home: &Path) -> Option<PathBuf> {
    let name = "cua-driver";
    let state = env::var_os("HERMES_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".hermes"));
    let mut roots = vec![state.join("tools")];
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(local).join("hermes/tools"));
    }
    for root in roots {
        let mut versions = Vec::new();
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let file_name = entry.file_name();
            let Some(version) = file_name
                .to_str()
                .and_then(|s| s.strip_prefix("cua-driver-"))
                .and_then(|s| s.split('-').next())
            else {
                continue;
            };
            let Ok(parts) = version
                .split('.')
                .map(str::parse::<u32>)
                .collect::<Result<Vec<_>, _>>()
            else {
                continue;
            };
            let path = entry.path().join(name);
            if path.is_file() {
                versions.push((parts, path));
            }
        }
        if let Some((_, path)) = versions.into_iter().max() {
            return Some(path);
        }
    }
    path_entries()
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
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

#[cfg(windows)]
fn prepare_cursor_theme(driver: &Path, dir: &Path) -> bool {
    use std::{io::Write, os::windows::process::CommandExt, process::Command};
    let bytes = include_bytes!("../assets/device/aurora.cua-theme");
    let installed = dirs::data_local_dir()
        .map(|base| base.join("Cua Driver/cursor-themes/io.hermeslite.cursor.aurora.cua-theme"));
    if installed.and_then(|p| std::fs::read(p).ok()).as_deref() == Some(bytes.as_slice()) {
        return true;
    }
    let Ok(mut file) = tempfile::Builder::new()
        .suffix(".cua-theme")
        .tempfile_in(dir)
    else {
        return false;
    };
    if file.write_all(bytes).is_err() {
        return false;
    }
    let path = file.into_temp_path();
    Command::new(driver)
        .args(["cursor-theme", "install"])
        .arg(&path)
        .creation_flags(0x08000000)
        .output()
        .is_ok_and(|r| r.status.success())
}

impl Host {
    pub fn detect(_independent_pointer: bool) -> Option<Self> {
        let home = dirs::home_dir()?;
        #[cfg(not(windows))]
        let driver = locate_driver(&home);
        #[cfg(windows)]
        let runtime_dir = crate::device_runtime::directory()?;
        #[cfg(windows)]
        let driver = Some(runtime_dir.join("cua-driver.exe"));
        let shell = locate_shell();
        #[cfg(windows)]
        let shell = shell.or_else(|| Some(runtime_dir.join("shell/usr/bin/bash.exe")));
        #[cfg(windows)]
        let driver_shim = driver.as_ref().and_then(|_| {
            // Gateway shell snapshots survive disconnects and application restarts.
            let dir = dirs::data_local_dir()?
                .join("HermesDesktopLite")
                .join("device-tools");
            std::fs::create_dir_all(&dir).ok()?;
            let file = dir.join("cua-driver");
            let script = include_str!("device_cua_windows.sh")
                .replace("\r\n", "\n")
                .replace("@bundle-id@", &env!("LITE_DEVICE_RUNTIME_ID")[..16])
                .replace(
                    "# @pointer-mode@",
                    if _independent_pointer {
                        "shared_pointer=0"
                    } else {
                        "shared_pointer=2"
                    },
                );
            if std::fs::read(&file).ok().as_deref() != Some(script.as_bytes()) {
                use std::io::Write;
                let mut staged = tempfile::NamedTempFile::new_in(&dir).ok()?;
                staged.write_all(script.as_bytes()).ok()?;
                staged.persist(&file).ok()?;
            }
            Some(dir)
        });
        #[cfg(windows)]
        let driver = driver.filter(|_| driver_shim.is_some());
        Some(Self {
            #[cfg(windows)]
            runtime_dir,
            #[cfg(windows)]
            independent_pointer: _independent_pointer,
            #[cfg(windows)]
            ready: Default::default(),
            #[cfg(windows)]
            driver_shim,
            shell,
            driver,
            home,
        })
    }

    pub fn declaration(&self, id: &str, mode: &str) -> Value {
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
            "shell_available": self.shell.is_some(), "computer_use": self.shell.is_some() && self.driver.is_some(),
            "app_version":env!("CARGO_PKG_VERSION")})
    }

    #[cfg(windows)]
    pub async fn prepare(self: &std::sync::Arc<Self>) -> anyhow::Result<()> {
        let host = self.clone();
        self.ready.get_or_try_init(|| async move {
            tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
                crate::device_runtime::prepare(&host.runtime_dir)?;
                Ok(host.independent_pointer && host.driver.as_deref().zip(host.driver_shim.as_deref())
                    .is_some_and(|(driver, dir)| prepare_cursor_theme(driver, dir)))
            }).await?
        }).await?;
        Ok(())
    }

    #[cfg(windows)]
    pub fn control(&self) -> PathBuf { self.runtime_dir.join("lite-control.exe") }

    pub fn environment(&self, command: &mut tokio::process::Command) {
        command.env_clear();
        for key in [
            "HOME",
            "USER",
            "LOGNAME",
            "USERNAME",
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
            "XAUTHORITY",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
        ] {
            if let Some(v) = env::var_os(key) {
                command.env(key, v);
            }
        }
        let paths = self
            .driver
            .as_deref()
            .and_then(Path::parent)
            .into_iter()
            .map(Path::to_owned)
            .chain(path_entries());
        #[cfg(windows)]
        let paths = self.driver_shim.iter().cloned()
            .chain(self.shell.as_deref().filter(|p| p.starts_with(&self.runtime_dir))
                .and_then(Path::parent).map(Path::to_owned))
            .chain(paths);
        #[cfg(windows)]
        if let Some(driver) = &self.driver {
            command.env("HERMES_LITE_CUA_EXECUTABLE", shell_path(driver));
            if self.ready.get() == Some(&true) {
                command.env("HERMES_LITE_CURSOR_THEME", "io.hermeslite.cursor.aurora");
            }
            if let Some(dir) = &self.driver_shim {
                command.env("HERMES_LITE_CUA_SHIM", shell_path(&dir.join("cua-driver")));
            }
            if let Ok(exe) = env::current_exe() {
                command.env("HERMES_LITE_CUA_HELPER", shell_path(&exe));
                command.env("HERMES_LITE_CUA_OWNER", std::process::id().to_string());
            }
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
