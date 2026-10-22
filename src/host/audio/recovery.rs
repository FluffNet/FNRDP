//! Recover only FNRDP-owned audio objects after a killed host process.
use super::*;
use std::{fs, os::unix::fs::OpenOptionsExt, path::PathBuf};
fn journal(output: bool) -> Option<PathBuf> {
    std::env::var_os("FNRDP_HOST_STATE").map(|root| {
        PathBuf::from(root).join(if output {
            "audio-output.json"
        } else {
            "audio-input.json"
        })
    })
}
fn owned(name: &str) -> Option<u32> {
    let rest = name.strip_prefix("fnrdp_")?;
    let (pid, kind) = rest.split_once('_')?;
    if !matches!(kind, "output" | "input" | "input_sink")
        && !kind
            .strip_prefix("mic_")
            .or_else(|| kind.strip_prefix("spk_"))
            .is_some_and(|s| s.parse::<u32>().is_ok_and(|id| id > 0))
    {
        return None;
    }
    pid.parse().ok().filter(|pid| *pid > 0)
}
fn stale(name: &str) -> bool {
    owned(name).is_some_and(|pid| {
        pid == std::process::id() || !std::path::Path::new(&format!("/proc/{pid}")).exists()
    })
}
fn module_name(module: &J) -> Option<&str> {
    if !matches!(
        module["name"].str(),
        "module-null-sink" | "module-remap-source" | "module-pipe-source"
    ) {
        return None;
    }
    module["argument"]
        .str()
        .split_whitespace()
        .find_map(|arg| {
            arg.strip_prefix("sink_name=")
                .or_else(|| arg.strip_prefix("source_name="))
        })
        .filter(|name| owned(name).is_some())
}
fn parse_modules(text: &str) -> Vec<J> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            let index = fields.next()?.parse::<u32>().ok()?;
            Some(J::obj([
                ("index", (index as i64).into()),
                ("name", fields.next()?.into()),
                ("argument", fields.next()?.into()),
            ]))
        })
        .collect()
}
fn modules() -> Result<Vec<J>, String> {
    // pactl's JSON module listing omits indices on PipeWire. The short
    // listing includes the server's actual module handle on both servers.
    Ok(parse_modules(&pulse(&["list", "short", "modules"])?))
}
pub(super) fn unload_owned(id: &str, name: &str) {
    let Ok(modules) = modules() else {
        return;
    };
    for module in &modules {
        if module["index"].int().to_string() == id
            && module_name(module).is_some_and(|n| n == name || n == format!("{name}_sink"))
        {
            let _ = pulse(&["unload-module", id]);
        }
    }
}
fn remove_pipe(name: &str) {
    use std::os::unix::fs::FileTypeExt;
    let Some(pid) = owned(name) else {
        return;
    };
    let Some(runtime) = std::env::var_os("FNRDP_HOST_RUNTIME") else {
        return;
    };
    let file = if name.ends_with("_input") {
        format!("audio-input-{pid}.pipe")
    } else if let Some((_, id)) = name.rsplit_once("_mic_") {
        format!("audio-mic-{pid}-{id}.pipe")
    } else {
        return;
    };
    let path = PathBuf::from(runtime).join(file);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_fifo()) {
        let _ = fs::remove_file(path);
    }
}
pub(super) fn save(devices: &Devices) -> Result<(), String> {
    save_default(devices.output, &devices.name, &devices.previous)
}
pub(super) fn save_default(output: bool, name: &str, previous: &str) -> Result<(), String> {
    let Some(path) = journal(output) else {
        return Ok(());
    };
    let temporary = path.with_extension("tmp");
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(0x20000)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    file.write_all(
        J::obj([("name", name.into()), ("previous", previous.into())])
            .encode()
            .as_bytes(),
    )
    .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    fs::rename(temporary, path).map_err(|e| e.to_string())
}
pub(super) fn forget(devices: &Devices) {
    if let Some(path) = journal(devices.output) {
        if fs::read(&path)
            .ok()
            .and_then(|b| J::parse(&b).ok())
            .is_some_and(|j| j["name"].str() == devices.name)
        {
            let _ = fs::remove_file(path);
        }
    }
}
pub fn recover() -> Result<(), String> {
    let modules = modules()?;
    for output in [false, true] {
        let Some(path) = journal(output) else {
            continue;
        };
        let Some(j) = fs::read(&path).ok().and_then(|b| J::parse(&b).ok()) else {
            continue;
        };
        let name = j["name"].str();
        if !stale(name) {
            continue;
        }
        let previous = j["previous"].str();
        if !previous.starts_with('-')
            && !previous.chars().any(char::is_control)
            && !previous.is_empty()
            && pulse(&[if output {
                "get-default-sink"
            } else {
                "get-default-source"
            }])
            .is_ok_and(|current| current == name)
        {
            let _ = pulse(&[
                if output {
                    "set-default-sink"
                } else {
                    "set-default-source"
                },
                previous,
            ]);
        }
        let _ = fs::remove_file(path);
    }
    // Remove sources first so none retain a reference to an old monitor sink.
    for kind in [
        "module-pipe-source",
        "module-remap-source",
        "module-null-sink",
    ] {
        for module in &modules {
            if module["name"].str() == kind && module_name(module).is_some_and(stale) {
                let _ = pulse(&["unload-module", &module["index"].int().to_string()]);
                if kind == "module-pipe-source" {
                    remove_pipe(module_name(module).unwrap());
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pipewire_short_listing_retains_module_handles() {
        let modules = parse_modules(
            "536870930\tmodule-remap-source\tmaster=x.monitor source_name=fnrdp_123_input\t\ninvalid\tmodule-null-sink\tsink_name=fnrdp_123_output\t",
        );
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0]["index"].int(), 536870930);
        assert_eq!(module_name(&modules[0]), Some("fnrdp_123_input"));
    }
    #[test]
    fn recovery_never_owns_unrelated_audio_modules() {
        assert_eq!(owned("fnrdp_123_output"), Some(123));
        assert_eq!(owned("fnrdp_123_input_sink"), Some(123));
        for name in [
            "other_123_output",
            "fnrdp_0_output",
            "fnrdp_123_speakers",
            "fnrdp_bad_input",
        ] {
            assert!(owned(name).is_none());
        }
        assert!(
            module_name(&J::obj([
                ("name", "module-loopback".into()),
                ("argument", "sink_name=fnrdp_123_output".into())
            ]))
            .is_none()
        );
    }
}
