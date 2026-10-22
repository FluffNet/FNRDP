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
        let cookie = login.and_then(|login| match login.cookie() {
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
            INFO_TYPE_LOGON_LONG,
            (&logon as *const HostLogonInfo).cast(),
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
    unsafe { send_cookie(context, &login.cookie()?) }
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
