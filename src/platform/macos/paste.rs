//! Puts text at the cursor of the active app through the clipboard and Cmd+V, then gives the
//! clipboard back.
use super::permissions;
use crate::config::OutputConfig;
use anyhow::{Context, Result, bail};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSNumber, NSString};
use std::time::Duration;

/// Tags our synthesized key presses so the hotkey tap ignores them.
pub const OWN_EVENT_MARK: i64 = 0x7277_6173;
/// Tells clipboard managers not to record this content (nspasteboard.org).
const TRANSIENT_TYPE: &str = "org.nspasteboard.TransientType";
const KEYCODE_V: u16 = 9;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Pasted,
    /// Pasting was not safe. The text is on the clipboard instead.
    LeftOnClipboard(&'static str),
}

/// Process that owns the frontmost normal window. Unlike `NSWorkspace`, this works on threads
/// without a run loop, and it needs no permission.
pub fn frontmost_pid() -> Option<i64> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let windows = CGWindowListCopyWindowInfo(options, 0)?;
    // SAFETY: the function returns an array of dictionaries with string keys, and CFArray and
    // CFDictionary are toll-free bridged to their Foundation counterparts.
    let windows = unsafe {
        &*std::ptr::from_ref(&*windows).cast::<NSArray<NSDictionary<NSString, AnyObject>>>()
    };
    let number = |window: &NSDictionary<NSString, AnyObject>, key: &str| {
        let value = window.objectForKey(&NSString::from_str(key))?;
        Some(value.downcast_ref::<NSNumber>()?.as_i64())
    };
    windows
        .iter()
        .find(|w| number(w, "kCGWindowLayer") == Some(0))
        .and_then(|w| number(&w, "kCGWindowOwnerPID"))
}

pub fn copy(text: &str) -> Result<()> {
    autoreleasepool(|_| write_text(&NSPasteboard::generalPasteboard(), text, false).map(drop))
}

/// `target` is the frontmost process when the user finished speaking.
pub fn insert(text: &str, target: Option<i64>, config: &OutputConfig) -> Result<Outcome> {
    autoreleasepool(|_| {
        let board = NSPasteboard::generalPasteboard();
        if let Some(reason) = unsafe_reason(target, config) {
            write_text(&board, text, false)?;
            return Ok(Outcome::LeftOnClipboard(reason));
        }
        let saved = config.restore_clipboard.then(|| Snapshot::take(&board));
        let written = write_text(&board, text, saved.is_some())?;
        // The app may have changed while a large clipboard was being saved.
        if let Some(reason) = unsafe_reason(target, config) {
            write_text(&board, text, false)?;
            return Ok(Outcome::LeftOnClipboard(reason));
        }
        if let Err(e) = press_cmd_v() {
            write_text(&board, text, false)?;
            return Err(e.context("the text is on the clipboard"));
        }
        if let Some(saved) = saved {
            std::thread::sleep(Duration::from_millis(config.restore_delay_ms));
            saved.restore_if_unchanged(&board, written)?;
        }
        Ok(Outcome::Pasted)
    })
}

fn unsafe_reason(target: Option<i64>, config: &OutputConfig) -> Option<&'static str> {
    if permissions::secure_input_active() {
        Some("a password field has the keyboard (Secure Input)")
    } else if !permissions::accessibility_granted() {
        Some("Accessibility permission is missing (see `rwave doctor`)")
    } else if config.abort_on_app_switch && frontmost_pid() != target {
        Some("the active app changed")
    } else {
        None
    }
}

/// Returns the pasteboard's change count after the write.
fn write_text(board: &NSPasteboard, text: &str, transient: bool) -> Result<isize> {
    let item = NSPasteboardItem::new();
    // SAFETY: an immutable constant exported by AppKit.
    let string_type = unsafe { NSPasteboardTypeString };
    let mut ok = item.setString_forType(&NSString::from_str(text), string_type);
    if transient {
        ok &= item.setData_forType(&NSData::new(), &NSString::from_str(TRANSIENT_TYPE));
    }
    if !ok || !replace_contents(board, vec![item]) {
        bail!("cannot write to the clipboard");
    }
    Ok(board.changeCount())
}

fn replace_contents(board: &NSPasteboard, items: Vec<Retained<NSPasteboardItem>>) -> bool {
    board.clearContents();
    if items.is_empty() {
        return true;
    }
    let objects: Vec<_> = items
        .into_iter()
        .map(ProtocolObject::from_retained)
        .collect();
    board.writeObjects(&NSArray::from_retained_slice(&objects))
}

