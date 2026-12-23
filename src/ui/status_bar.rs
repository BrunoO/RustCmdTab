//! Menu bar status item (`NSStatusBar`) with Quit, Launch at Login, and Permissions.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSString};
use std::cell::RefCell;

#[link(name = "ServiceManagement", kind = "framework")]
extern "C" {}

const SM_APP_SERVICE_STATUS_ENABLED: isize = 1;

struct StatusBarIvars {
    on_show: fn(),
    on_permissions: fn(),
    login_item: Retained<NSMenuItem>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AltTabStatusBarHandler"]
    #[ivars = StatusBarIvars]
    struct StatusBarHandler;

    impl StatusBarHandler {
        #[unsafe(method(showSwitcher:))]
        fn show_switcher(&self, _sender: &NSMenuItem) {
            (self.ivars().on_show)();
        }

        #[unsafe(method(toggleLaunchAtLogin:))]
        fn toggle_launch_at_login(&self, _sender: &NSMenuItem) {
            let currently_enabled = is_launch_at_login_enabled();
            let _ = set_launch_at_login(!currently_enabled);
            let now_enabled = is_launch_at_login_enabled();
            self.ivars()
                .login_item
                .setState(if now_enabled { 1 } else { 0 });
        }

        #[unsafe(method(openPermissions:))]
        fn open_permissions(&self, _sender: &NSMenuItem) {
            (self.ivars().on_permissions)();
        }

        #[unsafe(method(showHelp:))]
        fn show_help(&self, _sender: &NSMenuItem) {
            let mtm = MainThreadMarker::from(self);
            super::alert::show_alert(
                mtm,
                "RustCmdTab — Shortcuts",
                "Cmd+Tab / Option+Tab: open switcher (Cmd+Shift+Tab reverses)\n\
                 Tab / Up / Down: navigate\n\
                 Type: filter windows and tabs\n\
                 Right / Left: expand or collapse tabs\n\
                 Enter: switch\n\
                 Esc: clear filter or cancel\n\
                 Cmd+T: expand tabs\n\
                 Cmd+W: close selected tab or window\n\
                 Cmd+M: minimize window\n\
                 Cmd+Q: quit app\n\
                 1-9 / Home / End / PageUp / PageDown: quick navigation",
                None,
            );
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: &NSMenuItem) {
            let mtm = MainThreadMarker::from(self);
            let app = NSApplication::sharedApplication(mtm);
            app.terminate(None);
        }
    }
);

impl StatusBarHandler {
    fn new(
        mtm: MainThreadMarker,
        on_show: fn(),
        on_permissions: fn(),
        login_item: Retained<NSMenuItem>,
    ) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(StatusBarIvars {
            on_show,
            on_permissions,
            login_item,
        });
        unsafe { msg_send![super(this), init] }
    }
}

struct StatusBarState {
    _item: Retained<NSStatusItem>,
    _handler: Retained<StatusBarHandler>,
}

thread_local! {
    static STATUS_BAR: RefCell<Option<StatusBarState>> = const { RefCell::new(None) };
}

fn main_app_service() -> Option<Retained<AnyObject>> {
    unsafe {
        let cls = objc2::runtime::AnyClass::get(c"SMAppService")?;
        msg_send![cls, mainAppService]
    }
}

fn is_launch_at_login_enabled() -> bool {
    let Some(svc) = main_app_service() else {
        return false;
    };
    let status: isize = unsafe { msg_send![&*svc, status] };
    status == SM_APP_SERVICE_STATUS_ENABLED
}

fn set_launch_at_login(enabled: bool) -> bool {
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

/// Install the menu bar status item (`NSStatusBar`).
pub fn init_status_bar(mtm: MainThreadMarker, on_show: fn(), on_permissions: fn()) {
    let status_bar = NSStatusBar::systemStatusBar();
    let item = status_bar.statusItemWithLength(NSVariableStatusItemLength);

    if let Some(btn) = item.button(mtm) {
        let sym = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("rectangle.stack"),
            Some(&NSString::from_str("RustCmdTab")),
        );
        if let Some(img) = sym {
            img.setTemplate(true);
            btn.setImage(Some(&img));
        } else {
            btn.setTitle(&NSString::from_str("⌘⇥"));
        }
    }

    let menu = NSMenu::new(mtm);

    let header = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("RustCmdTab"),
            None,
            &NSString::from_str(""),
        )
    };
    header.setEnabled(false);
    menu.addItem(&header);

    let show_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Show Switcher"),
            Some(sel!(showSwitcher:)),
            &NSString::from_str(""),
        )
    };
    menu.addItem(&show_item);

    menu.addItem(&NSMenuItem::separatorItem(mtm));

    let login_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Launch at Login"),
            Some(sel!(toggleLaunchAtLogin:)),
            &NSString::from_str(""),
        )
    };
    login_item.setState(if is_launch_at_login_enabled() { 1 } else { 0 });
    menu.addItem(&login_item);

    let perm_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Privacy & Security Settings…"),
            Some(sel!(openPermissions:)),
            &NSString::from_str(""),
        )
    };
    menu.addItem(&perm_item);

    let help_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("About RustCmdTab / Shortcuts…"),
            Some(sel!(showHelp:)),
            &NSString::from_str(""),
        )
    };
    menu.addItem(&help_item);

    menu.addItem(&NSMenuItem::separatorItem(mtm));

    let quit_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Quit RustCmdTab"),
            Some(sel!(quitApp:)),
            &NSString::from_str("q"),
        )
    };
    menu.addItem(&quit_item);

    let handler = StatusBarHandler::new(mtm, on_show, on_permissions, login_item.clone());
    unsafe {
        show_item.setTarget(Some(&*handler));
        login_item.setTarget(Some(&*handler));
        perm_item.setTarget(Some(&*handler));
        help_item.setTarget(Some(&*handler));
        quit_item.setTarget(Some(&*handler));
    }

    item.setMenu(Some(&menu));

    STATUS_BAR.with(|s| {
        *s.borrow_mut() = Some(StatusBarState {
            _item: item,
            _handler: handler,
        });
    });
}
