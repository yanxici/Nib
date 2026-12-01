use std::error::Error;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_MEASURING_MODE_NATURAL,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, GetDC, InvalidateRect, ReleaseDC, SelectObject, UpdateWindow,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HBRUSH, HDC, HGDIOBJ,
    PAINTSTRUCT, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetSystemMetrics, KillTimer, LoadCursorW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
    SetTimer, SetWindowLongPtrW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GWLP_USERDATA, IDC_ARROW, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SW_SHOWNOACTIVATE, WM_CLOSE,
    WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

const TIMER_DEADLINE: usize = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Win32,
    D2d,
    Dwrite,
    D2dSoftware,
    DwriteSoftware,
    D2dDcSoftware,
    DwriteDcSoftware,
}

impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Win32 => "win32",
            Self::D2d => "d2d",
            Self::Dwrite => "dwrite",
            Self::D2dSoftware => "d2d-software",
            Self::DwriteSoftware => "dwrite-software",
            Self::D2dDcSoftware => "d2d-dc-software",
            Self::DwriteDcSoftware => "dwrite-dc-software",
        }
    }

    fn uses_d2d(self) -> bool {
        self != Self::Win32
    }

    fn uses_dwrite(self) -> bool {
        matches!(
            self,
            Self::Dwrite | Self::DwriteSoftware | Self::DwriteDcSoftware
        )
    }

    fn software(self) -> bool {
        matches!(
            self,
            Self::D2dSoftware | Self::DwriteSoftware | Self::D2dDcSoftware | Self::DwriteDcSoftware
        )
    }

    fn dc(self) -> bool {
        matches!(self, Self::D2dDcSoftware | Self::DwriteDcSoftware)
    }
}

struct WindowState {
    mode: Mode,
    hwnd: HWND,
    d2d: Option<ID2D1Factory>,
    target: Option<ID2D1HwndRenderTarget>,
    dc_target: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    dwrite: Option<IDWriteFactory>,
    format: Option<IDWriteTextFormat>,
    gdi_brush: HBRUSH,
    mem_dc: HDC,
    window_dc: HDC,
    dib: HBITMAP,
    dib_old: HGDIOBJ,
    width: u32,
    height: u32,
    boot_started: Instant,
    first_frame_unix_ms: Option<u128>,
    phases: Vec<(&'static str, f64)>,
    memory: Vec<MemorySample>,
}

#[derive(Clone, Copy)]
struct MemorySample {
    name: &'static str,
    private_mb: f64,
    ws_mb: f64,
}

fn memory_snapshot() -> (f64, f64) {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut counters as *mut _ as *mut _,
            counters.cb,
        )
        .is_ok()
    };
    if !ok {
        return (0.0, 0.0);
    }
    (
        counters.PrivateUsage as f64 / 1_048_576.0,
        counters.WorkingSetSize as f64 / 1_048_576.0,
    )
}

impl WindowState {
    fn mark(&mut self, name: &'static str) {
        self.phases
            .push((name, self.boot_started.elapsed().as_secs_f64() * 1000.0));
    }

    fn mark_mem(&mut self, name: &'static str) {
        let (private_mb, ws_mb) = memory_snapshot();
        self.memory.push(MemorySample {
            name,
            private_mb,
            ws_mb,
        });
    }

