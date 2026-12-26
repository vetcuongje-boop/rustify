//! The audio session of an iOS app: what lets music go on with the screen off, and where the
//! system tells that a call took the speaker.

use block2::RcBlock;
use objc2::runtime::AnyObject;
use objc2_avf_audio::{
    AVAudioSession, AVAudioSessionCategoryPlayback, AVAudioSessionInterruptionNotification,
    AVAudioSessionInterruptionOptionKey, AVAudioSessionInterruptionTypeKey,
    AVAudioSessionRouteChangeNotification, AVAudioSessionRouteChangeReasonKey,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSNumber, NSString};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once};

/// Something other than the listener changes whether music can be heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interruption {
    /// Another app or a call took the output.
    Began,
    /// It is free again. The flag tells whether music should go on.
    Ended(bool),
    /// Headphones were unplugged. Music must not go on through the speaker.
    Unplugged,
}

type Tell = Arc<dyn Fn(Interruption) + Send + Sync>;

static STOPPED: AtomicU32 = AtomicU32::new(0);
static TELL: Mutex<Option<Tell>> = Mutex::new(None);

fn tell(what: Interruption) {
    let to = TELL.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(to) = to {
        to(what)
    }
}

/// Grows whenever the system stopped all output. Streams from before stay silent.
pub(crate) fn stops() -> u32 {
    STOPPED.load(Ordering::Relaxed)
}

/// Every stream so far is dead. Call it once they are paused, so that they are not reopened at once.
pub fn output_stopped() {
    STOPPED.fetch_add(1, Ordering::Relaxed);
}

/// Asks the system for a short stretch of background time on iOS, so work
/// that is already running (a download, a page load) can finish after the
/// app leaves the screen instead of being cut off at once. The lease ends
/// itself after 25 seconds; playing audio keeps the app alive far longer
/// than that through the playback category.
pub fn background_lease() {
    #[cfg(target_os = "ios")]
    unsafe {
        use objc2::runtime::AnyClass;
        let Some(cls) = AnyClass::get(c"UIApplication") else { return };
        let app: objc2::rc::Retained<AnyObject> = objc2::msg_send![cls, sharedApplication];
        let task: usize = objc2::msg_send![&*app, beginBackgroundTaskWithExpirationHandler: std::ptr::null_mut::<objc2::runtime::AnyObject>()];
        if task == 0 {
            return;
        }
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(25));
            let app: objc2::rc::Retained<AnyObject> = objc2::msg_send![cls, sharedApplication];
            let _: () = objc2::msg_send![&*app, endBackgroundTask: task];
        });
    }
}

/// Declares the app a music player. Call it before the first sound.
pub fn prepare() {
    unsafe {
        let Some(playback) = AVAudioSessionCategoryPlayback else { return };
        if let Err(e) = AVAudioSession::sharedInstance().setCategory_error(playback) {
            eprintln!("audio session: {e}");
        }
    }
}

/// Takes the output, which stops the music of other apps.
pub(crate) fn activate() {
    if let Err(e) = unsafe { AVAudioSession::sharedInstance().setActive_error(true) } {
        eprintln!("audio session: {e}");
    }
}

fn number(note: &NSNotification, key: Option<&NSString>) -> Option<usize> {
    let info = note.userInfo()?;
    let info = unsafe { info.cast_unchecked::<NSString, AnyObject>() };
    let value = info.objectForKey(key?)?;
    Some(value.downcast_ref::<NSNumber>()?.unsignedIntegerValue())
}

/// Tells `to`, and nobody who was given here before.
pub fn watch(to: Option<Tell>) {
    *TELL.lock().unwrap_or_else(|e| e.into_inner()) = to;
    static OBSERVED: Once = Once::new();
    OBSERVED.call_once(observe);
}

fn observe() {
    let center = NSNotificationCenter::defaultCenter();
    unsafe {
        let interrupted = RcBlock::new(move |note: NonNull<NSNotification>| {
            let note = note.as_ref();
            match number(note, AVAudioSessionInterruptionTypeKey) {
                Some(1) => tell(Interruption::Began),
                Some(0) => tell(Interruption::Ended(
                    number(note, AVAudioSessionInterruptionOptionKey).is_some_and(|o| o & 1 != 0),
                )),
                _ => {}
            }
        });
        let rerouted = RcBlock::new(move |note: NonNull<NSNotification>| {
            // The old device is unavailable.
            if number(note.as_ref(), AVAudioSessionRouteChangeReasonKey) == Some(2) {
                tell(Interruption::Unplugged)
            }
        });
        for (name, block) in [
            (AVAudioSessionInterruptionNotification, &interrupted),
            (AVAudioSessionRouteChangeNotification, &rerouted),
        ] {
            // The observers live as long as the app.
            let observer = center.addObserverForName_object_queue_usingBlock(name, None, None, block);
            std::mem::forget(observer);
        }
    }
}
