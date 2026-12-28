//! WindowServer metadata and cross-Space focus helpers via private SkyLight APIs.
//!
//! `CGWindowListCopyWindowInfo` returns windows from other Spaces, but it also
//! includes placeholder windows with no Space membership. `AXWindows` only
//! reports the current Space, so it cannot distinguish a real window on another
//! Space/full-screen Space from a placeholder.
//!
//! SkyLight's batched window query exposes Space membership and window state
//! without talking to the owning application. These symbols are loaded lazily
//! through `dlsym`; if unavailable, callers fall back to the public APIs.

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;
use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::sync::OnceLock;

type CgsConnectionId = u32;

/// Relevant WindowServer facts for one CGWindowID.
#[derive(Debug, Default)]
pub(crate) struct WindowServerFacts {
    pub(crate) space_type_mask: u64,
    pub(crate) tags: u64,
    pub(crate) title: String,
}

impl WindowServerFacts {
    /// Real application windows belong to a Space type (normal or full-screen).
    /// Placeholder/phantom windows report a zero Space mask.
    pub(crate) fn is_real_window(&self) -> bool {
        self.space_type_mask != 0
    }

    /// The WindowServer minimized bit is available for windows on any Space.
    pub(crate) fn is_minimized(&self) -> bool {
        self.tags & (1 << 60) != 0
    }
}

#[repr(C)]
struct ProcessSerialNumber {
    high_long: u32,
    low_long: u32,
}

type CgsMainConnectionIdFn = unsafe extern "C" fn() -> CgsConnectionId;
type WindowQueryWindowsFn =
    unsafe extern "C" fn(CgsConnectionId, *const c_void, i32) -> *const c_void;
type WindowQueryResultCopyWindowsFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
type WindowIteratorAdvanceFn = unsafe extern "C" fn(*const c_void) -> bool;
type WindowIteratorGetWindowIdFn = unsafe extern "C" fn(*const c_void) -> u32;
type WindowIteratorGetSpaceTypeMaskFn = unsafe extern "C" fn(*const c_void) -> u64;
type WindowIteratorGetTagsFn = unsafe extern "C" fn(*const c_void) -> u64;
type WindowIteratorCopyTitleFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
type SetFrontProcessWithOptionsFn = unsafe extern "C" fn(*mut ProcessSerialNumber, u32, u32) -> i32;
type PostEventRecordToFn = unsafe extern "C" fn(*mut ProcessSerialNumber, *mut u8) -> i32;
type CopySpacesForWindowsFn =
    unsafe extern "C" fn(CgsConnectionId, i32, *const c_void) -> *const c_void;
type CopyManagedDisplayForSpaceFn =
    unsafe extern "C" fn(CgsConnectionId, u64) -> *const c_void;
type ManagedDisplayGetCurrentSpaceFn = unsafe extern "C" fn(CgsConnectionId, *const c_void) -> u64;
type ManagedDisplaySetCurrentSpaceFn =
    unsafe extern "C" fn(CgsConnectionId, *const c_void, u64) -> i32;

struct SkyLightApi {
    cgs_main_connection_id: CgsMainConnectionIdFn,
    window_query_windows: WindowQueryWindowsFn,
    window_query_result_copy_windows: WindowQueryResultCopyWindowsFn,
    window_iterator_advance: WindowIteratorAdvanceFn,
    window_iterator_get_window_id: WindowIteratorGetWindowIdFn,
    window_iterator_get_space_type_mask: WindowIteratorGetSpaceTypeMaskFn,
    window_iterator_get_tags: WindowIteratorGetTagsFn,
    window_iterator_copy_title: WindowIteratorCopyTitleFn,
    set_front_process_with_options: SetFrontProcessWithOptionsFn,
    post_event_record_to: PostEventRecordToFn,
    copy_spaces_for_windows: CopySpacesForWindowsFn,
    copy_managed_display_for_space: CopyManagedDisplayForSpaceFn,
    managed_display_get_current_space: ManagedDisplayGetCurrentSpaceFn,
    managed_display_set_current_space: ManagedDisplaySetCurrentSpaceFn,
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn GetProcessForPID(pid: i32, psn: *mut ProcessSerialNumber) -> i32;
}

