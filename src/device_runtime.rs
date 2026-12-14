use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

static BUNDLE: &[u8] = include_bytes!("../assets/device/windows-x64.zip");

// A gateway launches its daemon from a short-lived Bash command. Keep the
// cursor alive across calls, but never beyond the owning Lite process.
pub(crate) fn serve_cursor() -> Result<()> {
    use std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    };
    use windows_sys::Win32::{
        Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            CREATE_NO_WINDOW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForMultipleObjects,
            WaitForSingleObject,
        },
    };

    let mut args = std::env::args_os().skip(2);
    ensure!(args.next().as_deref() == Some(std::ffi::OsStr::new("serve")), "Expected serve");
    let pid = std::env::var("HERMES_LITE_CUA_OWNER")?.parse::<u32>()?;
    let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if raw.is_null() {
        return Err(io::Error::last_os_error().into());
    }
    let owner = unsafe { OwnedHandle::from_raw_handle(raw) };
    ensure!(
        unsafe { WaitForSingleObject(owner.as_raw_handle(), 0) } == WAIT_TIMEOUT,
        "Desktop client exited"
    );
    let driver = directory().context("Missing device runtime")?.join("cua-driver.exe");
    let mut child = std::process::Command::new(driver)
        .arg("serve")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    let handles = [child.as_raw_handle(), owner.as_raw_handle()];
    let event = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
    if event == WAIT_OBJECT_0 {
        let status = child.wait()?;
        ensure!(status.success(), "Cursor daemon exited with {status}");
    } else {
        // Only this exact child, never other sessions or applications it opened.
        child.kill()?;
        child.wait()?;
        ensure!(event == WAIT_OBJECT_0 + 1, "Cursor wait failed");
    }
    Ok(())
}

pub(crate) fn directory() -> Option<PathBuf> {
    Some(
        dirs::data_local_dir()?
            .join("HermesDesktopLite")
            .join("runtime")
            .join(env!("LITE_DEVICE_RUNTIME_ID")),
    )
}

pub(crate) fn prepare(dir: &Path) -> Result<()> {
    extract(dir, BUNDLE, false)?;
    extract(
        dir,
        include_bytes!("../assets/device/work-screen-x64.zip"),
        true,
    )
}

fn extract(dir: &Path, bytes: &[u8], verify: bool) -> Result<()> {
    let mut zip = zip::ZipArchive::new(io::Cursor::new(bytes))?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let name = file
            .enclosed_name()
            .context("Invalid bundled device runtime path")?;
        let path = dir.join(name);
        let size = file.size();
        let expected = if verify {
            let mut data = Vec::new();
            io::Read::read_to_end(&mut file, &mut data)?;
            Some(data)
        } else {
            None
        };
        let installed = || {
            fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == size)
                && expected
                    .as_ref()
                    .is_none_or(|data| fs::read(&path).is_ok_and(|v| &v == data))
        };
        if installed() {
            continue;
        }
        let parent = path.parent().context("Missing runtime directory")?;
        fs::create_dir_all(parent)?;
        let mut staged = tempfile::NamedTempFile::new_in(parent)?;
        if let Some(data) = &expected {
            io::Write::write_all(&mut staged, data)?;
        } else {
            ensure!(
                io::copy(&mut file, &mut staged)? == size,
                "Incomplete device runtime file"
            );
        }
        if let Err(error) = staged.persist(&path) {
            // Another Lite instance may have published and started this executable.
            if !installed() {
                return Err(error.error).with_context(|| format!("Install {}", path.display()));
            }
        }
    }
    Ok(())
}
