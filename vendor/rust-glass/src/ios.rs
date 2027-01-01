//! What winit leaves out on iOS: a keyboard that composes, the clipboard and links.

#[cfg(target_os = "ios")]
#[link(name = "UniformTypeIdentifiers", kind = "framework")]
unsafe extern "C" {}

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use objc2::encode::{Encode, Encoding};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use unicode_segmentation::UnicodeSegmentation;
use winit::event_loop::ActiveEventLoop;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

use crate::input::{Event, Key};

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    static UIKeyboardWillChangeFrameNotification: &'static NSString;
    static UIKeyboardFrameEndUserInfoKey: &'static NSString;
    static UIApplicationWillResignActiveNotification: &'static NSString;
    static UIApplicationDidBecomeActiveNotification: &'static NSString;
}
#[link(name = "SafariServices", kind = "framework")]
unsafe extern "C" {}

type Send = Box<dyn Fn(Vec<Event>)>;

thread_local! {
    static SEND: RefCell<Option<Send>> = const { RefCell::new(None) };
    /// What the text field had after the last change.
    static TYPED: RefCell<String> = const { RefCell::new(String::new()) };
    static KEYBOARD: Cell<f32> = const { Cell::new(0.0) };
    /// When a system `deleteBackward` was last delivered.
    static DEL_BACK: RefCell<Option<Instant>> = const { RefCell::new(None) };
    /// The fallback repeat timer while the system is not repeating deletes.
    static DEL_TIMER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static DEL_REPEATS: Cell<usize> = const { Cell::new(0) };
}

thread_local! {
    /// The root view controller, remembered so a package file can be handed
    /// to the share sheet without a window at hand.
    static CONTROLLER: Cell<usize> = const { Cell::new(0) };
}

/// Stops the fallback delete-repeat timer, if it is running.
fn stop_repeating_delete() {
    DEL_TIMER.with(|t| {
        if let Some(timer) = t.borrow_mut().take() {
            unsafe { let () = msg_send![&*timer, invalidate]; }
        }
    });
    DEL_BACK.with(|t| *t.borrow_mut() = None);
    DEL_REPEATS.set(0);
}

fn send(events: Vec<Event>) {
    SEND.with_borrow(|s| {
        if let Some(s) = s {
            s(events)
        }
    });
}

/// How much of the bottom of the screen the keyboard covers, in points.
pub(crate) fn keyboard_height() -> f32 {
    KEYBOARD.get()
}

/// Forgets the keyboard height when the window goes away, so coming
/// back from another app does not inherit a keyboard that is not
/// actually up (and the bars it pushed off screen).
pub(crate) fn reset_keyboard_height() {
    KEYBOARD.set(0.);
}

/// The alternate app icon by name, or the primary one for `None`
/// (iOS only; a name missing from the bundle simply does nothing).
pub(crate) fn set_app_icon(name: Option<&str>) {
    use block2::RcBlock;
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(UIApplication), sharedApplication];
        // A nil completion handler silently drops the swap on
        // recent iOS; hand over a real (empty) block.
        let handler = RcBlock::new(|_: *mut AnyObject| {});
        match name {
            Some(name) => {
                let icon = NSString::from_str(name);
                let () = msg_send![&*app, setAlternateIconName: &*icon, completionHandler: &*handler];
            }
            None => {
                let () = msg_send![&*app, setAlternateIconName: std::ptr::null::<NSString>(), completionHandler: &*handler];
            }
        }
    }
}

/// The major version of the iOS (or iPadOS) the app runs on, read once from
/// `operatingSystemVersionString` (for example "Version 17.4 (Build ...)").
/// 0 when it cannot be read. Reading the string instead of the version
/// struct keeps this free of any symbol newer than the oldest supported
/// system: everything here is looked up at runtime.
pub fn os_major() -> u32 {
    static MAJOR: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MAJOR.get_or_init(|| unsafe {
        let Some(process) = AnyClass::get(c"NSProcessInfo") else { return 0 };
        let info: Option<Retained<AnyObject>> = msg_send![process, processInfo];
        let Some(info) = info else { return 0 };
        let version: Option<Retained<NSString>> = msg_send![&*info, operatingSystemVersionString];
        let version = version.map(|v| v.to_string()).unwrap_or_default();
        version
            .split(|c: char| !c.is_ascii_digit())
            .find(|part| !part.is_empty())
            .and_then(|part| part.parse().ok())
            .unwrap_or(0)
    })
}

