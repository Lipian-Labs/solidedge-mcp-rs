// SPDX-License-Identifier: MIT OR Apache-2.0
//! The modal-dialog probe: what the server's main window is doing, read from the window manager
//! without the worker and without sending any window a message.
//!
//! The worker reads the root object's `hWnd` property once per attach and keeps it as a plain
//! integer ([`MainWindow`]); [`Session::dialog_state`](super::Session::dialog_state) then probes
//! that window on the calling thread, so it answers while the worker is stuck inside a COM call,
//! which is exactly when it is needed.
//!
//! Every call it makes only reads the window manager's own state: `IsWindow`,
//! `GetWindowThreadProcessId`, `IsHungAppWindow`, `IsWindowEnabled`, `IsWindowVisible`,
//! `GetLastActivePopup`, `GetWindow`, `EnumWindows`, `GetClassNameW` and
//! `InternalGetWindowText`. The title is read with `InternalGetWindowText` rather than
//! `GetWindowTextW`, because Microsoft documents that it "obtains the window text directly from
//! the window structure associated with the specified window's handle", "unlike GetWindowText
//! which obtains the text by sending the window a WM_GETTEXT message"; `GetWindowTextW` sends
//! that message to windows of the calling process ("if the target window is not responding and it
//! belongs to the calling application, GetWindowText will cause the calling application to become
//! unresponsive"). Microsoft marks `InternalGetWindowText` and `IsHungAppWindow` "not intended
//! for general use"; they are what lets the probe never block.
//!
//! Modality in Win32 means the owner is disabled while its dialog runs, so: a window that is
//! enabled has no modal dialog ([`DialogState::None`], even when it owns modeless popups); a
//! disabled one with an enabled, visible popup in its chain of owned windows is
//! [`DialogState::Modal`] (the deepest such popup, as nested dialogs stack); a disabled one
//! without such a popup is [`DialogState::Disabled`] (the dialog may belong to another top-level
//! window, or be on its way). A window whose thread has not read its messages for a while (about
//! five seconds, per `IsHungAppWindow`) is [`DialogState::Hung`]. The probe only looks: it never
//! enables, focuses, moves, closes or messages any window.

use std::ffi::c_void;
use std::fmt;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetClassNameW, GetLastActivePopup, GetWindow, GetWindowThreadProcessId,
    InternalGetWindowText, IsHungAppWindow, IsWindow, IsWindowVisible,
};
use windows::core::BOOL;

/// The most UTF-16 units of a dialog title kept.
pub const MAX_TITLE_UNITS: usize = 256;
/// The most UTF-16 units of a window class name kept (Windows itself allows 256).
pub const MAX_CLASS_UNITS: usize = 256;
/// The most top-level windows looked at when searching for a dialog.
const MAX_WINDOWS: usize = 16_384;
/// The longest chain of owners followed from a popup to the main window.
const MAX_OWNER_DEPTH: usize = 32;

/// What the server's main window is doing, from [`Session::dialog_state`](super::Session::dialog_state).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DialogState {
    /// The main window is enabled and responding: no modal dialog holds it.
    None,
    /// The main window is disabled and owns this enabled, visible popup: a modal dialog.
    Modal {
        /// The dialog's title, at most [`MAX_TITLE_UNITS`] UTF-16 units.
        title: String,
        /// Whether the title was longer and has been cut.
        title_truncated: bool,
        /// The dialog's window class name (`#32770` for a standard dialog box), at most
        /// [`MAX_CLASS_UNITS`] UTF-16 units.
        class: String,
    },
    /// The main window is disabled but owns no enabled, visible popup.
    Disabled,
    /// The window manager considers the main window's thread not responding.
    Hung,
    /// The probe cannot tell.
    Unknown {
        /// Why not.
        why: WhyUnknown,
    },
}

/// Why [`DialogState::Unknown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WhyUnknown {
    /// The session is not attached (never yet, or not since a disconnect), so no window is known.
    NotAttached,
    /// The root object has no `hWnd` property.
    NoWindowProperty,
    /// Reading `hWnd` failed (for example the server was busy) or gave no integer.
    WindowNotRead,
    /// `hWnd` named no window.
    NotAWindow,
    /// The window is gone, or its handle now belongs to another process.
    WindowGone,
}