fn api() -> Option<&'static SkyLightApi> {
    static API: OnceLock<Option<SkyLightApi>> = OnceLock::new();
    API.get_or_init(|| unsafe { load_api() }).as_ref()
}

unsafe fn load_api() -> Option<SkyLightApi> {
    let handle = libc::dlopen(
        c"/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight".as_ptr(),
        libc::RTLD_LAZY | libc::RTLD_LOCAL,
    );
    if handle.is_null() {
        return None;
    }

    Some(SkyLightApi {
        cgs_main_connection_id: load_symbol(handle, c"CGSMainConnectionID")?,
        window_query_windows: load_symbol(handle, c"SLSWindowQueryWindows")?,
        window_query_result_copy_windows: load_symbol(handle, c"SLSWindowQueryResultCopyWindows")?,
        window_iterator_advance: load_symbol(handle, c"SLSWindowIteratorAdvance")?,
        window_iterator_get_window_id: load_symbol(handle, c"SLSWindowIteratorGetWindowID")?,
        window_iterator_get_space_type_mask: load_symbol(
            handle,
            c"SLSWindowIteratorGetSpaceTypeMask",
        )?,
        window_iterator_get_tags: load_symbol(handle, c"SLSWindowIteratorGetTags")?,
        window_iterator_copy_title: load_symbol(handle, c"SLSWindowIteratorCopyTitle")?,
        set_front_process_with_options: load_symbol(handle, c"_SLPSSetFrontProcessWithOptions")?,
        post_event_record_to: load_symbol(handle, c"SLPSPostEventRecordTo")?,
        copy_spaces_for_windows: load_symbol(handle, c"SLSCopySpacesForWindows")?,
        copy_managed_display_for_space: load_symbol(handle, c"SLSCopyManagedDisplayForSpace")?,
        managed_display_get_current_space: load_symbol(
            handle,
            c"SLSManagedDisplayGetCurrentSpace",
        )?,
        managed_display_set_current_space: load_symbol(
            handle,
            c"SLSManagedDisplaySetCurrentSpace",
        )?,
    })
}

unsafe fn load_symbol<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
    let ptr = libc::dlsym(handle, name.as_ptr());
    if ptr.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&ptr))
    }
}

/// Query WindowServer facts for a batch of CGWindowIDs.
pub(crate) fn query_windows(ids: &[u32]) -> Option<HashMap<u32, WindowServerFacts>> {
    if ids.is_empty() {
        return Some(HashMap::new());
    }
    let api = api()?;
    let numbers: Vec<CFNumber> = ids.iter().map(|&id| CFNumber::from(id as i64)).collect();
    let array = CFArray::from_CFTypes(&numbers);

    unsafe {
        let cid = (api.cgs_main_connection_id)();
        let query_ref =
            (api.window_query_windows)(cid, array.as_concrete_TypeRef() as *const c_void, 0);
        if query_ref.is_null() {
            return None;
        }
        let query = CFType::wrap_under_create_rule(query_ref);

        let iterator_ref = (api.window_query_result_copy_windows)(query.as_CFTypeRef());
        if iterator_ref.is_null() {
            return None;
        }
        let iterator = CFType::wrap_under_create_rule(iterator_ref);

        let mut facts = HashMap::with_capacity(ids.len());
        let max_rows = ids.len().saturating_mul(4).max(256);
        let mut rows = 0usize;
        while rows < max_rows && (api.window_iterator_advance)(iterator.as_CFTypeRef()) {
            rows += 1;
            let id = (api.window_iterator_get_window_id)(iterator.as_CFTypeRef());
            let title_ref = (api.window_iterator_copy_title)(iterator.as_CFTypeRef());
            let title = if title_ref.is_null() {
                String::new()
            } else {
                CFString::wrap_under_create_rule(title_ref as _).to_string()
            };
            facts.insert(
                id,
                WindowServerFacts {
                    space_type_mask: (api.window_iterator_get_space_type_mask)(
                        iterator.as_CFTypeRef(),
                    ),
                    tags: (api.window_iterator_get_tags)(iterator.as_CFTypeRef()),
                    title,
                },
            );
        }
        Some(facts)
    }
}