/// The keys that turn `old` into `new`, for a caret that stands at the end of both.
fn difference(old: &str, new: &str) -> Vec<Event> {
    let same: usize = old.graphemes(true).zip(new.graphemes(true)).take_while(|(a, b)| a == b).map(|(a, _)| a.len()).sum();
    let mut out = vec![Event::Key(Key::Backspace); old[same..].graphemes(true).count()];
    if new.len() > same {
        out.push(Event::Text(new[same..].into()));
    }
    out
}

fn text(field: &AnyObject) -> String {
    let text: Option<Retained<NSString>> = unsafe { msg_send![field, text] };
    text.map(|t| t.to_string()).unwrap_or_default()
}

extern "C-unwind" fn changed(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    stop_repeating_delete();
    let new = text(this);
    let old = TYPED.replace(new.clone());
    send(difference(&old, &new));
}

extern "C-unwind" fn done(this: &AnyObject, _: Sel, _: *mut AnyObject) {
    stop_repeating_delete();
    send(vec![Event::Key(Key::Enter)]);
    // Like Apple's own keyboards, "Done" also puts the keyboard away at
    // once instead of waiting for the app to drop the field's focus.
    unsafe { let _: bool = msg_send![this, resignFirstResponder]; }
}

/// Erases one cluster the way the widget sees it: the hidden field is cut
/// to match so the next typed change still diffs cleanly, and the app gets
/// the Backspace directly, instead of through the superclass delete whose
/// `changed` round-trip lost the system's hold-to-repeat.
fn erase(field: &AnyObject) {
    let cur = text(field);
    if !cur.is_empty() {
        let end = cur.grapheme_indices(true).last().map_or(cur.len(), |(pos, _)| pos);
        let new = &cur[..end];
        TYPED.with(|t| *t.borrow_mut() = new.to_owned());
        unsafe { let () = msg_send![field, setText: &*NSString::from_str(new)]; }
    }
    send(vec![Event::Key(Key::Backspace)]);
}

fn start_repeating_delete(field: &AnyObject) {
    DEL_TIMER.with(|t| {
        let mut slot = t.borrow_mut();
        if slot.is_none() {
            let timer: Retained<AnyObject> = unsafe {
                msg_send![class!(NSTimer), scheduledTimerWithTimeInterval: 0.06f64, target: field, selector: sel!(rustGlassDeleteTick:), userInfo: std::ptr::null::<AnyObject>(), repeats: true]
            };
            *slot = Some(timer);
        }
    });
}

/// The text of the widget can be longer than what was typed since it got the focus.
extern "C-unwind" fn delete(this: &AnyObject, _: Sel) {
    DEL_BACK.with(|t| *t.borrow_mut() = Some(Instant::now()));
    start_repeating_delete(this);
    erase(this);
}

/// Fallback repeat while the system keyboard is not repeating deletes on
/// its own: after a short hold it erases at a steady rate until the field
/// is empty, the keyboard goes away, or the system takes over repeating.
extern "C-unwind" fn delete_tick(field: &AnyObject, _: Sel, _: *mut AnyObject) {
    let first: bool = unsafe { msg_send![field, isFirstResponder] };
    let held_by_system = DEL_BACK
        .with(|t| t.borrow().is_some_and(|at| at.elapsed() < Duration::from_millis(500)));
    if !first || text(field).is_empty() || DEL_REPEATS.get() >= 40 {
        return stop_repeating_delete();
    }
    if held_by_system {
        return;
    }
    DEL_REPEATS.set(DEL_REPEATS.get() + 1);
    erase(field);
}

/// The app went to sleep: a keyboard height remembered from before
/// would push every bottom bar up the screen on return, so forget
/// it. A keyboard that really comes back posts its frame again.
extern "C-unwind" fn app_resigned(_: &AnyObject, _: Sel, _: &AnyObject) {
    KEYBOARD.set(0.);
    send(Vec::new());
}

