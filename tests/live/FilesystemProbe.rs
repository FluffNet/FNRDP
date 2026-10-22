//! Destructive only inside a new, uniquely named disposable fixture directory.
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    path::PathBuf,
    time::{Instant, UNIX_EPOCH},
};
#[repr(C)]
struct Times {
    sec: i64,
    nsec: i64,
}
unsafe extern "C" {
    fn utimensat(dir: i32, path: *const i8, times: *const Times, flags: i32) -> i32;
}
fn main() {
    let a = std::env::args().collect::<Vec<_>>();
    assert!(a.len() >= 3);
    let root = PathBuf::from(&a[2]);
    if a[1] == "exercise" {
        let folder = root.join(format!("FNRDP-FS-{}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let path = folder.join("large-שלום-😀.bin");
        let mut f = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let size = 5 * 1024u64 * 1024 * 1024 + 123;
        f.set_len(size).unwrap();
        assert_eq!(f.metadata().unwrap().len(), size);
        for off in [0, (1u64 << 32) - 16, (1u64 << 32) + 16, size - 64] {
            let marker = format!("FNRDP-64BIT-{off:020}");
            f.seek(SeekFrom::Start(off)).unwrap();
            f.write_all(marker.as_bytes()).unwrap();
            f.seek(SeekFrom::Start(off)).unwrap();
            let mut b = vec![0; marker.len()];
            f.read_exact(&mut b).unwrap();
            assert_eq!(b, marker.as_bytes());
        }
        f.seek(SeekFrom::Start(2 * 1024 * 1024)).unwrap();
        let mut zero = [1; 256];
        f.read_exact(&mut zero).unwrap();
        assert_eq!(zero, [0; 256]);
        println!("PASS 5 GiB length, markers below/above 4 GiB, tail and sparse zero reads");
        f.set_len((1u64 << 32) + 17).unwrap();
        assert_eq!(f.metadata().unwrap().len(), (1u64 << 32) + 17);
        f.set_len(8192).unwrap();
        assert_eq!(f.metadata().unwrap().len(), 8192);
        f.set_len(16384).unwrap();
        f.seek(SeekFrom::Start(8192)).unwrap();
        f.read_exact(&mut zero).unwrap();
        assert_eq!(zero, [0; 256]);
        println!("PASS nonzero truncate down/up and zero-filled extension");
        match f.sync_all() {
            Ok(()) => println!("PASS fsync"),
            Err(e) => println!("PARTIAL fsync: {e}"),
        };
        drop(f);
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        let times = [
            Times {
                sec: 1700000000,
                nsec: 0,
            },
            Times {
                sec: 1700000001,
                nsec: 0,
            },
        ];
        assert_eq!(
            unsafe { utimensat(-100, c.as_ptr(), times.as_ptr(), 0) },
            0,
            "{}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            fs::metadata(&path)
                .unwrap()
                .modified()
                .unwrap()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            1700000001
        );
        println!("PASS modification time");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!fs::metadata(&path).unwrap().permissions().readonly());
        println!("PASS readonly permission mapping");
        let target = folder.join("replacement.bin");
        fs::write(&target, b"old").unwrap();
        fs::rename(&path, &target).unwrap();
        assert_eq!(fs::metadata(&target).unwrap().len(), 16384);
        fs::remove_file(target).unwrap();
        fs::remove_dir(folder).unwrap();
        println!("PASS rename with replacement, delete and directory cleanup");
    } else if a[1] == "create" {
        let mut f = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&root)
            .unwrap();
        let size = 5 * 1024u64 * 1024 * 1024 + 123;
        f.set_len(size).unwrap();
        for off in [0, (1u64 << 32) - 16, (1u64 << 32) + 16, size - 64] {
            f.seek(SeekFrom::Start(off)).unwrap();
            f.write_all(format!("FNRDP-64BIT-{off:020}").as_bytes())
                .unwrap()
        }
        println!("Created {size}-byte sparse transfer fixture");
    } else if a[1] == "copy" {
        let start = Instant::now();
        let mut input = File::open(&root).unwrap();
        let mut out = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&a[3])
            .unwrap();
        let mut n = 0u64;
        let mut block = vec![0u8; 1024 * 1024];
        loop {
            let size = input.read(&mut block).unwrap();
            if size == 0 {
                break;
            }
            out.write_all(&block[..size]).unwrap();
            n += size as u64;
        }
        println!("Copied {n} bytes in {:.3}s", start.elapsed().as_secs_f64());
    } else {
        panic!("Unknown mode")
    }
}
