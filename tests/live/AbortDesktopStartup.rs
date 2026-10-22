//! Authenticated local startup probe: close the control socket before Ready.
//! Run as a disposable host account; supply its password only on stdin.
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

fn main() {
    let user = std::env::args().nth(1).expect("account");
    assert!(
        !user.is_empty()
            && user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    );
    let mut password = Vec::new();
    std::io::stdin()
        .take(4097)
        .read_to_end(&mut password)
        .unwrap();
    while password.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
        password.pop();
    }
    assert!(!password.is_empty() && password.len() <= 4096);
    let mut socket = UnixStream::connect(format!("/run/fnrdp-host-auth-{user}/auth.sock")).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(50)))
        .unwrap();
    socket
        .write_all(&(password.len() as u32).to_le_bytes())
        .unwrap();
    socket.write_all(&password).unwrap();
    password.fill(0);
    let mut response = [0];
    socket.read_exact(&mut response).unwrap();
    assert_eq!(response, [1], "Authentication failed");
    socket.write_all(b"P").unwrap();
    socket.read_exact(&mut response).unwrap();
    assert_eq!(response, [1], "Desktop preparation failed");
    drop(socket);
    println!("Prepared locked desktop; closed before Ready");
}
