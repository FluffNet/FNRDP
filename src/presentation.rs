//! Immutable output images shared with Qt. Only compatibility views and
//! screenshots stitch outputs into a combined desktop.
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
use std::{collections::BTreeMap, sync::{Mutex, OnceLock, Weak}};
type ViewRect = (u32,u32,u32,u32);
type Views = BTreeMap<ViewRect, Weak<ViewTiming>>;
pub struct ViewTiming { rect:ViewRect, order:u64, timing:Mutex<crate::cadence::OutputTiming>,gpu:std::sync::atomic::AtomicBool }
fn views() -> &'static Mutex<Views> { static VIEWS:OnceLock<Mutex<Views>>=OnceLock::new(); VIEWS.get_or_init(Mutex::default) }
pub fn view(image:&Image) -> Arc<ViewTiming> {
    let rect=(image.x,image.y,image.width,image.height); let mut views=views().lock().unwrap();
    if let Some(view)=views.get(&rect).and_then(Weak::upgrade) {return view;}
    let view=Arc::new(ViewTiming {rect, order:revision(), timing:Mutex::default(),gpu:std::sync::atomic::AtomicBool::new(false)});
    views.insert(rect,Arc::downgrade(&view)); view
}
impl ViewTiming {
    pub fn present(&self,revision:u64,now:std::time::Instant){self.timing.lock().unwrap().present(revision,now);}
    pub fn use_gpu(&self,value:bool){self.gpu.store(value,Ordering::Release);}
}
pub fn rates() -> crate::json::J {
    use crate::json::J;
    let mut registry=views().lock().unwrap();registry.retain(|_,view|view.strong_count()>0);
    let mut views=registry.values().filter_map(Weak::upgrade).collect::<Vec<_>>();views.sort_by_key(|v|v.order);
    J::Array(views.into_iter().filter_map(|view| {
        let timing=view.timing.lock().unwrap(); if timing.presented.total==0 {return None;}
        let (x,y,w,h)=view.rect;
        Some(J::obj([("x",(x as usize).into()),("y",(y as usize).into()),("width",(w as usize).into()),("height",(h as usize).into()),("presentedFps",timing.presented.rate(std::time::Instant::now()).into()),("presentedUpdates",(timing.presented.total as usize).into()),("frameIntervals",timing.presented.intervals(std::time::Instant::now())),("gpuPresentation",view.gpu.load(Ordering::Acquire).into())]))
    }).collect())
}
pub fn revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
#[derive(Clone)]
pub struct Image {
    pub x: u32, pub y: u32, pub width: u32, pub height: u32,
    pub pixels: Arc<Vec<u8>>, pub revision: u64,
    pub gpu:Option<Arc<crate::gpu_image::GpuImage>>,
    pub timing: Option<Arc<std::sync::Mutex<crate::cadence::OutputTiming>>>,
}
pub struct Snapshot {
    pub width: u32, pub height: u32,
    images: Vec<Image>, revision: u64,
}
impl Image {pub fn cpu_pixels(&self)->&[u8]{self.gpu.as_ref().map_or(self.pixels.as_slice(),|gpu|gpu.pixels())}}
impl Snapshot {
    pub fn native_region(&self,x:i32,y:i32,w:i32,h:i32,previous:u64)->Option<Image> {
        let region=if w<=0 || h<=0 {(0,0,self.width,self.height)}else{(u32::try_from(x).ok()?,u32::try_from(y).ok()?,w as u32,h as u32)};
        self.images.iter().find(|i|(i.x,i.y,i.width,i.height)==region && i.gpu.is_some() && i.revision!=previous).cloned()
    }
    pub fn timings(&self, region: &Image) -> Vec<(Arc<std::sync::Mutex<crate::cadence::OutputTiming>>,u64)> {
        self.images.iter().filter(|image| image.x < region.x+region.width && image.x+image.width > region.x && image.y < region.y+region.height && image.y+image.height > region.y)
            .filter_map(|image| image.timing.clone().map(|timing|(timing,image.revision))).collect()
    }
    pub fn new(width: u32, height: u32, images: Vec<Image>) -> Self {
        Self { width, height, images, revision: revision() }
    }
    pub fn region(&self, x: i32, y: i32, width: i32, height: i32, previous: u64) -> Option<Image> {
        let (x, y, width, height) = if width <= 0 || height <= 0 { (0, 0, self.width, self.height) }
        else { (u32::try_from(x).ok()?, u32::try_from(y).ok()?, width as u32, height as u32) };
        if width == 0 || height == 0 || x.checked_add(width)? > self.width || y.checked_add(height)? > self.height { return None; }
        if let Some(image) = self.images.iter().find(|i| i.x == x && i.y == y && i.width == width && i.height == height) {
            return (image.revision != previous).then(|| image.clone());
        }
        let revision=self.images.iter().filter(|image|image.x<x+width && image.x+image.width>x && image.y<y+height && image.y+image.height>y).map(|image|image.revision).max().unwrap_or(self.revision);
        if previous == revision { return None; }
        let mut pixels = vec![0; (width as usize).checked_mul(height as usize)?.checked_mul(4)?];
        for image in &self.images {
            let right = image.x.checked_add(image.width)?.min(x + width);
            let bottom = image.y.checked_add(image.height)?.min(y + height);
            let left = image.x.max(x); let top = image.y.max(y);
            if left >= right || top >= bottom { continue; }
            let source=image.cpu_pixels();
            if source.len() != (image.width as usize).checked_mul(image.height as usize)?.checked_mul(4)? { return None; }
            for row in top..bottom {
                let from = ((row - image.y) as usize * image.width as usize + (left - image.x) as usize) * 4;
                let to = ((row - y) as usize * width as usize + (left - x) as usize) * 4;
                let length = (right - left) as usize * 4;
                pixels[to..to+length].copy_from_slice(&source[from..from+length]);
            }
        }
        Some(Image { x, y, width, height, pixels: Arc::new(pixels), revision, timing:None,gpu:None })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn image(x: u32, y: u32, width: u32, height: u32, color: u8) -> Image {
        Image { x, y, width, height, pixels: Arc::new(vec![color; (width * height * 4) as usize]), revision: revision(), timing:None,gpu:None }
    }
    #[test]
    fn unchanged_output_retains_pixels_and_revision_when_another_output_advances() {
        let left = image(0,0,3,4,17); let right = image(3,0,2,2,91);
        let first = Snapshot::new(5,4,vec![left.clone(),right.clone()]);
        let visible = first.region(3,0,2,2,0).unwrap();
        assert!(Arc::ptr_eq(&visible.pixels,&right.pixels));
        let next = Snapshot::new(5,4,vec![image(0,0,3,4,23),right]);
        assert!(next.region(3,0,2,2,visible.revision).is_none());
        assert!(next.region(0,0,3,4,left.revision).is_some());
        drop(first); drop(next); assert_eq!(visible.pixels[0],91);
    }
    #[test]
    fn unequal_outputs_and_tiles_stitch_on_request_with_black_gaps_and_checked_bounds() {
        let snapshot = Snapshot::new(5,4,vec![image(0,0,3,4,17),image(3,0,2,2,91)]);
        let all = snapshot.region(0,0,0,0,0).unwrap();
        for y in 0..4 { for x in 0..5 {
            assert_eq!(all.pixels[(y*5+x)*4],if x < 3 {17} else if y < 2 {91} else {0});
        }}
        let crop = snapshot.region(2,1,3,2,0).unwrap();
        assert_eq!(&crop.pixels[..12], &[17,17,17,17,91,91,91,91,91,91,91,91]);
        assert_eq!(&crop.pixels[12..], &[17,17,17,17,0,0,0,0,0,0,0,0]);
        assert!(snapshot.region(-1,0,2,2,0).is_none());
        assert!(snapshot.region(0,0,i32::MAX,2,0).is_none());
        assert!(snapshot.region(0,0,0,0,all.revision).is_none());
    }
}
