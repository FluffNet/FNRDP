//! Detect a vanished client without treating an idle desktop as disconnected.
//! Configure the public socket too: the worker's loopback proxy remains alive
//! when the laptop loses power, so probing only that proxy cannot detect loss.
use std::{ffi::c_void, net::TcpStream, os::fd::AsRawFd};

pub(super) fn configure(socket: &TcpStream) -> Result<(), String> {
    unsafe extern "C" {
        fn setsockopt(fd: i32, level: i32, option: i32, value: *const c_void, length: u32) -> i32;
    }
    // Linux SO_KEEPALIVE, TCP_KEEPIDLE, TCP_KEEPINTVL, TCP_KEEPCNT and
    // TCP_USER_TIMEOUT. The latter bounds unacknowledged streaming data too.
    for (level, option, value) in [
        (1, 9, 1i32),
        (6, 4, 10),
        (6, 5, 3),
        (6, 6, 3),
        (6, 18, 20_000),
    ] {
        if unsafe {
            setsockopt(
                socket.as_raw_fd(),
                level,
                option,
                (&value as *const i32).cast(),
                4,
            )
        } != 0
        {
            return Err(format!(
                "Cannot configure RDP connection recovery: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    #[test]
    fn idle_probe_settings_are_socket_local_and_peer_closure_is_observable() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        configure(&peer).unwrap();
        unsafe extern "C" {
            fn getsockopt(
                fd: i32,
                level: i32,
                option: i32,
                value: *mut c_void,
                length: *mut u32,
            ) -> i32;
        }
        for (level, option, expected) in
            [(1, 9, 1), (6, 4, 10), (6, 5, 3), (6, 6, 3), (6, 18, 20_000)]
        {
            let mut value = 0i32;
            let mut length = 4;
            assert_eq!(
                unsafe {
                    getsockopt(
                        peer.as_raw_fd(),
                        level,
                        option,
                        (&mut value as *mut i32).cast(),
                        &mut length,
                    )
                },
                0
            );
            assert_eq!(value, expected);
        }
        client.write_all(b"idle desktop remains usable").unwrap();
        let mut bytes = [0; b"idle desktop remains usable".len()];
        peer.read_exact(&mut bytes).unwrap();
        drop(client);
        assert_eq!(peer.read(&mut bytes).unwrap(), 0);
    }
}
