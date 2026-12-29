//! Windows' own dialog, for what is asked and said outside the window.

use std::ptr::null_mut;

use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{shown, wide};
use crate::app::Question;

/// None for a no; else whether the box beside `also` is ticked, which it isn't at first.
pub fn ask(question: &Question, also: Option<&str>) -> Option<bool> {
    let (yes, also) = (shown(question.yes), also.map(shown));
    let button = TASKDIALOG_BUTTON { nButtonID: IDYES, pszButtonText: yes.as_ptr() };
    let (answer, ticked) = show(&question.title, &question.says, |dialog| {
        dialog.dwFlags |= TDF_ALLOW_DIALOG_CANCELLATION;
        dialog.dwCommonButtons = TDCBF_CANCEL_BUTTON;
        dialog.cButtons = 1;
        dialog.pButtons = &button;
        dialog.nDefaultButton = if question.careful { IDCANCEL } else { IDYES };
        if let Some(also) = &also {
            dialog.pszVerificationText = also.as_ptr();
        }
    });
    (answer == IDYES).then_some(ticked)
}

pub fn say(title: &str, says: &str) {
    show(title, says, |dialog| {
        dialog.dwFlags |= TDF_ALLOW_DIALOG_CANCELLATION;
        dialog.dwCommonButtons = TDCBF_CLOSE_BUTTON;
    });
}

/// Returns the button that closed it and whether its box is ticked. What `fill` points it
/// to has to outlive the call.
pub fn show(title: &str, says: &str, fill: impl FnOnce(&mut TASKDIALOGCONFIG)) -> (i32, bool) {
    let (name, title, says) = (wide("thinkpol"), shown(title), shown(says));
    let (mut answer, mut ticked) = (0, 0);
    // SAFETY: what the dialog reads outlives it.
    unsafe {
        let mut dialog: TASKDIALOGCONFIG = std::mem::zeroed();
        dialog.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
        dialog.dwFlags = TDF_USE_HICON_MAIN | TDF_SIZE_TO_CONTENT;
        dialog.pszWindowTitle = name.as_ptr();
        dialog.Anonymous1.hMainIcon = super::app_icon(SM_CXICON);
        dialog.pszMainInstruction = title.as_ptr();
        dialog.pszContent = says.as_ptr();
        fill(&mut dialog);
        TaskDialogIndirect(&dialog, &mut answer, null_mut(), &mut ticked);
    }
    (answer, ticked != 0)
}