/// Switch the display showing `window_id` to a Space containing that window.
/// Returns true when the window is (or has been made) current on its display.
pub(crate) fn switch_to_window_space(window_id: u32) -> bool {
    let Some(api) = api() else {
        return false;
    };
    let number = CFNumber::from(window_id as i64);
    let wids = CFArray::from_CFTypes(&[number]);
    unsafe {
        let cid = (api.cgs_main_connection_id)();
        let spaces_ref = (api.copy_spaces_for_windows)(
            cid,
            7, // CGSAllSpacesMask
            wids.as_concrete_TypeRef() as *const c_void,
        );
        if spaces_ref.is_null() {
            return false;
        }
        let spaces: CFArray<*const c_void> = CFArray::wrap_under_create_rule(spaces_ref as _);
        let space_ids: Vec<u64> = spaces
            .get_all_values()
            .into_iter()
            .filter_map(|ptr| CFNumber::wrap_under_get_rule(ptr as _).to_i64())
            .filter(|id| *id > 0)
            .map(|id| id as u64)
            .collect();
        if space_ids.is_empty() {
            return false;
        }

        let mut first: Option<(*const c_void, u64)> = None;
        for sid in space_ids {
            let display_ref = (api.copy_managed_display_for_space)(cid, sid);
            if display_ref.is_null() {
                continue;
            }
            let display = CFString::wrap_under_create_rule(display_ref as _);
            let display_ref = display.as_concrete_TypeRef() as *const c_void;
            let current = (api.managed_display_get_current_space)(cid, display_ref);
            if current == sid {
                return true;
            }
            if first.is_none() {
                first = Some((display_ref, sid));
            }
        }

        let Some((display_ref, sid)) = first else {
            return false;
        };
        (api.managed_display_set_current_space)(cid, display_ref, sid) == 0
    }
}

/// Front `pid` with `window_id` as the target window. Passing the window ID
/// makes macOS switch to a Space showing that window when it is on another
/// Space/full-screen Space.
pub(crate) fn front_process_with_window(pid: i32, window_id: u32) -> bool {
    let Some(api) = api() else {
        return false;
    };
    let mut psn = ProcessSerialNumber {
        high_long: 0,
        low_long: 0,
    };
    unsafe {
        if GetProcessForPID(pid, &mut psn) != 0 {
            return false;
        }
        // 0x200 = kSLPSModeUserGenerated
        if (api.set_front_process_with_options)(&mut psn, window_id, 0x200) != 0 {
            return false;
        }
        make_key_window(api, &mut psn, window_id);
        true
    }
}

/// Make the target window key with a synthetic mouse down/up aimed far outside
/// its content. SkyLight applies focus/Space switching fully only once the
/// window becomes key.
unsafe fn make_key_window(api: &SkyLightApi, psn: &mut ProcessSerialNumber, window_id: u32) {
    let mut bytes = [0u8; 0x100];
    bytes[0x04] = 0xF8;
    bytes[0x3A] = 0x10;

    // CoreDrag reads the button mask independently of the event type.
    let left_button_down = core_graphics2::event_source::CGEventSource::button_state(
        core_graphics2::event_types::CGEventSourceStateID::CombinedSessionState,
        core_graphics2::event_types::CGMouseButton::Left,
    );
    bytes[0xC4] = if left_button_down { 1 } else { 0 };

    let point_x = 300_000.0f64.to_ne_bytes();
    let point_y = 300_000.0f64.to_ne_bytes();
    bytes[0x10..0x18].copy_from_slice(&point_x);
    bytes[0x18..0x20].copy_from_slice(&point_y);
    bytes[0x20..0x28].copy_from_slice(&point_x);
    bytes[0x28..0x30].copy_from_slice(&point_y);
    bytes[0x3C..0x40].copy_from_slice(&window_id.to_ne_bytes());

    bytes[0x08] = 0x01;
    (api.post_event_record_to)(psn, bytes.as_mut_ptr());
    bytes[0x08] = 0x02;
    (api.post_event_record_to)(psn, bytes.as_mut_ptr());
}
