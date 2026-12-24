//! What winit leaves out on iOS: a keyboard that composes, the clipboard and links.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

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
}
#[link(name = "SafariServices", kind = "framework")]
unsafe extern "C" {}

type Send = Box<dyn Fn(Vec<Event>)>;

thread_local! {
    static SEND: RefCell<Option<Send>> = const { RefCell::new(None) };
    /// What the text field had after the last change.
    static TYPED: RefCell<String> = const { RefCell::new(String::new()) };
    static KEYBOARD: Cell<f32> = const { Cell::new(0.0) };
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
    let new = text(this);
    let old = TYPED.replace(new.clone());
    send(difference(&old, &new));
}

extern "C-unwind" fn done(_: &AnyObject, _: Sel, _: *mut AnyObject) {
    send(vec![Event::Key(Key::Enter)]);
}

/// The text of the widget can be longer than what was typed since it got the focus.
extern "C-unwind" fn delete(this: &AnyObject, _: Sel) {
    if text(this).is_empty() {
        return send(vec![Event::Key(Key::Backspace)]);
    }
    unsafe { msg_send![super(this, class!(UITextField)), deleteBackward] }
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
            class.add_method(sel!(rustGlassKeyboardMoved:), moved as extern "C-unwind" fn(_, _, _));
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
            Some(Self { field })
        }
    }

    /// Opens or closes the keyboard. `fresh` when another field begins.
    pub fn show(&self, show: bool, fresh: bool) {
        unsafe {
            if show {
                if fresh {
                    TYPED.take();
                    let () = msg_send![&*self.field, setText: &*NSString::from_str("")];
                }
                let _: bool = msg_send![&*self.field, becomeFirstResponder];
            } else {
                let _: bool = msg_send![&*self.field, resignFirstResponder];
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
