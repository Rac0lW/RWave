//! Listen-only event tap that feeds `crate::hotkey`.
use crate::config::{HotkeyKey, TranslateKey};
use crate::hotkey::{Input, RawEvent};
use anyhow::{Context, Result};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventTapProxy, CGEventType,
};
use std::cell::OnceCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Instant;

struct Tap {
    port: OnceCell<CFRetained<CFMachPort>>,
    target: HotkeyKey,
    translate_key: Option<TranslateKey>,
    deliver: Box<dyn Fn(Input, Instant)>,
}

/// Watches the keyboard for the life of the process on a thread of its own. `deliver` runs on that
/// thread and must return quickly, or macOS disables the tap.
pub fn watch(
    target: HotkeyKey,
    translate_key: Option<TranslateKey>,
    deliver: impl Fn(Input, Instant) + Send + 'static,
) -> Result<()> {
    let (ready, started) = mpsc::channel();
    std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || {
            let tap = Box::new(Tap {
                port: OnceCell::new(),
                target,
                translate_key,
                deliver: Box::new(deliver),
            });
            let installed = install(tap);
            let ok = installed.is_ok();
            let _ = ready.send(installed);
            if ok {
                CFRunLoop::run();
            }
        })?;
    started.recv().context("the hotkey thread died")?
}

fn install(tap: Box<Tap>) -> Result<()> {
    let events = [
        CGEventType::FlagsChanged,
        CGEventType::KeyDown,
        CGEventType::LeftMouseDown,
        CGEventType::RightMouseDown,
        CGEventType::OtherMouseDown,
    ];
    let mask = events.iter().fold(0u64, |mask, e| mask | 1 << e.0);
    // The tap lives as long as the process, so its context is never freed.
    let tap: &'static Tap = Box::leak(tap);
    // SAFETY: `on_event` matches the callback type, and `tap` is valid forever and used only on
    // this thread, whose run loop drives the callback.
    let port = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::HeadInsertEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(on_event),
            std::ptr::from_ref(tap).cast_mut().cast(),
        )
    }
    .context("macOS refused the keyboard event tap (Input Monitoring permission)")?;
    let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)
        .context("cannot attach the event tap to a run loop")?;
    let run_loop = CFRunLoop::current().context("this thread has no run loop")?;
    // SAFETY: an immutable constant exported by CoreFoundation.
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    let _ = tap.port.set(port);
    Ok(())
}

unsafe extern "C-unwind" fn on_event(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    context: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: `install` passed a leaked `Tap`, and only this thread touches it.
    let tap = unsafe { &*context.cast::<Tap>() };
    let raw = match kind {
        CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput => {
            if let Some(port) = tap.port.get() {
                CGEvent::tap_enable(port, true);
            }
            Some(RawEvent::Interrupted)
        }
        // SAFETY: for real event types macOS passes a valid event for the duration of the call.
        _ => to_raw(kind, unsafe { event.as_ref() }),
    };
    if let Some(input) = raw.and_then(|raw| Input::from_raw(raw, tap.target, tap.translate_key)) {
        (tap.deliver)(input, Instant::now());
    }
    event.as_ptr()
}

fn to_raw(kind: CGEventType, event: &CGEvent) -> Option<RawEvent> {
    let field = |f| CGEvent::integer_value_field(Some(event), f);
    if field(CGEventField::EventSourceUserData) == super::paste::OWN_EVENT_MARK {
        return None;
    }
    let keycode = field(CGEventField::KeyboardEventKeycode);
    Some(match kind {
        CGEventType::FlagsChanged => RawEvent::FlagsChanged {
            keycode,
            flags: CGEvent::flags(Some(event)).0,
        },
        CGEventType::KeyDown => RawEvent::KeyDown { keycode },
        _ => RawEvent::MouseDown,
    })
}
