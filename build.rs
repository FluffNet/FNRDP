//! Generate the small FreeRDP ABI surface from the installed C headers.
//! The probe runs only at build time. No C/C++ protocol shim is linked into FNRDP.
use std::{env, fs, path::PathBuf, process::Command};
fn run(command: &mut Command) -> String {
    let out = command.output().expect("run ABI probe tool");
    assert!(
        out.status.success(),
        "ABI probe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 probe output")
}
fn main() {
    println!("cargo:rerun-if-changed=packaging/kde-separate-connections.js");
    println!("cargo:rerun-if-changed=src/rdp/abi.schema");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    println!("cargo:rerun-if-changed=src/host/abi.schema");
    let schema = fs::read_to_string("src/rdp/abi.schema").unwrap()
        + &fs::read_to_string("src/host/abi.schema").unwrap();
    type Record = (String, String, Vec<(String, String)>);
    let mut records: Vec<Record> = Vec::new();
    for line in schema.lines() {
        let (a, b) = line.trim().split_once('|').expect("ABI schema");
        if line.starts_with(' ') {
            records.last_mut().unwrap().2.push((a.into(), b.into()));
        } else {
            records.push((a.into(), b.into(), Vec::new()));
        }
    }
    let mut probe = String::from(
        "#include <stdio.h>\n#include <stddef.h>\n#include <freerdp/svc.h>\n#include <freerdp/client.h>\n#include <freerdp/client/cliprdr.h>\n#include <freerdp/client/disp.h>\n#include <freerdp/client/cmdline.h>\n#include <freerdp/utils/cliprdr_utils.h>\n#include <freerdp/codec/color.h>\n#include <winpr/clipboard.h>\n#include <winpr/input.h>\n#include <netinet/tcp.h>\n#include <png.h>\n#include <dbus/dbus.h>\nint main(void) {\n",
    );
    probe = probe.replace("int main(void)", "#include <pipewire/pipewire.h>\n#include <spa/buffer/meta.h>\n#include <spa/param/video/raw.h>\n#include <spa/param/format.h>\n#include <spa/param/buffers.h>\n#include <gst/gst.h>\n#include <gst/app/gstappsink.h>\n#include <gst/video/gstvideometa.h>\nint main(void)");
    probe = probe.replace("int main(void)", "#include <libavcodec/avcodec.h>\n#include <libxcvt/libxcvt.h>\n#include <libavutil/hwcontext.h>\n#include <libavutil/hwcontext_vaapi.h>\n#include <va/va_drmcommon.h>\n#include <libavutil/frame.h>\n#include <freerdp/transport_io.h>\n#include <freerdp/server/rdpgfx.h>\n#include <freerdp/codec/h264.h>\n#include <freerdp/session.h>\n#include <freerdp/peer.h>\n#include <freerdp/server/cliprdr.h>\n#include <freerdp/server/disp.h>\n#include <freerdp/server/rdpsnd.h>\n#include <freerdp/server/audin.h>\n#include <freerdp/server/rdpdr.h>\n#define FUSE_USE_VERSION 31\n#include <fuse3/fuse.h>\nint main(void)");
    probe = probe.replace("int main(void)", "#include <libavcodec/bsf.h>\nint main(void)");
    probe = probe.replace("int main(void)", "#include <freerdp/client/rdpsnd.h>\n#include <sys/socket.h>\n#include <sys/uio.h>\nint main(void)");
    probe = probe.replace("int main(void)", "#include <freerdp/server/rdpecam.h>\n#include <freerdp/server/rdpecam-enumerator.h>\nint main(void)");
    for (c, _, fields) in &records {
        probe += &format!("printf(\"S %zu %zu\\n\", sizeof({c}), _Alignof({c}));\n");
        for (field, _) in fields {
            probe += &format!(
                "printf(\"F %zu %zu\\n\", offsetof({c}, {field}), sizeof((({c}*)0)->{field}));\n"
            );
        }
    }
    let constants = "RDP_CLIENT_INTERFACE_VERSION FreeRDP_SelectedProtocol FreeRDP_NlaSecurity FreeRDP_ExtSecurity FreeRDP_TlsSecurity FreeRDP_Password FreeRDP_GatewayEnabled FreeRDP_GatewayPassword FreeRDP_CertificateName FreeRDP_TcpConnectTimeout FreeRDP_SoftwareGdi FreeRDP_UnicodeInput FreeRDP_CertificateCallbackPreferPEM FreeRDP_HasHorizontalWheel FreeRDP_AsyncUpdate FreeRDP_AsyncChannels FreeRDP_GatewayUseSameCredentials FreeRDP_DisableWallpaper FreeRDP_DisableFullWindowDrag FreeRDP_DisableMenuAnims FreeRDP_DisableThemes FreeRDP_AllowFontSmoothing FreeRDP_BitmapCachePersistEnabled FreeRDP_PerformanceFlags FreeRDP_UseMultimon FreeRDP_MonitorCount FreeRDP_DesktopWidth FreeRDP_DesktopHeight FreeRDP_DesktopScaleFactor FreeRDP_DeviceScaleFactor PIXEL_FORMAT_BGRX32 PIXEL_FORMAT_BGRA32 FREERDP_ERROR_AUTHENTICATION_FAILED FREERDP_ERROR_CONNECT_LOGON_FAILURE FREERDP_ERROR_CONNECT_WRONG_PASSWORD VERIFY_CERT_FLAG_FP_IS_PEM RDP_NETCHAR_RESULT_TYPE_BW_AVG_RTT RDP_NETCHAR_RESULT_TYPE_BASE_RTT_BW_AVG_RTT CB_CAN_LOCK_CLIPDATA CB_STREAM_FILECLIP_ENABLED CB_USE_LONG_FORMAT_NAMES CB_CAPS_VERSION_2 CB_CAPSTYPE_GENERAL CB_CLIP_CAPS CB_FORMAT_LIST CB_FORMAT_LIST_RESPONSE CB_FORMAT_DATA_REQUEST CB_FORMAT_DATA_RESPONSE CB_FILECONTENTS_RESPONSE CB_RESPONSE_OK CB_RESPONSE_FAIL ERROR_ACCESS_DENIED ERROR_INVALID_DATA PTR_FLAGS_MOVE PTR_FLAGS_DOWN PTR_FLAGS_BUTTON1 PTR_FLAGS_BUTTON2 PTR_FLAGS_BUTTON3 PTR_FLAGS_HWHEEL PTR_FLAGS_WHEEL PTR_FLAGS_WHEEL_NEGATIVE KBD_FLAGS_RELEASE RDP_SCANCODE_LCONTROL RDP_SCANCODE_LMENU RDP_SCANCODE_DELETE RDP_SCANCODE_LWIN RDP_SCANCODE_KEY_V WINPR_KEYCODE_TYPE_XKB WINPR_KBD_TYPE_IBM_ENHANCED PNG_FORMAT_BGRA PNG_IMAGE_VERSION";
    for name in constants.split_whitespace().chain([
        "SPA_TYPE_Rectangle", "SPA_TYPE_Fraction", "SPA_FORMAT_VIDEO_size", "SPA_FORMAT_VIDEO_framerate",
        "SPA_TYPE_OBJECT_ParamBuffers", "SPA_PARAM_Buffers", "SPA_PARAM_BUFFERS_buffers", "SPA_PARAM_BUFFERS_blocks", "SPA_PARAM_BUFFERS_size", "SPA_PARAM_BUFFERS_stride",
        "PW_DIRECTION_OUTPUT", "PW_STREAM_FLAG_DRIVER", "PW_STREAM_FLAG_MAP_BUFFERS", "PW_STREAM_STATE_STREAMING",
        "AV_CODEC_ID_H264",
        "AVMEDIA_TYPE_VIDEO",
        "SPA_TYPE_Object",
        "SPA_TYPE_Id",
        "SPA_TYPE_Int",
        "SPA_TYPE_Long",
        "SPA_FORMAT_VIDEO_modifier",
        "SPA_POD_PROP_FLAG_MANDATORY",
        "SPA_TYPE_Choice",
        "SPA_CHOICE_Range",
        "SPA_TYPE_OBJECT_Format",
        "SPA_TYPE_OBJECT_ParamMeta",
        "SPA_PARAM_EnumFormat",
        "SPA_PARAM_Format",
        "SPA_PARAM_Meta",
        "SPA_FORMAT_mediaType",
        "SPA_FORMAT_mediaSubtype",
        "SPA_FORMAT_VIDEO_format",
        "SPA_MEDIA_TYPE_video",
        "SPA_MEDIA_SUBTYPE_raw",
        "SPA_VIDEO_FORMAT_BGRx",
        "SPA_VIDEO_FORMAT_BGRA",
        "SPA_VIDEO_FORMAT_RGBA",
        "SPA_META_Cursor",
        "SPA_PARAM_META_type",
        "SPA_PARAM_META_size",
        "PW_STREAM_FLAG_AUTOCONNECT",
        "RDP_NETCHAR_RESULT_TYPE_BASE_RTT_AVG_RTT",
        "PW_STREAM_FLAG_DONT_RECONNECT",
        "PW_DIRECTION_INPUT",
        "FreeRDP_LargePointerFlag",
        "LARGE_POINTER_FLAG_96x96",
        "LARGE_POINTER_FLAG_384x384",
        "GST_BUFFER_FLAG_CORRUPTED",
        "GST_BUFFER_FLAG_GAP",
        "PTR_XFLAGS_BUTTON1",
        "PTR_XFLAGS_BUTTON2",
        "PTR_XFLAGS_DOWN",
        "FreeRDP_HasExtendedMouseEvent",
        "FreeRDP_HasRelativeMouseEvent",
        "FreeRDP_AudioCapture",
        "FreeRDP_AudioPlayback",
        "FreeRDP_RemoteConsoleAudio",
        "FreeRDP_OsMajorType",
        "RDPGFX_CAPVERSION_8",
        "RDPGFX_CAPVERSION_81",
        "RDPGFX_CAPVERSION_10",
        "RDPGFX_CAPVERSION_101",
        "RDPGFX_CAPVERSION_102",
        "RDPGFX_CAPVERSION_103",
        "RDPGFX_CAPVERSION_104",
        "RDPGFX_CAPVERSION_105",
        "RDPGFX_CAPVERSION_106",
        "RDPGFX_CAPVERSION_106_ERR",
        "RDPGFX_CAPVERSION_107",
        "RDPGFX_CAPS_FLAG_AVC_DISABLED",
        "RDPGFX_CAPS_FLAG_AVC420_ENABLED",
        "RDPGFX_CODECID_AVC420",
        "RDPGFX_CODECID_AVC444",
        "RDPGFX_CODECID_AVC444v2",
        "RDPGFX_CODECID_UNCOMPRESSED",
        "WTSSessionId",
        "AV_PIX_FMT_YUV420P",
        "AV_PIX_FMT_NV12",
        "AV_PIX_FMT_YUYV422",
        "AV_PIX_FMT_BGR24",
        "AV_PIX_FMT_BGR0",
        "AV_PIX_FMT_VAAPI",
        "AV_PIX_FMT_DRM_PRIME",
        "AV_HWDEVICE_TYPE_VAAPI",
        "AV_HWDEVICE_TYPE_CUDA",
        "AV_PIX_FMT_CUDA",
        "AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX",
        "VAProfileAV1Profile0",
        "VAProfileH264ConstrainedBaseline",
        "VAEntrypointVLD",
        "GFX_PIXEL_FORMAT_XRGB_8888",
        "H264_CONTEXT_OPTION_RATECONTROL",
        "H264_RATECONTROL_CQP",
        "H264_CONTEXT_OPTION_BITRATE",
        "H264_CONTEXT_OPTION_FRAMERATE",
        "H264_CONTEXT_OPTION_QP",
        "H264_CONTEXT_OPTION_USAGETYPE",
        "H264_CONTEXT_OPTION_HW_ACCEL",
        "FREERDP_ERROR_CONNECT_TRANSPORT_FAILED",
        "FREERDP_ERROR_CONNECT_CANCELLED",
        "FreeRDP_ServerHostname",
        "FreeRDP_ServerPort",
        "FreeRDP_GfxH264",
        "FreeRDP_GfxAVC444",
        "FreeRDP_GfxAVC444v2",
        "INFO_TYPE_LOGON_PLAIN_NOTIFY",
        "INFO_TYPE_LOGON_LONG",
        "INFO_TYPE_LOGON_EXTENDED_INF",
        "FreeRDP_SupportMultitransport",
        "FreeRDP_MultitransportFlags",
        "FreeRDP_NetworkAutoDetect",
        "FreeRDP_NSCodecId",
        "CB_FILECONTENTS_REQUEST",
        "FreeRDP_RdpSecurity",
        "FreeRDP_ConsoleSession",
        "FreeRDP_RdpServerRsaKey",
        "FreeRDP_EncryptionMethods",
        "FreeRDP_EncryptionLevel",
        "FreeRDP_NoBitmapCompressionHeader",
        "FreeRDP_ClientBuild",
        "FreeRDP_VCChunkSize",
        "FreeRDP_RdpServerCertificate",
        "FreeRDP_NtlmSamFile",
        "FreeRDP_TLSMinVersion",
        "FreeRDP_KeyboardLayout",
        "FreeRDP_ServerAutoReconnectCookie",
        "FreeRDP_ClientAutoReconnectCookie",
        "Disconnect_Ultimatum_user_requested",
        "CONNECTION_STATE_CONNECT_TIME_AUTO_DETECT_REQUEST",
        "CONNECTION_STATE_FINALIZATION_PERSISTENT_KEY_LIST",

        "FreeRDP_ColorDepth",
        "FreeRDP_RemoteFxCodec",
        "FreeRDP_NSCodec",
        "FreeRDP_SurfaceCommandsEnabled",
        "FreeRDP_MultifragMaxRequestSize",
        "FreeRDP_MonitorDefArray",
        "FreeRDP_SupportMonitorLayoutPdu",
        "FreeRDP_SupportGraphicsPipeline",
        "FreeRDP_RefreshRect",
        "FreeRDP_SuppressOutput",
        "FreeRDP_Username",
        "FreeRDP_Domain",
        "FreeRDP_Authentication",
        "FreeRDP_DesktopResize",
        "FreeRDP_ServerMode",
        "FreeRDP_BitmapCacheEnabled",
        "FreeRDP_NegotiateSecurityLayer",
        "FreeRDP_SupportDynamicChannels",
    ]) {
        probe += &format!("printf(\"K {name} %llu\\n\", (unsigned long long)({name}));\n");
    }
    probe += "return 0;}\n";
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("abi_probe.c"), probe).unwrap();
    let flags = run(Command::new("pkg-config").args([
        "--cflags",
        "freerdp3",
        "freerdp-client3",
        "libavcodec",
        "winpr3",
        "libpng",
        "dbus-1",
        "libpipewire-0.3",
        "gstreamer-1.0",
    ]));
    let exe = out.join("abi_probe");
    let mut cc = Command::new(env::var("CC").unwrap_or("cc".into()));
    cc.args(["-std=gnu11", "-Werror", "-Wno-deprecated-declarations"])
        .args(flags.split_whitespace())
        .arg(out.join("abi_probe.c"))
        .arg("-o")
        .arg(&exe);
    run(&mut cc);
    let result = run(&mut Command::new(exe));
    let mut lines = result.lines();
    let mut rust = String::new();
    for (_, name, fields) in records {
        let nums: Vec<usize> = lines
            .next()
            .unwrap()
            .split_whitespace()
            .skip(1)
            .map(|v| v.parse().unwrap())
            .collect();
        let (size, align) = (nums[0], nums[1]);
        rust +=
            &format!("#[repr(C, align({align}))]\n#[derive(Clone, Copy)]\npub struct {name} {{\n");
        let mut cursor = 0;
        let mut checks = String::new();
        let mut layout = Vec::new();
        for (field, ty) in fields {
            let ns: Vec<usize> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .skip(1)
                .map(|v| v.parse().unwrap())
                .collect();
            layout.push((ns[0], ns[1], field, ty));
        }
        layout.sort_by_key(|v| v.0);
        for (offset, bytes, field, ty) in layout {
            if offset > cursor {
                rust += &format!("pub _pad{cursor}: [u8; {}],\n", offset - cursor);
            }
            let field = if field == "type" {
                "r#type".to_string()
            } else {
                field
            };
            // Some libc stat fields have different widths on x86_64 and AArch64.
            let ty = match (ty.as_str(), bytes) {
                ("u32_or_u64", 4) => "u32",
                ("u32_or_u64", 8) => "u64",
                ("i32_or_i64", 4) => "i32",
                ("i32_or_i64", 8) => "i64",
                ("u32_or_u64" | "i32_or_i64", _) => {
                    panic!("unsupported width {bytes} for {name}.{field}")
                }
                (ty, _) => ty,
            };
            rust += &format!("pub {field}: {ty},\n");
            checks += &format!(
                "assert!(std::mem::offset_of!({name}, {field}) == {offset}); assert!(std::mem::size_of::<{ty}>() == {bytes});\n"
            );
            cursor = offset + bytes;
        }
        if size > cursor {
            rust += &format!("pub _pad{cursor}: [u8; {}],\n", size - cursor);
        }
        rust += &format!(
            "}}\nconst _: () = {{ assert!(std::mem::size_of::<{name}>() == {size}); {checks} }};\n"
        );
    }
    for line in lines {
        let mut p = line.split_whitespace();
        assert_eq!(p.next(), Some("K"));
        rust += &format!(
            "pub const {}: u32 = {};\n",
            p.next().unwrap(),
            p.next().unwrap()
        );
    }
    fs::write(out.join("rdp_abi.rs"), rust).unwrap();
    for library in [
        "freerdp3",
        "freerdp-client3",
        "freerdp-server3",
        "avcodec",
        "avutil",
        "swscale",
        "EGL",
        "GL",
        "gbm",
        "va",
        "winpr3",
        "png16",
        "fuse3",
        "pipewire-0.3",
    ] {
        println!("cargo:rustc-link-lib={library}");
    }
}
