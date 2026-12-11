//! Controller for an already-running FNRDP --ui-agent DIRECTORY instance.
#[path = "../../src/json.rs"]
#[allow(dead_code)] // Standalone controller uses only the JSON parser and encoder.
mod json;
use std::{
    fs,
    io::{self, Read},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
fn main() {
    let args = std::env::args().collect::<Vec<_>>();
    assert!(
        args.len() == 3 && args[1] == "agent",
        "Usage: ui-agent agent DIRECTORY < command.json"
    );
    let root = PathBuf::from(&args[2]);
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    let command = json::J::parse(input.as_bytes()).expect("Valid JSON command");
    assert!(command.has("seq"), "Unique command sequence required");
    fs::write(root.join("command.tmp"), input).unwrap();
    fs::rename(root.join("command.tmp"), root.join("command.json")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        if let Ok(bytes) = fs::read(root.join("response.json")) {
            if let Ok(reply) = json::J::parse(&bytes) {
                if reply["seq"].int() == command["seq"].int() {
                    println!("{}", reply.encode());
                    return;
                }
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("FNRDP UI agent did not respond within eight seconds");
}
