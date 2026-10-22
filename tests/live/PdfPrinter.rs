//! Disposable CUPS PDF printer backend for the authorized development VM.
//! Installed only during QA, never included in the application package.
use std::{
    fs,
    io::{Read, Write},
    process::{Command, Stdio},
};
unsafe extern "C" {
    fn setgroups(n: usize, p: *const u32) -> i32;
    fn setgid(id: u32) -> i32;
    fn setuid(id: u32) -> i32;
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.is_empty() {
        println!("direct fnrdp-test-pdf:/ \"FNRDP Test PDF\" \"FNRDP Test PDF\"");
        return;
    }
    assert!(args.len() >= 5);
    let mut input = vec![];
    if let Some(path) = args.get(5) {
        fs::File::open(path)
            .unwrap()
            .take(64 * 1024 * 1024)
            .read_to_end(&mut input)
            .unwrap();
    } else {
        std::io::stdin()
            .take(64 * 1024 * 1024)
            .read_to_end(&mut input)
            .unwrap();
    }
    assert!(args[0].chars().all(|c| c.is_ascii_digit()));
    assert_eq!(unsafe { setgroups(0, std::ptr::null()) }, 0);
    assert_eq!(unsafe { setgid(1000) }, 0);
    assert_eq!(unsafe { setuid(1000) }, 0);
    let folder = "/home/mai/FNRDP-host-dev/results/printer-output";
    fs::create_dir_all(folder).unwrap();
    let mut c = Command::new("/usr/bin/gs")
        .args([
            "-q",
            "-dSAFER",
            "-dBATCH",
            "-dNOPAUSE",
            "-sDEVICE=pdfwrite",
            &format!("-sOutputFile={folder}/job-{}.pdf", args[0]),
            "-",
        ])
        .env("TMPDIR", folder)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(&input).unwrap();
    assert!(c.wait().unwrap().success());
}