/// Every item of a pasteboard with all its representations.
struct Snapshot(Vec<Vec<(Retained<NSString>, Retained<NSData>)>>);

impl Snapshot {
    fn take(board: &NSPasteboard) -> Self {
        let items = board.pasteboardItems();
        Self(
            items
                .iter()
                .flat_map(|items| items.iter())
                .map(|item| {
                    let types = item.types();
                    types
                        .iter()
                        .filter_map(|t| Some((t.clone(), item.dataForType(&t)?)))
                        .collect()
                })
                .collect(),
        )
    }

    fn restore_if_unchanged(self, board: &NSPasteboard, written: isize) -> Result<()> {
        if board.changeCount() != written {
            tracing::debug!("the clipboard has new content, not restoring the old one");
            return Ok(());
        }
        let items = self
            .0
            .into_iter()
            .filter(|representations| !representations.is_empty())
            .map(|representations| {
                let item = NSPasteboardItem::new();
                for (kind, data) in representations {
                    item.setData_forType(&data, &kind);
                }
                item
            })
            .collect();
        if !replace_contents(board, items) {
            bail!("cannot restore the clipboard");
        }
        Ok(())
    }
}

fn press_cmd_v() -> Result<()> {
    let source = CGEventSource::new(CGEventSourceStateID::Private);
    for down in [true, false] {
        let event = CGEvent::new_keyboard_event(source.as_deref(), KEYCODE_V, down)
            .context("cannot create a key event")?;
        // Explicit flags: a modifier the user still holds must not turn this into another shortcut.
        CGEvent::set_flags(Some(&event), CGEventFlags::MaskCommand);
        CGEvent::set_integer_value_field(
            Some(&event),
            CGEventField::EventSourceUserData,
            OWN_EVENT_MARK,
        );
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
        std::thread::sleep(Duration::from_millis(8));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // These use private pasteboards, so the user's clipboard is never touched.

    fn text(board: &NSPasteboard) -> Option<String> {
        let kind = unsafe { NSPasteboardTypeString };
        board.stringForType(kind).map(|s| s.to_string())
    }

    #[test]
    fn snapshot_restores_every_item_and_type() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let html = NSString::from_str("public.html");
        let first = NSPasteboardItem::new();
        first.setString_forType(&NSString::from_str("plain"), unsafe {
            NSPasteboardTypeString
        });
        first.setString_forType(&NSString::from_str("<b>rich</b>"), &html);
        let second = NSPasteboardItem::new();
        second.setString_forType(&NSString::from_str("two"), unsafe {
            NSPasteboardTypeString
        });
        assert!(replace_contents(&board, vec![first, second]));

        let saved = Snapshot::take(&board);
        let written = write_text(&board, "dictated", true).unwrap();
        assert_eq!(text(&board).as_deref(), Some("dictated"));
        let types = board.types().unwrap();
        assert!(types.iter().any(|t| t.to_string() == TRANSIENT_TYPE));

        saved.restore_if_unchanged(&board, written).unwrap();
        let items = board.pasteboardItems().unwrap();
        assert_eq!(items.len(), 2);
        let rich = items.objectAtIndex(0).stringForType(&html).unwrap();
        assert_eq!(rich.to_string(), "<b>rich</b>");
        let plain = |i| {
            items
                .objectAtIndex(i)
                .stringForType(unsafe { NSPasteboardTypeString })
        };
        assert_eq!(plain(0).unwrap().to_string(), "plain");
        assert_eq!(plain(1).unwrap().to_string(), "two");
    }

    #[test]
    fn newer_clipboard_content_is_not_overwritten() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        write_text(&board, "old", false).unwrap();
        let saved = Snapshot::take(&board);
        let written = write_text(&board, "dictated", true).unwrap();
        write_text(&board, "copied meanwhile", false).unwrap();
        saved.restore_if_unchanged(&board, written).unwrap();
        assert_eq!(text(&board).as_deref(), Some("copied meanwhile"));
    }

    #[test]
    fn empty_clipboard_is_restored_to_empty() {
        let board = NSPasteboard::pasteboardWithUniqueName();
        let saved = Snapshot::take(&board);
        let written = write_text(&board, "dictated", true).unwrap();
        saved.restore_if_unchanged(&board, written).unwrap();
        assert_eq!(text(&board), None);
    }

    #[test]
    #[ignore = "needs a logged-in desktop session"]
    fn finds_the_frontmost_app() {
        let pid = frontmost_pid().expect("some app window is on screen");
        println!("{pid}: {:?}", super::super::process_path(pid as u32));
    }
}
