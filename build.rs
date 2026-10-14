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
    println!("cargo:rerun-if-changed=src/rdp/abi.schema");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let schema = fs::read_to_string("src/rdp/abi.schema").unwrap();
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
        "#include <stdio.h>\n#include <stddef.h>\n#include <freerdp/client.h>\n#include <freerdp/client/cliprdr.h>\n#include <freerdp/client/disp.h>\n#include <freerdp/client/cmdline.h>\n#include <freerdp/utils/cliprdr_utils.h>\n#include <freerdp/codec/color.h>\n#include <winpr/clipboard.h>\n#include <winpr/input.h>\n#include <netinet/tcp.h>\n#include <png.h>\n#include <dbus/dbus.h>\nint main(void) {\n",
    );
    for (c, _, fields) in &records {
        probe += &format!("printf(\"S %zu %zu\\n\", sizeof({c}), _Alignof({c}));\n");
        for (field, _) in fields {
            probe += &format!(
                "printf(\"F %zu %zu\\n\", offsetof({c}, {field}), sizeof((({c}*)0)->{field}));\n"
            );
        }
    }
    let constants = "RDP_CLIENT_INTERFACE_VERSION FreeRDP_SelectedProtocol FreeRDP_NlaSecurity FreeRDP_ExtSecurity FreeRDP_TlsSecurity FreeRDP_Password FreeRDP_GatewayEnabled FreeRDP_GatewayPassword FreeRDP_CertificateName FreeRDP_TcpConnectTimeout FreeRDP_SoftwareGdi FreeRDP_UnicodeInput FreeRDP_CertificateCallbackPreferPEM FreeRDP_HasHorizontalWheel FreeRDP_AsyncUpdate FreeRDP_AsyncChannels FreeRDP_GatewayUseSameCredentials FreeRDP_DisableWallpaper FreeRDP_DisableFullWindowDrag FreeRDP_DisableMenuAnims FreeRDP_DisableThemes FreeRDP_AllowFontSmoothing FreeRDP_BitmapCachePersistEnabled FreeRDP_PerformanceFlags FreeRDP_UseMultimon FreeRDP_MonitorCount FreeRDP_DesktopWidth FreeRDP_DesktopHeight FreeRDP_DesktopScaleFactor FreeRDP_DeviceScaleFactor PIXEL_FORMAT_BGRX32 PIXEL_FORMAT_BGRA32 FREERDP_ERROR_AUTHENTICATION_FAILED FREERDP_ERROR_CONNECT_LOGON_FAILURE FREERDP_ERROR_CONNECT_WRONG_PASSWORD VERIFY_CERT_FLAG_FP_IS_PEM RDP_NETCHAR_RESULT_TYPE_BW_AVG_RTT RDP_NETCHAR_RESULT_TYPE_BASE_RTT_BW_AVG_RTT CB_CAN_LOCK_CLIPDATA CB_STREAM_FILECLIP_ENABLED CB_USE_LONG_FORMAT_NAMES CB_CAPS_VERSION_2 CB_CAPSTYPE_GENERAL CB_CLIP_CAPS CB_FORMAT_LIST CB_FORMAT_LIST_RESPONSE CB_FORMAT_DATA_REQUEST CB_FORMAT_DATA_RESPONSE CB_FILECONTENTS_RESPONSE CB_RESPONSE_OK CB_RESPONSE_FAIL ERROR_ACCESS_DENIED ERROR_INVALID_DATA PTR_FLAGS_MOVE PTR_FLAGS_DOWN PTR_FLAGS_BUTTON1 PTR_FLAGS_BUTTON2 PTR_FLAGS_BUTTON3 PTR_FLAGS_HWHEEL PTR_FLAGS_WHEEL PTR_FLAGS_WHEEL_NEGATIVE KBD_FLAGS_RELEASE RDP_SCANCODE_LCONTROL RDP_SCANCODE_LMENU RDP_SCANCODE_DELETE RDP_SCANCODE_LWIN RDP_SCANCODE_KEY_V WINPR_KEYCODE_TYPE_XKB WINPR_KBD_TYPE_IBM_ENHANCED PNG_FORMAT_BGRA PNG_IMAGE_VERSION";
    for name in constants
        .split_whitespace()
        .chain(["FreeRDP_RdpSecurity", "FreeRDP_ConsoleSession"])
    {
        probe += &format!("printf(\"K {name} %llu\\n\", (unsigned long long)({name}));\n");
    }
    probe += "return 0;}\n";
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("abi_probe.c"), probe).unwrap();
    let flags = run(Command::new("pkg-config").args([
        "--cflags",
        "freerdp3",
        "freerdp-client3",
        "winpr3",
        "libpng",
        "dbus-1",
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
    for library in ["freerdp3", "freerdp-client3", "winpr3", "png16"] {
        println!("cargo:rustc-link-lib={library}");
    }
}
