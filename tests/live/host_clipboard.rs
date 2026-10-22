//! Local Wayland clipboard fixture. Set sources stay alive for the test client.
// Build the core first, then pass -C panic=abort --extern fnrdp_core=.../libfnrdp_core.rlib.
use fnrdp_core::host::desktop::clipboard::{Clipboard,Content};
use std::{io::Write,path::Path,time::{Duration,Instant}};
fn main(){
    let args=std::env::args().skip(1).collect::<Vec<_>>();let mut clipboard=Clipboard::new().expect("Wayland clipboard");
    if args.first().is_some_and(|s|s=="set"){
        assert!((args.len()-1)%2==0);let mut content=Content::new();for pair in args[1..].chunks_exact(2){content.insert(pair[0].clone(),std::fs::read(&pair[1]).unwrap());}clipboard.set(content);println!("READY");std::io::stdout().flush().unwrap();
        let end=Instant::now()+Duration::from_secs(900);while Instant::now()<end{clipboard.poll();std::thread::sleep(Duration::from_millis(20));}
    }else{
        let directory=Path::new(args.get(1).expect("get OUTPUT_DIRECTORY"));std::fs::create_dir_all(directory).unwrap();
        let end=Instant::now()+Duration::from_secs(8);loop{if let Some(content)=clipboard.poll(){if !content.is_empty(){for(mime,name)in [("text/plain;charset=utf-8","text.txt"),("text/plain","text-plain.txt"),("text/html","html.html"),("text/rtf","rich.rtf"),("image/png","image.png"),("text/uri-list","uris.txt")]{if let Some(bytes)=content.get(mime){std::fs::write(directory.join(name),bytes).unwrap();println!("{mime}: {} bytes",bytes.len());}}return;}}assert!(Instant::now()<end,"Clipboard did not arrive");std::thread::sleep(Duration::from_millis(30));}
    }
}
