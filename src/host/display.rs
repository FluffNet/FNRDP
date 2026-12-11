//! RDPEDISP callbacks queue bounded layouts; KWin changes stay on the peer thread.
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32},
};
unsafe extern "C" {
    fn disp_server_context_new(vcm: *mut c_void) -> *mut HostDisplay;
    fn disp_server_context_free(context: *mut HostDisplay);
    fn WTSVirtualChannelManagerGetDrdynvcState(vcm: *mut c_void) -> u8;
    fn WTSVirtualChannelManagerSetDVCCreationCallback(
        vcm: *mut c_void,
        callback: Option<unsafe extern "C" fn(*mut c_void, u32, i32) -> i32>,
        data: *mut c_void,
    );
}
struct Queue {
    layout: Mutex<Option<(Instant, Vec<DisplayMonitor>)>>,
    id: AtomicU32,
    ready: AtomicBool,
}
unsafe extern "C" fn assigned(context: *mut HostDisplay, id: u32) -> i32 {
    unsafe {
        (&*(*context).custom.cast::<Queue>())
            .id
            .store(id, Ordering::Relaxed);
    }
    1
}
unsafe extern "C" fn created(data: *mut c_void, id: u32, status: i32) -> i32 {
    let q = unsafe { &*data.cast::<Queue>() };
    if status >= 0 && q.id.load(Ordering::Relaxed) == id {
        q.ready.store(true, Ordering::Release);
    }
    1
}
pub fn bounds(monitors: &[DisplayMonitor]) -> Option<(u32, u32)> {
    if monitors.is_empty()
        || monitors.len() > 8
        || monitors.iter().filter(|m| m.Flags & 1 != 0).count() != 1
    {
        return None;
    }
    let left = monitors.iter().map(|m| i64::from(m.Left)).min()?;
    let top = monitors.iter().map(|m| i64::from(m.Top)).min()?;
    let mut right = left;
    let mut bottom = top;
    for m in monitors {
        if !(200..=8192).contains(&m.Width)
            || !(200..=8192).contains(&m.Height)
            || !matches!(m.Orientation, 0 | 90 | 180 | 270)
        {
            return None;
        }
        right = right.max(i64::from(m.Left) + i64::from(m.Width));
        bottom = bottom.max(i64::from(m.Top) + i64::from(m.Height));
    }
    let w = u32::try_from(right - left).ok()?;
    let h = u32::try_from(bottom - top).ok()?;
    valid_size(w, h).then_some((w, h))
}
unsafe extern "C" fn layout(context: *mut HostDisplay, pdu: *const HostDisplayLayout) -> u32 {
    unsafe {
        if pdu.is_null()
            || (*pdu).NumMonitors == 0
            || (*pdu).NumMonitors > 8
            || (*pdu).Monitors.is_null()
        {
            return 13;
        }
        let values = std::slice::from_raw_parts((*pdu).Monitors, (*pdu).NumMonitors as usize);
        if bounds(values).is_none() {
            return 13;
        }
        if let Ok(mut slot) = (&*(*context).custom.cast::<Queue>()).layout.lock() {
            *slot = Some((Instant::now(), values.to_vec()));
        }
    }
    0
}
pub struct Channel {
    context: *mut HostDisplay,
    queue: Box<Queue>,
    opened: bool,
}
impl Channel {
    pub unsafe fn new(vcm: *mut c_void, rdp: *mut Context) -> Result<Self, String> {
        unsafe {
            let context = disp_server_context_new(vcm);
            if context.is_null() {
                return Err("Cannot initialize live display control".into());
            }
            let mut queue = Box::new(Queue {
                layout: Mutex::new(None),
                id: AtomicU32::new(u32::MAX),
                ready: AtomicBool::new(false),
            });
            (*context).custom = (&mut *queue as *mut Queue).cast();
            (*context).rdpcontext = rdp;
            (*context).MaxNumMonitors = 8;
            (*context).MaxMonitorAreaFactorA = 8192;
            (*context).MaxMonitorAreaFactorB = 4096;
            (*context).DispMonitorLayout = Some(layout);
            (*context).ChannelIdAssigned = Some(assigned);
            WTSVirtualChannelManagerSetDVCCreationCallback(vcm, Some(created), (*context).custom);
            Ok(Self {
                context,
                queue,
                opened: false,
            })
        }
    }
    pub fn poll(&mut self, active: bool) -> Option<Vec<DisplayMonitor>> {
        unsafe {
            if !self.opened && WTSVirtualChannelManagerGetDrdynvcState((*self.context).vcm) == 2 {
                self.opened = true;
                if (*self.context)
                    .Open
                    .is_none_or(|open| open(self.context) != 0)
                {
                    eprintln!("Cannot open live display control");
                }
            }
            if self.queue.ready.swap(false, Ordering::Acquire)
                && (*self.context)
                    .DisplayControlCaps
                    .is_some_and(|send| send(self.context) == 0)
            {
                eprintln!("Live display control ready: up to eight monitors");
            }
            let mut slot = self.queue.layout.lock().ok()?;
            if active
                && slot
                    .as_ref()
                    .is_some_and(|(at, _)| at.elapsed() >= Duration::from_millis(90))
            {
                slot.take().map(|(_, v)| v)
            } else {
                None
            }
        }
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        unsafe {
            WTSVirtualChannelManagerSetDVCCreationCallback(
                (*self.context).vcm,
                None,
                ptr::null_mut(),
            );
            if self.opened {
                if let Some(close) = (*self.context).Close {
                    close(self.context);
                }
            }
            disp_server_context_free(self.context);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn monitor(x: i32, y: i32, w: u32, h: u32, primary: bool) -> DisplayMonitor {
        let mut m: DisplayMonitor = zero();
        m.Left = x;
        m.Top = y;
        m.Width = w;
        m.Height = h;
        m.Flags = u32::from(primary);
        m
    }
    #[test]
    fn live_layouts_bound_negative_positions_and_allocations() {
        assert_eq!(
            bounds(&[
                monitor(-1280, 0, 1280, 800, false),
                monitor(0, 0, 1280, 800, true)
            ]),
            Some((2560, 800))
        );
        assert!(
            bounds(&[
                monitor(i32::MIN, 0, 1280, 800, false),
                monitor(i32::MAX, 0, 1280, 800, true)
            ])
            .is_none()
        );
        assert!(bounds(&[monitor(0, 0, 8192, 8192, true)]).is_none());
        assert!(
            bounds(&[
                monitor(0, 0, 1280, 800, true),
                monitor(1280, 0, 1280, 800, true)
            ])
            .is_none()
        );
    }
}