    fn paint(&mut self) -> windows::core::Result<()> {
        self.mark("paint_begin");
        if let Some(target) = &self.target {
            unsafe { target.BeginDraw() };
            self.draw_scene(target);
            unsafe { target.EndDraw(None, None)? };
        } else if let Some(target) = &self.dc_target {
            let rect = RECT {
                left: 0,
                top: 0,
                right: self.width as i32,
                bottom: self.height as i32,
            };
            let hdc = if self.window_dc.is_invalid() {
                self.mem_dc
            } else {
                self.window_dc
            };
            unsafe {
                target.BindDC(hdc, &rect)?;
                target.BeginDraw();
            }
            self.draw_scene(target);
            unsafe {
                target.EndDraw(None, None)?;
                if self.window_dc.is_invalid() {
                    let dc = GetDC(Some(self.hwnd));
                    BitBlt(
                        dc,
                        0,
                        0,
                        self.width as i32,
                        self.height as i32,
                        Some(self.mem_dc),
                        0,
                        0,
                        SRCCOPY,
                    )?;
                    ReleaseDC(Some(self.hwnd), dc);
                }
            }
        } else if !self.gdi_brush.is_invalid() {
            let mut client = RECT::default();
            unsafe {
                let _ = GetClientRect(self.hwnd, &mut client);
                let dc = GetDC(Some(self.hwnd));
                FillRect(dc, &client, self.gdi_brush);
                ReleaseDC(Some(self.hwnd), dc);
            }
        }
        if self.first_frame_unix_ms.is_none() {
            self.first_frame_unix_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|value| value.as_millis());
            self.mark("first_frame");
            self.mark_mem("first_frame");
        }
        Ok(())
    }

    fn draw_scene(&self, target: &ID2D1RenderTarget) {
        unsafe {
            target.Clear(Some(&D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            }))
        };
        if let (Some(format), Some(brush)) = (&self.format, &self.brush) {
            let text: Vec<u16> = "Nib baseline: 你好 nihao".encode_utf16().collect();
            let rect = D2D_RECT_F {
                left: 24.0,
                top: 24.0,
                right: 360.0,
                bottom: 72.0,
            };
            unsafe {
                target.DrawText(
                    &text,
                    format,
                    &rect,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
    }

    fn write_summary(&self) {
        let Ok(path) = std::env::var("NIB_PROBE_SUMMARY") else {
            return;
        };
        let startup_ms = self
            .phases
            .iter()
            .rev()
            .find(|(name, _)| *name == "first_frame")
            .map(|(_, value)| *value)
            .unwrap_or(0.0);
        let first = self
            .first_frame_unix_ms
            .map(|value| value.to_string())
            .unwrap_or_else(|| "null".to_string());
        let phases = self
            .phases
            .iter()
            .map(|(name, ms)| format!("{{\"name\":\"{name}\",\"ms\":{ms:.3}}}"))
            .collect::<Vec<_>>()
            .join(",");
        let memory = self
            .memory
            .iter()
            .map(|sample| {
                format!(
                    "{{\"name\":\"{}\",\"private_mb\":{:.2},\"ws_mb\":{:.2}}}",
                    sample.name, sample.private_mb, sample.ws_mb
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let json = format!(
            "{{\"first_frame_unix_ms\":{first},\"startup_ms\":{startup_ms:.3},\"mode\":\"{}\",\"width\":{},\"height\":{},\"phases\":[{phases}],\"memory\":[{memory}]}}\n",
            self.mode.label(),
            self.width,
            self.height
        );
        if let Some(parent) = std::path::Path::new(&path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, json);
    }
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    if pointer == 0 {
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    }
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer) };
    let state = unsafe { &mut *(pointer as *mut WindowState) };
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            unsafe {
                let _ = BeginPaint(hwnd, &mut paint);
            }
            if let Err(error) = state.paint() {
                eprintln!("baseline paint: {error}");
            }
            unsafe {
                let _ = EndPaint(hwnd, &paint);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_DEADLINE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_DEADLINE);
                state.mark_mem("idle");
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn register_class(instance: HINSTANCE) -> windows::core::Result<HSTRING> {
    let class = HSTRING::from("NibBaselineWindow");
    let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };
    let window_class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: Default::default(),
        hCursor: cursor,
        hbrBackground: Default::default(),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(class.as_ptr()),
    };
    if unsafe { RegisterClassW(&window_class) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(class)
}

fn logical_size() -> (f32, f32) {
    let fallback = (1280.0, 720.0);
    let Ok(value) = std::env::var("NIB_BASELINE_SIZE") else {
        return fallback;
    };
    let Some((width, height)) = value.split_once('x') else {
        return fallback;
    };
    let Ok(width) = width.trim().parse::<f32>() else {
        return fallback;
    };
    let Ok(height) = height.trim().parse::<f32>() else {
        return fallback;
    };
    if width < 64.0 || height < 64.0 {
        return fallback;
    }
    (width, height)
}

fn create_window(
    instance: HINSTANCE,
    title: &str,
    logical_width: f32,
    logical_height: f32,
) -> windows::core::Result<HWND> {
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let width = (logical_width * scale).round() as i32;
    let height = (logical_height * scale).round() as i32;
    let screen_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let screen_height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let x = ((screen_width - width) / 2).max(0);
    let y = ((screen_height - height) / 2).max(0);
    let class = HSTRING::from("NibBaselineWindow");
    let title = HSTRING::from(title);
    let style = WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU;
    unsafe {
        CreateWindowExW(
            Default::default(),
            &class,
            &title,
            style,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

fn configure_window(hwnd: HWND) {
    let enabled: i32 = 0;
    let round = DWMWCP_ROUND;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &enabled as *const _ as *const _,
            std::mem::size_of_val(&enabled) as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const _ as *const _,
            std::mem::size_of_val(&round) as u32,
        );
    }
}

fn create_d2d_target(
    factory: &ID2D1Factory,
    hwnd: HWND,
    scale: f32,
    software: bool,
) -> windows::core::Result<ID2D1HwndRenderTarget> {
    let mut client = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut client);
    }
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: if software {
            D2D1_RENDER_TARGET_TYPE_SOFTWARE
        } else {
            D2D1_RENDER_TARGET_TYPE_DEFAULT
        },
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0 * scale,
        dpiY: 96.0 * scale,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U {
            width: client.right.max(1) as u32,
            height: client.bottom.max(1) as u32,
        },
        presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    };
    unsafe { factory.CreateHwndRenderTarget(&props, &hwnd_props) }
}

