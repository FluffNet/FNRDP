//! Start the real client after a test host goes down and boots, without SSHing
//! into that host first (which would itself create a PAM login/user manager).
use std::{net::{SocketAddr, TcpStream}, process::Command, thread, time::{Duration, Instant}};
fn online(address: SocketAddr) -> bool {
    TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok()
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let address: SocketAddr = args[0].parse().expect("HOST:PORT followed by client arguments");
    let start = Instant::now();
    while online(address) {
        assert!(start.elapsed() < Duration::from_secs(30), "The test host did not shut down");
        thread::sleep(Duration::from_millis(300));
    }
    println!("Host is down; waiting for its RDP service without logging in over SSH");
    while !online(address) {
        assert!(start.elapsed() < Duration::from_secs(90), "The RDP service did not return");
        thread::sleep(Duration::from_millis(500));
    }
    println!("RDP is available after {} ms; launching the client", start.elapsed().as_millis());
    let status = Command::new("/usr/bin/fnrdp").args(&args[1..]).status().unwrap();
    std::process::exit(status.code().unwrap_or(1));
}