impl fmt::Display for WhyUnknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAttached => "the session is not attached",
            Self::NoWindowProperty => "the application object has no hWnd property",
            Self::WindowNotRead => "the application's hWnd could not be read",
            Self::NotAWindow => "the application's hWnd names no window",
            Self::WindowGone => "the application's window is gone",
        })
    }
}

impl fmt::Display for DialogState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str("no modal dialog is open"),
            Self::Modal { title, title_truncated, class } => {
                let more = if *title_truncated { "..." } else { "" };
                write!(f, "waiting on a modal dialog titled {title:?}{more} (window class {class})")
            }
            Self::Disabled => f.write_str("the main window is disabled, but no dialog was found"),
            Self::Hung => f.write_str("the main window is not responding"),
            Self::Unknown { why } => write!(f, "unknown: {why}"),
        }
    }
}

/// The main window as the worker found it at attach, kept as plain integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MainWindow {
    NotAttached,
    NotExposed,
    NotRead,
    NotAWindow,
    /// A window handle and the process that owned it when it was read.
    Window {
        hwnd: isize,
        pid: u32,
    },
}

impl MainWindow {
    /// The probe's answer for this window.
    pub(crate) fn dialog_state(self) -> DialogState {
        let why = match self {
            Self::Window { hwnd, pid } => return probe(hwnd, Some(pid)),
            Self::NotAttached => WhyUnknown::NotAttached,
            Self::NotExposed => WhyUnknown::NoWindowProperty,
            Self::NotRead => WhyUnknown::WindowNotRead,
            Self::NotAWindow => WhyUnknown::NotAWindow,
        };
        DialogState::Unknown { why }
    }
}

fn hwnd(raw: isize) -> HWND {
    HWND(raw as *mut c_void)
}

fn exists(window: HWND) -> bool {
    // SAFETY: `IsWindow` accepts any value and only looks it up.
    unsafe { IsWindow(Some(window)) }.as_bool()
}

fn process_of(window: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is a live local the call writes; an invalid handle leaves it 0.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) };
    pid
}

/// The main window behind an `hWnd` value, with the process that owns it now.
pub(crate) fn identify(raw: isize) -> MainWindow {
    let window = hwnd(raw);
    if raw == 0 || !exists(window) {
        return MainWindow::NotAWindow;
    }
    match process_of(window) {
        0 => MainWindow::NotAWindow,
        pid => MainWindow::Window { hwnd: raw, pid },
    }
}

fn enabled(window: HWND) -> bool {
    // SAFETY: reads a style bit of the window; any handle is accepted.
    unsafe { IsWindowEnabled(window) }.as_bool()
}

fn visible(window: HWND) -> bool {
    // SAFETY: reads style bits of the window and its parents; any handle is accepted.
    unsafe { IsWindowVisible(window) }.as_bool()
}

/// Reads a window string through `read`, keeping at most `cap` units; also says whether it was
/// longer.
fn text(window: HWND, cap: usize, read: fn(HWND, &mut [u16]) -> i32) -> (String, bool) {
    // One unit for the terminating NUL and one to see that the text was longer than `cap`.
    let mut buffer = vec![0u16; cap.saturating_add(2)];
    let copied = read(window, &mut buffer);
    let copied = usize::try_from(copied).unwrap_or(0).min(buffer.len());
    let truncated = copied > cap;
    let mut kept = buffer.get(..copied.min(cap)).unwrap_or_default();
    // A cut between the halves of a surrogate pair would end in a lone high surrogate.
    if truncated && kept.last().is_some_and(|u| (0xD800..0xDC00).contains(u)) {
        kept = kept.split_last().map_or(kept, |(_, rest)| rest);
    }
    (String::from_utf16_lossy(kept), truncated)
}

