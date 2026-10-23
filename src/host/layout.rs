//! Persist physical output state before changing it, including crash recovery.
use crate::json::J;
use std::{
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    process::Command,
};
fn path() -> PathBuf {
    if let Some(state) = std::env::var_os("FNRDP_HOST_STATE") {
        return PathBuf::from(state).join("layout.json");
    }
    let state = PathBuf::from(format!(
        "/var/lib/fnrdp-host-{}",
        std::env::var("USER").unwrap_or_default()
    ));
    if state.is_dir() {
        return state.join("layout.json");
    }
    legacy_path()
}
fn legacy_path() -> PathBuf {
    PathBuf::from(std::env::var("FNRDP_HOST_RUNTIME").unwrap_or_else(|_| {
        format!(
            "/run/fnrdp-host-{}",
            std::env::var("USER").unwrap_or_default()
        )
    }))
    .join("layout.json")
}
pub(super) fn remote_icon_path() -> PathBuf {
    path().with_file_name("remote-icons.json")
}
pub fn outputs() -> Result<J, String> {
    super::desktop::outputs::snapshot()
}
pub fn refresh_status(rates: &[(String, f64)], preferences: Option<&J>) -> J {
    let requested = preferences.map(|p| p["monitors"].arr()).unwrap_or_default();
    J::Array(
        rates
            .iter()
            .enumerate()
            .map(|(index, (name, rate))| {
                let maximum = requested
                    .get(index)
                    .map(|m| m["refreshRate"].num())
                    .filter(|r| (24.0..=1000.0).contains(r))
                    .unwrap_or(60.0);
                J::obj([
                    ("name", name.clone().into()),
                    ("refreshRate", (*rate).into()),
                    ("maxRefreshRate", maximum.into()),
                ])
            })
            .collect(),
    )
}
pub fn restore() -> Result<(), String> {
    let result = restore_layout();
    super::notifications::restore();
    result
}
fn restore_layout() -> Result<(), String> {
    super::effects::restore();
    let path = path();
    let legacy = legacy_path();
    if path != legacy && !path.exists() && legacy.is_file() {
        let saved = J::parse(&std::fs::read(&legacy).map_err(|e| e.to_string())?)?;
        persist(&path, &saved)?;
        std::fs::remove_file(legacy).map_err(|e| e.to_string())?;
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let saved = J::parse(&bytes)?;
    super::panels::recover();
    // Inactive users cannot configure their DRM outputs. Keep the original
    // journal across remote reconnects until this account owns the console.
    if !super::session::owns_physical_console(super::auth::uid()) {
        return Ok(());
    }
    let current = match outputs() {
        Ok(current) => current,
        Err(e) => {
            eprintln!("Physical layout recovery deferred until a desktop is ready: {e}");
            return Ok(());
        }
    };
    let changes = current["outputs"]
        .arr()
        .iter()
        .filter_map(|now| {
            let name = now["name"].str();
            saved["outputs"]
                .arr()
                .iter()
                .find(|old| old["name"].str() == name)
                .map(|old| {
                    (
                        name.to_owned(),
                        old["enabled"].bool(),
                        old["pos"]["x"].int() as i32,
                        old["pos"]["y"].int() as i32,
                        Some(old["scale"].num()),
                        old["priority"].int() as u32,
                    )
                })
        })
        .collect::<Vec<_>>();
    // An inactive logind session temporarily loses its DRM outputs. Keep the
    // recovery journal until the physical seat is activated again.
    if changes.is_empty() && !saved["outputs"].arr().is_empty() {
        return Ok(());
    }
    super::desktop::outputs::apply_saved(&changes, Some(&saved))?;
    let native_names = changes
        .iter()
        .filter(|c| c.1)
        .map(|c| c.0.clone())
        .collect::<Vec<_>>();
    if !saved["plasmaIcons"].arr().is_empty() {
        let pending = path.with_file_name("desktop-icons.json");
        persist(
            &pending,
            &J::obj([
                ("desktops", saved["plasmaIcons"].clone()),
                (
                    "outputs",
                    J::Array(native_names.into_iter().map(J::String).collect()),
                ),
            ]),
        )?;
        // Icon-model readiness must never delay or reject a physical login.
        // A short-lived user helper owns the bounded UI refresh separately.
        let status = Command::new("/usr/bin/timeout")
            .args([
                "2",
                "/usr/bin/systemd-run",
                "--user",
                "--quiet",
                "--collect",
                "--unit=fnrdp-desktop-icon-recovery",
                "--property=RuntimeMaxSec=12s",
                "/usr/bin/fnrdp-host",
                "--recover-desktop-icons",
            ])
            .arg(&pending)
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err("Desktop icon restoration was deferred".into());
        }
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    Ok(())
}
fn persist(path: &std::path::Path, saved: &J) -> Result<(), String> {
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .custom_flags(0x20000)
        .open(&temporary)
        .map_err(|e| e.to_string())?;
    file.write_all(saved.encode().as_bytes())
        .map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(temporary, path).map_err(|e| e.to_string())
}
pub struct Layout {
    saved: J,
    active: bool,
    desired: std::cell::RefCell<Vec<super::desktop::outputs::Change>>,
    checked: std::cell::Cell<std::time::Instant>,
    remembered_scales: Vec<f64>,
    panels: std::cell::RefCell<super::panels::Mirrors>,
}
fn scale_preferences(document: &J) -> Vec<f64> {
    let values = document.arr();
    if values.len() > 8
        || values
            .iter()
            .any(|v| !matches!(v, J::Number(n) if (0.5..=4.0).contains(n)))
    {
        return Vec::new();
    }
    values.iter().map(J::num).collect()
}
fn load_scales() -> Vec<f64> {
    let mut bytes = Vec::new();
    std::fs::File::open(path().with_file_name("remote-scales.json"))
        .and_then(|file| file.take(512).read_to_end(&mut bytes))
        .ok()
        .and_then(|_| J::parse(&bytes).ok())
        .map_or_else(Vec::new, |value| scale_preferences(&value))
}
fn adopt_remote_scales(desired: &mut [super::desktop::outputs::Change], now: &J) -> bool {
    let scaled = desired.iter().any(|(name, enabled, _, _, scale, _)| {
        *enabled
            && now["outputs"].arr().iter().any(|o| {
                o["name"].str() == name
                    && (0.5..=4.0).contains(&o["scale"].num())
                    && scale.is_some_and(|old| (old - o["scale"].num()).abs() > 0.01)
            })
    });
    if scaled {
        for (name, enabled, x, y, scale, _) in desired {
            if !*enabled {
                continue;
            }
            if let Some(output) = now["outputs"]
                .arr()
                .iter()
                .find(|o| o["name"].str() == name && (0.5..=4.0).contains(&o["scale"].num()))
            {
                *scale = Some(output["scale"].num());
                *x = output["pos"]["x"].int() as i32;
                *y = output["pos"]["y"].int() as i32;
            }
        }
    }
    scaled
}
impl Layout {
    pub fn save() -> Result<Self, String> {
        restore()?;
        super::plasma::wait_for(&[])?;
        // KWin's scripting interface is an optional, isolated adapter. Keep it
        // alive after disconnect so the final removal of owned outputs also
        // recovers windows. It is inert for unrelated physical layout changes.
        let recovery = Command::new("/usr/bin/qdbus6")
            .args([
                "org.kde.KWin",
                "/Scripting",
                "org.kde.kwin.Scripting.isScriptLoaded",
                "fnrdp-window-recovery",
            ])
            .output();
        if !recovery
            .as_ref()
            .is_ok_and(|o| o.status.success() && o.stdout.starts_with(b"true"))
        {
            let loaded = Command::new("/usr/bin/qdbus6")
                .args([
                    "org.kde.KWin",
                    "/Scripting",
                    "org.kde.kwin.Scripting.loadDeclarativeScript",
                    "/usr/share/fnrdp/HostWindowRecovery.qml",
                    "fnrdp-window-recovery",
                ])
                .output();
            if loaded
                .as_ref()
                .is_ok_and(|o| o.status.success() && !o.stdout.starts_with(b"-"))
            {
                let _ = Command::new("/usr/bin/qdbus6")
                    .args(["org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting.start"])
                    .output();
            } else {
                eprintln!("Compositor window recovery adapter is unavailable");
            }
        }
        let p = path();
        let mut saved = match std::fs::read(&p) {
            Ok(bytes) => J::parse(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => outputs()?,
            Err(e) => return Err(e.to_string()),
        };
        if !saved.map().contains_key("plasmaIcons") {
            let mut document = saved.map();
            document.insert("plasmaIcons".into(), super::plasma::capture_positions()?);
            saved = J::Object(document);
        }
        persist(&p, &saved)?;
        super::effects::suspend();
        super::notifications::suspend();
        Ok(Self {
            saved,
            active: true,
            desired: Default::default(),
            checked: std::cell::Cell::new(std::time::Instant::now()),
            remembered_scales: load_scales(),
            panels: std::cell::RefCell::new(super::panels::Mirrors::new()),
        })
    }
    pub fn prepare_transition(&self) {
        self.remember_remote_icons();
        // Remove owned panels while their old screens and containments are
        // still alive. Reading a destroyed panel through Plasma's scripting
        // wrapper can dereference a dead KConfigGroup.
        self.panels.borrow_mut().finish();
    }
    fn remember_remote_icons(&self) {
        if self.desired.borrow().is_empty() {
            return;
        }
        let result = super::plasma::capture_positions().and_then(|snapshot| {
            if snapshot.arr().is_empty() {
                return Ok(());
            }
            persist(&remote_icon_path(), &snapshot)
        });
        if let Err(error) = result {
            eprintln!("Cannot save remote desktop icon positions: {error}");
        }
    }
    pub fn refresh_panels(&self) {
        self.panels.borrow_mut().configure(
            self.desired
                .borrow()
                .iter()
                .filter(|c| c.1)
                .map(|c| c.0.clone())
                .collect(),
        );
    }
    pub fn client_refresh(&self, layout: &J) -> Result<f64, String> {
        let names = self.desired.borrow();
        let names: Vec<_> = names.iter().filter(|c| c.1).collect();
        let monitors = layout["monitors"].arr();
        if names.len() != monitors.len() || monitors.is_empty() {
            return Err("Waiting for matching client monitor layout".into());
        }
        let requests = names
            .iter()
            .zip(monitors)
            .map(|(name, m)| {
                let rate = if m.has("refreshRate") {
                    m["refreshRate"].num()
                } else {
                    60.0
                };
                (
                    name.0.clone(),
                    m["width"].int() as u32,
                    m["height"].int() as u32,
                    rate,
                )
            })
            .collect::<Vec<_>>();
        let now = outputs()?;
        for (name, w, h, _) in &requests {
            if !now["outputs"].arr().iter().any(|o| {
                o["name"].str() == name
                    && o["modes"].arr().iter().any(|m| {
                        m["size"]["width"].int() == i64::from(*w)
                            && m["size"]["height"].int() == i64::from(*h)
                    })
            }) {
                return Err("Waiting for matching client monitor dimensions".into());
            }
        }
        super::desktop::outputs::refresh_rates(&requests)?;
        Ok(requests.iter().map(|r| r.3).fold(24.0, f64::max))
    }
    pub fn current_refresh(&self) -> Result<Vec<(String, f64)>, String> {
        let now = outputs()?;
        self.desired
            .borrow()
            .iter()
            .filter(|c| c.1)
            .map(|change| {
                let o = now["outputs"]
                    .arr()
                    .iter()
                    .find(|o| o["name"].str() == change.0)
                    .ok_or("Remote display is not ready")?;
                let m = o["modes"]
                    .arr()
                    .iter()
                    .find(|m| m["id"].str() == o["currentModeId"].str())
                    .ok_or("Remote display mode is not ready")?;
                Ok((change.0.clone(), m["refreshRate"].num()))
            })
            .collect()
    }
    pub fn activate(&self, monitors: &[(String, i32, i32)]) -> Result<(), String> {
        let now = outputs()?;
        let mut changes = Vec::new();
        let scales = self
            .desired
            .borrow()
            .iter()
            .filter(|c| c.1)
            .map(|c| c.4.unwrap_or(1.0))
            .collect::<Vec<_>>();
        let created = now["outputs"]
            .arr()
            .iter()
            .filter(|o| {
                monitors.iter().any(|(requested, _, _)| {
                    o["name"].str() == requested
                        || o["name"].str() == format!("Virtual-{requested}")
                })
            })
            .collect::<Vec<_>>();
        if created.len() != monitors.len() {
            return Err("KWin did not register the requested virtual outputs".into());
        }
        // Keep physical outputs until Plasma has registered the replacement
        // desktop views. Cold startup otherwise leaves FolderView referring
        // to the output that disappeared before its model finished loading.
        super::plasma::wait_for(
            &created
                .iter()
                .map(|o| o["name"].str().to_owned())
                .collect::<Vec<_>>(),
        )?;
        for (i, (requested, x, y)) in monitors.iter().enumerate() {
            let output = created
                .iter()
                .find(|o| {
                    o["name"].str() == format!("Virtual-{requested}")
                        || o["name"].str() == requested
                })
                .ok_or("A virtual output identity changed")?;
            let name = output["name"].str();
            let left = monitors.iter().map(|m| m.1).min().unwrap_or(0);
            let top = monitors.iter().map(|m| m.2).min().unwrap_or(0);
            changes.push((
                name.to_owned(),
                true,
                *x - left,
                *y - top,
                Some(
                    scales
                        .get(i)
                        .or_else(|| self.remembered_scales.get(i))
                        .copied()
                        .unwrap_or(1.0),
                ),
                (i + 1) as u32,
            ));
        }
        for output in self.saved["outputs"].arr() {
            if output["enabled"].bool() {
                let name = output["name"].str();
                changes.push((name.to_owned(), false, 0, 0, None, 0));
            }
        }
        // KWin 6.8 virtual outputs cannot be disabled. The owning screencast
        // removes them when the previous Desktop is dropped after replacement.
        let available = changes
            .iter()
            .filter(|(name, _, _, _, _, _)| {
                now["outputs"].arr().iter().any(|o| o["name"].str() == name)
            })
            .cloned()
            .collect::<Vec<_>>();
        // Output creation can race KScreen's own hotplug configuration. Each
        // apply enumerates fresh Wayland objects; retry briefly without ever
        // accepting a failed transaction as our new desired layout.
        for attempt in 0..3 {
            match super::desktop::outputs::apply(&available) {
                Ok(()) => break,
                Err(error) if attempt == 2 => return Err(error),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
        self.panels.borrow_mut().configure(
            changes
                .iter()
                .filter(|c| c.1)
                .map(|c| c.0.clone())
                .collect(),
        );
        self.desired.replace(changes);
        Ok(())
    }
    pub fn pointer_regions(
        &self,
        topology: &[(i32, i32, u32, u32)],
    ) -> Vec<super::input::PointerRegion> {
        let left = topology.iter().map(|m| m.0).min().unwrap_or(0);
        let top = topology.iter().map(|m| m.1).min().unwrap_or(0);
        self.desired
            .borrow()
            .iter()
            .filter(|c| c.1)
            .zip(topology)
            .map(|(c, m)| super::input::PointerRegion {
                pixels: (m.0 - left, m.1 - top, m.2, m.3),
                logical: (c.2, c.3),
                scale: c.4.unwrap_or(1.0),
            })
            .collect()
    }
    pub fn maintain(&self) -> Result<bool, String> {
        if self.checked.get().elapsed() < std::time::Duration::from_secs(1) {
            return Ok(false);
        }
        self.checked.set(std::time::Instant::now());
        self.panels.borrow_mut().poll();
        let mut desired = self.desired.borrow_mut();
        if desired.is_empty() {
            return Ok(false);
        }
        let now = outputs()?;
        // A scale selected inside the remote desktop is a user preference,
        // not compositor damage. Keep it, including any adjusted positions,
        // while retaining the physical-output disable/ownership protections.
        if adopt_remote_scales(&mut desired, &now) {
            // Only deliberate remote scale changes write this per-account
            // preference. Physical geometry/ownership is never restored from it.
            let values = J::Array(
                desired
                    .iter()
                    .filter(|c| c.1)
                    .map(|c| J::Number(c.4.unwrap_or(1.0)))
                    .collect(),
            );
            if let Err(error) = persist(&path().with_file_name("remote-scales.json"), &values) {
                eprintln!("Cannot remember the remote display scale: {error}");
            }
        }
        let mismatch = desired.iter().any(|(name, enabled, x, y, scale, _)| {
            now["outputs"]
                .arr()
                .iter()
                .find(|o| o["name"].str() == name)
                .map_or(*enabled, |o| {
                    o["enabled"].bool() != *enabled
                        || (*enabled
                            && (o["pos"]["x"].int() != i64::from(*x)
                                || o["pos"]["y"].int() != i64::from(*y)
                                || scale.is_some_and(|s| (o["scale"].num() - s).abs() > 0.01)))
                })
        });
        if mismatch {
            let available = desired
                .iter()
                .filter(|(name, _, _, _, _, _)| {
                    now["outputs"].arr().iter().any(|o| o["name"].str() == name)
                })
                .cloned()
                .collect::<Vec<_>>();
            super::desktop::outputs::apply(&available)?;
            eprintln!("Remote output layout restored after compositor reconfiguration");
        }
        Ok(true)
    }
}
impl Drop for Layout {
    fn drop(&mut self) {
        if self.active {
            self.remember_remote_icons();
            self.panels.borrow_mut().finish();
            if let Err(e) = restore() {
                eprintln!("Physical layout restoration needs attention: {e}");
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_scaling_keeps_adjusted_positions_but_never_adopts_physical_outputs() {
        let mut desired = vec![
            ("Virtual-FNRDP-a".into(), true, 0, 0, Some(1.0), 1),
            ("Virtual-FNRDP-b".into(), true, 1920, 0, Some(1.0), 2),
            ("DP-1".into(), false, 0, 0, None, 0),
        ];
        let now = J::parse(
            br#"{"outputs":[
            {"name":"Virtual-FNRDP-a","scale":1.5,"pos":{"x":0,"y":0}},
            {"name":"Virtual-FNRDP-b","scale":1.25,"pos":{"x":1280,"y":-40}},
            {"name":"DP-1","enabled":true,"scale":2,"pos":{"x":500,"y":0}}
        ]}"#,
        )
        .unwrap();
        adopt_remote_scales(&mut desired, &now);
        assert_eq!(desired[0].4, Some(1.5));
        assert_eq!(
            (desired[1].2, desired[1].3, desired[1].4),
            (1280, -40, Some(1.25))
        );
        assert_eq!(desired[2], ("DP-1".into(), false, 0, 0, None, 0));
        let layout = Layout {
            saved: J::Null,
            active: false,
            desired: std::cell::RefCell::new(desired),
            checked: std::cell::Cell::new(std::time::Instant::now()),
            remembered_scales: Vec::new(),
            panels: std::cell::RefCell::new(super::super::panels::Mirrors::new()),
        };
        let regions = layout.pointer_regions(&[(-1920, 0, 1920, 1080), (0, 0, 1280, 800)]);
        assert_eq!(regions[0].pixels, (0, 0, 1920, 1080));
        assert_eq!(regions[1].logical, (1280, -40));
        let mut desired = layout.desired.borrow_mut();
        let bad = J::parse(
            br#"{"outputs":[{"name":"Virtual-FNRDP-a","scale":0,"pos":{"x":100,"y":20}}]}"#,
        )
        .unwrap();
        adopt_remote_scales(&mut desired, &bad);
        assert_eq!((desired[0].2, desired[0].4), (0, Some(1.5)));
    }
    #[test]
    fn remembered_remote_scales_are_bounded_and_contain_no_output_ownership() {
        assert_eq!(
            scale_preferences(&J::parse(b"[1.5,1.25,2]").unwrap()),
            vec![1.5, 1.25, 2.0]
        );
        for input in [
            b"[0]".as_slice(),
            b"[5]",
            b"[1,null]",
            b"[1,1,1,1,1,1,1,1,1]",
            b"{\"outputs\":[{\"enabled\":true}]}",
        ] {
            assert!(scale_preferences(&J::parse(input).unwrap()).is_empty());
        }
    }
    #[test]
    fn each_display_retains_its_client_maximum_when_a_lower_mode_is_selected() {
        let requested =
            J::parse(br#"{"monitors":[{"refreshRate":169.83},{"refreshRate":74.97}]}"#).unwrap();
        let status = refresh_status(
            &[("primary".into(), 60.0), ("secondary".into(), 74.97)],
            Some(&requested),
        );
        assert_eq!(status.arr()[0]["refreshRate"].num(), 60.0);
        assert_eq!(status.arr()[0]["maxRefreshRate"].num(), 169.83);
        assert_eq!(status.arr()[1]["maxRefreshRate"].num(), 74.97);
        assert_eq!(
            refresh_status(&[("legacy".into(), 60.0)], None).arr()[0]["maxRefreshRate"].num(),
            60.0
        );
    }
}