fn create_dc_target(
    factory: &ID2D1Factory,
    scale: f32,
) -> windows::core::Result<ID2D1DCRenderTarget> {
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0 * scale,
        dpiY: 96.0 * scale,
        usage: D2D1_RENDER_TARGET_USAGE_NONE,
        minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    };
    unsafe { factory.CreateDCRenderTarget(&props) }
}

fn create_dib(width: u32, height: u32) -> windows::core::Result<(HDC, HBITMAP, HGDIOBJ)> {
    let screen = unsafe { GetDC(None) };
    let mem_dc = unsafe { CreateCompatibleDC(Some(screen)) };
    let bitmap_info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let dib = unsafe {
        CreateDIBSection(
            Some(screen),
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut bits,
            None,
            0,
        )?
    };
    let old = unsafe { SelectObject(mem_dc, HGDIOBJ(dib.0)) };
    unsafe {
        ReleaseDC(None, screen);
    }
    Ok((mem_dc, dib, old))
}

pub fn run(mode: Mode, seconds: f32, boot_started: Instant) -> Result<(), Box<dyn Error>> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)?.into() };
    let _class = register_class(instance)?;
    let (logical_width, logical_height) = logical_size();
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let width = (logical_width * scale).round() as u32;
    let height = (logical_height * scale).round() as u32;
    let hwnd = create_window(instance, "Nib Baseline", logical_width, logical_height)?;
    configure_window(hwnd);

    let mut state = WindowState {
        mode,
        hwnd,
        d2d: None,
        target: None,
        dc_target: None,
        brush: None,
        dwrite: None,
        format: None,
        gdi_brush: HBRUSH::default(),
        mem_dc: HDC::default(),
        window_dc: HDC::default(),
        dib: HBITMAP::default(),
        dib_old: HGDIOBJ::default(),
        width,
        height,
        boot_started,
        first_frame_unix_ms: None,
        phases: Vec::new(),
        memory: Vec::new(),
    };
    state.mark("window_created");
    state.mark_mem("window_created");

    if mode.uses_d2d() {
        let factory = crate::render::factory()?;
        state.d2d = Some(factory.clone());
        state.mark("d2d_factory");
        state.mark_mem("d2d_factory");
        let color = D2D1_COLOR_F {
            r: 0.05,
            g: 0.45,
            b: 0.32,
            a: 1.0,
        };
        if mode.dc() {
            let window_dc = if std::env::var_os("NIB_DC_WINDOW").is_some() {
                unsafe { GetDC(Some(hwnd)) }
            } else {
                HDC::default()
            };
            let (mem_dc, dib, old) = if window_dc.is_invalid() {
                create_dib(width, height)?
            } else {
                (HDC::default(), HBITMAP::default(), HGDIOBJ::default())
            };
            let target = create_dc_target(&factory, scale)?;
            let brush = unsafe { target.CreateSolidColorBrush(&color, None)? };
            state.mem_dc = mem_dc;
            state.window_dc = window_dc;
            state.dib = dib;
            state.dib_old = old;
            state.dc_target = Some(target);
            state.brush = Some(brush);
        } else {
            let target = create_d2d_target(&factory, hwnd, scale, mode.software())?;
            let brush = unsafe { target.CreateSolidColorBrush(&color, None)? };
            state.target = Some(target);
            state.brush = Some(brush);
        }
        state.mark("d2d_target");
        state.mark_mem("d2d_target");

        if mode.uses_dwrite() {
            let dwrite: IDWriteFactory =
                unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
            let family = HSTRING::from("Segoe UI");
            let locale = HSTRING::from("zh-cn");
            let format = unsafe {
                dwrite.CreateTextFormat(
                    &family,
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0 * scale,
                    &locale,
                )?
            };
            state.format = Some(format);
            state.dwrite = Some(dwrite);
            state.mark("dwrite_text_format");
            state.mark_mem("dwrite_text_format");
        }
    } else {
        state.gdi_brush = unsafe { CreateSolidBrush(COLORREF(0x00FF_FFFF)) };
    }

    let pointer = Box::into_raw(Box::new(state));
    let noactivate = std::env::var("NIB_SHOW").as_deref() == Ok("noactivate");
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, pointer as isize);
        (*pointer).mark("before_show");
        if noactivate {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            (*pointer).mark("after_show");
            let _ = InvalidateRect(Some(hwnd), None, true);
            (*pointer).mark("after_invalidate");
            let _ = UpdateWindow(hwnd);
            (*pointer).mark("after_update");
            let _ = SetForegroundWindow(hwnd);
            (*pointer).mark("after_foreground");
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
            (*pointer).mark("after_focus");
        } else {
            let _ = ShowWindow(hwnd, SW_SHOW);
            (*pointer).mark("after_show");
            let _ = SetForegroundWindow(hwnd);
            (*pointer).mark("after_foreground");
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
            (*pointer).mark("after_focus");
            let _ = InvalidateRect(Some(hwnd), None, true);
            (*pointer).mark("after_invalidate");
            let _ = UpdateWindow(hwnd);
            (*pointer).mark("after_update");
        }
        (*pointer).mark_mem("window_shown");
        let _ = SetTimer(
            Some(hwnd),
            TIMER_DEADLINE,
            (seconds.max(0.05) * 1000.0) as u32,
            None,
        );
    }

    let mut message = MSG::default();
    loop {
        let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
        if result.0 == -1 || result.0 == 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }

    let state = unsafe { Box::from_raw(pointer) };
    state.write_summary();
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if !state.gdi_brush.is_invalid() {
            let _ = DeleteObject(state.gdi_brush.into());
        }
        if !state.dib.is_invalid() {
            let _ = SelectObject(state.mem_dc, state.dib_old);
            let _ = DeleteObject(state.dib.into());
        }
        if !state.mem_dc.is_invalid() {
            let _ = DeleteDC(state.mem_dc);
        }
        if !state.window_dc.is_invalid() {
            ReleaseDC(Some(hwnd), state.window_dc);
        }
    }
    Ok(())
}
