//! L'overlay di MinimalEQ (indicatore del profilo, pannello dell'analisi) sopra le altre finestre.
//! I giochi a schermo intero senza bordi si rimettono in cima quando prendono il focus: ogni tanto
//! l'overlay torna sopra, senza mai prendere il focus (il gioco non si riduce a icona).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// Una volta sola, appena creata: niente focus, niente Alt+Tab, i clic passano sotto
pub fn prepare(hwnd: isize) {
    let h = HWND(hwnd as *mut _);
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let add = (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0) as isize;
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex | add);
    }
    keep_on_top(hwnd);
}

/// di nuovo in cima, senza attivarla
pub fn keep_on_top(hwnd: isize) {
    let h = HWND(hwnd as *mut _);
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}
