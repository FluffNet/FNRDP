//! Tell ordinary clients that logon completed so they can recover a lost link.
use crate::rdp::abi::*;
use std::{ffi::CString, ptr};

pub unsafe fn announce(
    context: *mut Context,
    user: &str,
    login: Option<&mut super::guard::Login>,
) -> Result<(), String> {
    unsafe {
        let update = (*context.cast::<HostContext>()).update;
        let send = (*update)
            .SaveSessionInfo
            .ok_or("Missing server logon callback")?;
        let username = CString::new(user).map_err(|_| "Invalid account name")?;
        let mut logon: HostLogonInfo = zero();
        let classic = freerdp_settings_get_uint32((*context).settings, FreeRDP_SelectedProtocol) == 0;
        let cookie = login.filter(|_| !classic).and_then(|login| match login.cookie() {
            Ok(cookie) => Some(cookie),
            Err(error) => {
                eprintln!("Reconnect grant unavailable: {error}");
                None
            }
        });
        logon.sessionId = cookie
            .as_ref()
            .map_or_else(super::auth::uid, |cookie| cookie.id);
        logon.username = username.as_ptr().cast_mut();
        logon.domain = ptr::null_mut();
        if send(
            context,
            if classic { INFO_TYPE_LOGON_PLAIN_NOTIFY } else { INFO_TYPE_LOGON_LONG },
            if classic { ptr::null() } else { (&logon as *const HostLogonInfo).cast() },
        ) == 0
        {
            return Err("Cannot announce the authenticated desktop".into());
        }
        if let Some(cookie) = cookie {
            send_cookie(context, &cookie)?;
        }
        eprintln!(
            "Authenticated desktop announced; standard reconnect grant issued when available"
        );
        Ok(())
    }
}
pub unsafe fn refresh(
    context: *mut Context,
    login: &mut super::guard::Login,
) -> Result<(), String> {
    unsafe {
        if freerdp_settings_get_uint32((*context).settings, FreeRDP_SelectedProtocol) == 0 {
            // Reconnect grants are bound to TLS. Classic clients use password
            // sign-in and the original logon notification, without extensions.
            return Ok(());
        }
        send_cookie(context, &login.cookie()?)
    }
}
unsafe fn send_cookie(
    context: *mut Context,
    cookie: &super::reconnect::Cookie,
) -> Result<(), String> {
    unsafe {
        let update = (*context.cast::<HostContext>()).update;
        let send = (*update)
            .SaveSessionInfo
            .ok_or("Missing server logon callback")?;
        let mut extended: HostLogonExtended = zero();
        extended.haveCookie = 1;
        extended.LogonId = cookie.id;
        extended.ArcRandomBits = cookie.random;
        // The root PAM broker grants this only after authenticated desktop
        // startup, and consumes its verifier once within a bounded drop window.
        let result = send(
            context,
            INFO_TYPE_LOGON_EXTENDED_INF,
            (&extended as *const HostLogonExtended).cast(),
        );
        crate::crypto::erase(&mut extended.ArcRandomBits);
        if result == 0 {
            return Err("Cannot announce automatic reconnection support".into());
        }
        eprintln!("Standard RDP reconnect cookie refreshed");
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn accepted(context: *mut Context, kind: u32, data: *const std::ffi::c_void) -> i32 {
        unsafe {
            let classic = freerdp_settings_get_uint32((*context).settings, FreeRDP_SelectedProtocol) == 0;
            i32::from(if classic {
                kind == INFO_TYPE_LOGON_PLAIN_NOTIFY && data.is_null()
            } else {
                kind == INFO_TYPE_LOGON_LONG && !data.is_null()
                    && std::ffi::CStr::from_ptr((*data.cast::<HostLogonInfo>()).username).to_bytes() == b"sy"
            })
        }
    }
    #[test]
    fn classic_logon_uses_a_plain_notification_and_tls_retains_long_logon_info() {
        unsafe extern "C" {
            fn freerdp_settings_new(flags: u32) -> *mut std::ffi::c_void;
            fn freerdp_settings_free(settings: *mut std::ffi::c_void);
        }
        unsafe {
            for protocol in [0, 1] {
                let settings = freerdp_settings_new(1);
                assert!(!settings.is_null());
                freerdp_settings_set_uint32(settings, FreeRDP_SelectedProtocol, protocol);
                let mut update: HostUpdate = zero();
                update.SaveSessionInfo = Some(accepted);
                let mut context: HostContext = zero();
                context.settings = settings;
                context.update = &mut update;
                assert!(announce((&mut context as *mut HostContext).cast(), "sy", None).is_ok());
                freerdp_settings_free(settings);
            }
        }
    }
}
