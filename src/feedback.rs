//! "Report a problem": a local report folder with the user's description, the
//! recent diagnostics log (already scrubbed of sign-in tokens), the latest
//! self-test, a list of recognised known problems with their fixes, and, only
//! when the user ticks the box, a picture of the portal window. Nothing is sent
//! anywhere; the folder opens so the user can check it.

use std::path::PathBuf;

/// Known problems: a log signature, what it means and what fixes it.
const KNOWN: &[(&str, &str, &str)] = &[
    ("allowance cannot reserve", "TTA AI allowance used up (429)",
        "Wait for the allowance to reset, then continue the same conversation. An administrator can raise the allowance on the TTA gateway."),
    ("usage is unverified", "Provider usage could not be verified",
        "Check Usage and local project changes. Avoid sending the same request again while its outcome is unresolved."),
    ("usage could not be verified", "Provider usage could not be verified",
        "Check Usage and local project changes. Avoid sending the same request again while its outcome is unresolved."),
    ("max_output_tokens", "Reply cut off by the gateway's reply cap",
        "Press \u{201c}Continue in smaller steps\u{201d}."),
    ("already admitted", "The gateway treated a request as a repeat (409)",
        "Send the message again. Portal 0.1.9 and later give every request a new identity."),
    ("status 401", "Sign-in or project approval expired (401)", "Sign out and sign in again."),
    ("<- 401", "Sign-in or project approval expired (401)", "Sign out and sign in again."),
    ("windows sandbox", "The Codex Windows sandbox could not start",
        "An administrator may need to run the one-time Codex sandbox setup on this PC."),
    ("ParserError", "The assistant used a bash command in PowerShell",
        "Usually harmless: it retries with PowerShell. Portal 0.1.10 tells it to use PowerShell."),
    ("Too Many Requests", "The TTA gateway refused the request: busy or allowance used up (429)",
        "Wait a little and try again; if it keeps happening, the allowance is used up."),
    ("no reply", "The PC could not reach the TTA gateway",
        "Check the internet connection, then try again."),
];

