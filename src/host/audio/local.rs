//! One bounded health check after authenticated physical takeover. Never poll
//! an idle desktop or reset audio merely because an RDP connection ended.
use super::*;
use std::{process::ExitStatus, thread, time::Duration};

#[derive(Debug, PartialEq)]
enum Outcome {
    Healthy,
    PolicyRestarted,
    PulseRestarted,
    GraphRestarted,
    Skipped,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Services {
    Policy,
    Pulse,
    Graph,
}
trait Backend {
    fn local(&mut self) -> bool;
    fn probe(&mut self) -> bool;
    fn restart(&mut self, services: Services) -> Result<(), String>;
}
fn recover(backend: &mut impl Backend) -> Result<Outcome, String> {
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    if backend.probe() {
        return Ok(Outcome::Healthy);
    }
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    // Re-enumerate hardware without disconnecting application audio clients.
    // Restarting pipewire-pulse first can strand an existing Firefox stream.
    backend.restart(Services::Policy)?;
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    if backend.probe() {
        return Ok(Outcome::PolicyRestarted);
    }
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    backend.restart(Services::Pulse)?;
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    if backend.probe() {
        return Ok(Outcome::PulseRestarted);
    }
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    backend.restart(Services::Graph)?;
    if !backend.local() {
        return Ok(Outcome::Skipped);
    }
    if backend.probe() {
        Ok(Outcome::GraphRestarted)
    } else {
        Err("Physical audio did not recover after the bounded service restart".into())
    }
}

enum Failure {
    Timeout,
    Other(String),
}
fn wait(child: &mut Child, timeout: Duration) -> Result<ExitStatus, Failure> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Timeout);
            }
            Err(error) => return Err(Failure::Other(error.to_string())),
        }
    }
}
fn command(command: &mut Command, timeout: Duration) -> Result<(), Failure> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Failure::Other(e.to_string()))?;
    match wait(&mut child, timeout)? {
        status if status.success() => Ok(()),
        status => Err(Failure::Other(format!(
            "Audio service command exited with {status}"
        ))),
    }
}
fn failure(error: Failure) -> String {
    match error {
        Failure::Timeout => "Audio service command timed out".into(),
        Failure::Other(error) => error,
    }
}
struct System;
fn playback_output_available() -> bool {
    pulse(&["get-default-sink"]).is_ok_and(|name| {
        !name.is_empty() && name != "auto_null" && !name.starts_with("fnrdp_")
    })
}
impl Backend for System {
    fn local(&mut self) -> bool {
        let Some(runtime) = std::env::var_os("FNRDP_HOST_RUNTIME") else {
            return false;
        };
        std::path::Path::new(&runtime).is_dir()
            && !std::path::Path::new(&runtime).join("active").exists()
            && crate::host::session::owns_physical_console(crate::host::auth::uid())
    }
    fn probe(&mut self) -> bool {
        // A successful stream to the dummy/retiring RDP output does not prove
        // that the physical desktop has its hardware back.
        if !playback_output_available() {
            return false;
        }
        // A successful pactl info is insufficient: stream creation/draining may
        // still be stuck. Play 20 ms of silence through the actual default sink.
        // 3840 bytes fit PIPE_BUF; writing cannot wait for a stalled server.
        let Ok(mut child) = Command::new("/usr/bin/paplay")
            .args([
                "--raw",
                "--format=s16le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=20",
                "--client-name=FNRDP",
                "--stream-name=Physical audio recovery check",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        let written = child
            .stdin
            .take()
            .is_some_and(|mut input| input.write_all(&[0; 3840]).is_ok());
        matches!(wait(&mut child, Duration::from_secs(2)), Ok(status) if written && status.success())
    }
    fn restart(&mut self, services: Services) -> Result<(), String> {
        let units: &[&str] = match services {
            Services::Policy => &["wireplumber.service"],
            Services::Pulse => &["pipewire-pulse.service"],
            Services::Graph => &["pipewire.service", "wireplumber.service", "pipewire-pulse.service"],
        };
        if !self.local() {
            return Err("Physical audio recovery cancelled after the seat changed".into());
        }
        eprintln!(
            "Physical audio probe failed; restarting this user's {}",
            match services {
                Services::Policy => "WirePlumber hardware and routing manager",
                Services::Pulse => "PipeWire PulseAudio service",
                Services::Graph => "PipeWire audio services",
            }
        );
        match command(
            Command::new("/usr/bin/systemctl")
                .args(["--user", "restart"])
                .args(units),
            Duration::from_secs(3),
        ) {
            Ok(()) => {
                // Unit startup can finish before ALSA discovery. Do not mistake
                // that short gap for a broken application audio server.
                if services == Services::Policy {
                    let started = Instant::now();
                    while self.local() && !playback_output_available()
                        && started.elapsed() < Duration::from_secs(3)
                    {
                        thread::sleep(Duration::from_millis(100));
                    }
                }
                Ok(())
            }
            Err(Failure::Timeout) if self.local() => {
                // A daemon with a blocked shutdown must not keep the user in a
                // 90-second stop job. Target only these fixed user units.
                command(
                    Command::new("/usr/bin/systemctl")
                        .args(["--user", "kill", "--kill-whom=main", "--signal=KILL"])
                        .args(units),
                    Duration::from_secs(2),
                )
                .map_err(failure)?;
                command(
                    Command::new("/usr/bin/systemctl")
                        .args(["--user", "restart", "--no-block"])
                        .args(units),
                    Duration::from_secs(2),
                )
                .map_err(failure)
            }
            Err(error) => Err(failure(error)),
        }
    }
}
pub fn run() -> Result<(), String> {
    if crate::host::auth::uid() < 1000 {
        return Err("Run local audio recovery as the desktop account".into());
    }
    if !std::path::Path::new("/usr/bin/paplay").is_file() {
        return Err("Cannot verify physical audio: the system playback tool is missing".into());
    }
    let mut system = System;
    // The helper starts from the authenticated PAM handoff before PLM switches
    // VTs. Require a stable physical desktop; do not delay PAM or the greeter.
    let started = Instant::now();
    let mut active_at = None;
    while started.elapsed() < Duration::from_secs(10) {
        if system.local() {
            if active_at.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(1) {
                break;
            }
        } else {
            active_at = None;
        }
        thread::sleep(Duration::from_millis(100));
    }
    if active_at.is_none_or(|since| since.elapsed() < Duration::from_secs(1)) {
        return Ok(());
    }
    // PulseAudio-only systems retain their normal lifecycle. Recovery here is
    // explicitly for the system-provided PipeWire user services.
    if command(
        Command::new("/usr/bin/systemctl").args([
            "--user",
            "is-active",
            "--quiet",
            "pipewire.service",
        ]),
        Duration::from_secs(1),
    )
    .is_err()
    {
        return Ok(());
    }
    if let Err(error) = super::routes::restore(|| system.local(), false) {
        eprintln!("Native audio routing recovery: {error}");
    }
    let outcome = recover(&mut system)?;
    // Keep the original routes pending through every health check/restart.
    // Commit them only after playback works, including the no-restart case.
    if outcome != Outcome::Skipped
        && let Err(error) = super::routes::restore(|| system.local(), true)
    {
        eprintln!("Native audio routing after service recovery: {error}");
    }
    match outcome {
        Outcome::Healthy => eprintln!("Physical audio stream verified; no service restart needed"),
        Outcome::PolicyRestarted => {
            eprintln!("Physical audio recovered after refreshing WirePlumber; application audio connections retained")
        }
        Outcome::PulseRestarted => {
            eprintln!("Physical audio recovered after restarting the PulseAudio service")
        }
        Outcome::GraphRestarted => {
            eprintln!("Physical audio recovered after restarting PipeWire audio services")
        }
        Outcome::Skipped => eprintln!("Physical audio recovery skipped after the seat changed"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    struct Fake {
        seats: VecDeque<bool>,
        probes: VecDeque<bool>,
        restarts: Vec<Services>,
    }
    impl Backend for Fake {
        fn local(&mut self) -> bool {
            self.seats.pop_front().unwrap_or(true)
        }
        fn probe(&mut self) -> bool {
            self.probes.pop_front().unwrap()
        }
        fn restart(&mut self, services: Services) -> Result<(), String> {
            self.restarts.push(services);
            Ok(())
        }
    }
    fn fake(probes: &[bool]) -> Fake {
        Fake {
            seats: VecDeque::new(),
            probes: probes.iter().copied().collect(),
            restarts: vec![],
        }
    }
    #[test]
    fn healthy_audio_is_never_restarted() {
        let mut backend = fake(&[true]);
        assert_eq!(recover(&mut backend), Ok(Outcome::Healthy));
        assert!(backend.restarts.is_empty());
    }
    #[test]
    fn refresh_hardware_policy_before_disconnecting_application_audio_clients() {
        let mut backend = fake(&[false, true]);
        assert_eq!(recover(&mut backend), Ok(Outcome::PolicyRestarted));
        assert_eq!(backend.restarts, [Services::Policy]);
        let mut backend = fake(&[false, false, true]);
        assert_eq!(recover(&mut backend), Ok(Outcome::PulseRestarted));
        assert_eq!(backend.restarts, [Services::Policy, Services::Pulse]);
        let mut backend = fake(&[false, false, false, true]);
        assert_eq!(recover(&mut backend), Ok(Outcome::GraphRestarted));
        assert_eq!(backend.restarts, [Services::Policy, Services::Pulse, Services::Graph]);
    }
    #[test]
    fn a_new_remote_connection_or_different_physical_user_cancels_recovery() {
        let mut backend = fake(&[false]);
        backend.seats = [true, false].into();
        assert_eq!(recover(&mut backend), Ok(Outcome::Skipped));
        assert!(backend.restarts.is_empty());
        let mut backend = fake(&[false, false]);
        backend.seats = [true, true, true, false].into();
        assert_eq!(recover(&mut backend), Ok(Outcome::Skipped));
        assert_eq!(backend.restarts, [Services::Policy]);
    }
    #[test]
    fn unrecoverable_audio_never_loops_or_restarts_repeatedly() {
        let mut backend = fake(&[false, false, false, false]);
        assert!(recover(&mut backend).is_err());
        assert_eq!(backend.restarts, [Services::Policy, Services::Pulse, Services::Graph]);
    }
}
