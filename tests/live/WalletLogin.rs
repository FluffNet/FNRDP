//! Live KWallet handoff fixture. Run as the VM desktop user. Password on stdin,
//! never argv/environment. This does not test account authentication; the RDP
//! login tests separately exercise the privileged broker's PAM checks.
use std::{
    io::{Read, Write},
    os::fd::OwnedFd,
    os::unix::net::UnixStream,
    process::{Command, Stdio},
    time::Duration,
};
fn main() {
    let user = std::env::var("USER").unwrap();
    let uid = Command::new("id").arg("-u").output().unwrap();
    let uid = String::from_utf8(uid.stdout).unwrap();
    let mut password = Vec::new();
    std::io::stdin()
        .take(4097)
        .read_to_end(&mut password)
        .unwrap();
    while matches!(password.last(), Some(b'\n' | b'\r')) {
        password.pop();
    }
    assert!((1..=4096).contains(&password.len()));
    let (mut socket, peer) = UnixStream::pair().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let input: OwnedFd = peer.try_clone().unwrap().into();
    let output: OwnedFd = peer.into();
    let mut child = Command::new("/usr/bin/timeout")
        .args([
            "--kill-after=1",
            "15",
            "/usr/bin/fnrdp-host",
            "--pam-session",
            &user,
            uid.trim(),
        ])
        .stdin(Stdio::from(input))
        .stdout(Stdio::from(output))
        .spawn()
        .unwrap();
    socket
        .write_all(&(password.len() as u32).to_le_bytes())
        .unwrap();
    socket.write_all(&password).unwrap();
    for byte in &mut password {
        unsafe {
            std::ptr::write_volatile(byte, 0);
        }
    }
    let mut reply = [0];
    socket.read_exact(&mut reply).unwrap();
    assert!(child.wait().unwrap().success());
    println!("wallet_unlocked={}", reply == [1]);
}
