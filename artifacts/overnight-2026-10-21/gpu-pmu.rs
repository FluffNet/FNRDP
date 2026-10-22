// Linux x86_64 diagnostic only. Uses public perf PMU event descriptions.
use std::{fs::{self,File},io::Read,os::fd::FromRawFd,time::{Duration,Instant}};
unsafe extern "C" {fn syscall(number:i64, ...)->i64;}
#[repr(C)]
struct Attr {kind:u32,size:u32,config:u64,period:u64,sample:u64,read:u64,flags:u64,wakeup:u32,bp:u32,extra:u64}
struct Counter {name:String,file:File,scale:f64,previous:u64}
impl Counter {
    fn new(pmu:&str,event:&str)->std::io::Result<Self> {
        let base=format!("/sys/bus/event_source/devices/{pmu}");
        let kind=fs::read_to_string(format!("{base}/type"))?.trim().parse::<u32>().unwrap();
        let description=fs::read_to_string(format!("{base}/events/{event}"))?;
        let value=description.trim().split('=').nth(1).unwrap().trim_start_matches("0x");
        let config=u64::from_str_radix(value,16).unwrap();
        let attr=Attr {kind,size:std::mem::size_of::<Attr>() as u32,config,period:0,sample:0,read:3,flags:0,wakeup:0,bp:0,extra:0};
        let fd=unsafe{syscall(298,&attr as *const Attr,-1i32,0i32,-1i32,8u64)};
        if fd<0 {return Err(std::io::Error::last_os_error());}
        let scale=if pmu=="i915" {1.0/10_000_000.0} else {fs::read_to_string(format!("{base}/events/{event}.scale"))?.trim().parse::<f64>().unwrap()};
        let mut counter=Self{name:format!("{pmu}_{event}"),file:unsafe{File::from_raw_fd(fd as i32)},scale,previous:0};
        counter.previous=counter.read()?;Ok(counter)
    }
    fn read(&mut self)->std::io::Result<u64> {
        let mut bytes=[0u8;24];self.file.read_exact(&mut bytes)?;
        Ok(u64::from_ne_bytes(bytes[..8].try_into().unwrap()))
    }
}
fn main()->std::io::Result<()> {
    let mut counters=Vec::new();
    for (pmu,event) in [("i915","rcs0-busy"),("i915","rcs0-sema"),("i915","rcs0-wait"),("i915","vcs0-busy"),("i915","vcs0-sema"),("i915","vcs0-wait"),("uncore_imc","data_reads"),("uncore_imc","data_writes")] {
        match Counter::new(pmu,event) {Ok(c)=>counters.push(c),Err(e)=>eprintln!("{pmu}/{event}: {e}")}
    }
    if counters.is_empty(){return Err(std::io::Error::other("No GPU/memory PMU counters available"));}
    let mut previous=Instant::now();
    for _ in 0..16 {
        std::thread::sleep(Duration::from_secs(2));let now=Instant::now();let seconds=now.duration_since(previous).as_secs_f64();previous=now;
        let mut fields=vec![format!("\"seconds\":{seconds:.6}")];
        for c in &mut counters {
            let current=c.read()?;let delta=current.saturating_sub(c.previous);c.previous=current;
            fields.push(format!("\"{}\":{:.3}",c.name,delta as f64*c.scale/seconds));
        }
        println!("{{{}}}",fields.join(","));
    }
    Ok(())
}
