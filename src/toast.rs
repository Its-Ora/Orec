//! Petit popup en haut à droite (« Clip enregistré »), affiché 2,5 s.
//!
//! La fenêtre ne prend JAMAIS le focus : WS_EX_NOACTIVATE + affichage sans
//! activation, elle traverse les clics (WS_EX_TRANSPARENT) et n'apparaît pas
//! dans la barre des tâches. Le jeu ne perd donc ni le focus ni le plein écran.

use std::sync::Mutex;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

const W: i32 = 300;
const H: i32 = 56;
const DURATION_MS: u32 = 2500;

/// Un seul popup à la fois : le texte courant est lu par WM_PAINT.
static TEXT: Mutex<String> = Mutex::new(String::new());
/// Empêche deux popups de se superposer.
static BUSY: Mutex<()> = Mutex::new(());

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT { left: 0, top: 0, right: W, bottom: H };
            // Fond violet sombre + liseré violet à gauche.
            let bg = CreateSolidBrush(COLORREF(0x002A1A24)); // BGR
            FillRect(hdc, &rc, bg);
            let _ = DeleteObject(bg);
            let accent = CreateSolidBrush(COLORREF(0x00DC4682));
            FillRect(hdc, &RECT { left: 0, top: 0, right: 5, bottom: H }, accent);
            let _ = DeleteObject(accent);

            let font = CreateFontW(
                22, 0, 0, 0, FW_SEMIBOLD.0 as i32, 0, 0, 0,
                DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
                0, w!("Segoe UI"),
            );
            let old = SelectObject(hdc, font);
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00FFFFFF));
            let text = TEXT.lock().map(|t| t.clone()).unwrap_or_default();
            let mut wide: Vec<u16> = format!("● {text}").encode_utf16().collect();
            rc.left = 18;
            DrawTextW(hdc, &mut wide, &mut rc, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS);
            SelectObject(hdc, old);
            let _ = DeleteObject(font);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = KillTimer(hwnd, 1);
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Affiche le popup sans bloquer l'appelant.
pub fn show(text: impl Into<String>) {
    let text = text.into();
    std::thread::spawn(move || unsafe {
        let Ok(_guard) = BUSY.lock() else { return };
        if let Ok(mut t) = TEXT.lock() {
            *t = text;
        }
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = w!("OrecToast");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: module.into(),
            lpszClassName: class,
            hCursor: HCURSOR::default(),
            ..Default::default()
        };
        RegisterClassW(&wc); // échoue sans gravité si déjà enregistrée

        let x = GetSystemMetrics(SM_CXSCREEN) - W - 24;
        let y = 24;
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class,
            PCWSTR::null(),
            WS_POPUP,
            x, y, W, H,
            None, None, module, None,
        ) else {
            return;
        };
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA);
        let rgn = CreateRoundRectRgn(0, 0, W + 1, H + 1, 14, 14);
        SetWindowRgn(hwnd, rgn, true);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        SetTimer(hwnd, 1, DURATION_MS, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
