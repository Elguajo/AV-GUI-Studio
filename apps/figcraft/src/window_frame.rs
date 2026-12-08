//! Keeps the custom (undecorated) title bar windows truly borderless on Windows (#1343).
//!
//! winit 0.30 gives an undecorated window the `WS_CAPTION | WS_BORDER` styles and hides the
//! non-client area by spreading the client rect over it (`WM_NCCALCSIZE`). On some systems the
//! desktop compositor still reserves that frame for the window surface: the content is drawn about
//! 30 px low (a black band above it) while the pointer keeps the un-offset client coordinates, so
//! clicks land on something other than what is drawn under them.
//!
//! winit 0.27 omitted those styles for undecorated windows and had no offset. [`WindowFrame`]
//! restores that: it strips `WS_CAPTION` and `WS_BORDER` from every window of this process that
//! draws its own title bar, and has Windows recalculate the frame. winit puts the styles back
//! whenever it changes the window flags (maximize, restore, ...), so the step runs every frame; it
//! reads each style and writes only when it differs, so it costs next to nothing.
//!
//! The same step also keeps each window on its monitor's work area: a maximized window is placed so
//! that the part Windows shows of it is exactly the work area ([`maximized_placement`]), and a
//! window opening bigger than the work area is fitted into it once ([`opening_placement`]).
//!
//! The same fix is in DesignCraft (#2139) and PhotoCraft (#2401). The long-term fix is in winit
//! (storytold/winit#17); this module goes when the pinned winit has it.
//!
//! The Windows calls go through safe `winsafe` wrappers (the workspace forbids `unsafe`). Which
//! windows are ours is found by enumerating this process's top-level windows of winit's window
//! class, so the main window and every other window opened later are covered alike, and a file
//! dialog or message box of the same process is left alone.

/// `WS_BORDER`.
#[cfg(any(windows, test))]
const WS_BORDER: u32 = 0x0080_0000;
/// `WS_CAPTION`, which already includes `WS_BORDER`.
#[cfg(any(windows, test))]
const WS_CAPTION: u32 = 0x00C0_0000;

/// `style` without the OS title bar and frame (`WS_CAPTION`, `WS_BORDER`). The sizing border
/// (`WS_THICKFRAME`) and the window buttons stay, so edge resizing, Aero snap and the system menu
/// keep working, as they did with winit 0.27's undecorated windows.
#[cfg(any(windows, test))]
pub fn borderless_style(style: u32) -> u32 {
    style & !(WS_CAPTION | WS_BORDER)
}

/// `WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX`: the frame bits a borderless
/// window keeps, all of which winit drops (with the rest of `WS_OVERLAPPEDWINDOW`) for full screen.
#[cfg(any(windows, test))]
const WS_WINDOW_FRAME: u32 = 0x0008_0000 | 0x0004_0000 | 0x0002_0000 | 0x0001_0000;

/// Whether `style` is a window winit has made full screen. Full screen from a maximized window
/// keeps `WS_MAXIMIZE`, and fitting it to the work area would put the taskbar back over it.
#[cfg(any(windows, test))]
pub fn is_fullscreen_style(style: u32) -> bool {
    style & WS_WINDOW_FRAME == 0
}

/// Where a maximized borderless window belongs: the monitor's work area grown by the sizing border
/// Windows hides on a maximized window, or `None` when it is already there. Rects are
/// `(left, top, right, bottom)` in screen pixels; `border` is the sizing border's thickness on each
/// side (`left, top, right, bottom`, positive).
///
/// Without `WS_CAPTION`, Windows maximizes a window over the whole monitor (plus its sizing border),
/// as it would a full-screen one, while winit's `WM_NCCALCSIZE` keeps the client area to the work
/// area: the rest of the window, over the taskbar, is a blank strip of non-client area. Placing the
/// window on the work area alone is not enough either: the compositor still clips the sizing
/// border off every side of a maximized window, so the desktop showed through an 8 px gap around
/// it and the outer 8 px of the app were cut off. Grown by that border, the visible part of the
/// window and its client area are both exactly the work area, as for a captioned window.
#[cfg(any(windows, test))]
pub fn maximized_placement(window: (i32, i32, i32, i32), work: (i32, i32, i32, i32), border: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let target = (work.0 - border.0, work.1 - border.1, work.2 + border.2, work.3 + border.3);
    (window != target).then_some(target)
}