/// The app woke up: redraw so the insets are recomputed at once.
extern "C-unwind" fn app_active(_: &AnyObject, _: Sel, _: &AnyObject) {
    send(Vec::new());
}

extern "C-unwind" fn moved(_: &AnyObject, _: Sel, note: &AnyObject) {
    let height = unsafe {
        let info: Option<Retained<AnyObject>> = msg_send![note, userInfo];
        let Some(info) = info else { return };
        let value: Option<Retained<AnyObject>> = msg_send![&*info, objectForKey: UIKeyboardFrameEndUserInfoKey];
        let Some(value) = value else { return };
        let keyboard: NSRect = msg_send![&*value, CGRectValue];
        let screen: Retained<AnyObject> = msg_send![class!(UIScreen), mainScreen];
        let all: NSRect = msg_send![&*screen, bounds];
        // The small keyboard of an iPad floats above everything and covers nothing for long.
        let docked = keyboard.origin.y + keyboard.size.height >= all.size.height - 1.0;
        if docked { (all.size.height - keyboard.origin.y).max(0.0) as f32 } else { 0.0 }
    };
    if KEYBOARD.replace(height) != height {
        send(Vec::new());
    }
}

/// A text field outside of the window. Typing into a real one is what makes accents, input methods,
/// dictation and the text of other apps work. Every change of it is sent on as keys and text.
fn field_class() -> &'static AnyClass {
    static CLASS: std::sync::OnceLock<&'static AnyClass> = std::sync::OnceLock::new();
    CLASS.get_or_init(|| {
        let mut class = ClassBuilder::new(c"RustGlassKeys", class!(UITextField)).expect("the class is made once");
        unsafe {
            class.add_method(sel!(rustGlassChanged:), changed as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(rustGlassDone:), done as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(deleteBackward), delete as extern "C-unwind" fn(_, _));
            class.add_method(sel!(rustGlassDeleteTick:), delete_tick as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(rustGlassKeyboardMoved:), moved as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(rustGlassAppResigned:), app_resigned as extern "C-unwind" fn(_, _, _));
            class.add_method(sel!(rustGlassAppActive:), app_active as extern "C-unwind" fn(_, _, _));
        }
        class.register()
    })
}

pub(crate) struct Keys {
    field: Retained<AnyObject>,
}

impl Keys {
    pub fn new(window: &Window, to: impl Fn(Vec<Event>) + 'static) -> Option<Self> {
        let RawWindowHandle::UiKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
        SEND.set(Some(Box::new(to)));
        if let Some(vc) = handle.ui_view_controller {
            remember(vc.cast::<AnyObject>());
        }
        const EDITING_CHANGED: usize = 1 << 17;
        const EDITING_ENDED_ON_EXIT: usize = 1 << 19;
        unsafe {
            let view: &AnyObject = handle.ui_view.cast::<AnyObject>().as_ref();
            let field: Retained<AnyObject> = msg_send![field_class(), new];
            let outside = NSRect::new(NSPoint::new(0.0, -200.0), NSSize::new(100.0, 40.0));
            let () = msg_send![&*field, setFrame: outside];
            // Nobody sees what these would change.
            let () = msg_send![&*field, setAutocorrectionType: 1isize];
            let () = msg_send![&*field, setAutocapitalizationType: 0isize];
            let () = msg_send![&*field, setSpellCheckingType: 1isize];
            let () = msg_send![&*field, setSmartQuotesType: 1isize];
            let () = msg_send![&*field, setSmartDashesType: 1isize];
            let () = msg_send![&*field, setKeyboardAppearance: 1isize];
            // "Done".
            let () = msg_send![&*field, setReturnKeyType: 9isize];
            let () = msg_send![&*field, addTarget: &*field, action: sel!(rustGlassChanged:), forControlEvents: EDITING_CHANGED];
            let () = msg_send![&*field, addTarget: &*field, action: sel!(rustGlassDone:), forControlEvents: EDITING_ENDED_ON_EXIT];
            let () = msg_send![view, addSubview: &*field];
            let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
            let () = msg_send![
                &*center,
                addObserver: &*field,
                selector: sel!(rustGlassKeyboardMoved:),
                name: UIKeyboardWillChangeFrameNotification,
                object: std::ptr::null::<AnyObject>()
            ];
            let () = msg_send![
                &*center,
                addObserver: &*field,
                selector: sel!(rustGlassAppResigned:),
                name: UIApplicationWillResignActiveNotification,
                object: std::ptr::null::<AnyObject>()
            ];
            let () = msg_send![
                &*center,
                addObserver: &*field,
                selector: sel!(rustGlassAppActive:),
                name: UIApplicationDidBecomeActiveNotification,
                object: std::ptr::null::<AnyObject>()
            ];
            Some(Self { field })
        }
    }

