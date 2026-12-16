use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

// Leave room in device.exec's 1 MiB tail buffer for the enclosing shell's output.
const INLINE_BUDGET: usize = 768 * 1024;

fn temporary_shot(name: &str) -> bool {
    name.strip_prefix("hermes-cua-shot-")
        .and_then(|s| s.strip_suffix(".png"))
        .is_some_and(|n| n.len() == 12 && n.bytes().all(|c| c.is_ascii_hexdigit()))
}

// Older gateways send a Bash path in JSON. Current gateways send a basename.
fn native_destination(request: &mut Value) {
    // The device backend runs the CLI in its temporary directory and fetches
    // the generated basename from that directory if the image cannot be inlined.
    if let Some(file) = request["screenshot_out_file"].as_str()
        && temporary_shot(file)
        && let Ok(cwd) = std::env::current_dir()
    {
        request["screenshot_out_file"] =
            Value::String(cwd.join(file).to_string_lossy().into_owned());
        return;
    }
    if let Some(path) = request["screenshot_out_file"].as_str()
        && matches!(path.as_bytes(), [b'/', b'a'..=b'z' | b'A'..=b'Z', b'/', ..])
    {
        request["screenshot_out_file"] = Value::String(format!(
            "{}:{}",
            path[1..2].to_ascii_uppercase(),
            &path[2..]
        ));
    }
}

fn prepare_capture(request: &mut Value, tool: &str) {
    native_destination(request);
    // Hermes vision uses a shallow, one-element read whose tree is discarded.
    // Explicit AX/SOM and snapshot queries keep the original driver contract.
    if tool == "get_window_state"
        && request.is_object()
        && request["include_screenshot"] != false
        && request.get("include_accessibility_tree").is_none()
        && request.get("tree_format").is_none()
        && request.get("query").is_none()
        && request.get("since").is_none()
        && request["max_elements"] == 1
        && request["max_depth"] == 1
    {
        request["include_accessibility_tree"] = Value::Bool(false);
    }
}

pub(crate) fn convert_request() -> Result<()> {
    let mut request: Value = serde_json::from_reader(io::stdin().lock())?;
    prepare_capture(&mut request, &std::env::args().nth(2).unwrap_or_default());
    serde_json::to_writer(io::stdout().lock(), &request)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vision_skips_tree_without_overriding_explicit_ax_or_som() {
        let mut request =
            serde_json::json!({"max_elements":1,"max_depth":1,"pid":45,"window_id":66});
        for (key, value) in [
            ("tree_format", serde_json::json!("elements")),
            ("include_accessibility_tree", Value::Bool(true)),
            ("include_screenshot", Value::Bool(false)),
            ("query", serde_json::json!("button")),
        ] {
            let mut explicit = request.clone();
            explicit[key] = value;
            let original = explicit.clone();
            prepare_capture(&mut explicit, "get_window_state");
            assert_eq!(explicit, original);
        }
        prepare_capture(&mut request, "get_window_state");
        assert_eq!(request["include_accessibility_tree"], false);
        assert_eq!(request["window_id"], 66);
    }
    #[test]
    fn bash_temp_and_native_screenshot_round_trip() {
        use crate::device_host::shell_path;
        let native = "D:/测试 User/Temp/shot.png";
        let shell = shell_path(Path::new(r"\\?\D:\测试 User\Temp\shot.png"));
        assert_eq!(shell, "/d/测试 User/Temp/shot.png");
        let mut args = serde_json::json!({"screenshot_out_file":shell,"session":"x"});
        native_destination(&mut args);
        assert_eq!(
            args,
            serde_json::json!({"screenshot_out_file":native,"session":"x"})
        );
        assert_eq!(
            shell_path(Path::new(r"\\server\share\tmp")),
            "//server/share/tmp"
        );
        for path in [
            "shot.png",
            native,
            "//server/share/shot.png",
            "/tmp/shot.png",
        ] {
            let mut args = serde_json::json!({"screenshot_out_file":path});
            native_destination(&mut args);
            assert_eq!(args["screenshot_out_file"], path);
        }
    }
}

pub(crate) fn forward(request: &str) -> Result<()> {
    let mut bytes = Vec::new();
    let mut input = io::stdin().lock();
    let mut block = [0u8; 32 * 1024];
    let mut out = io::stdout().lock();
    // A call returns one JSON object. Descendants of the driver can inherit
    // stdout and keep it open after the complete response has arrived.
    let mut result = loop {
        let n = input.read(&mut block)?;
        if n == 0 {
            out.write_all(&bytes)?;
            return Ok(());
        }
        bytes.extend_from_slice(&block[..n]);
        if block[..n].iter().rev().find(|b| !b.is_ascii_whitespace()) == Some(&b'}')
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        {
            break value;
        }
    };
    // Hermes reads capture errors from the CLI's text field (tree_markdown).
    if result["isError"] == true && result["tree_markdown"].is_null() {
        if let Some(code) = result["code"].as_str().or_else(|| result["error"].as_str()) {
            result["tree_markdown"] = Value::String(code.to_owned());
        }
        serde_json::to_writer(&mut out, &result)?;
        out.write_all(b"\n")?;
        return Ok(());
    }
    let Some(returned) = result["screenshot_file_path"].as_str() else {
        out.write_all(&bytes)?;
        return Ok(());
    };
    let normalized = returned.replace('\\', "/");
    let normalized = if let Some(rest) = normalized.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else {
        normalized.trim_start_matches("//?/").to_owned()
    };
    let requested = serde_json::from_str::<Value>(request)
        .ok()
        .and_then(|v| v["screenshot_out_file"].as_str().map(PathBuf::from));
    let path = Path::new(&normalized);
    result["screenshot_file_path"] = Value::String(normalized.clone());
    // Only consume the gateway's own single-use screenshot in the local temp directory.
    // Custom destinations and oversized captures keep the upstream chunked file transport.
    let temporary = requested.as_deref() == Some(path)
        && path.parent() == Some(std::env::temp_dir().as_path())
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(temporary_shot);
    let mut inlined = false;
    if temporary
        && let Ok(meta) = fs::symlink_metadata(path)
        && meta.is_file()
        && meta.len() < INLINE_BUDGET as u64
        && bytes.len() + meta.len() as usize * 4 / 3 + 64 < INLINE_BUDGET
        && let Ok(png) = fs::read(path)
        && png.starts_with(b"\x89PNG\r\n\x1a\n")
    {
        result["screenshot_png_b64"] = Value::String(STANDARD.encode(png));
        inlined = true;
    }
    serde_json::to_writer(&mut out, &result)?;
    out.write_all(b"\n")?;
    out.flush()?;
    if inlined {
        let _ = fs::remove_file(path);
    }
    Ok(())
}
