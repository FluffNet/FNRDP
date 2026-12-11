//! Record only connection/graphics telemetry from an owned --ui-agent client.
//! Run beside the client so SSH latency cannot distort the sampling cadence.
#[path = "../../src/json.rs"]
#[allow(dead_code)]
mod json;
use json::J;
use std::{fs, io::Write, path::PathBuf, thread, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert_eq!(args.len(), 4, "frame-observer AGENT_DIRECTORY OUTPUT_JSONL SECONDS");
    let agent = PathBuf::from(&args[1]);
    let seconds: u64 = args[3].parse().unwrap();
    let mut output = fs::File::create(&args[2]).unwrap();
    let started = Instant::now();
    let mut seq = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as usize;
    while started.elapsed() < Duration::from_secs(seconds) {
        let tick = Instant::now(); seq += 1;
        let command = J::obj([("seq", seq.into()), ("action", "snapshot".into())]);
        fs::write(agent.join("observer.tmp"), command.encode()).unwrap();
        fs::rename(agent.join("observer.tmp"), agent.join("command.json")).unwrap();
        let snapshot = loop {
            if let Ok(bytes) = fs::read(agent.join("response.json")) {
                if let Ok(reply) = J::parse(&bytes) {
                    if reply["seq"].int() as usize == seq { break reply["snapshot"].clone(); }
                }
            }
            assert!(tick.elapsed() < Duration::from_secs(5), "UI agent stopped responding");
            thread::sleep(Duration::from_millis(20));
        };
        let row = J::obj([
            ("time", SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64().into()),
            ("state", snapshot["state"].clone()), ("ping", snapshot["ping"].clone()),
            ("graphics", snapshot["graphics"].clone()),
            ("waiting", snapshot["waitingDialog"]["visible"].clone()),
        ]);
        writeln!(output, "{}", row.encode()).unwrap(); output.flush().unwrap();
        thread::sleep(Duration::from_secs(1).saturating_sub(tick.elapsed()));
    }
}