    /// Opens or closes the keyboard. `fresh` when another field begins.
    pub fn show(&self, show: bool, fresh: bool) {
        stop_repeating_delete();
        unsafe {
            if show {
                if fresh {
                    TYPED.take();
                    let () = msg_send![&*self.field, setText: &*NSString::from_str("")];
                }
                let _: bool = msg_send![&*self.field, becomeFirstResponder];
            } else {
                let _: bool = msg_send![&*self.field, resignFirstResponder];
                // Belt and braces: ending editing on the superview puts
                // the keyboard away even if bookkeeping lost track of
                // which field is the responder.
                let sup: Option<Retained<AnyObject>> = msg_send![&*self.field, superview];
                if let Some(sup) = sup {
                    let _: bool = msg_send![&*sup, endEditing: true];
                }
            }
        }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        SEND.take();
        unsafe {
            let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
            let () = msg_send![&*center, removeObserver: &*self.field];
            let () = msg_send![&*self.field, removeFromSuperview];
        }
    }
}

/// No block, where a method takes an optional one.
#[repr(transparent)]
struct NoBlock(*const c_void);
unsafe impl Encode for NoBlock {
    const ENCODING: Encoding = Encoding::Block;
}

/// Opens a page on top of the app, which goes on in the meantime. In Safari it would be suspended.
pub(crate) fn open_url(window: &Window, url: &str) {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else { return };
    let Some(controller) = handle.ui_view_controller else { return };
    remember(controller.cast::<AnyObject>());
    unsafe {
        let controller: &AnyObject = controller.cast::<AnyObject>().as_ref();
        let url: Option<Retained<AnyObject>> = msg_send![class!(NSURL), URLWithString: &*NSString::from_str(url)];
        let Some(url) = url else { return };
        let page: Allocated<AnyObject> = msg_send![class!(SFSafariViewController), alloc];
        let page: Retained<AnyObject> = msg_send![page, initWithURL: &*url];
        let () = msg_send![
            controller,
            presentViewController: &*page,
            animated: true,
            completion: NoBlock(std::ptr::null())
        ];
    }
}

fn remember(controller: std::ptr::NonNull<AnyObject>) {
    CONTROLLER.with(|c| c.set(controller.as_ptr() as usize));
}

/// Asks the system to rotate to the orientation `mode` names: 0 follows the
/// device, 1 is portrait, 2 landscape. The geometry request is the iOS 16
/// way; older systems get the device orientation key instead.
pub(crate) fn set_orientation(window: &Window, mode: u32) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::UiKit(handle) = handle.as_raw() else { return };
    let Some(controller) = handle.ui_view_controller else { return };
    remember(controller.cast::<AnyObject>());
    // UIInterfaceOrientationMask: portrait 1, landscape right 4, left 8.
    let mask: usize = match mode {
        1 => 1,
        2 => 4 | 8,
        _ => 15,
    };
    unsafe {
        let controller: &AnyObject = controller.cast::<AnyObject>().as_ref();
        let mut asked = false;
        if let Some(prefs_class) = AnyClass::get(c"UIViewControllerGeometryPreferences") {
            let prefs: Allocated<AnyObject> = msg_send![prefs_class, alloc];
            let prefs: Retained<AnyObject> =
                msg_send![prefs, initWithInterfaceOrientations: mask];
            let () = msg_send![
                controller,
                requestGeometryUpdateWithPreferences: &*prefs,
                completionHandler: NoBlock(std::ptr::null())
            ];
            asked = true;
        }
        if !asked && mode != 0 {
            // UIInterfaceOrientation: portrait 1, landscape left 4.
            let raw: i32 = if mode == 1 { 1 } else { 4 };
            let device: Option<Retained<AnyObject>> = msg_send![class!(UIDevice), currentDevice];
            let number: Option<Retained<AnyObject>> =
                msg_send![class!(NSNumber), numberWithInt: raw];
            if let (Some(device), Some(number)) = (device, number) {
                let () = msg_send![&*device, setValue: &*number, forKey: &*NSString::from_str("orientation")];
                let () = msg_send![class!(UIViewController), attemptRotationToDeviceOrientation];
            }
        }
    }
}

