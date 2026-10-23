//! Older Windows channel endpoints require the virtual-channel PDU header.
use super::*;
unsafe extern "C" {
    fn WTSChannelGetId(peer: *mut HostPeer, name: *const c_char) -> u16;
    fn WTSChannelGetOptions(peer: *mut HostPeer, channel: u16) -> i64;
}

pub(super) unsafe extern "C" fn send_channel(
    client: *mut c_void,
    channel: u16,
    data: *const u8,
    size: usize,
) -> i32 {
    unsafe {
        let peer = client.cast::<HostPeer>();
        let Some(send) = (*peer).SendChannelPacket else { return 0 };
        let chunk_size = freerdp_settings_get_uint32(
            (*(*peer).context).settings, FreeRDP_VCChunkSize,
        ) as usize;
        if chunk_size == 0 || (size != 0 && data.is_null()) { return 0; }
        let header = WTSChannelGetOptions(peer, channel) & 0x00200000 != 0;
        let padded;
        let (data, size) = if channel == WTSChannelGetId(peer, c"cliprdr".as_ptr()) && size >= 8 {
            // Original Windows clipboard endpoints require the four trailing
            // reserved bytes used by the pre-Vista wire format. dataLen still
            // describes only the clipboard body, excluding this padding.
            padded = [std::slice::from_raw_parts(data, size), &[0; 4]].concat();
            (padded.as_ptr(), padded.len())
        } else { (data, size) };
        send_fragments(peer, channel, data, size, chunk_size, header, send)
    }
}
unsafe fn send_fragments(peer: *mut HostPeer, channel: u16, data: *const u8, size: usize, chunk_size: usize, header: bool, send: unsafe extern "C" fn(*mut HostPeer,u16,usize,u32,*const u8,usize)->i32) -> i32 {
    unsafe {
        // SHOW_PROTOCOL preserves the header needed by legacy clipboard/audio
        // endpoints to reassemble channel messages. Modern peers keep FreeRDP's
        // existing SendChannelData callback.
        let mut offset = 0;
        while offset < size {
            let chunk = chunk_size.min(size - offset);
            let flags = (u32::from(header) << 4) | u32::from(offset == 0) | (u32::from(offset + chunk == size) << 1);
            if send(peer, channel, size, flags, data.add(offset), chunk) == 0 { return 0; }
            offset += chunk;
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Packets { values: Vec<(u16, usize, u32, Vec<u8>)>, fail: bool }
    unsafe extern "C" fn packet(peer: *mut HostPeer, channel: u16, total: usize, flags: u32, data: *const u8, size: usize) -> i32 {
        unsafe {
            let packets = &mut *(*peer).ContextExtra.cast::<Packets>();
            packets.values.push((channel, total, flags, std::slice::from_raw_parts(data, size).to_vec()));
            i32::from(!packets.fail)
        }
    }
    #[test]
    fn legacy_channel_fragments_preserve_headers_and_propagate_transport_failure() {
        unsafe extern "C" {
            fn freerdp_settings_new(flags: u32) -> *mut c_void;
            fn freerdp_settings_free(settings: *mut c_void);
        }
        unsafe {
            let settings = freerdp_settings_new(1);
            assert!(!settings.is_null());
            freerdp_settings_set_uint32(settings, FreeRDP_VCChunkSize, 3);
            let mut context: HostContext = zero(); context.settings = settings;
            let mut packets = Packets::default();
            let mut peer: HostPeer = zero();
            peer.context = (&mut context as *mut HostContext).cast();
            peer.ContextExtra = (&mut packets as *mut Packets).cast();
            peer.SendChannelPacket = Some(packet);
            let peer = (&mut peer as *mut HostPeer).cast();
            assert_eq!(send_fragments(peer, 1004, b"abcdefgh".as_ptr(), 8, 3, true, packet), 1);
            assert_eq!(packets.values, vec![(1004, 8, 0x11, b"abc".to_vec()), (1004, 8, 0x10, b"def".to_vec()), (1004, 8, 0x12, b"gh".to_vec())]);
            packets.values.clear(); packets.fail = true;
            assert_eq!(send_fragments(peer, 1004, b"abcdefgh".as_ptr(), 8, 3, true, packet), 0);
            assert_eq!(packets.values.len(), 1);
            freerdp_settings_free(settings);
        }
    }
}
