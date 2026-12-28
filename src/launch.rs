//! Application launch arguments and opt-in integration-test fixture data.
use crate::{crypto, json::J, rdp::Image};
use std::{collections::BTreeMap, fs, io, path::Path};
pub fn boot() -> J {
    crate::taskbar::start();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |flag: &str, offset: usize| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + offset))
            .cloned()
            .unwrap_or_default()
    };
    let has = |flag| args.iter().any(|a| a == flag);
    let line = || {
        let mut s = String::new();
        {
            use std::io::{BufRead, Read};
            io::stdin().lock().take(16385).read_line(&mut s).ok();
        }
        if s.len() > 16384 {
            return String::new();
        }
        s.trim_end_matches(['\r', '\n']).to_owned()
    };
    let smoke = has("--smoke-test");
    let mut map = BTreeMap::from([
        (
            "args".into(),
            J::Array(args.iter().map(|a| a.clone().into()).collect()),
        ),
        ("smoke".into(), smoke.into()),
        ("host".into(), arg("--smoke-test", 1).into()),
        ("user".into(), arg("--smoke-test", 2).into()),
        ("output".into(), arg("--smoke-test", 3).into()),
        (
            "secret".into(),
            if smoke && !has("--use-saved-password") && !has("--forget-password") {
                line()
            } else {
                String::new()
            }
            .into(),
        ),
        (
            "master".into(),
            if has("--master-password-stdin") {
                line()
            } else {
                String::new()
            }
            .into(),
        ),
        (
            "retry".into(),
            if has("--retry-password-stdin") {
                line()
            } else {
                String::new()
            }
            .into(),
        ),
        (
            "reconnectSecret".into(),
            if has("--exercise-quick-settings") {
                line()
            } else {
                String::new()
            }
            .into(),
        ),
    ]);
    let profile = if has("--check-profile-launch") {
        arg("--check-profile-launch", 1)
    } else {
        args.iter()
            .find(|s| s.to_lowercase().ends_with(".rdp"))
            .cloned()
            .unwrap_or_default()
    };
    let profile = if !profile.is_empty() && !profile.starts_with("file:") {
        file_url(&std::env::current_dir().unwrap_or_default().join(profile))
    } else {
        profile
    };
    map.insert("profile".into(), profile.into());
    J::Object(map)
}
pub fn tools(request: &J) -> Result<J, String> {
    let path = Path::new(request["path"].str());
    let value = match request["op"].str() {
        "network-focus" => crate::network_focus::update(request["enabled"].bool()),
        "transport-info" => crate::transport::client_transport().map_or(J::Null, Into::into),
        "traffic-info" => crate::traffic::snapshot(),
        "native-pixels" => {
            let screenshot = Image::decode(&crypto::unbase64(request["screenshot"].str())?, 1);
            let frame = Image::decode(&crypto::unbase64(request["frame"].str())?, 1);
            if screenshot.pixels.is_empty() || frame.pixels.is_empty() {
                return Err("Missing image for native-pixel check.".into());
            }
            let viewport = &request["viewport"];
            let sx = viewport["x"].int() as i32;
            let sy = viewport["y"].int() as i32;
            let (sw, sh) = if viewport["width"].int() > 0 {
                (
                    viewport["width"].int() as i32,
                    viewport["height"].int() as i32,
                )
            } else {
                (frame.width, frame.height)
            };
            if screenshot.width != sw || screenshot.height != sh {
                return Err("Rendered dimensions differ from native framebuffer pixels.".into());
            }
            let mut compared = 0;
            let mut matched = 0;
            for y in (140..sh - 60).step_by(7) {
                for x in (80..sw - 80).step_by(7) {
                    let source = ((sy + y) * frame.width + sx + x) as usize * 4;
                    let dest = (y * sw + x) as usize * 4;
                    if source + 4 > frame.pixels.len() || dest + 4 > screenshot.pixels.len() {
                        return Err("Pixel sample outside framebuffer.".into());
                    }
                    compared += 1;
                    if frame.pixels[source..source + 3] == screenshot.pixels[dest..dest + 3] {
                        matched += 1;
                    }
                }
            }
            J::obj([
                ("compared", compared.into()),
                ("matched", matched.into()),
                (
                    "exact",
                    (compared > 0 && matched as f64 / compared as f64 > 0.98).into(),
                ),
            ])
        }
        "shortcut-forwarding" => crate::shortcuts::call(request["enabled"].bool()),
        "graphics-status" => crate::interaction::graphics(),
        "mouse-capture" => {
            let release = request["release"].bool();
            let status = crate::interaction::capture(
                request
                    .has("requested")
                    .then(|| request["requested"].bool()),
                release,
            );
            let enabled = status["requested"].bool() && request["focused"].bool();
            let mut result = crate::pointer_lock::call(enabled).map();
            result.insert("requested".into(), status["requested"].clone());
            result.insert("supported".into(), status["available"].clone());
            result.insert("automatic".into(), status["automatic"].clone());
            J::Object(result)
        }
        "recover-session" => {
            if !crate::session::request_recovery() {
                return Err(
                    "No connected session is available, or recovery is already in progress.".into(),
                );
            }
            true.into()
        }
        "restart-session" => {
            crate::session::request_restart(&request["options"])?;
            true.into()
        }
        "clipboard-publication" => {
            crate::clipboard::publication_check(request["finish"].bool(), &request["clipboard"])
                .into()
        }
        "mkdir" => {
            fs::create_dir_all(path).map_err(|e| e.to_string())?;
            J::Null
        }
        "write" => {
            fs::write(path, request["text"].str()).map_err(|e| e.to_string())?;
            J::Null
        }
        "read" => fs::read_to_string(path).map_err(|e| e.to_string())?.into(),
        "rename" => {
            fs::rename(path, request["destination"].str()).map_err(|e| e.to_string())?;
            J::Null
        }
        "hash" => {
            if !path.exists()
                || (request["size"].int() > 0
                    && fs::metadata(path).map_err(|e| e.to_string())?.len()
                        != request["size"].int() as u64)
            {
                J::Null
            } else {
                crypto::hex(&crypto::sha256_reader(
                    fs::File::open(path).map_err(|e| e.to_string())?,
                )?)
                .into()
            }
        }
        "image-pattern" => {
            let mut pixels = Vec::with_capacity(160 * 96 * 4);
            for _ in 0..96 {
                for x in 0..160 {
                    pixels.extend_from_slice(if x < 80 {
                        &[0, 0, 255, 255]
                    } else {
                        &[0, 255, 0, 255]
                    });
                }
            }
            crypto::base64(&Image::new(160, 96, &pixels).encode(1)).into()
        }
        "image-script" => include_str!("../tests/fixtures/image-roundtrip.ps1").into(),
        "text-script" => include_str!("../tests/fixtures/text-roundtrip.ps1").into(),
        "file-fixture" => {
            let token = std::process::id();
            let folder = Path::new(request["desktop"].str());
            let name = format!("FNRDP clipboard {token} café.txt");
            let drop = format!("FNRDP drop {token}.txt");
            let large = request["large"].bool();
            let incoming = format!(
                "FNRDP Windows {token}.{}",
                if large { "bin" } else { "txt" }
            );
            let bytes = "Copied from Fluff through FNRDP.\nUnicode: café — שלום 🐾\n".as_bytes();
            fs::write(folder.join(&name), bytes).map_err(|e| e.to_string())?;
            fs::write(folder.join(&drop), bytes).map_err(|e| e.to_string())?;
            let hash = crypto::hex(&crypto::sha256(bytes));
            let create = if large {
                r"
 $block=New-Object byte[] (1024*1024)
 for ($i=0;$i -lt $block.Length;$i++) { $block[$i]=$i % 251 }
 $out=[IO.File]::Create($desktop+'\'+$return)
 try { for ($i=0;$i -lt 256;$i++) { $out.Write($block,0,$block.Length) } } finally { $out.Dispose() }
"
            } else {
                "[IO.File]::WriteAllText($desktop+'\\'+$return,\"Copied from Windows through FNRDP.`r`n\",(New-Object Text.UTF8Encoding($false)))"
            };
            let script = include_str!("../tests/fixtures/file-roundtrip.ps1")
                .replace("@NAME@", &name)
                .replace("@DROP@", &drop)
                .replace("@RETURN@", &incoming)
                .replace("@HASH@", &hash)
                .replace("@CREATE_RETURN@", create);
            J::obj([
                ("name", name.into()),
                ("drop", drop.into()),
                ("incoming", incoming.into()),
                ("script", script.into()),
                ("size", (if large { 256 * 1024 * 1024 } else { 36 }).into()),
                (
                    "expected",
                    if large {
                        "0c5ebcf5cb0e4611da9ecf2adf97f248001e00ed6c0bd75a3a44a33ff26d3612".into()
                    } else {
                        crypto::hex(&crypto::sha256(b"Copied from Windows through FNRDP.\r\n"))
                            .into()
                    },
                ),
            ])
        }
        "copy" => {
            let result = std::process::Command::new(program(&["kioclient6", "kioclient"])?)
                .args([
                    "copy",
                    request["source"].str(),
                    request["destination"].str(),
                ])
                .spawn()
                .map_err(|e| e.to_string())?;
            J::obj([("pid", (result.id() as i64).into())])
        }
        "start" => {
            let name = request["name"].str();
            if !["dolphin", "ydotool", "spectacle"].contains(&name) {
                return Err("Unknown integration application.".into());
            }
            let child = std::process::Command::new(program(&[name])?)
                .args(request["args"].arr().iter().map(J::str))
                .spawn()
                .map_err(|e| e.to_string())?;
            J::obj([("pid", (child.id() as i64).into())])
        }
        "env" => std::env::var(request["name"].str())
            .unwrap_or_default()
            .into(),
        _ => return Err("Unknown integration tool operation.".into()),
    };
    Ok(J::obj([("value", value)]))
}

fn program(names: &[&str]) -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let search = std::env::var_os("PATH").unwrap_or_default();
    for name in names {
        for dir in std::env::split_paths(&search) {
            let path = dir.join(name);
            if fs::metadata(&path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            {
                return Ok(path);
            }
        }
    }
    Err(format!(
        "Integration utility not found: {}",
        names.join(" or ")
    ))
}

pub fn file_url(path: &Path) -> String {
    use std::fmt::Write;
    let mut s = String::from("file://");
    for &b in path.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            write!(s, "%{b:02X}").unwrap();
        }
    }
    s
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_profile_paths_escape_reserved_and_unicode_characters() {
        assert_eq!(
            file_url(Path::new("/tmp/profile # café.rdp")),
            "file:///tmp/profile%20%23%20caf%C3%A9.rdp"
        );
    }
}
