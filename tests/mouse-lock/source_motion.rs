//! Root-free Source-style input regression target, using the system SDL2 ABI.
//! Run separately from games. Only this window's motion is observed.
//! No hooks, preloads, input-device access or changes to game configuration.
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    time::Duration,
};

#[repr(C, align(8))]
struct Event([u8; 56]);
#[link(name = "SDL2")]
unsafe extern "C" {
    fn SDL_Init(flags: u32) -> c_int;
    fn SDL_Quit();
    fn SDL_GetError() -> *const c_char;
    fn SDL_GetCurrentVideoDriver() -> *const c_char;
    fn SDL_CreateWindow(
        title: *const c_char,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        flags: u32,
    ) -> *mut c_void;
    fn SDL_DestroyWindow(window: *mut c_void);
    fn SDL_PollEvent(event: *mut Event) -> c_int;
    fn SDL_SetRelativeMouseMode(enabled: c_int) -> c_int;
    fn SDL_GetRelativeMouseMode() -> c_int;
    fn SDL_GetRelativeMouseState(x: *mut c_int, y: *mut c_int) -> u32;
    fn SDL_GetMouseState(x: *mut c_int, y: *mut c_int) -> u32;
    fn SDL_WarpMouseInWindow(window: *mut c_void, x: c_int, y: c_int);
    fn SDL_SetWindowGrab(window: *mut c_void, enabled: c_int);
    fn SDL_ShowCursor(enabled: c_int) -> c_int;
    fn SDL_RaiseWindow(window: *mut c_void);
    fn SDL_MinimizeWindow(window: *mut c_void);
    fn SDL_RestoreWindow(window: *mut c_void);
    fn SDL_SetWindowFullscreen(window: *mut c_void, flags: u32) -> c_int;
    fn SDL_GetWindowSize(window: *mut c_void, w: *mut c_int, h: *mut c_int);
    fn SDL_GetWindowFlags(window: *mut c_void) -> u32;
    fn SDL_GL_CreateContext(window: *mut c_void) -> *mut c_void;
    fn SDL_GL_DeleteContext(context: *mut c_void);
    fn SDL_GL_SwapWindow(window: *mut c_void);
}
#[link(name = "GL")]
unsafe extern "C" {
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(mask: u32);
}

#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    x: i64,
    y: i64,
    travel_x: u64,
    travel_y: u64,
    reports: u64,
}
impl Counts {
    fn add(&mut self, x: i32, y: i32) {
        self.x += i64::from(x);
        self.y += i64::from(y);
        self.travel_x += u64::from(x.unsigned_abs());
        self.travel_y += u64::from(y.unsigned_abs());
        self.reports += u64::from(x != 0 || y != 0);
    }
    fn json(self) -> String {
        format!(
            "{{\"x\":{},\"y\":{},\"travelX\":{},\"travelY\":{},\"reports\":{}}}",
            self.x, self.y, self.travel_x, self.travel_y, self.reports
        )
    }
    fn matches(self, x: i64, y: i64) -> bool {
        self.x == x && self.y == y
    }
}

