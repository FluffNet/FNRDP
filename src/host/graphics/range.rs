//! Signal explicit full-range colorimetry for the system encoder's pictures.
//! Consistent interpretation matters when video and exact bitmaps share a surface.
//! FFmpeg's public metadata filter changes headers only, never image samples.
use super::*;
unsafe extern "C" {
    fn av_bsf_get_by_name(name: *const c_char) -> *const c_void;
    fn av_bsf_alloc(filter: *const c_void, context: *mut *mut HostAvBsf) -> i32;
    fn av_bsf_init(context: *mut HostAvBsf) -> i32;
    fn av_bsf_free(context: *mut *mut HostAvBsf);
    fn av_bsf_send_packet(context: *mut HostAvBsf, packet: *mut HostAvPacket) -> i32;
    fn av_bsf_receive_packet(context: *mut HostAvBsf, packet: *mut HostAvPacket) -> i32;
    fn av_packet_alloc() -> *mut HostAvPacket;
    fn av_packet_free(packet: *mut *mut HostAvPacket);
    fn av_packet_unref(packet: *mut HostAvPacket);
    fn av_new_packet(packet: *mut HostAvPacket, size: i32) -> i32;
    fn av_opt_set(
        object: *mut c_void,
        name: *const c_char,
        value: *const c_char,
        flags: i32,
    ) -> i32;
}
pub(super) struct FullRange {
    context: *mut HostAvBsf,
    packet: *mut HostAvPacket,
}
impl FullRange {
    pub fn new() -> Option<Self> {
        unsafe {
            let mut filter = Self {
                context: ptr::null_mut(),
                packet: av_packet_alloc(),
            };
            let definition = av_bsf_get_by_name(c"h264_metadata".as_ptr());
            if definition.is_null()
                || filter.packet.is_null()
                || av_bsf_alloc(definition, &mut filter.context) < 0
            {
                return None;
            }
            (*(*filter.context).par_in).codec_type = AVMEDIA_TYPE_VIDEO as i32;
            (*(*filter.context).par_in).codec_id = AV_CODEC_ID_H264 as i32;
            for (name, value) in [
                (c"video_full_range_flag", c"1"),
                (c"colour_primaries", c"1"),
                (c"transfer_characteristics", c"1"),
                (c"matrix_coefficients", c"1"),
            ] {
                if av_opt_set(
                    (*filter.context).priv_data,
                    name.as_ptr(),
                    value.as_ptr(),
                    0,
                ) < 0
                {
                    return None;
                }
            }
            (av_bsf_init(filter.context) >= 0).then_some(filter)
        }
    }
    pub fn apply(&mut self, bytes: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let size = i32::try_from(bytes.len()).ok().filter(|n| *n > 0)?;
            av_packet_unref(self.packet);
            if av_new_packet(self.packet, size) < 0 {
                return None;
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), (*self.packet).data, bytes.len());
            if av_bsf_send_packet(self.context, self.packet) < 0
                || av_bsf_receive_packet(self.context, self.packet) < 0
            {
                return None;
            }
            let packet = &*self.packet;
            if packet.size <= 0 || packet.data.is_null() {
                return None;
            }
            Some(std::slice::from_raw_parts(packet.data, packet.size as usize).to_vec())
        }
    }
    pub fn desktop601(&mut self) -> Option<()> {
        unsafe {
            // The conversion matrix does not change the desktop's sRGB
            // primaries or transfer function.
            for (name, value) in [
                (c"colour_primaries", c"1"),
                (c"transfer_characteristics", c"13"),
                (c"matrix_coefficients", c"6"),
            ] {
                if av_opt_set((*self.context).priv_data, name.as_ptr(), value.as_ptr(), 0) < 0 {
                    return None;
                }
            }
        }
        Some(())
    }
}
impl Drop for FullRange {
    fn drop(&mut self) {
        unsafe {
            av_packet_free(&mut self.packet);
            av_bsf_free(&mut self.context);
        }
    }
}