/// Where a new window that does not fit its monitor's work area belongs: its size cut to the work
/// area and its position moved inside it, or `None` when it already fits. Rects are
/// `(left, top, right, bottom)` in screen pixels.
///
/// The window opens at 1440 x 900 points, which eframe only cuts to the monitor's *full* size.
/// On a smaller display (1920 x 1200 at 135 %, 1920 x 1080 at 125 % and up, 1366 x 768) the window
/// then covered the taskbar and ran past the bottom of the screen, its status bar and bottom
/// toolbar out of reach.
#[cfg(any(windows, test))]
pub fn opening_placement(window: (i32, i32, i32, i32), work: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let width = (window.2 - window.0).min(work.2 - work.0);
    let height = (window.3 - window.1).min(work.3 - work.1);
    let left = window.0.clamp(work.0, work.2 - width);
    let top = window.1.clamp(work.1, work.3 - height);
    let target = (left, top, left + width, top + height);
    (window != target).then_some(target)
}

/// The per-frame step that keeps the windows borderless; a no-op where the OS draws the frame
/// (macOS, Linux, the BSDs), where the app uses the system title bar, and in the browser.
pub struct WindowFrame {
    step: Option<Box<dyn FnMut()>>,
}

impl WindowFrame {
    /// The step for an app whose windows draw their own title bar when `custom_titlebar`.
    pub fn new(custom_titlebar: bool) -> Self {
        Self { step: platform::step(custom_titlebar) }
    }

    /// Run the step; call it once per frame, before the frame is laid out.
    pub fn run(&mut self) {
        if let Some(step) = self.step.as_mut() {
            step();
        }
    }

    #[cfg(test)]
    fn with_step(step: Box<dyn FnMut()>) -> Self {
        Self { step: Some(step) }
    }
}

#[cfg(windows)]
mod platform {
    use std::collections::HashSet;

    use winsafe::{HWND, HwndPlace, POINT, RECT, SIZE, co};

    /// winit's window class (`WindowAttributes`' default `class_name`).
    const WINIT_CLASS: &str = "Window Class";

    /// A step that strips the frame styles from this process's windows each call, or `None` when
    /// the app uses the system title bar (the windows are decorated).
    pub fn step(custom_titlebar: bool) -> Option<Box<dyn FnMut()>> {
        if !custom_titlebar {
            return None;
        }
        let pid = std::process::id();
        // The windows seen by the last step, by handle value (only compared, never used as one):
        // a window not among them is new and is fitted to its work area once.
        let mut seen: HashSet<usize> = HashSet::new();
        Some(Box::new(move || {
            let mut now = HashSet::with_capacity(seen.len());
            // The windows are handed over as real `HWND`s; nothing is wrapped from a raw handle.
            let _ = winsafe::EnumWindows(|hwnd| {
                if is_ours(&hwnd, pid) {
                    let key = hwnd.ptr() as usize;
                    strip(&hwnd);
                    if !seen.contains(&key) {
                        fit_opening(&hwnd);
                    }
                    fit_maximized(&hwnd);
                    now.insert(key);
                }
                true
            });
            seen = now;
        }))
    }

    /// Whether `hwnd` is one of this process's winit windows.
    fn is_ours(hwnd: &HWND, pid: u32) -> bool {
        hwnd.GetWindowThreadProcessId().1 == pid && matches!(hwnd.GetClassName().as_deref(), Ok(WINIT_CLASS))
    }

    /// Removes `WS_CAPTION`/`WS_BORDER` and has Windows recalculate the frame; a no-op once they
    /// are gone.
    fn strip(hwnd: &HWND) {
        let style = hwnd.style();
        // The decision is the tested arithmetic; the write uses the same bits as winsafe's flags.
        if super::borderless_style(style.raw()) == style.raw() {
            return;
        }
        hwnd.set_style(style & !(co::WS::CAPTION | co::WS::BORDER));
        let _ = hwnd.SetWindowPos(
            HwndPlace::None,
            POINT::new(),
            SIZE::new(),
            co::SWP::FRAMECHANGED | co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOZORDER | co::SWP::NOACTIVATE,
        );
    }

