//! Probe the same resolver used by real sessions, without starting the GUI.
fn main() {
    let Some(host) = std::env::args().nth(1) else {
        eprintln!("Usage: resolve COMPUTER[:PORT]");
        std::process::exit(2);
    };
    match fnrdp_core::resolve(&host) {
        Ok(result) => println!("{result}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}
