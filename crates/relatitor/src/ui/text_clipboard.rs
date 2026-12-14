//! Plain text shared by GPUI inputs and graph fields. The keyboard probes
//! replace the platform clipboard with an empty, process-local one.

use gpui::{App, ClipboardItem, Global};

#[derive(Default)]
struct Local(Option<String>);
impl Global for Local {}

pub(crate) fn isolate(cx: &mut App) {
    cx.set_global(Local::default());
}

pub(crate) fn read(cx: &App) -> Option<String> {
    if let Some(local) = cx.try_global::<Local>() {
        return local.0.clone();
    }
    cx.read_from_clipboard().and_then(|item| item.text())
}

pub(crate) fn write(text: String, cx: &mut App) {
    if cx.has_global::<Local>() {
        cx.global_mut::<Local>().0 = Some(text);
    } else {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}