fn title(window: HWND) -> (String, bool) {
    text(window, MAX_TITLE_UNITS, |w, b| {
        // SAFETY: `b` is a live buffer whose length the binding passes with it; the call copies
        // at most that many units, NUL included, out of the window structure (no message).
        unsafe { InternalGetWindowText(w, b) }
    })
}

fn class(window: HWND) -> String {
    text(window, MAX_CLASS_UNITS, |w, b| {
        // SAFETY: as for the title; the class name comes from the window's class record.
        unsafe { GetClassNameW(w, b) }
    })
    .0
}

unsafe extern "system" fn collect(window: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the address of the `Vec` that `top_level_windows` lends for the duration
    // of `EnumWindows`, which calls this on the same thread.
    let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
    if list.len() >= MAX_WINDOWS {
        return BOOL(0);
    }
    list.push(window);
    BOOL(1)
}

/// The desktop's top-level windows, at most [`MAX_WINDOWS`].
fn top_level_windows() -> Vec<HWND> {
    let mut list: Vec<HWND> = Vec::with_capacity(256);
    // SAFETY: `collect` only pushes into `list`, which outlives the call; `EnumWindows` does not
    // send messages. Its result only says whether `collect` stopped early, which the cap does.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&raw mut list as isize)) };
    list
}

/// How many owner steps lead from `window` to `owner`, if they do.
fn owner_depth(window: HWND, owner: HWND) -> Option<usize> {
    let mut current = window;
    for depth in 1..=MAX_OWNER_DEPTH {
        // SAFETY: reads the window's owner; an invalid handle or none is an error.
        current = unsafe { GetWindow(current, GW_OWNER) }.ok()?;
        if current == owner {
            return Some(depth);
        }
    }
    None
}

/// The enabled, visible popup the disabled `owner` is waiting on, if any.
fn modal_popup(owner: HWND) -> Option<HWND> {
    let usable = |w: HWND| w != owner && exists(w) && enabled(w) && visible(w);
    // What Windows itself brings forward when the disabled owner is clicked.
    // SAFETY: reads the owner's last active popup; returns the owner itself when there is none.
    let last = unsafe { GetLastActivePopup(owner) };
    if usable(last) && owner_depth(last, owner).is_some() {
        return Some(last);
    }
    top_level_windows()
        .into_iter()
        .filter(|w| usable(*w))
        .filter_map(|w| owner_depth(w, owner).map(|d| (d, w)))
        .max_by_key(|(d, _)| *d)
        .map(|(_, w)| w)
}

/// Probes the top-level window `raw`; with `pid`, a handle now owned by another process counts as
/// gone (handles are reused).
pub(crate) fn probe(raw: isize, pid: Option<u32>) -> DialogState {
    let window = hwnd(raw);
    if raw == 0 {
        return DialogState::Unknown { why: WhyUnknown::NotAWindow };
    }
    if !exists(window) || pid.is_some_and(|pid| process_of(window) != pid) {
        return DialogState::Unknown { why: WhyUnknown::WindowGone };
    }
    // SAFETY: asks the window manager whether the window's thread reads its messages; it sends
    // nothing to the window.
    if unsafe { IsHungAppWindow(window) }.as_bool() {
        return DialogState::Hung;
    }
    if enabled(window) {
        return DialogState::None;
    }
    match modal_popup(window) {
        Some(popup) => {
            let (title, title_truncated) = title(popup);
            DialogState::Modal { title, title_truncated, class: class(popup) }
        }
        None => DialogState::Disabled,
    }
}

