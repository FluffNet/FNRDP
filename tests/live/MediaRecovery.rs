//! Observe an explicitly launched, disposable Firefox profile over its local
//! Marionette socket. Rust owns framing, deadlines and progress assertions.
//! No normal browser profile or remote web page is read by this fixture.
#[path = "../../src/json.rs"]
#[allow(dead_code)]
mod json;
use json::J;
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    thread,
    time::Duration,
};

struct Browser {
    socket: TcpStream,
    sequence: i64,
}
impl Browser {
    fn receive(&mut self) -> J {
        let mut length = String::new();
        loop {
            let mut byte = [0];
            self.socket
                .read_exact(&mut byte)
                .expect("Browser response before deadline");
            if byte[0] == b':' {
                break;
            }
            assert!(byte[0].is_ascii_digit() && length.len() < 8);
            length.push(byte[0] as char);
        }
        let length: usize = length.parse().unwrap();
        assert!(length <= 1024 * 1024);
        let mut bytes = vec![0; length];
        self.socket.read_exact(&mut bytes).unwrap();
        J::parse(&bytes).unwrap()
    }
    fn request(&mut self, name: &str, parameters: J) -> J {
        self.sequence += 1;
        let message = J::Array(vec![
            0i64.into(),
            self.sequence.into(),
            name.into(),
            parameters,
        ])
        .encode();
        write!(self.socket, "{}:{message}", message.len()).unwrap();
        let reply = self.receive();
        let fields = reply.arr();
        assert_eq!(fields.len(), 4);
        assert_eq!(fields[0].int(), 1);
        assert_eq!(fields[1].int(), self.sequence);
        assert_eq!(
            fields[2],
            J::Null,
            "Browser command failed: {}",
            reply.encode()
        );
        fields[3].clone()
    }
    fn script(&mut self, script: &str) -> J {
        self.request(
            "WebDriver:ExecuteScript",
            J::obj([
                ("script", script.into()),
                ("args", J::Array(vec![])),
                ("newSandbox", false.into()),
                ("sandbox", "default".into()),
            ]),
        )["value"]
            .clone()
    }
    fn sample(&mut self) -> J {
        self.script("const v=document.querySelector('video'); if(!v)return {missing:true}; const q=v.getVideoPlaybackQuality(); return {time:v.currentTime, duration:Number.isFinite(v.duration)?v.duration:0, frames:q.totalVideoFrames, dropped:q.droppedVideoFrames, paused:v.paused, ready:v.readyState, muted:v.muted, visibility:document.visibilityState, error:v.error?.code??0};")
    }
}
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    assert!(
        args.len() == 3,
        "Usage: media-recovery PORT play|check|sample|reload"
    );
    let port: u16 = args[1].parse().unwrap();
    let socket = TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(8)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut browser = Browser {
        socket,
        sequence: 0,
    };
    let greeting = browser.receive();
    assert_eq!(greeting["marionetteProtocol"].int(), 3);
    browser.request(
        "WebDriver:NewSession",
        J::obj([("capabilities", J::obj([]))]),
    );
    browser.request(
        "WebDriver:SetTimeouts",
        J::obj([("script", 3000i64.into()), ("pageLoad", 8000i64.into())]),
    );
    if args[2] == "reload" {
        browser.request("WebDriver:Refresh", J::obj([]));
    }
    if matches!(args[2].as_str(), "play" | "reload") {
        browser.script("const v=document.querySelector('video'); if(v){v.loop=true; v.muted=false; v.volume=1; v.play();} return true;");
    }
    let before = browser.sample();
    thread::sleep(Duration::from_secs(2));
    let after = browser.sample();
    browser.request("WebDriver:DeleteSession", J::obj([]));
    println!(
        "{}",
        J::obj([("before", before.clone()), ("after", after.clone())]).encode()
    );
    if args[2] != "sample" {
        assert!(!after["missing"].bool() && !after["paused"].bool() && after["error"].int() == 0);
        assert!(
            after["frames"].int() > before["frames"].int() + 10,
            "Video frames stopped"
        );
        let mut elapsed = after["time"].num() - before["time"].num();
        if elapsed < 0.0 {
            elapsed += after["duration"].num();
        }
        assert!(elapsed > 1.0, "Media playback clock stopped");
    }
}
