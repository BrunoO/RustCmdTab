//! Launch-at-login registration via `SMAppService`.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::msg_send;

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

const SM_APP_SERVICE_STATUS_ENABLED: isize = 1;

fn main_app_service() -> Option<Retained<AnyObject>> {
    unsafe {
        let cls = objc2::runtime::AnyClass::get(c"SMAppService")?;
        msg_send![cls, mainAppService]
    }
}

pub(crate) fn is_launch_at_login_enabled() -> bool {
    let Some(svc) = main_app_service() else {
        return false;
    };
    let status: isize = unsafe { msg_send![&*svc, status] };
    status == SM_APP_SERVICE_STATUS_ENABLED
}

pub(crate) fn set_launch_at_login(enabled: bool) -> bool {
    let Some(svc) = main_app_service() else {
        return false;
    };
    unsafe {
        let mut err: *mut AnyObject = std::ptr::null_mut();
        if enabled {
            msg_send![&*svc, registerAndReturnError: &mut err]
        } else {
            msg_send![&*svc, unregisterAndReturnError: &mut err]
        }
    }
}
