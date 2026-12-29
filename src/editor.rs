use crate::{groups::COLORS, ui::Ui};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
const FINISH: u32 = WM_APP + 66;
unsafe extern "system" fn editor_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CLOSE || (msg == WM_COMMAND && matches!(w.0, 1 | 2)) {
            let _ = PostMessageW(
                Some(h),
                FINISH,
                WPARAM(if msg == WM_CLOSE { 2 } else { w.0 }),
                LPARAM(0),
            );
            return LRESULT(0);
        }
        DefWindowProcW(h, msg, w, l)
    }
}
impl Ui {
    pub fn group_editor(&self, name: &str, color: usize) -> Result<Option<(String, usize)>> {
        self.input_dialog(name, Some(color))
    }
    pub fn zoom_editor(&self, current: u16) -> Result<Option<u16>> {
        Ok(self
            .input_dialog(&current.to_string(), None)?
            .and_then(|(text, _)| text.parse().ok()))
    }
    fn input_dialog(&self, name: &str, color: Option<usize>) -> Result<Option<(String, usize)>> {
        let zoom = color.is_none();
        let height = if zoom { 180 } else { 260 };
        unsafe {
            let inst = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = w!("AeroBrowser.Group");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(editor_proc),
                hInstance: inst,
                lpszClassName: class,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: GetSysColorBrush(COLOR_BTNFACE),
                ..Default::default()
            });
            let mut r = RECT::default();
            GetWindowRect(self.h, &mut r)?;
            let px = |n| self.px(n);
            let h = CreateWindowExW(
                WS_EX_DLGMODALFRAME,
                class,
                if zoom {
                    w!("Масштаб по умолчанию")
                } else {
                    w!("Группа вкладок")
                },
                WS_CAPTION | WS_SYSMENU,
                (r.left + r.right - px(360)) / 2,
                (r.top + r.bottom - px(height)) / 2,
                px(360),
                px(height),
                Some(self.h),
                None,
                Some(inst),
                None,
            )?;
            let child = |kind: PCWSTR,
                         label: &str,
                         style: WINDOW_STYLE,
                         coords: [i32; 4],
                         id: usize|
             -> Result<HWND> {
                let [x, y, width, height] = coords.map(px);
                let c = CreateWindowExW(
                    Default::default(),
                    kind,
                    &HSTRING::from(label),
                    WS_VISIBLE | WS_CHILD | style,
                    x,
                    y,
                    width,
                    height,
                    Some(h),
                    Some(HMENU(id as _)),
                    Some(inst),
                    None,
                )?;
                SendMessageW(
                    c,
                    WM_SETFONT,
                    Some(WPARAM(self.font.0 as _)),
                    Some(LPARAM(1)),
                );
                Ok(c)
            };
            child(
                w!("STATIC"),
                if zoom {
                    "Масштаб сайтов от 50 до 200 %"
                } else {
                    "Название"
                },
                WINDOW_STYLE(0),
                [18, 12, 310, 22],
                5,
            )?;
            let edit = child(
                w!("EDIT"),
                name,
                WS_TABSTOP
                    | WS_BORDER
                    | WINDOW_STYLE((if zoom { ES_NUMBER } else { ES_AUTOHSCROLL }) as _),
                [18, 36, 310, 28],
                3,
            )?;
            SendMessageW(edit, 0xc5, Some(WPARAM(if zoom { 3 } else { 48 })), None);
            let combo = if let Some(color) = color {
                child(w!("STATIC"), "Цвет", WINDOW_STYLE(0), [18, 80, 310, 20], 6)?;
                let combo = child(
                    w!("COMBOBOX"),
                    "",
                    WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as _),
                    [18, 103, 310, 210],
                    4,
                )?;
                for (label, _, _) in COLORS {
                    let s = HSTRING::from(label);
                    SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(s.as_ptr() as _)));
                }
                SendMessageW(combo, CB_SETCURSEL, Some(WPARAM(color)), None);
                Some(combo)
            } else {
                None
            };
            let y = height - 97;
            child(
                w!("BUTTON"),
                "Сохранить",
                WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as _),
                [101, y, 112, 32],
                1,
            )?;
            child(w!("BUTTON"), "Отмена", WS_TABSTOP, [222, y, 106, 32], 2)?;
            let prev = GetFocus();
            let _ = EnableWindow(self.h, false);
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetFocus(Some(edit));
            SendMessageW(edit, 0xb1, Some(WPARAM(0)), Some(LPARAM(-1)));
            let mut msg = MSG::default();
            let answer = loop {
                if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                    PostQuitMessage(0);
                    break None;
                }
                if (msg.hwnd == h && msg.message == FINISH && msg.wParam.0 == 2)
                    || (msg.message == WM_KEYDOWN && msg.wParam.0 == 27)
                {
                    break None;
                }
                if (msg.hwnd == h && msg.message == FINISH)
                    || (msg.message == WM_KEYDOWN && msg.wParam.0 == 13)
                {
                    let mut text = [0; 50];
                    let len = GetWindowTextW(edit, &mut text);
                    let chosen =
                        combo.map_or(0, |h| SendMessageW(h, CB_GETCURSEL, None, None).0 as usize);
                    let s = String::from_utf16_lossy(&text[..len as usize])
                        .trim()
                        .to_string();
                    if zoom && !s.parse::<u16>().is_ok_and(|n| (50..=200).contains(&n)) {
                        let _ = SetFocus(Some(edit));
                        SendMessageW(edit, 0xb1, Some(WPARAM(0)), Some(LPARAM(-1)));
                        continue;
                    }
                    if !s.is_empty() && chosen < COLORS.len() {
                        break Some((s, chosen));
                    }
                    let _ = SetFocus(Some(edit));
                    continue;
                }
                if !IsDialogMessageW(h, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            };
            let _ = EnableWindow(self.h, true);
            let _ = DestroyWindow(h);
            let _ = SetActiveWindow(self.h);
            let _ = SetFocus(Some(prev));
            Ok(answer)
        }
    }
}
