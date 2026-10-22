fn main() {
    if let Err(error) = fnrdp_core::host::run() {
        eprintln!("FNRDP Host: {error}");
        std::process::exit(1);
    }
}
