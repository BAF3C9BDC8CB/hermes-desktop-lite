//! Windows user-scoped, atomic checkpoints. Never store the pipe capability in plaintext.
use super::Inbox;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{io::Write, path::Path};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    pub scope: String,
    pub profile: String,
    pub sid: String,
    pub key: String,
    pub endpoint: String,
    pub inbox: Inbox,
}
fn protect(bytes: &mut [u8], seal: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // DPAPI owns the output allocation until LocalFree. Input lives for the entire call.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(data)
    }
}
pub(super) fn save(path: &Path, data: &Snapshot) -> Result<()> {
    if data.inbox.channels.is_empty() {
        return remove(path);
    }
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let bytes = protect(&mut serde_json::to_vec(data)?, true)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&bytes)?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    Ok(())
}
pub(super) fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => Ok(r?),
    }
}
pub(super) fn load(path: &Path, scope: &str) -> Result<Snapshot> {
    let meta = std::fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() < 8 * 1024 * 1024,
        "bad event checkpoint"
    );
    let s: Snapshot = serde_json::from_slice(&protect(&mut std::fs::read(path)?, false)?)?;
    ensure!(
        s.scope == scope && !s.profile.is_empty() && !s.key.is_empty() && !s.sid.is_empty(),
        "wrong event scope"
    );
    Ok(s)
}