/// Files chosen in the document picker, written by its delegate on the main
/// thread and collected by a worker. A lock, not a thread-local: the two are
/// different threads.
static PICKED: std::sync::Mutex<Option<Vec<String>>> = const { std::sync::Mutex::new(None) };

thread_local! {
    /// The picker and its delegate, kept alive while the picker is up (the
    /// delegate property does not retain).
    static PICKER: RefCell<Option<(Retained<AnyObject>, Retained<AnyObject>)>> = const { RefCell::new(None) };
}

fn picked_done(paths: Vec<String>) {
    if let Ok(mut slot) = PICKED.lock() {
        *slot = Some(paths);
    }
    PICKER.with(|p| {
        p.borrow_mut().take();
    });
}

extern "C-unwind" fn picker_picked(_: &AnyObject, _: Sel, _: &AnyObject, urls: &AnyObject) {
    let mut out = Vec::new();
    unsafe {
        let count: usize = msg_send![urls, count];
        for i in 0..count {
            let url: Option<Retained<AnyObject>> = msg_send![urls, objectAtIndex: i];
            let Some(url) = url else { continue };
            let path: Option<Retained<NSString>> = msg_send![&*url, path];
            if let Some(path) = path {
                out.push(path.to_string());
            }
        }
    }
    picked_done(out);
}

extern "C-unwind" fn picker_cancelled(_: &AnyObject, _: Sel, _: &AnyObject) {
    picked_done(Vec::new());
}

fn picker_class() -> &'static AnyClass {
    static CLASS: std::sync::OnceLock<&'static AnyClass> = std::sync::OnceLock::new();
    CLASS.get_or_init(|| {
        let mut class = ClassBuilder::new(c"RustGlassPicker", class!(NSObject)).expect("the class is made once");
        unsafe {
            class.add_method(sel!(documentPicker:didPickDocumentsAtURLs:), picker_picked as extern "C-unwind" fn(_, _, _, _));
            class.add_method(sel!(documentPickerWasCancelled:), picker_cancelled as extern "C-unwind" fn(_, _, _));
        }
        class.register()
    })
}

fn audio_types() -> Option<Retained<AnyObject>> {
    unsafe {
        let cls = AnyClass::get(c"UTType")?;
        let mut types: Option<Retained<AnyObject>> = None;
        for id in ["public.audio", "public.mpeg-4", "public.zip-archive"] {
            let name = NSString::from_str(id);
            let t: Option<Retained<AnyObject>> = msg_send![cls, typeWithIdentifier: &*name];
            let Some(t) = t else { continue };
            types = Some(match types {
                None => msg_send![class!(NSArray), arrayWithObject: &*t],
                Some(list) => msg_send![&*list, arrayByAddingObject: &*t],
            });
        }
        types
    }
}

