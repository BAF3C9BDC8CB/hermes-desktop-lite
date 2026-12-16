fn main() {
    // ONNX Runtime's CoreML code (static, from ort on macOS) uses `@available`,
    // whose helper `__isPlatformVersionAtLeast` lives in clang's runtime. Without
    // LTO, Rust's std happens to supply it; with LTO std's copy is dropped before
    // the native library is linked. Link clang's own runtime so either works.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let output = std::process::Command::new("cc").arg("--print-resource-dir").output().ok();
        if let Some(output) = output.filter(|output| output.status.success()) {
            let dir = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            let runtime = std::path::Path::new(&dir).join("lib/darwin/libclang_rt.osx.a");
            if runtime.exists() {
                println!("cargo:rustc-link-arg={}", runtime.display());
            } else {
                println!("cargo:warning=clang runtime not found at {}", runtime.display());
            }
        }
    }
    unix_engine();
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/hermes.rc");
        println!("cargo:rerun-if-changed=assets/hermes.ico");
        embed_resource::compile("assets/hermes.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Hermes taskbar and executable icon");
        onnxruntime::embed();
        use sha2::{Digest, Sha256};
        let runtime = "assets/device/windows-x64.zip";
        println!("cargo:rerun-if-changed={runtime}");
        let workspace = if cfg!(feature = "litedisplay") {
            "target/litedisplay/work-screen-x64.zip"
        } else {
            "assets/device/work-screen-x64.zip"
        };
        let work_path = std::path::Path::new(workspace).canonicalize()
            .expect("Pack the selected work screen engine with scripts/pack-work-screen.ps1 first");
        println!("cargo:rustc-env=LITE_WORK_BUNDLE={}", work_path.display());
        println!("cargo:rerun-if-changed={workspace}");
        let mut bytes = std::fs::read(runtime).expect("read bundled Windows device runtime");
        bytes.extend(std::fs::read(workspace).expect("read work screen package"));
        let id: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        println!("cargo:rustc-env=LITE_DEVICE_RUNTIME_ID={id}");
    }
}

/// LiteCUA's Linux and macOS engine, shipped inside Lite as the Windows engine
/// is. Point HERMES_LITE_UNIX_ENGINE_BUILD at a built `lite-control` for the
/// target (LiteCUA `unix/`); without it Lite looks for one next to itself.
fn unix_engine() {
    const VAR: &str = "HERMES_LITE_UNIX_ENGINE_BUILD";
    println!("cargo::rustc-check-cfg=cfg(lite_engine_embedded)");
    println!("cargo:rerun-if-env-changed={VAR}");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if os != "linux" && os != "macos" {
        return;
    }
    let Some(path) = std::env::var_os(VAR) else { return };
    let path = std::path::Path::new(&path).canonicalize().expect("HERMES_LITE_UNIX_ENGINE_BUILD must name a built lite-control");
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = std::fs::read(&path).expect("read lite-control");
    // FNV-1a: a new folder whenever the engine changes.
    let id = bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3));
    println!("cargo:rustc-cfg=lite_engine_embedded");
    println!("cargo:rustc-env=LITE_UNIX_ENGINE_FILE={}", path.display());
    println!("cargo:rustc-env=LITE_UNIX_ENGINE_ID={id:016x}");
}

/// ONNX Runtime for the pet's 高清 (`src/pet_hd.rs`). Microsoft's Windows build
/// uses the dynamic C runtime and Lite the static one, so the DLL can't be
/// linked: it is embedded, still deflated as Microsoft's NuGet package stores
/// it, and written out on first use. Only that one entry is fetched from the
/// 160 MB package, by range requests, and checked against a pinned hash.
#[cfg(windows)]
mod onnxruntime {
    use std::{env, fs, path::PathBuf};

    use sha2::{Digest, Sha256};

    const VERSION: &str = "1.31.1";
    const ENTRY: &str = "runtimes/win-x64/native/onnxruntime.dll";
    const SHA256: &str = "cb2fa518b18356617f6f9f460c012501da2819ec7e5c1d80bd8f5de20492db0c";
    /// A local onnxruntime.dll to embed instead (offline builds).
    const LOCAL: &str = "HERMES_LITE_ONNXRUNTIME_DLL";

    pub fn embed() {
        println!("cargo:rerun-if-env-changed={LOCAL}");
        println!("cargo:rustc-env=HERMES_LITE_ONNXRUNTIME={VERSION}");
        let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("onnxruntime.dll.deflate");
        if env::var_os(LOCAL).is_none() && out.exists() {
            return;
        }
        let deflated = match env::var_os(LOCAL) {
            Some(path) => {
                let dll = fs::read(&path).unwrap_or_else(|error| panic!("{LOCAL}: {error}"));
                miniz_oxide::deflate::compress_to_vec(&dll, 6)
            }
            None => {
                let deflated = download();
                let dll = miniz_oxide::inflate::decompress_to_vec(&deflated).expect("inflate onnxruntime.dll");
                let digest: String = Sha256::digest(&dll).iter().map(|byte| format!("{byte:02x}")).collect();
                assert_eq!(digest, SHA256, "onnxruntime.dll from NuGet does not match the pinned hash");
                deflated
            }
        };
        fs::write(&out, deflated).expect("write onnxruntime.dll.deflate");
    }

    /// The entry's raw (deflated) bytes, read straight out of the package.
    fn download() -> Vec<u8> {
        let url = format!(
            "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/{VERSION}/microsoft.ml.onnxruntime.{VERSION}.nupkg"
        );
        let size: u64 = ureq::head(&url)
            .call()
            .expect("reach NuGet for ONNX Runtime")
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok()?.parse().ok())
            .expect("NuGet package size");
        let range = |start: u64, len: u64| -> Vec<u8> {
            let mut response = ureq::get(&url)
                .header("Range", format!("bytes={start}-{}", start + len - 1))
                .call()
                .expect("read the NuGet package");
            response.body_mut().with_config().limit(64 << 20).read_to_vec().expect("read the NuGet package")
        };
        let u16_at = |bytes: &[u8], at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]) as u64;
        let u32_at = |bytes: &[u8], at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as u64;
        // End of central directory, then the directory itself.
        let tail_len = size.min(1 << 16);
        let tail = range(size - tail_len, tail_len);
        let end = tail.windows(4).rposition(|window| window == b"PK\x05\x06").expect("zip directory");
        let directory = range(u32_at(&tail, end + 16), u32_at(&tail, end + 12));
        let mut at = 0;
        while at + 46 <= directory.len() {
            let (name_len, extra_len, comment_len) =
                (u16_at(&directory, at + 28) as usize, u16_at(&directory, at + 30) as usize, u16_at(&directory, at + 32) as usize);
            let name = &directory[at + 46..at + 46 + name_len];
            if name == ENTRY.as_bytes() {
                assert_eq!(u16_at(&directory, at + 10), 8, "onnxruntime.dll is not deflated in the package");
                let (compressed, offset) = (u32_at(&directory, at + 20), u32_at(&directory, at + 42));
                let local = range(offset, 30);
                let data = offset + 30 + u16_at(&local, 26) + u16_at(&local, 28);
                return range(data, compressed);
            }
            at += 46 + name_len + extra_len + comment_len;
        }
        panic!("{ENTRY} is not in the ONNX Runtime package");
    }
}
