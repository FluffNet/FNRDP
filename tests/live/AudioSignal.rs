//! Inspect synthetic 44.1 kHz stereo s16le recordings without capturing live microphones.
//! Usage: AudioSignal file.raw expected-frequency
use std::{f64::consts::TAU,fs};
fn main(){
    let args:Vec<_>=std::env::args().collect();
    let expected:f64=args[2].parse().unwrap();
    let bytes=fs::read(&args[1]).unwrap();
    let samples:Vec<_>=bytes.chunks_exact(4).map(|b|i16::from_le_bytes([b[0],b[1]]) as f64/32768.0).collect();
    let block=samples.chunks_exact(44100).max_by(|a,b|energy(a).total_cmp(&energy(b))).expect("at least one second of audio");
    let rms=energy(block).sqrt();
    let mut selected=0.0;
    let mut other:f64=0.0;
    print!("{{\"file\":\"{}\",\"bytes\":{},\"rms\":{rms:.6},\"amplitudes\":{{",args[1],bytes.len());
    for (i,freq) in [440.0,880.0,1000.0,1600.0].into_iter().enumerate(){
        let mut re=0.0;let mut im=0.0;
        for (n,s) in block.iter().enumerate(){let angle=TAU*freq*n as f64/44100.0;re+=s*angle.cos();im+=s*angle.sin();}
        let amplitude=2.0*re.hypot(im)/block.len() as f64;
        if freq==expected{selected=amplitude;}else{other=other.max(amplitude);}
        print!("{}\"{freq}\":{amplitude:.6}",if i>0{","}else{""});
    }
    let pass=rms>0.02&&selected>0.04&&selected>other*20.0;
    println!("}},\"pass\":{pass}}}");
    if !pass{std::process::exit(1);}
}
fn energy(samples:&[f64])->f64{samples.iter().map(|s|s*s).sum::<f64>()/samples.len() as f64}
