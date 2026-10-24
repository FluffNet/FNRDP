//! Files arrive first; a tiny QML layer surface supplies a valid Wayland drag serial.
use super::desktop::Desktop;
use std::{
    io::Read,
    os::fd::AsRawFd,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn fcntl(fd: i32, command: i32, ...) -> i32;
}
enum Stage {
    Window,
    Started,
    Move(Instant),
    Release(Instant),
    Finished,
    Paste(Instant),
}
pub struct Relay {
    child: Option<Child>,
    errors: Box<dyn Read + Send>,
    uris: Vec<u8>,
    buffer: String,
    point: (u16, u16),
    stage: Stage,
    started: Instant,
    pressed: bool,
}
impl Relay {
    pub fn start(point: (i32, i32), uris: &[u8], width: u32, height: u32) -> Result<Self, String> {
        let urls = valid_urls(point, uris, width, height)?;
        let source = std::env::var("FNRDP_DROP_RELAY_QML")
            .unwrap_or_else(|_| "/usr/share/fnrdp/HostDropRelay.qml".into());
        let mut child = Command::new("/usr/lib/qt6/bin/qml")
            .arg(source)
            .arg("--")
            .arg("--fnrdp-uris")
            .args(urls)
            .env("QT_QPA_PLATFORM", "wayland")
            .env("WAYLAND_DISPLAY", super::desktop::wayland_socket()?)
            .env("QT_FORCE_STDERR_LOGGING", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let errors = child
            .stderr
            .take()
            .ok_or("Cannot monitor native drag source")?;
        if unsafe { fcntl(errors.as_raw_fd(), 4, 0x800) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Cannot monitor native drag source".into());
        }
        Ok(Self {
            child: Some(child),
            errors: Box::new(errors),
            uris: uris.to_vec(),
            buffer: String::new(),
            point: (point.0 as u16, point.1 as u16),
            stage: Stage::Window,
            started: Instant::now(),
            pressed: false,
        })
    }
    pub fn paste(
        point: (i32, i32),
        uris: &[u8],
        width: u32,
        height: u32,
        desktop: &Desktop,
    ) -> Result<Self, String> {
        valid_urls(point, uris, width, height)?;
        let mut relay = Self {
            child: None,
            errors: Box::new(std::io::empty()),
            uris: uris.to_vec(),
            buffer: String::new(),
            point: (point.0 as u16, point.1 as u16),
            stage: Stage::Window,
            started: Instant::now(),
            pressed: false,
        };
        relay.begin_paste(desktop);
        Ok(relay)
    }
    pub fn pending_paste(&self) -> Option<&[u8]> {
        matches!(self.stage, Stage::Paste(_)).then_some(self.uris.as_slice())
    }
    fn begin_paste(&mut self, desktop: &Desktop) {
        self.cancel(desktop);
        desktop.mouse(0x0800, self.point.0, self.point.1);
        desktop.mouse(0x9000, self.point.0, self.point.1);
        desktop.mouse(0x1000, self.point.0, self.point.1);
        self.stage = Stage::Paste(Instant::now() + Duration::from_millis(180));
    }
    /// A rejected native file drop falls back once to Paste at the same target.
    pub fn poll(&mut self, desktop: &mut Desktop, files_current: bool) -> bool {
        let mut bytes = [0u8; 2048];
        while let Ok(n) = self.errors.read(&mut bytes) {
            if n == 0 {
                break;
            }
            self.buffer.push_str(&String::from_utf8_lossy(&bytes[..n]));
            if self.buffer.len() > 16384 {
                self.begin_paste(desktop);
                return true;
            }
        }
        while let Some(end) = self.buffer.find('\n') {
            let line = self.buffer[..end].to_owned();
            self.buffer.drain(..=end);
            if std::env::var_os("FNRDP_TRACE").is_some() && line.contains("FNRDP_DROP_") {
                eprintln!("Native relay: {line}");
            }
            if let Some(at) = line.find("FNRDP_DROP_READY ") {
                if matches!(self.stage, Stage::Window) {
                    let pos = line[at + 17..]
                        .split_whitespace()
                        .filter_map(|v| v.parse::<i32>().ok())
                        .collect::<Vec<_>>();
                    if pos.len() != 2 {
                        self.begin_paste(desktop);
                        return true;
                    }
                    let (x, y) = (pos[0] - desktop.origin.0, pos[1] - desktop.origin.1);
                    if std::env::var_os("FNRDP_TRACE").is_some() {
                        eprintln!(
                            "Native relay source {x},{y}; destination {},{}",
                            self.point.0, self.point.1
                        );
                    }
                    if !(0..=65535).contains(&x) || !(0..=65535).contains(&y) {
                        self.begin_paste(desktop);
                        return true;
                    }
                    desktop.mouse(0x0800, x as u16, y as u16);
                    desktop.mouse(0x9000, x as u16, y as u16);
                    self.pressed = true;
                    self.stage = Stage::Started;
                }
            } else if line.contains("FNRDP_DROP_STARTED") && matches!(self.stage, Stage::Started) {
                self.stage = Stage::Move(Instant::now() + Duration::from_millis(180));
            } else if let Some(at) = line.find("FNRDP_DROP_FINISHED ") {
                let accepted = line[at + 20..].trim() == "1";
                eprintln!(
                    "Native file drop {}",
                    if accepted {
                        "accepted"
                    } else {
                        "not accepted by the target application"
                    }
                );
                self.cancel(desktop);
                if accepted {
                    return false;
                }
                self.begin_paste(desktop);
                return true;
            }
        }
        match self.stage {
            Stage::Move(at) if Instant::now() >= at => {
                desktop.mouse(0x0800, self.point.0, self.point.1);
                self.stage = Stage::Release(Instant::now() + Duration::from_millis(500));
            }
            Stage::Release(at) if Instant::now() >= at => {
                desktop.mouse(0x1000, self.point.0, self.point.1);
                self.pressed = false;
                self.stage = Stage::Finished;
            }
            Stage::Paste(at) => {
                if !files_current {
                    eprintln!("Native paste fallback cancelled: the clipboard selection changed");
                    return false;
                }
                if Instant::now() >= at {
                    desktop.key(29, true);
                    desktop.key(47, true);
                    desktop.key(47, false);
                    desktop.key(29, false);
                    eprintln!("Native file drop: pasted into the target after drop rejection");
                    return false;
                }
                return true;
            }
            _ => {}
        }
        if self.started.elapsed() > Duration::from_secs(8)
            || self
                .child
                .as_mut()
                .is_some_and(|child| child.try_wait().ok().flatten().is_some())
        {
            self.begin_paste(desktop);
            true
        } else {
            true
        }
    }
    pub fn cancel(&mut self, desktop: &Desktop) {
        if self.pressed {
            desktop.mouse(0x1000, self.point.0, self.point.1);
            self.pressed = false;
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn valid_urls(
    point: (i32, i32),
    uris: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<&str>, String> {
    if point.0 < 0 || point.1 < 0 || point.0 as u32 >= width || point.1 as u32 >= height {
        return Err("Invalid native drop position".into());
    }
    let uris = std::str::from_utf8(uris).map_err(|_| "Invalid transferred file URLs")?;
    let urls = uris
        .lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if urls.is_empty() || urls.iter().any(|u| !u.starts_with("file:///")) {
        return Err("Native drops require transferred local files".into());
    }
    Ok(urls)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paste_fallback_requires_a_real_file_offer_and_valid_drop_position() {
        assert!(valid_urls((10, 10), b"file:///tmp/archive.7z\r\n", 100, 100).is_ok());
        assert!(valid_urls((-1, 10), b"file:///tmp/a", 100, 100).is_err());
        assert!(valid_urls((100, 10), b"file:///tmp/a", 100, 100).is_err());
        assert!(valid_urls((10, 10), b"", 100, 100).is_err());
        assert!(valid_urls((10, 10), b"https://example.invalid/file", 100, 100).is_err());
    }
}