/// Tests only: windows the test creates in its own process, off screen and never activated.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE,
        PeekMessageW, RegisterClassW, WINDOW_STYLE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_POPUP, WS_VISIBLE,
    };
    use windows::core::PCWSTR;

    /// The class of every test window.
    pub(crate) const CLASS: &str = "SeComProbeTestWindow";

    unsafe extern "system" fn procedure(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: the default handling of a message to a window of this thread.
        unsafe { DefWindowProcW(w, m, wp, lp) }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn register() {
        static DONE: OnceLock<()> = OnceLock::new();
        DONE.get_or_init(|| {
            let name = wide(CLASS);
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                // SAFETY: the module handle of this executable.
                hInstance: unsafe { GetModuleHandleW(None) }.unwrap().into(),
                lpszClassName: PCWSTR(name.as_ptr()),
                ..Default::default()
            };
            // SAFETY: `class` and the name it points at are live for the call, which copies them.
            assert_ne!(unsafe { RegisterClassW(&raw const class) }, 0);
        });
    }

    /// A top-level test window on the calling thread, destroyed on drop.
    pub(crate) struct TestWindow(pub(crate) HWND);

    impl TestWindow {
        /// Creates one titled `title`, owned by `owner`, shown (off screen) when `visible`.
        pub(crate) fn new(title: &str, owner: Option<&TestWindow>, visible: bool) -> Self {
            register();
            let class = wide(CLASS);
            let title = wide(title);
            let style = if visible { WS_POPUP | WS_VISIBLE } else { WS_POPUP };
            // SAFETY: the strings outlive the call; a popup off screen that never activates.
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    PCWSTR(class.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WINDOW_STYLE(style.0),
                    -32_000,
                    -32_000,
                    40,
                    40,
                    owner.map(|o| o.0),
                    None,
                    Some(GetModuleHandleW(None).unwrap().into()),
                    None,
                )
            }
            .unwrap();
            Self(hwnd)
        }

        pub(crate) fn raw(&self) -> isize {
            self.0.0 as isize
        }

        pub(crate) fn enable(&self, on: bool) {
            // SAFETY: a window of this thread; only its enabled state changes.
            let _ = unsafe { EnableWindow(self.0, on) };
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: a window this thread created and still owns.
            let _ = unsafe { DestroyWindow(self.0) };
        }
    }

    /// Reads this thread's messages, so the window manager sees it responding.
    pub(crate) fn pump() {
        let mut msg = MSG::default();
        // SAFETY: `msg` is a live local; standard message loop calls.
        while unsafe { PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            // SAFETY: as above.
            unsafe { DispatchMessageW(&raw const msg) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use super::testing::{CLASS, TestWindow, pump};
    use super::*;

    fn probed(window: &TestWindow) -> DialogState {
        pump();
        probe(window.raw(), Some(std::process::id()))
    }

    #[test]
    fn an_enabled_window_has_no_dialog() {
        let main = TestWindow::new("main", None, true);
        assert_eq!(probed(&main), DialogState::None);
        // A modeless popup does not make it modal.
        let tool = TestWindow::new("tool", Some(&main), true);
        assert_eq!(probed(&main), DialogState::None);
        drop(tool);
    }

    #[test]
    fn a_disabled_window_without_a_popup_is_disabled() {
        let main = TestWindow::new("main", None, true);
        main.enable(false);
        assert_eq!(probed(&main), DialogState::Disabled);
        // A hidden popup (a tooltip, say) is not a dialog.
        let hidden = TestWindow::new("hidden", Some(&main), false);
        assert_eq!(probed(&main), DialogState::Disabled);
        // Nor is a disabled one.
        let off = TestWindow::new("off", Some(&main), true);
        off.enable(false);
        assert_eq!(probed(&main), DialogState::Disabled);
        drop((hidden, off));
    }

    #[test]
    fn a_disabled_owner_with_an_enabled_popup_is_modal() {
        let main = TestWindow::new("main", None, true);
        let dialog = TestWindow::new("Save changes?", Some(&main), true);
        main.enable(false);
        assert_eq!(
            probed(&main),
            DialogState::Modal {
                title: "Save changes?".to_owned(),
                title_truncated: false,
                class: CLASS.to_owned()
            }
        );
        // A dialog over the dialog: the innermost one is the one waiting.
        let inner = TestWindow::new("Are you sure?", Some(&dialog), true);
        dialog.enable(false);
        assert!(
            matches!(probed(&main), DialogState::Modal { title, .. } if title == "Are you sure?")
        );
        // Closing it brings the first back.
        drop(inner);
        dialog.enable(true);
        assert!(
            matches!(probed(&main), DialogState::Modal { title, .. } if title == "Save changes?")
        );
    }

    #[test]
    fn a_long_title_is_capped() {
        let main = TestWindow::new("main", None, true);
        // An emoji straddling the cap: its high surrogate is at the last kept position.
        let long = format!("{}😀{}", "x".repeat(MAX_TITLE_UNITS - 1), "y".repeat(1000));
        let dialog = TestWindow::new(&long, Some(&main), true);
        main.enable(false);
        match probed(&main) {
            DialogState::Modal { title, title_truncated, class } => {
                assert!(title_truncated);
                assert_eq!(title, "x".repeat(MAX_TITLE_UNITS - 1), "the lone half is dropped");
                assert_eq!(class, CLASS);
            }
            other => panic!("{other:?}"),
        }
        drop(dialog);
        // Exactly the cap is not truncated.
        let exact = TestWindow::new(&"z".repeat(MAX_TITLE_UNITS), Some(&main), true);
        match probed(&main) {
            DialogState::Modal { title, title_truncated, .. } => {
                assert!(!title_truncated);
                assert_eq!(title.len(), MAX_TITLE_UNITS);
            }
            other => panic!("{other:?}"),
        }
        drop(exact);
    }

    #[test]
    fn null_destroyed_and_foreign_handles_are_unknown() {
        assert_eq!(probe(0, None), DialogState::Unknown { why: WhyUnknown::NotAWindow });
        assert_eq!(identify(0), MainWindow::NotAWindow);
        let main = TestWindow::new("main", None, true);
        let raw = main.raw();
        assert_eq!(identify(raw), MainWindow::Window { hwnd: raw, pid: std::process::id() });
        // The same handle claimed for another process counts as gone.
        let other = std::process::id().wrapping_add(4);
        assert_eq!(probe(raw, Some(other)), DialogState::Unknown { why: WhyUnknown::WindowGone });
        drop(main);
        assert_eq!(probe(raw, None), DialogState::Unknown { why: WhyUnknown::WindowGone });
        assert_eq!(identify(raw), MainWindow::NotAWindow);
        let gone = MainWindow::Window { hwnd: raw, pid: std::process::id() };
        assert_eq!(gone.dialog_state(), DialogState::Unknown { why: WhyUnknown::WindowGone });
        for (cached, why) in [
            (MainWindow::NotAttached, WhyUnknown::NotAttached),
            (MainWindow::NotExposed, WhyUnknown::NoWindowProperty),
            (MainWindow::NotRead, WhyUnknown::WindowNotRead),
            (MainWindow::NotAWindow, WhyUnknown::NotAWindow),
        ] {
            assert_eq!(cached.dialog_state(), DialogState::Unknown { why });
        }
    }

    /// A window whose thread stops reading messages is reported hung once the window manager
    /// says so (about five seconds).
    #[test]
    fn a_window_whose_thread_stops_reading_messages_is_hung() {
        let (made_tx, made) = mpsc::sync_channel(1);
        let (release, release_rx) = mpsc::sync_channel::<()>(1);
        let thread = std::thread::spawn(move || {
            // Hidden: a visible hung window would get a ghost from the shell.
            let window = TestWindow::new("hung", None, false);
            pump();
            made_tx.send(window.raw()).unwrap();
            // Blocks without reading messages.
            let _ = release_rx.recv_timeout(Duration::from_secs(60));
            drop(window);
        });
        let raw = made.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(probe(raw, Some(std::process::id())), DialogState::None);
        let started = Instant::now();
        loop {
            let state = probe(raw, Some(std::process::id()));
            if state == DialogState::Hung {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(30), "never hung: {state:?}");
            std::thread::sleep(Duration::from_millis(50));
        }
        release.send(()).unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn states_read_as_sentences() {
        let modal = DialogState::Modal {
            title: "Save".to_owned(),
            title_truncated: true,
            class: "#32770".to_owned(),
        };
        assert_eq!(
            modal.to_string(),
            "waiting on a modal dialog titled \"Save\"... (window class #32770)"
        );
        let unknown = DialogState::Unknown { why: WhyUnknown::NotAttached };
        assert_eq!(unknown.to_string(), "unknown: the session is not attached");
    }
}