    /// Fits a window opening bigger than its monitor's work area into it; a no-op for a window that
    /// fits, or opens maximized or minimized. Runs once per window, so a window the user moves
    /// partly off screen later stays where it is put.
    fn fit_opening(hwnd: &HWND) {
        if hwnd.IsZoomed() || hwnd.IsIconic() || super::is_fullscreen_style(hwnd.style().raw()) {
            return;
        }
        let (Ok(window), Ok(info)) = (hwnd.GetWindowRect(), hwnd.MonitorFromWindow(co::MONITOR::DEFAULTTONEAREST).GetMonitorInfo()) else {
            return;
        };
        let w = info.rcWork;
        let Some((left, top, right, bottom)) =
            super::opening_placement((window.left, window.top, window.right, window.bottom), (w.left, w.top, w.right, w.bottom))
        else {
            return;
        };
        let _ = hwnd.SetWindowPos(
            HwndPlace::None,
            POINT::with(left, top),
            SIZE::with(right - left, bottom - top),
            co::SWP::NOZORDER | co::SWP::NOACTIVATE,
        );
    }

    /// Moves a maximized window, which Windows spreads over the whole monitor once it has no
    /// caption, onto its monitor's work area (grown by the sizing border Windows hides); a no-op
    /// when it is there, not maximized, or full screen. The window stays maximized and keeps its
    /// restore position.
    ///
    /// The move also has Windows recalculate the frame (`SWP_FRAMECHANGED`): without it, a window
    /// leaving full screen for maximized came back with its sizing border unclipped, 8 px of blank
    /// frame past the work area's left, top and right edges (onto a neighbouring monitor).
    fn fit_maximized(hwnd: &HWND) {
        if !hwnd.IsZoomed() || super::is_fullscreen_style(hwnd.style().raw()) {
            return;
        }
        let (Ok(window), Ok(info)) = (hwnd.GetWindowRect(), hwnd.MonitorFromWindow(co::MONITOR::DEFAULTTONEAREST).GetMonitorInfo()) else {
            return;
        };
        // The frame the window's own styles have at its DPI: the border Windows clips off a
        // maximized window. Zero when it cannot be had, which keeps the window on the work area.
        let frame =
            winsafe::AdjustWindowRectExForDpi(RECT::default(), hwnd.style(), false, hwnd.style_ex(), hwnd.GetDpiForWindow()).unwrap_or_default();
        let w = info.rcWork;
        let Some((left, top, right, bottom)) = super::maximized_placement(
            (window.left, window.top, window.right, window.bottom),
            (w.left, w.top, w.right, w.bottom),
            (-frame.left, -frame.top, frame.right, frame.bottom),
        ) else {
            return;
        };
        let _ = hwnd.SetWindowPos(
            HwndPlace::None,
            POINT::with(left, top),
            SIZE::with(right - left, bottom - top),
            co::SWP::FRAMECHANGED | co::SWP::NOZORDER | co::SWP::NOACTIVATE,
        );
    }
}

#[cfg(not(windows))]
mod platform {
    pub fn step(_custom_titlebar: bool) -> Option<Box<dyn FnMut()>> {
        None
    }
}