/// Shows the system document picker limited to audio, several files at a
/// time, copied to a temporary folder the app then reads. The choice lands
/// in `take_picked_files`; cancelling lands as an empty list. Main thread.
pub fn pick_audio_files() {
    if let Ok(mut slot) = PICKED.lock() {
        *slot = None;
    }
    CONTROLLER.with(|c| {
        let raw = c.get();
        if raw == 0 {
            picked_done(Vec::new());
            return;
        }
        unsafe {
            let controller: &AnyObject = &*(raw as *const AnyObject);
            let Some(types) = audio_types() else {
                picked_done(Vec::new());
                return;
            };
            let picker_obj: Allocated<AnyObject> =
                msg_send![class!(UIDocumentPickerViewController), alloc];
            let picker: Option<Retained<AnyObject>> =
                msg_send![picker_obj, initForOpeningContentTypes: &*types, asCopy: true];
            let Some(picker) = picker else {
                picked_done(Vec::new());
                return;
            };
            let delegate: Retained<AnyObject> = msg_send![picker_class(), new];
            let () = msg_send![&*picker, setDelegate: &*delegate];
            let () = msg_send![&*picker, setAllowsMultipleSelection: true];
            PICKER.with(|p| {
                *p.borrow_mut() = Some((picker.clone(), delegate));
            });
            // Presenting from a controller outside the window hierarchy
            // throws; with no window there is nothing to present on.
            let view: Option<Retained<AnyObject>> = msg_send![controller, view];
            let in_window = match &view {
                Some(v) => {
                    let w: Option<Retained<AnyObject>> = msg_send![&**v, window];
                    w.is_some()
                }
                None => false,
            };
            if !in_window {
                picked_done(Vec::new());
                return;
            }
            let () = msg_send![
                controller,
                presentViewController: &*picker,
                animated: true,
                completion: NoBlock(std::ptr::null())
            ];
        }
    });
}

/// The files from the last picker, once. `None` while it is still up.
pub fn take_picked_files() -> Option<Vec<String>> {
    PICKED.lock().ok().and_then(|mut slot| slot.take())
}

/// Shows the system share sheet for the package at `path`, so an installer
/// app that registered for packages (TrollStore, eSign, SideStore) can open
/// it. The controller is the one remembered from the window.
pub fn open_package_file(path: &str) {
    CONTROLLER.with(|c| {
        let raw = c.get();
        if raw == 0 {
            return;
        }
        unsafe {
            let controller: &AnyObject = &*(raw as *const AnyObject);
            let url: Option<Retained<AnyObject>> =
                msg_send![class!(NSURL), fileURLWithPath: &*NSString::from_str(path)];
            let Some(url) = url else { return };
            let items: Option<Retained<AnyObject>> =
                msg_send![class!(NSArray), arrayWithObject: &*url];
            let Some(items) = items else { return };
            let sheet: Allocated<AnyObject> = msg_send![class!(UIActivityViewController), alloc];
            let sheet: Option<Retained<AnyObject>> = msg_send![
                sheet,
                initWithActivityItems: &*items,
                applicationActivities: std::ptr::null::<AnyObject>()
            ];
            let Some(sheet) = sheet else { return };
            // An iPad popover needs an anchor or the presentation is refused.
            let popover: Option<Retained<AnyObject>> =
                msg_send![&*sheet, popoverPresentationController];
            if let Some(popover) = popover {
                let view: Option<Retained<AnyObject>> = msg_send![controller, view];
                if let Some(view) = view {
                    let () = msg_send![&*popover, setSourceView: &*view];
                    let bounds: NSRect = msg_send![&*view, bounds];
                    let anchor = NSRect::new(
                        NSPoint::new(
                            bounds.origin.x + bounds.size.width / 2.0,
                            bounds.origin.y + bounds.size.height / 2.0,
                        ),
                        NSSize::new(1.0, 1.0),
                    );
                    let () = msg_send![&*popover, setSourceRect: anchor];
                }
            }
            let () = msg_send![
                controller,
                presentViewController: &*sheet,
                animated: true,
                completion: NoBlock(std::ptr::null())
            ];
        }
    });
}

pub(crate) struct Clipboard;

impl Clipboard {
    pub fn new(_: &ActiveEventLoop) -> Option<Self> {
        Some(Self)
    }

    fn board() -> Retained<AnyObject> {
        unsafe { msg_send![class!(UIPasteboard), generalPasteboard] }
    }

    pub fn set_text(&mut self, text: String) {
        unsafe { msg_send![&*Self::board(), setString: &*NSString::from_str(&text)] }
    }

    pub fn text(&mut self) -> Option<String> {
        let text: Option<Retained<NSString>> = unsafe { msg_send![&*Self::board(), string] };
        text.map(|t| t.to_string())
    }
}