/// The known problems whose signatures appear in `log`, most recent first, once each.
pub(crate) fn diagnose(log: &str) -> Vec<(&'static str, &'static str)> {
    // Every request line records "max_output_tokens=null"; that is not a cut-off.
    let log = log.replace("max_output_tokens=null", "").to_ascii_lowercase();
    let mut found: Vec<(usize, &'static str, &'static str)> = Vec::new();
    for (signature, name, fix) in KNOWN {
        if let Some(at) = log.rfind(&signature.to_ascii_lowercase()) {
            if !found.iter().any(|(_, known, _)| known == name) {
                found.push((at, name, fix));
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, name, fix)| (name, fix)).collect()
}

fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Writes the report folder and returns it.
pub(crate) fn save(description: &str, role: &str, picture: Option<&[u8]>) -> Result<PathBuf, String> {
    let root = crate::diagnostics::folder().ok_or("The diagnostics folder is unavailable.")?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dir = root.join("reports").join(format!("report-{stamp}"));
    std::fs::create_dir_all(&dir).map_err(|_| "The report folder could not be created.")?;
    let log = std::fs::read_to_string(root.join("portal-diagnostics.log")).unwrap_or_default();
    let recent = crate::diagnostics::scrub(&tail(&log, 400));
    let description: String = description.chars().filter(|ch| *ch == '\n' || !ch.is_control()).take(4000).collect();
    let mut report = format!(
        "# TTA AI Portal problem report\n\nPortal {} · {role} · {stamp}\n\n## What the user said\n\n{}\n\n## Recognised problems in the recent log\n\n",
        crate::VERSION, if description.trim().is_empty() { "(no description)" } else { description.trim() });
    // The latest request is what the user is reporting; older problems are context.
    let split = recent.rfind("=== Codex turn start").or_else(|| recent.rfind("Chat request failed")).unwrap_or(0);
    let latest = diagnose(&recent[split..]);
    let earlier: Vec<_> = diagnose(&recent[..split]).into_iter().filter(|known| !latest.contains(known)).collect();
    report.push_str("**In the latest request:**\n\n");
    if latest.is_empty() {
        report.push_str("- Nothing recognised. See log-tail.txt.\n");
    }
    for (name, fix) in latest {
        report.push_str(&format!("- **{name}**: {fix}\n"));
    }
    if !earlier.is_empty() {
        report.push_str("\n**Earlier in the log:**\n\n");
        for (name, fix) in earlier {
            report.push_str(&format!("- {name}: {fix}\n"));
        }
    }
    report.push_str(&format!("\n## Files\n\n- log-tail.txt: the last 400 diagnostics lines\n{}{}",
        if picture.is_some() { "- portal-window.bmp: the portal window when Report a problem was opened\n" } else { "" },
        "- self-test.md: the latest self-test report, if any\n"));
    std::fs::write(dir.join("report.md"), report).map_err(|_| "The report could not be saved.")?;
    let _ = std::fs::write(dir.join("log-tail.txt"), recent);
    if let Ok(test) = std::fs::read_to_string(root.join("self-test").join("latest.md")) {
        let _ = std::fs::write(dir.join("self-test.md"), test);
    }
    if let Some(picture) = picture {
        let _ = std::fs::write(dir.join("portal-window.bmp"), picture);
    }
    crate::diagnostics::log(&format!("Problem report saved: {}", dir.display()));
    Ok(dir)
}

/// A picture of the window's client area as a 32-bit BMP file.
#[cfg(windows)]
pub(crate) fn capture(hwnd: *mut std::ffi::c_void) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    type H = *mut c_void;
    #[repr(C)]
    struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
    #[repr(C)]
    struct InfoHeader { size: u32, width: i32, height: i32, planes: u16, bits: u16, compression: u32,
        image_size: u32, x_ppm: i32, y_ppm: i32, used: u32, important: u32 }
    #[link(name = "User32")]
    extern "system" {
        fn GetClientRect(hwnd: H, rect: *mut Rect) -> i32;
        fn GetDC(hwnd: H) -> H;
        fn ReleaseDC(hwnd: H, dc: H) -> i32;
        fn PrintWindow(hwnd: H, dc: H, flags: u32) -> i32;
    }
    #[link(name = "Gdi32")]
    extern "system" {
        fn CreateCompatibleDC(dc: H) -> H;
        fn CreateCompatibleBitmap(dc: H, width: i32, height: i32) -> H;
        fn SelectObject(dc: H, object: H) -> H;
        fn GetDIBits(dc: H, bitmap: H, start: u32, lines: u32, bits: *mut c_void, info: *mut InfoHeader, usage: u32) -> i32;
        fn DeleteDC(dc: H) -> i32;
        fn DeleteObject(object: H) -> i32;
    }
    unsafe {
        let mut rect = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        if GetClientRect(hwnd, &mut rect) == 0 { return None; }
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        if width <= 0 || height <= 0 || width > 8000 || height > 8000 { return None; }
        let screen = GetDC(hwnd);
        if screen.is_null() { return None; }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let old = SelectObject(memory, bitmap);
        // PW_CLIENTONLY | PW_RENDERFULLCONTENT, so WebView2 content is included.
        let printed = PrintWindow(hwnd, memory, 3) != 0;
        SelectObject(memory, old);
        let mut info = InfoHeader { size: 40, width, height: -height, planes: 1, bits: 32, compression: 0,
            image_size: 0, x_ppm: 0, y_ppm: 0, used: 0, important: 0 };
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let lines = if printed {
            GetDIBits(memory, bitmap, 0, height as u32, pixels.as_mut_ptr().cast(), &mut info, 0)
        } else { 0 };
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(hwnd, screen);
        if lines != height { return None; }
        let mut file = Vec::with_capacity(54 + pixels.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(54 + pixels.len() as u32).to_le_bytes());
        file.extend_from_slice(&0u32.to_le_bytes());
        file.extend_from_slice(&54u32.to_le_bytes());
        for field in [40u32, width as u32, (-height) as u32] { file.extend_from_slice(&field.to_le_bytes()); }
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        for field in [0u32, pixels.len() as u32, 2835, 2835, 0, 0] { file.extend_from_slice(&field.to_le_bytes()); }
        file.extend_from_slice(&pixels);
        Some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_known_problems_newest_first() {
        let log = "#1 body: {\"error\": {\"message\": \"Provider usage is unverified.\"}}\n\
                   ParserError: Missing file specification\n\
                   #9 body: {\"error\": {\"message\": \"The current allowance cannot reserve this request.\"}}";
        let found = diagnose(log);
        assert_eq!(found[0].0, "TTA AI allowance used up (429)");
        assert_eq!(found.len(), 3);
        assert_eq!(found[2].0, "Provider usage could not be verified");
        assert!(found[2].1.contains("Avoid sending the same request"));
        assert!(diagnose("all fine").is_empty());
        assert!(diagnose("POST responses: max_output_tokens=null, stream=true").is_empty());
    }

    /// Writes the upload JSON for a real report folder, for checking against the inbox server.
    #[test]
    #[ignore = "set TTA_REPORT_DIR and TTA_REPORT_OUT"]
    fn writes_upload_body_for_a_real_report() {
        let dir = std::path::PathBuf::from(std::env::var_os("TTA_REPORT_DIR").unwrap());
        let body = upload_body(&dir, "Staff", "The credit limit has reached");
        std::fs::write(std::env::var_os("TTA_REPORT_OUT").unwrap(), body.to_string()).unwrap();
    }

    #[test]
    fn halves_a_window_picture() {
        let (w, h) = (4usize, 2usize);
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&(54 + w * h * 4).to_le_bytes()[..4]);
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        for v in [40u32, w as u32, (-(h as i32)) as u32] { bmp.extend_from_slice(&v.to_le_bytes()); }
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        for i in 0..(w * h) as u8 { bmp.extend_from_slice(&[i, i, i, 255]); }
        let half = half_bmp(&bmp).unwrap();
        assert_eq!(half.len(), 54 + 2 * 4);
        assert_eq!(&half[54..58], &[0, 0, 0, 255]);
        assert_eq!(&half[58..62], &[2, 2, 2, 255]);
        assert!(half_bmp(b"not a picture").is_none());
    }
}