#[cfg(test)]
mod window_frame_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{WS_BORDER, WS_CAPTION, WindowFrame, borderless_style, is_fullscreen_style, maximized_placement, opening_placement};

    #[test]
    fn a_maximized_window_over_the_whole_monitor_moves_to_the_work_area_and_its_hidden_border() {
        // 1920x1200 monitor with a 65 px taskbar at 135 %: Windows put the captionless window over
        // all of it, and clips an 8 px sizing border off each side of a maximized window.
        let work = (0, 0, 1920, 1135);
        let border = (8, 8, 8, 8);
        assert_eq!(maximized_placement((-8, -8, 1928, 1208), work, border), Some((-8, -8, 1928, 1143)));
        // A second monitor left of the first, taskbar on top.
        let work = (-1920, 48, 0, 1080);
        assert_eq!(maximized_placement((-1928, -8, 8, 1088), work, border), Some((-1928, 40, 8, 1088)));
    }

    #[test]
    fn a_window_exactly_on_the_work_area_is_grown_so_its_clipped_border_leaves_no_gap() {
        // The placement before this fix: visible part 8 px inside the work area on every side.
        assert_eq!(maximized_placement((0, 0, 1920, 1135), (0, 0, 1920, 1135), (8, 8, 8, 8)), Some((-8, -8, 1928, 1143)));
    }

    #[test]
    fn a_window_already_in_place_is_left_alone() {
        assert_eq!(maximized_placement((-8, -8, 1928, 1143), (0, 0, 1920, 1135), (8, 8, 8, 8)), None);
        // No border known: the work area itself.
        assert_eq!(maximized_placement((0, 0, 1920, 1135), (0, 0, 1920, 1135), (0, 0, 0, 0)), None);
    }

    #[test]
    fn a_window_opening_bigger_than_the_work_area_is_cut_to_it_and_moved_inside() {
        // 1440 x 900 points cut by eframe to the 1920 x 1200 monitor, placed at Windows' cascade.
        let work = (0, 0, 1920, 1135);
        assert_eq!(opening_placement((2, 29, 1922, 1229), work), Some((0, 0, 1920, 1135)));
        // Too tall only: the width and the left edge stay.
        assert_eq!(opening_placement((100, 40, 1500, 1240), work), Some((100, 0, 1500, 1135)));
        // A monitor left of the primary, taskbar on top.
        assert_eq!(opening_placement((-1900, 30, -100, 1100), (-1920, 48, 0, 1080)), Some((-1900, 48, -100, 1080)));
    }

    #[test]
    fn a_window_that_fits_is_left_alone() {
        assert_eq!(opening_placement((200, 100, 1640, 1000), (0, 0, 1920, 1135)), None);
        assert_eq!(opening_placement((0, 0, 1920, 1135), (0, 0, 1920, 1135)), None);
    }

    #[test]
    fn a_fitting_window_partly_off_the_work_area_is_moved_inside() {
        // Opening past the bottom (the cascade) but small enough: moved up, size kept.
        assert_eq!(opening_placement((50, 700, 1050, 1300), (0, 0, 1920, 1135)), Some((50, 535, 1050, 1135)));
    }

    #[cfg(windows)]
    #[test]
    fn the_style_bits_match_winsafes() {
        use winsafe::co;
        assert_eq!(co::WS::CAPTION.raw(), WS_CAPTION);
        assert_eq!(co::WS::BORDER.raw(), WS_BORDER);
        assert_eq!((co::WS::SYSMENU | co::WS::THICKFRAME | co::WS::MINIMIZEBOX | co::WS::MAXIMIZEBOX).raw(), super::WS_WINDOW_FRAME);
    }

    const WS_SYSMENU: u32 = 0x0008_0000;
    const WS_THICKFRAME: u32 = 0x0004_0000;
    const WS_MINIMIZEBOX: u32 = 0x0002_0000;
    const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
    const WS_VISIBLE: u32 = 0x1000_0000;

    #[test]
    fn the_borderless_style_drops_the_caption_and_border_only() {
        let decorated = WS_CAPTION | WS_BORDER | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_VISIBLE;
        let bare = borderless_style(decorated);
        assert_eq!(bare & WS_CAPTION, 0, "caption gone");
        assert_eq!(bare & WS_BORDER, 0, "border gone");
        assert_eq!(bare & WS_THICKFRAME, WS_THICKFRAME, "edge resizing kept");
        assert_eq!(bare & (WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_SYSMENU), WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_SYSMENU, "window buttons kept");
        assert_eq!(bare & WS_VISIBLE, WS_VISIBLE, "unrelated bits kept");
    }

    #[test]
    fn full_screen_is_told_from_a_maximized_borderless_window() {
        const WS_MAXIMIZE: u32 = 0x0100_0000;
        const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
        const WS_CLIPCHILDREN: u32 = 0x0200_0000;
        // What the probe read on Windows 11: maximized borderless, then F11 from there.
        let maximized = WS_VISIBLE | WS_MAXIMIZE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
        assert_eq!(maximized, 0x170F_0000);
        assert!(!is_fullscreen_style(maximized));
        assert!(is_fullscreen_style(0x1700_0000), "full screen keeps WS_MAXIMIZE but no frame bits");
        // A fixed-size window still has its system menu: not full screen.
        assert!(!is_fullscreen_style(WS_VISIBLE | WS_CLIPSIBLINGS | WS_SYSMENU));
    }

    #[test]
    fn an_already_borderless_style_is_unchanged_so_no_frame_change_is_made() {
        let bare = WS_THICKFRAME | WS_SYSMENU | WS_MAXIMIZEBOX | WS_MINIMIZEBOX | WS_VISIBLE;
        assert_eq!(borderless_style(bare), bare);
        assert_eq!(borderless_style(borderless_style(bare | WS_CAPTION)), bare);
    }

    #[test]
    fn the_step_runs_each_time_the_frame_runs_it() {
        let calls = Arc::new(AtomicUsize::new(0));
        let n = calls.clone();
        let mut frame = WindowFrame::with_step(Box::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
        }));
        for _ in 0..3 {
            frame.run();
        }
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn no_step_is_fine() {
        // Decorated windows and other platforms have no step; running must do nothing.
        let mut frame = WindowFrame::new(false);
        frame.run();
    }
}
