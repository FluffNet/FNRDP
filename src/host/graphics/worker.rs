//! One persistent, exclusive encoder per output. The peer dispatches all changed
//! outputs before waiting, then submits one atomic RDPGFX frame. Both channels
//! have capacity one; no old pictures can accumulate behind a slow output.
use super::*;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
struct Job {
    pixels: Vec<u8>,
    mode: Mode,
    capture:Option<std::sync::Arc<crate::host::desktop::dmabuf::Frame>>,
}
pub(super) struct ResultFrame {
    pub pixels: Vec<u8>,
    pub streams: Option<[Vec<u8>; 2]>,
    backend: &'static str,
    gpu: bool,
    capture:bool,
}
pub(super) struct Worker {
    request: Option<SyncSender<Job>>,
    response: Receiver<ResultFrame>,
    thread: Option<std::thread::JoinHandle<()>>,
    backend: &'static str,
    gpu: bool,
    capture:bool,
}
impl Worker {
    #[cfg(test)]
    pub fn new(w: u32, h: u32, rate: f64) -> Option<Self> {
        Self::new_mode(w, h, rate, Mode::Avc444v2)
    }
    #[cfg(test)]
    pub fn new_mode(w: u32, h: u32, rate: f64, mode: Mode) -> Option<Self> {
        Self::new_notifying(w, h, rate, mode, None)
    }
    pub fn new_notifying(w: u32, h: u32, rate: f64, mode: Mode, completed: Option<std::sync::Arc<crate::event::Ready>>) -> Option<Self> {
        let (request, jobs) = sync_channel::<Job>(1);
        let (results, response) = sync_channel(1);
        let (ready, initialized) = sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("fnrdp-encode".into())
            .spawn(move || {
                let Some(mut encoder) = (if mode == Mode::Av1 {
                    encoder::Encoder::new_av1(w, h, rate)
                } else {
                    encoder::Encoder::new(w, h, rate)
                }) else {
                    let _ = ready.send(None);
                    return;
                };
                // Reject partial native pipelines before creating wire surfaces.
                // An AV1 context cannot be reused to send an AVC420 fallback.
                if mode.native() && !encoder.supports_video_mode(mode) {
                    let _ = ready.send(None);
                    return;
                }
                if ready
                    .send(Some((encoder.backend(), encoder.gpu_conversion())))
                    .is_err()
                {
                    return;
                }
                let region = HostRectangle {
                    left: 0,
                    top: 0,
                    right: w as u16,
                    bottom: h as u16,
                };
                while let Ok(job) = jobs.recv() {
                    let streams = if let Some(capture)=job.capture { encoder.encode_video_capture(&capture,job.mode) } else {encoder.encode_video(&job.pixels, job.mode, &region)};
                    if results
                        .send(ResultFrame {
                            pixels: job.pixels,
                            streams,
                            backend: encoder.backend(),
                            gpu: encoder.gpu_conversion(),
                            capture:encoder.gpu_capture(),
                        })
                        .is_err()
                    {
                        break;
                    }
                    if let Some(completed) = &completed { completed.signal(); }
                }
                // EGL and FFmpeg destruction happen on their owning thread.
            })
            .ok()?;
        let Some((backend, gpu)) = initialized.recv().ok().flatten() else {
            let _ = thread.join();
            return None;
        };
        Some(Self {
            request: Some(request),
            response,
            thread: Some(thread),
            backend,
            gpu,
            capture:false,
        })
    }
    pub fn backend(&self) -> &'static str {
        self.backend
    }
    pub fn gpu_conversion(&self) -> bool {
        self.gpu
    }
    pub fn gpu_capture(&self)->bool{self.capture}
    pub fn submit(&self, pixels: Vec<u8>, mode: Mode) -> bool {
        self.request
            .as_ref()
            .is_some_and(|q| q.send(Job { pixels, mode,capture:None }).is_ok())
    }
    pub fn submit_capture(&self,capture:std::sync::Arc<crate::host::desktop::dmabuf::Frame>,mode:Mode)->bool {
        self.request.as_ref().is_some_and(|q|q.send(Job{pixels:Vec::new(),mode,capture:Some(capture)}).is_ok())
    }
    pub fn receive(&mut self) -> Option<ResultFrame> {
        let result = self.response.recv().ok()?;
        self.status(&result);
        Some(result)
    }
    pub fn try_receive(&mut self) -> Result<Option<ResultFrame>, ()> {
        match self.response.try_recv() {
            Ok(result) => { self.status(&result); Ok(Some(result)) }
            Err(std::sync::mpsc::TryRecvError::Empty) => Ok(None),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(()),
        }
    }
    fn status(&mut self, result: &ResultFrame) {
        self.backend = result.backend;
        self.gpu = result.gpu;
        self.capture=result.capture;
    }
}
#[cfg(test)]
mod completion_tests {
    use super::*;
    #[test]
    fn completion_wakes_the_peer_and_results_can_be_collected_without_waiting() {
        let event = crate::event::Ready::new().unwrap();
        let mut workers = [64, 128].map(|w| Worker::new_notifying(w, 64, 60.0, Mode::Avc420, Some(event.clone())).unwrap());
        for color in [17, 199] {
            event.reset();
            for (i, worker) in workers.iter().enumerate() {
                assert!(worker.submit(vec![color; (64 << i) * 64 * 4], Mode::Avc420));
            }
            let mut received = [false; 2];
            while received.contains(&false) {
                event.reset();
                for (i, worker) in workers.iter_mut().enumerate() {
                    if !received[i] && let Some(result) = worker.try_receive().unwrap() {
                        assert!(result.streams.is_some());
                        assert_eq!(result.pixels[0], color);
                        received[i] = true;
                    }
                }
                if received.contains(&false) {
                    assert_eq!(unsafe { WaitForMultipleObjects(1, [event.handle()].as_ptr(), 0, 5000) }, 0);
                }
            }
            assert!(workers.iter_mut().all(|worker| worker.try_receive().unwrap().is_none()));
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.request.take();
        // At most one job is outstanding and fits the response channel, even
        // when another output fails before this response is collected.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires an authorized hardware encoder; opt-in long-session memory measurement"]
    fn hardware_avc420_memory_soak() {
        use std::io::Write;
        let seconds = std::env::var("FNRDP_MEMORY_STRESS_SECONDS").ok()
            .and_then(|value| value.parse::<u64>().ok()).unwrap_or(4200);
        let path = std::env::var("FNRDP_MEMORY_STRESS_REPORT").expect("report path required");
        let mut report = std::fs::File::create(path).unwrap();
        let (w, h) = (1920, 1080);
        let mut worker = Worker::new_mode(w, h, 60.0, Mode::Avc420).unwrap();
        assert!(matches!(worker.backend(), "h264_vaapi" | "h264_nvenc"));
        let mut pixels = vec![255; (w * h * 4) as usize];
        let start = Instant::now();
        let mut measured = start;
        let mut frames = 0u64;
        while start.elapsed() < Duration::from_secs(seconds) {
            for y in 0..h {
                let x = ((frames * 19) % u64::from(w - 32)) as u32;
                for x in x..x + 32 {
                    let at = ((y * w + x) * 4) as usize;
                    pixels[at..at + 3].copy_from_slice(&[frames as u8, (y % 256) as u8, 80]);
                }
            }
            assert!(worker.submit(std::mem::take(&mut pixels), Mode::Avc420));
            let result = worker.receive().expect("encoder worker ended");
            assert!(result.streams.is_some(), "hardware picture failed");
            assert!(matches!(worker.backend(), "h264_vaapi" | "h264_nvenc"), "unexpected software fallback");
            pixels = result.pixels;
            frames += 1;
            if frames == 1 || measured.elapsed() >= Duration::from_secs(10) {
                let fds = std::fs::read_dir("/proc/self/fd").unwrap().count();
                writeln!(report, "{{\"elapsed_s\":{},\"frames\":{},\"encoder\":\"{}\",\"gpu_conversion\":{},\"fds\":{},\"memory\":\"{}\"}}",
                    start.elapsed().as_secs(), frames, worker.backend(), worker.gpu_conversion(), fds,
                    crate::memory::diagnostic().unwrap_or_default()).unwrap();
                report.flush().unwrap();
                measured = Instant::now();
            }
            if let Some(wait) = (start + Duration::from_secs_f64(frames as f64 / 30.0)).checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
        }
        drop(worker);
        crate::memory::release_unused();
        writeln!(report, "{{\"finished\":true,\"frames\":{},\"memory\":\"{}\"}}", frames,
            crate::memory::diagnostic().unwrap_or_default()).unwrap();
    }
    #[test]
    #[ignore = "requires a hardware H.264 encoder; records a repeatable two-output processing workload"]
    fn hardware_pipeline_benchmark() {
        let sizes = [(2560u32, 1440u32), (1920, 1080)];
        let mut workers = sizes.map(|(w, h)| Worker::new(w, h, 170.0).unwrap());
        assert!(workers.iter().all(|w| w.backend() == "h264_vaapi"));
        if std::env::var("FNRDP_REQUIRE_GPU_CONVERSION").as_deref() == Ok("1") {
            assert!(workers.iter().all(Worker::gpu_conversion));
        }
        let mut images = sizes.map(|(w, h)| {
            (0..w * h)
                .flat_map(|i| {
                    [
                        ((i % w) * 255 / w) as u8,
                        ((i / w) * 255 / h) as u8,
                        128,
                        255,
                    ]
                })
                .collect::<Vec<_>>()
        });
        let mut samples = Vec::new();
        let mut bytes = 0usize;
        for n in 0..80 {
            for (index, (w, h)) in sizes.iter().enumerate() {
                for y in 0..*h {
                    let x = (n * 23) % (*w - 32);
                    for at in x..x + 32 {
                        let o = ((y * w + at) * 4) as usize;
                        images[index][o..o + 3].copy_from_slice(&[n as u8 * 2, 210, 50]);
                    }
                }
            }
            let started = Instant::now();
            for i in 0..2 {
                assert!(workers[i].submit(std::mem::take(&mut images[i]), Mode::Avc444v2));
            }
            for i in 0..2 {
                let result = workers[i].receive().unwrap();
                images[i] = result.pixels;
                bytes += result.streams.unwrap().iter().map(Vec::len).sum::<usize>();
                assert_eq!(workers[i].backend(), "h264_vaapi");
            }
            if n >= 10 {
                samples.push(started.elapsed().as_secs_f64() * 1000.0);
            }
        }
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "PIPELINE_BENCH GPU={} displays=2560x1440+1920x1080 mean={:.3}ms p50={:.3}ms p95={:.3}ms encoded_bytes={bytes}",
            workers[0].gpu_conversion(),
            samples.iter().sum::<f64>() / samples.len() as f64,
            samples[samples.len() / 2],
            samples[samples.len() * 95 / 100]
        );
    }
}