struct Lab {
    window: *mut c_void,
    mode: &'static str,
    raw: Counts,
    events: Counts,
    warp: Counts,
    running: bool,
}
impl Lab {
    unsafe fn paint(&self) {
        unsafe {
            glClearColor(0.13, 0.22, 0.27, 1.0);
            glClear(0x4000);
            SDL_GL_SwapWindow(self.window);
        }
    }
    fn reset(&mut self) {
        // Changing modes can leave old motion in SDL's independent state
        // accumulator. Never count setup/recentering from the preceding run.
        unsafe {
            let (mut x, mut y) = (0, 0);
            SDL_GetRelativeMouseState(&mut x, &mut y);
        }
        self.raw = Counts::default();
        self.events = Counts::default();
        self.warp = Counts::default();
    }
    unsafe fn center(&self) -> (i32, i32) {
        let (mut w, mut h) = (0, 0);
        unsafe {
            SDL_GetWindowSize(self.window, &mut w, &mut h);
        }
        (w / 2, h / 2)
    }
    unsafe fn mode(&mut self, mode: &str) -> bool {
        if !["raw", "events", "recenter", "warp", "released"].contains(&mode) {
            return false;
        }
        unsafe {
            SDL_SetRelativeMouseMode(0);
            SDL_SetWindowGrab(self.window, 0);
            SDL_ShowCursor(i32::from(mode == "released"));
            self.mode = match mode {
                "raw" => "raw",
                "events" => "events",
                "recenter" => "recenter",
                "warp" => "warp",
                _ => "released",
            };
            if ["raw", "events", "recenter"].contains(&mode) {
                if SDL_SetRelativeMouseMode(1) != 0 {
                    return false;
                }
            } else if mode == "warp" {
                SDL_SetWindowGrab(self.window, 1);
                let (x, y) = self.center();
                SDL_WarpMouseInWindow(self.window, x, y);
            }
        }
        self.reset();
        true
    }
    fn report(&self, ok: bool) -> String {
        let selected = match self.mode {
            "events" => self.events,
            "warp" => self.warp,
            _ => self.raw,
        };
        format!(
            "{{\"ok\":{ok},\"mode\":\"{}\",\"relativeRequested\":{},\"windowFlags\":{},\"selected\":{},\"raw\":{},\"events\":{},\"warp\":{}}}\n",
            self.mode,
            unsafe { SDL_GetRelativeMouseMode() != 0 },
            unsafe { SDL_GetWindowFlags(self.window) },
            selected.json(),
            self.raw.json(),
            self.events.json(),
            self.warp.json()
        )
    }
    unsafe fn command(&mut self, command: &str) -> String {
        let args: Vec<_> = command.split_whitespace().collect();
        let ok = unsafe {
            match args.as_slice() {
                ["reset"] => {
                    self.reset();
                    true
                }
                ["status"] => true,
                ["mode", mode] => self.mode(mode),
                ["focus"] => {
                    SDL_RaiseWindow(self.window);
                    true
                }
                ["minimize"] => {
                    SDL_MinimizeWindow(self.window);
                    true
                }
                ["restore"] => {
                    SDL_RestoreWindow(self.window);
                    SDL_RaiseWindow(self.window);
                    true
                }
                ["fullscreen", enabled] if ["0", "1"].contains(enabled) => {
                    SDL_SetWindowFullscreen(self.window, if *enabled == "1" { 0x1001 } else { 0 })
                        == 0
                }
                ["verify", x, y] => {
                    let selected = match self.mode {
                        "events" => self.events,
                        "warp" => self.warp,
                        _ => self.raw,
                    };
                    x.parse()
                        .ok()
                        .zip(y.parse().ok())
                        .is_some_and(|(x, y)| selected.matches(x, y))
                }
                ["quit"] => {
                    self.running = false;
                    true
                }
                _ => false,
            }
        };
        self.report(ok)
    }
    unsafe fn pump(&mut self) {
        let mut event = Event([0; 56]);
        unsafe {
            while SDL_PollEvent(&mut event) != 0 {
                let field =
                    |offset| i32::from_ne_bytes(event.0[offset..offset + 4].try_into().unwrap());
                match field(0) {
                    0x100 => self.running = false,
                    0x200 if [3, 6].contains(&event.0[12]) => self.paint(),
                    // SDL2 MouseMotionEvent: type, timestamp, window, which,
                    // state, x, y, xrel, yrel. Keep warps visible in this count.
                    0x400 => self.events.add(field(28), field(32)),
                    _ => {}
                }
            }
            let (mut x, mut y) = (0, 0);
            // Exercise the consumers separately, as games do. Polling the
            // relative-state accumulator is not part of an event-only target.
            if ["raw", "recenter"].contains(&self.mode) {
                SDL_GetRelativeMouseState(&mut x, &mut y);
                self.raw.add(x, y);
            }
            if self.mode == "warp" {
                SDL_GetMouseState(&mut x, &mut y);
                let (cx, cy) = self.center();
                self.warp.add(x - cx, y - cy);
                SDL_WarpMouseInWindow(self.window, cx, cy);
            } else if self.mode == "recenter" {
                let (cx, cy) = self.center();
                SDL_WarpMouseInWindow(self.window, cx, cy);
            }
        }
    }
}

fn request(path: &str, words: &[String]) -> String {
    let mut stream = UnixStream::connect(path).expect("connect owned fixture");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    writeln!(stream, "{}", words.join(" ")).unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    reply
}

