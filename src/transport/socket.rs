//! Per-socket burst capacity. Kernel UDP accounting includes packet metadata,
//! so a 128-datagram flight can exceed the default 208 KiB receive buffer even
//! though its encrypted payload is smaller. No system-wide tuning is needed.
use std::{ffi::c_void, net::UdpSocket, os::fd::AsRawFd};

pub(super) fn configure(socket: &UdpSocket) {
    unsafe extern "C" {
        fn setsockopt(fd: i32, level: i32, option: i32, value: *const c_void, length: u32) -> i32;
    }
    let bytes: i32 = 2 * 1024 * 1024;
    for option in [8, 7] { // Linux SOL_SOCKET: SO_RCVBUF, SO_SNDBUF.
        if unsafe { setsockopt(socket.as_raw_fd(), 1, option, (&bytes as *const i32).cast(), 4) } < 0 {
            eprintln!("Could not enlarge RDP UDP socket buffer: {}", std::io::Error::last_os_error());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_full_reliable_flight_survives_a_receiver_scheduling_delay() {
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        configure(&receiver);
        receiver.set_nonblocking(true).unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        for sequence in 0..256u32 {
            let mut packet = [0u8; 1132];
            packet[..4].copy_from_slice(&sequence.to_le_bytes());
            sender.send_to(&packet, receiver.local_addr().unwrap()).unwrap();
        }
        let mut packet = [0u8; 1132];
        for sequence in 0..256u32 {
            let (size, _) = receiver.recv_from(&mut packet).unwrap();
            assert_eq!(size, packet.len());
            assert_eq!(u32::from_le_bytes(packet[..4].try_into().unwrap()), sequence);
        }
        assert_eq!(receiver.recv_from(&mut packet).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }
}