/// The JSON a saved report folder is sent as. The picture is halved in each
/// direction to keep uploads small.
pub(crate) fn upload_body(dir: &std::path::Path, role: &str, description: &str) -> serde_json::Value {
    use base64::Engine;
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let picture = std::fs::read(dir.join("portal-window.bmp")).ok().and_then(|bmp| half_bmp(&bmp))
        .map(|bmp| base64::engine::general_purpose::STANDARD.encode(bmp));
    serde_json::json!({
        "role": role, "version": crate::VERSION, "description": description,
        "report_md": read("report.md"), "log_tail": read("log-tail.txt"),
        "picture_bmp_base64": picture,
    })
}

/// A 32-bit top-down BMP (as `capture` writes) at half the width and height.
pub(crate) fn half_bmp(bmp: &[u8]) -> Option<Vec<u8>> {
    let field = |at: usize| bmp.get(at..at + 4).map(|bytes| i32::from_le_bytes(bytes.try_into().unwrap()));
    let (width, height, bits) = (field(18)?, field(22)?, bmp.get(28).copied()?);
    if !bmp.starts_with(b"BM") || bits != 32 || width <= 1 || height >= -1 { return None; }
    let (width, height) = (width as usize, (-height) as usize);
    let pixels = bmp.get(54..54 + width * height * 4)?;
    let (half_w, half_h) = (width / 2, height / 2);
    let mut out = Vec::with_capacity(54 + half_w * half_h * 4);
    out.extend_from_slice(&bmp[..54]);
    out[2..6].copy_from_slice(&((54 + half_w * half_h * 4) as u32).to_le_bytes());
    out[18..22].copy_from_slice(&(half_w as i32).to_le_bytes());
    out[22..26].copy_from_slice(&(-(half_h as i32)).to_le_bytes());
    out[34..38].copy_from_slice(&((half_w * half_h * 4) as u32).to_le_bytes());
    for y in 0..half_h {
        for x in 0..half_w {
            let at = (y * 2 * width + x * 2) * 4;
            out.extend_from_slice(&pixels[at..at + 4]);
        }
    }
    Some(out)
}

/// `--fetch-reports`: downloads new reports from the TTA report inbox into
/// diagnostics/inbox/<id>/. The admin token is read from
/// diagnostics/report-admin-token.txt and never printed or logged.
pub(crate) fn fetch_reports() -> Result<usize, String> {
    use std::io::Read as _;
    let root = crate::diagnostics::folder().ok_or("The diagnostics folder is unavailable.")?;
    let token = std::fs::read_to_string(root.join("report-admin-token.txt"))
        .map_err(|_| "Save the inbox admin token in diagnostics\\report-admin-token.txt first.")?;
    let token = token.trim();
    let inbox = root.join("inbox");
    std::fs::create_dir_all(&inbox).map_err(|_| "The inbox folder could not be created.")?;
    let last = std::fs::read_to_string(inbox.join("last-id.txt")).unwrap_or_default().trim().to_owned();
    let base = format!("{}/ct183/reports/v1/reports", crate::identity::ORIGIN);
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(std::time::Duration::from_secs(60)).build();
    let get = |url: &str| agent.get(url).set("Authorization", &format!("Bearer {token}")).call()
        .map_err(|error| match error {
            ureq::Error::Status(status, _) => format!("The report inbox refused the request (status {status})."),
            _ => "The report inbox could not be reached.".to_owned(),
        });
    let list: serde_json::Value = get(&format!("{base}?after={last}"))?.into_json().map_err(|_| "The report inbox gave an invalid list.")?;
    let mut count = 0;
    for row in list["reports"].as_array().into_iter().flatten() {
        let Some(id) = row["id"].as_str().filter(|id| id.len() == 19 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')) else { continue };
        let full: serde_json::Value = get(&format!("{base}/{id}"))?.into_json().map_err(|_| "The report inbox gave an invalid report.")?;
        let dir = inbox.join(id);
        std::fs::create_dir_all(&dir).map_err(|_| "The inbox folder could not be created.")?;
        let _ = std::fs::write(dir.join("meta.json"), serde_json::to_string_pretty(&full["meta"]).unwrap_or_default());
        let _ = std::fs::write(dir.join("report.md"), full["report_md"].as_str().unwrap_or_default());
        let _ = std::fs::write(dir.join("log-tail.txt"), full["log_tail"].as_str().unwrap_or_default());
        if full["meta"]["has_picture"] == true {
            if let Ok(response) = get(&format!("{base}/{id}/picture")) {
                let mut picture = Vec::new();
                if response.into_reader().take(4 * 1024 * 1024).read_to_end(&mut picture).is_ok() {
                    let _ = std::fs::write(dir.join("portal-window.bmp"), picture);
                }
            }
        }
        let _ = std::fs::write(inbox.join("last-id.txt"), id);
        count += 1;
    }
    crate::diagnostics::log(&format!("Fetched {count} new report(s) from the TTA report inbox"));
    Ok(count)
}
