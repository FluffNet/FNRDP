//! Read-only Windows GUI-object monitor for mstsc stress tests. QA only; not packaged.
//! Run in the target process's interactive session; cross-session GUI counts are unavailable.
#![windows_subsystem = "windows"]
use std::{ffi::c_void,io::{Write,BufWriter},time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
type Handle = *mut c_void;
#[link(name="kernel32")]
unsafe extern "system" {
    fn OpenProcess(access:u32,inherit:i32,pid:u32)->Handle;
    fn CloseHandle(handle:Handle)->i32;
    fn GetExitCodeProcess(process:Handle,code:*mut u32)->i32;
}
#[link(name="user32")]
unsafe extern "system" { fn GetGuiResources(process:Handle,flags:u32)->u32; }
struct Process(Handle);
impl Drop for Process {fn drop(&mut self){unsafe{CloseHandle(self.0);}}}
fn main()->Result<(),Box<dyn std::error::Error>> {
    let args=std::env::args().collect::<Vec<_>>();
    if args.len()!=4 {return Err("Usage: WindowsProcessResources.exe PID SECONDS OUTPUT.jsonl".into());}
    let pid=args[1].parse::<u32>()?;
    let seconds=args[2].parse::<u64>()?;
    let process=Process(unsafe{OpenProcess(0x0400,0,pid)});
    if process.0.is_null(){return Err(std::io::Error::last_os_error().into());}
    let mut output=BufWriter::new(std::fs::File::create(&args[3])?);
    let start=Instant::now();
    while start.elapsed().as_secs()<seconds {
        let mut code=0;
        if unsafe{GetExitCodeProcess(process.0,&mut code)}==0 || code!=259 {break;}
        let values=[0,1,2,4].map(|flag|unsafe{GetGuiResources(process.0,flag)});
        writeln!(output,"{{\"time_ms\":{},\"elapsed_s\":{},\"pid\":{},\"gdi\":{},\"user\":{},\"gdi_peak\":{},\"user_peak\":{}}}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),start.elapsed().as_secs(),pid,values[0],values[1],values[2],values[3])?;
        output.flush()?;
        std::thread::sleep(Duration::from_secs(2));
    }
    Ok(())
}
