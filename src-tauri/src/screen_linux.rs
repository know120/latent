use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::Serialize;

const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024; // 8 MiB raw PNG cap
const PNG_MAGIC: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ScreenCaptureResult {
    pub mime_type: String,
    pub data_base64: String,
    pub bytes: usize,
    pub tool: String,
}

#[cfg(target_os = "linux")]
fn command_exists(bin: &str) -> bool {
    std::process::Command::new("which")
        .arg(bin)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
pub fn detect_capture_tool(session_type: &str) -> Option<&'static str> {
    let candidates: &[&str] = if session_type.eq_ignore_ascii_case("wayland") {
        &["grim", "gnome-screenshot", "scrot", "import"]
    } else {
        &["scrot", "gnome-screenshot", "import", "grim"]
    };

    candidates.iter().copied().find(|tool| command_exists(tool))
}

#[cfg(not(target_os = "linux"))]
pub fn detect_capture_tool(_session_type: &str) -> Option<&'static str> {
    None
}

fn encode_png(bytes: Vec<u8>, tool: &str) -> Result<ScreenCaptureResult, String> {
    if bytes.len() < 8 || &bytes[0..8] != PNG_MAGIC {
        return Err(format!("{} did not produce a valid PNG screenshot.", tool));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "Screenshot is {:.1} MiB (limit 8 MiB). Try capturing a smaller display or lower resolution.",
            bytes.len() as f64 / (1024.0 * 1024.0)
        ));
    }
    let size = bytes.len();
    Ok(ScreenCaptureResult {
        mime_type: "image/png".to_string(),
        data_base64: BASE64.encode(&bytes),
        bytes: size,
        tool: tool.to_string(),
    })
}

#[cfg(target_os = "linux")]
pub async fn capture_screen(session_type: &str) -> Result<ScreenCaptureResult, String> {
    use tokio::process::Command;

    let tool = detect_capture_tool(session_type).ok_or_else(|| {
        if session_type.eq_ignore_ascii_case("wayland") {
            "No screenshot tool found. Install grim (Wayland): sudo apt install grim".to_string()
        } else {
            "No screenshot tool found. Install scrot (X11): sudo apt install scrot".to_string()
        }
    })?;

    if tool == "grim" {
        let output = Command::new("grim")
            .arg("-")
            .output()
            .await
            .map_err(|e| format!("Failed to execute grim: {}", e))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(format!("grim failed: {}", stderr));
        }
        return encode_png(output.stdout, tool);
    }

    let tmp_path = std::env::temp_dir().join(format!(
        "latent-capture-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));

    let cmd_res = match tool {
        "scrot" => Command::new("scrot")
            .args(["-o", "-z"])
            .arg(&tmp_path)
            .output()
            .await,
        "gnome-screenshot" => Command::new("gnome-screenshot")
            .arg("-f")
            .arg(&tmp_path)
            .output()
            .await,
        "import" => Command::new("import")
            .args(["-window", "root"])
            .arg(&tmp_path)
            .output()
            .await,
        _ => return Err(format!("Unsupported screenshot tool: {}", tool)),
    };

    let output = match cmd_res {
        Ok(o) => o,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("Failed to execute {}: {}", tool, e));
        }
    };

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("{} failed: {}", tool, stderr));
    }

    let read_res = std::fs::read(&tmp_path);
    let _ = std::fs::remove_file(&tmp_path);
    let bytes = read_res.map_err(|e| format!("Failed to read screenshot: {}", e))?;
    encode_png(bytes, tool)
}

#[cfg(not(target_os = "linux"))]
pub async fn capture_screen(_session_type: &str) -> Result<ScreenCaptureResult, String> {
    Err("Native screen capture is currently implemented for Linux only.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_png_validates_magic_and_encodes() {
        let mut fake_png = PNG_MAGIC.to_vec();
        fake_png.extend_from_slice(&[1, 2, 3, 4]);
        let res = encode_png(fake_png, "grim").expect("should encode valid png magic");
        assert_eq!(res.mime_type, "image/png");
        assert_eq!(res.bytes, 12);
        assert_eq!(res.tool, "grim");
        assert!(!res.data_base64.is_empty());

        assert!(encode_png(b"not a png".to_vec(), "scrot").is_err());
    }
}