fn stress(path: &str, injector: &str, display: &str, rounds: usize, relative: bool) {
    let ctl = |words: &[&str]| {
        let reply = request(
            path,
            &words.iter().map(|w| w.to_string()).collect::<Vec<_>>(),
        );
        assert!(reply.starts_with("{\"ok\":true,"), "{words:?}: {reply}");
        reply
    };
    let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
    for round in 0..rounds {
        ctl(&["mode", "released"]);
        match round % 3 {
            0 => {
                ctl(&["focus"]);
            }
            1 => {
                ctl(&["minimize"]);
                wait(100);
                ctl(&["restore"]);
            }
            _ => {
                ctl(&["fullscreen", if round % 2 == 0 { "1" } else { "0" }]);
            }
        }
        wait(300);
        let position = std::process::Command::new(injector)
            .args([
                display,
                if relative {
                    "--relative-click"
                } else {
                    "--click"
                },
                "640",
                "360",
            ])
            .output()
            .unwrap();
        assert!(position.status.success());
        ctl(&["mode", "raw"]);
        wait(300);
        ctl(&["reset"]);
        let movement = std::process::Command::new(injector)
            .arg(display)
            .output()
            .unwrap();
        assert!(movement.status.success());
        wait(100);
        let result = ctl(&["verify", "360", "-120"]);
        wait(150);
        // The camera must retain its turn after input stops, rather than
        // returning to center while the window still requests capture.
        ctl(&["verify", "360", "-120"]);
        println!("STRESS_ROUND {} {}", round + 1, result.trim());
    }
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--ctl") {
        assert!(args.len() >= 4, "--ctl OWNED_SOCKET COMMAND");
        let reply = request(&args[2], &args[3..]);
        print!("{reply}");
        std::process::exit(i32::from(!reply.starts_with("{\"ok\":true,")));
    }
    if matches!(
        args.get(1).map(String::as_str),
        Some("--stress" | "--stress-native")
    ) {
        assert_eq!(
            args.len(),
            6,
            "--stress OWNED_SOCKET INJECTOR OWNED_WAYLAND_SOCKET ROUNDS"
        );
        stress(
            &args[2],
            &args[3],
            &args[4],
            args[5].parse::<usize>().unwrap().clamp(1, 1000),
            args[1] == "--stress-native",
        );
        return;
    }
    assert!(
        args.len() == 2 || (args.len() == 3 && args[2] == "--released"),
        "Specify a new owned control socket path, optionally --released"
    );
    let path = Path::new(&args[1]);
    let listener = UnixListener::bind(path).expect("refuse existing socket/path");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
    listener.set_nonblocking(true).unwrap();
    unsafe {
        assert_eq!(
            SDL_Init(0x20),
            0,
            "{}",
            CStr::from_ptr(SDL_GetError()).to_string_lossy()
        );
        let window = SDL_CreateWindow(
            c"FNRDP Source-style motion regression".as_ptr(),
            0x2fff0000,
            0x2fff0000,
            1280,
            720,
            0x26,
        );
        assert!(!window.is_null());
        let context = SDL_GL_CreateContext(window);
        assert!(
            !context.is_null(),
            "{}",
            CStr::from_ptr(SDL_GetError()).to_string_lossy()
        );
        println!(
            "VIDEO_DRIVER {}",
            CStr::from_ptr(SDL_GetCurrentVideoDriver()).to_string_lossy()
        );
        let mut lab = Lab {
            window,
            mode: "released",
            raw: Counts::default(),
            events: Counts::default(),
            warp: Counts::default(),
            running: true,
        };
        lab.paint();
        SDL_RaiseWindow(window);
        assert!(lab.mode(if args.len() == 3 { "released" } else { "raw" }));
        let mut last_paint = std::time::Instant::now();
        while lab.running {
            lab.pump();
            // Native Wayland state is committed with a frame. A static test
            // window must still submit frames after asynchronous focus/lock
            // changes, like the game this fixture stands in for.
            if last_paint.elapsed() >= Duration::from_millis(100) {
                lab.paint();
                last_paint = std::time::Instant::now();
            }
            if let Ok((mut stream, _)) = listener.accept() {
                stream
                    .set_read_timeout(Some(Duration::from_millis(50)))
                    .unwrap();
                let mut command = String::new();
                let reply = if Read::by_ref(&mut stream)
                    .take(256)
                    .read_to_string(&mut command)
                    .is_ok()
                {
                    lab.command(&command)
                } else {
                    lab.report(false)
                };
                let _ = stream.write_all(reply.as_bytes());
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        SDL_SetRelativeMouseMode(0);
        SDL_GL_DeleteContext(context);
        SDL_DestroyWindow(window);
        SDL_Quit();
    }
    std::fs::remove_file(path).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_motion_is_distinguishable_from_no_motion() {
        let mut counts = Counts::default();
        counts.add(120, -60);
        counts.add(-120, 60);
        assert!(counts.matches(0, 0));
        assert_eq!(
            (counts.travel_x, counts.travel_y, counts.reports),
            (240, 120, 2)
        );
    }
    #[test]
    fn preserves_many_small_reports_and_large_signed_counts() {
        let mut counts = Counts::default();
        for _ in 0..10_000 {
            counts.add(3, -1);
        }
        assert!(counts.matches(30_000, -10_000));
        counts.add(i32::MIN, i32::MAX);
        assert!(counts.matches(30_000 + i64::from(i32::MIN), -10_000 + i64::from(i32::MAX)));
    }
}
