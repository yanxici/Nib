use std::cell::{Cell, RefCell};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows::core::{implement, Interface, Ref, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Input::KeyboardAndMouse::{LoadKeyboardLayoutW, KLF_ACTIVATE};
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, CLSID_TF_ThreadMgr, ITextStoreACP, ITextStoreACPSink,
    ITextStoreACP_Impl, ITfCompositionView, ITfContext, ITfContextOwnerCompositionServices,
    ITfContextOwnerCompositionSink, ITfContextOwnerCompositionSink_Impl, ITfDocumentMgr,
    ITfInputProcessorProfileMgr, ITfInputProcessorProfiles, ITfKeystrokeMgr, ITfRange, ITfRangeACP,
    ITfSource, ITfThreadMgr, TEXT_STORE_LOCK_FLAGS, TEXT_STORE_TEXT_CHANGE_FLAGS,
    TF_IPPMF_ENABLEPROFILE, TF_IPPMF_FORPROCESS, TF_PROFILETYPE_INPUTPROCESSOR, TS_AE_END,
    TS_AE_START, TS_DEFAULT_SELECTION, TS_E_NOLOCK, TS_IAS_QUERYONLY, TS_RT_PLAIN, TS_RUNINFO,
    TS_SELECTIONSTYLE, TS_SELECTION_ACP, TS_STATUS, TS_TEXTCHANGE,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const NIB_IME_DIRTY: u32 = WM_APP + 0x4E;

/// Approximate monospace advance units used for CJK/emoji widening.
pub fn char_width_units(character: char) -> f32 {
    let code = character as u32;
    let wide = matches!(code,
        0x1100..=0x115F
        | 0x2E80..=0x303E
        | 0x3041..=0x33FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xA000..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF
        | 0x20000..=0x3FFFD
    );
    if wide {
        2.0
    } else {
        1.0
    }
}

pub struct TextState {
    /// UTF-16 slice currently exposed to TSF. This is *not* the whole document.
    pub text: Vec<u16>,
    /// Document UTF-16 offset of `text[0]`.
    pub window_start: usize,
    /// Document UTF-16 offset just past the window.
    pub window_end: usize,
    /// Absolute document UTF-16 selection.
    pub selection: (i32, i32),
    /// Last selection already reported to the TSF sink.
    pub notified_selection: (i32, i32),
    /// Absolute document UTF-16 composition extent.
    pub composition: Option<(i32, i32)>,
    /// Document line index for `line_starts[0]`.
    pub line_first: usize,
    /// Absolute document UTF-16 offset of each line start covered by the window.
    pub line_starts: Vec<usize>,
    /// Absolute document UTF-16 offset just past each line's text (excluding EOL).
    pub line_ends: Vec<usize>,
    /// Advance width of the hidden prefix before `window_start` on the first line.
    pub line_prefix_width: f32,
    /// Document line containing the caret.
    pub caret_line: usize,
    pub caret_visual_row: usize,
    pub visual: Vec<VisualSegment>,
    pub pending_edits: Vec<StateEdit>,
    pub revision: u64,
    pub hwnd: HWND,
    pub screen_origin: (i32, i32),
    pub screen_ext: RECT,
    clip_single_line: bool,
    pub line_height: i32,
    pub advance: f32,
    pub started: Instant,
    pub log_path: Option<PathBuf>,
    pub calls: u64,
    pub set_text_calls: u64,
    pub window_resets: u64,
    pub composition_starts: u64,
    pub composition_updates: u64,
    pub composition_services: Option<ITfContextOwnerCompositionServices>,
    pub composition_polls: u64,
    pub composition_refreshing: bool,
    pub sink: Option<ITextStoreACPSink>,
}

#[derive(Clone, Debug)]
pub struct LineLayout {
    pub first: usize,
    pub starts: Vec<usize>,
    pub ends: Vec<usize>,
    pub prefix_width: f32,
    pub visual: Vec<VisualSegment>,
    pub caret_visual_row: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct VisualSegment {
    pub start: usize,
    pub end: usize,
    pub row: usize,
}

#[derive(Clone, Debug)]
pub struct StateEdit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
    pub inserted: Vec<u16>,
    pub selection: (i32, i32),
}

impl TextState {
    pub fn new(hwnd: HWND, initial: &str) -> Rc<RefCell<Self>> {
        let units: Vec<u16> = initial.encode_utf16().collect();
        let len = units.len();
        let log_path = std::env::var_os("NIB_IME_LOG").map(PathBuf::from);
        let state = Rc::new(RefCell::new(Self {
            text: units,
            window_start: 0,
            window_end: len,
            selection: (len as i32, len as i32),
            notified_selection: (len as i32, len as i32),
            composition: None,
            line_first: 0,
            line_starts: vec![0],
            line_ends: vec![len],
            line_prefix_width: 0.0,
            caret_line: 0,
            caret_visual_row: 0,
            visual: Vec::new(),
            pending_edits: Vec::new(),
            revision: 0,
            hwnd,
            screen_origin: (0, 0),
            screen_ext: RECT::default(),
            clip_single_line: false,
            line_height: 22,
            advance: 7.8,
            started: Instant::now(),
            log_path,
            calls: 0,
            set_text_calls: 0,
            window_resets: 0,
            composition_starts: 0,
            composition_updates: 0,
            composition_services: None,
            composition_polls: 0,
            composition_refreshing: false,
            sink: None,
        }));
        log(&state, "tsf_state_created", initial);
        state
    }

    /// Load a single-line field and place the caret after its last UTF-16 unit.
    pub fn set_single_line(&mut self, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let len = units.len();
        self.set_window(
            0,
            units,
            (len, len),
            LineLayout {
                first: 0,
                starts: vec![0],
                ends: vec![len],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        self.notified_selection = self.selection;
        self.clip_single_line = true;
        self.composition = None;
        self.caret_line = 0;
        self.pending_edits.clear();
        self.revision += 1;
    }

    /// Replace the TSF-visible window. `selection` is in document UTF-16 units.
    pub fn set_window(
        &mut self,
        start: usize,
        units: Vec<u16>,
        selection: (usize, usize),
        layout: LineLayout,
    ) {
        self.window_resets += 1;
        self.window_start = start;
        self.window_end = start + units.len();
        self.text = units;
        self.line_first = layout.first;
        self.line_starts = layout.starts;
        self.line_ends = layout.ends;
        self.line_prefix_width = layout.prefix_width.max(0.0);
        self.visual = layout.visual;
        self.caret_visual_row = layout.caret_visual_row;
        self.selection = (
            selection.0.clamp(start, self.window_end) as i32,
            selection.1.clamp(start, self.window_end) as i32,
        );
    }

    pub fn window_len(&self) -> usize {
        self.text.len()
    }

    /// Recompute line tables after an edit made through the local TSF window.
    pub fn rebuild_window_lines(&mut self) {
        let first_start = self
            .line_starts
            .first()
            .copied()
            .unwrap_or(self.window_start);
        let mut starts = vec![first_start];
        let mut ends = Vec::new();
        let mut offset = self.window_start;
        let mut segment_start = 0usize;
        for (index, unit) in self.text.iter().enumerate() {
            if *unit != b'\n' as u16 {
                continue;
            }
            let mut content_units = index - segment_start;
            if content_units > 0 && self.text[index - 1] == b'\r' as u16 {
                content_units -= 1;
            }
            ends.push(offset + content_units);
            offset += index + 1 - segment_start;
            starts.push(offset);
            segment_start = index + 1;
        }
        let tail_end = offset + self.text.len().saturating_sub(segment_start);
        ends.push(tail_end);
        while ends.len() < starts.len() {
            ends.push(tail_end);
        }
        self.line_starts = starts;
        self.line_ends = ends;
        self.visual.clear();
    }

    fn acp_to_doc(&self, acp: i32) -> usize {
        self.window_start + (acp.max(0) as usize).min(self.text.len())
    }

    fn doc_to_acp(&self, doc: usize) -> i32 {
        doc.clamp(self.window_start, self.window_end)
            .saturating_sub(self.window_start) as i32
    }

    fn line_index_for_doc(&self, doc: usize) -> usize {
        if self.line_starts.is_empty() {
            return 0;
        }
        let index = self
            .line_starts
            .partition_point(|start| *start <= doc)
            .saturating_sub(1);
        index.min(self.line_starts.len() - 1)
    }

    /// Map an absolute document UTF-16 offset to a screen rectangle origin.
    fn doc_to_screen(&self, doc: usize) -> (i32, i32) {
        let doc = doc.clamp(self.window_start, self.window_end);
        if !self.visual.is_empty() {
            let index = self
                .visual
                .partition_point(|segment| segment.start <= doc)
                .saturating_sub(1);
            let segment = self.visual[index.min(self.visual.len() - 1)];
            let scan_start = segment.start.max(self.window_start).min(doc);
            let mut scan = scan_start;
            let mut width = if segment.start < self.window_start && scan_start == self.window_start
            {
                self.line_prefix_width
            } else {
                0.0
            };
            while scan < doc {
                let Some((character, units)) = self.char_at_window_offset(scan - self.window_start)
                else {
                    break;
                };
                width += char_width_units(character);
                scan += units;
            }
            let x = self.screen_origin.0 + (width * self.advance).round() as i32;
            let y = self.screen_origin.1
                + (segment.row as i64 - self.caret_visual_row as i64) as i32 * self.line_height;
            return (x, y);
        }
        let index = self.line_index_for_doc(doc);
        let line_start = self.line_starts[index];
        let mut scan = line_start.max(self.window_start);
        let mut width = if index == 0 && line_start < self.window_start {
            self.line_prefix_width
        } else {
            0.0
        };
        while scan < doc {
            let Some((character, units)) = self.char_at_window_offset(scan - self.window_start)
            else {
                break;
            };
            width += char_width_units(character);
            scan += units;
        }
        let line = self.line_first + index;
        let x = self.screen_origin.0 + (width * self.advance).round() as i32;
        let y =
            self.screen_origin.1 + (line as i64 - self.caret_line as i64) as i32 * self.line_height;
        (x, y)
    }

    /// Map a screen point to an absolute document UTF-16 offset.
    fn screen_to_doc(&self, x: i32, y: i32) -> usize {
        if self.line_starts.is_empty() {
            return self.window_start;
        }
        let row_delta = if self.line_height > 0 {
            ((y - self.screen_origin.1) as f32 / self.line_height as f32).round() as i64
        } else {
            0
        };
        if !self.visual.is_empty() {
            let target_row = (self.caret_visual_row as i64 + row_delta).max(0) as usize;
            let segment = self
                .visual
                .iter()
                .find(|segment| segment.row >= target_row)
                .or_else(|| self.visual.last())
                .copied()
                .unwrap_or(VisualSegment {
                    start: self.window_start,
                    end: self.window_end,
                    row: self.caret_visual_row,
                });
            let target = ((x - self.screen_origin.0) as f32 / self.advance.max(1.0)).max(0.0);
            let mut scan = segment.start.max(self.window_start);
            let mut width = if segment.start < self.window_start {
                self.line_prefix_width
            } else {
                0.0
            };
            while scan < segment.end.min(self.window_end) {
                let Some((character, units)) = self.char_at_window_offset(scan - self.window_start)
                else {
                    break;
                };
                let next = width + char_width_units(character);
                if target < (width + next) * 0.5 {
                    return scan.clamp(self.window_start, self.window_end);
                }
                width = next;
                scan += units;
            }
            return scan
                .min(segment.end)
                .clamp(self.window_start, self.window_end);
        }
        let index = (self.caret_line as i64 - self.line_first as i64 + row_delta)
            .clamp(0, self.line_starts.len().saturating_sub(1) as i64) as usize;
        let line_start = self.line_starts[index];
        let line_end = self.line_ends.get(index).copied().unwrap_or(line_start);
        let target = ((x - self.screen_origin.0) as f32 / self.advance.max(1.0)).max(0.0);
        let mut scan = line_start.max(self.window_start);
        let mut width = if index == 0 && line_start < self.window_start {
            self.line_prefix_width
        } else {
            0.0
        };
        if target <= width {
            return scan.min(line_end).clamp(self.window_start, self.window_end);
        }
        while scan < line_end {
            let Some((character, units)) = self.char_at_window_offset(scan - self.window_start)
            else {
                break;
            };
            let next = width + char_width_units(character);
            if target < (width + next) * 0.5 {
                return scan.clamp(self.window_start, self.window_end);
            }
            width = next;
            scan += units;
        }
        scan.min(line_end).clamp(self.window_start, self.window_end)
    }

    fn char_at_window_offset(&self, offset: usize) -> Option<(char, usize)> {
        let tail = self.text.get(offset..)?;
        let mut decoder = char::decode_utf16(tail.iter().copied());
        let character = decoder.next()?.ok()?;
        Some((character, character.len_utf16()))
    }

    pub fn display(&self) -> String {
        String::from_utf16_lossy(&self.text)
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
}

pub fn log(state: &Rc<RefCell<TextState>>, event: &str, detail: &str) {
    let state = state.borrow();
    let Some(path) = state.log_path.as_ref() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_millis())
            .unwrap_or_default();
        let _ = writeln!(
            file,
            "{wall} +{:.3}ms {event} {detail}",
            state.started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

pub fn refresh_composition(state: &Rc<RefCell<TextState>>) -> bool {
    let services = state.borrow().composition_services.clone();
    let Some(services) = services else {
        return false;
    };
    {
        let mut guard = state.borrow_mut();
        if guard.composition_refreshing {
            return false;
        }
        guard.composition_refreshing = true;
    }
    let mut found = None;
    unsafe {
        if let Ok(views) = services.EnumCompositions() {
            let mut items: [Option<ITfCompositionView>; 1] = [None];
            let mut fetched = 0u32;
            if views.Next(&mut items, &mut fetched).is_ok() && fetched > 0 {
                if let Some(view) = items[0].take() {
                    if let Ok(range) = view.GetRange() {
                        if let Ok(acp) = range.cast::<ITfRangeACP>() {
                            let mut start = 0i32;
                            let mut length = 0i32;
                            if acp.GetExtent(&mut start, &mut length).is_ok() {
                                found = Some((start, start + length));
                            }
                        }
                    }
                }
            }
        }
    }
    let mut guard = state.borrow_mut();
    guard.composition_refreshing = false;
    guard.composition_polls += 1;
    let found = found.map(|(start, end)| {
        (
            (guard.window_start + start as usize) as i32,
            (guard.window_start + end as usize) as i32,
        )
    });
    let changed = guard.composition != found;
    if changed {
        guard.composition = found;
        guard.revision += 1;
    }
    drop(guard);
    if changed {
        log(state, "composition_poll", &format!("{found:?}"));
    }
    changed
}

fn activate_requested_profile(state: &Rc<RefCell<TextState>>) {
    if std::env::var_os("NIB_IME_PROFILE").as_deref() != Some(std::ffi::OsStr::new("ms-pinyin")) {
        return;
    }
    unsafe {
        let profiles: ITfInputProcessorProfiles =
            match CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER) {
                Ok(value) => value,
                Err(error) => {
                    log(state, "ime_profiles_unavailable", &format!("{error}"));
                    return;
                }
            };
        let clsid = GUID::from_u128(0x81D4E9C9_1D3B_41BC_9E6C_4B40BF79E35E);
        let profile = GUID::from_u128(0xFA550B04_5AD7_411F_A5AC_CA038EC515D7);
        let hkl =
            LoadKeyboardLayoutW(windows::core::w!("00000804"), KLF_ACTIVATE).unwrap_or_default();
        log(
            state,
            "ime_profile_layout",
            &format!("hkl=0x{:X}", hkl.0 as usize),
        );
        match profiles.EnableLanguageProfile(&clsid, 0x0804, &profile, true) {
            Ok(()) => log(state, "ime_profile_enable", "ok"),
            Err(error) => log(state, "ime_profile_enable_failed", &format!("{error}")),
        }
        let mut activation_error = None;
        for attempt in 0..4 {
            let result = match profiles.cast::<ITfInputProcessorProfileMgr>() {
                Ok(profile_manager) => profile_manager.ActivateProfile(
                    TF_PROFILETYPE_INPUTPROCESSOR,
                    0x0804,
                    &clsid,
                    &profile,
                    hkl,
                    TF_IPPMF_FORPROCESS | TF_IPPMF_ENABLEPROFILE,
                ),
                Err(_) => profiles.ActivateLanguageProfile(&clsid, 0x0804, &profile),
            };
            match result {
                Ok(()) => {
                    activation_error = None;
                    log(
                        state,
                        "ime_profile_activated",
                        &format!("ms-pinyin attempt={}", attempt + 1),
                    );
                    break;
                }
                Err(error) => {
                    activation_error = Some(error);
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
        let mut langid = 0u16;
        let mut active = GUID::zeroed();
        let active_read = profiles
            .GetActiveLanguageProfile(&clsid, &mut langid, &mut active)
            .is_ok();
        if active_read {
            log(
                state,
                "ime_profile_active",
                &format!("langid=0x{langid:04X} profile={active:?}"),
            );
        }
        if active_read && active == profile {
            if activation_error.is_some() {
                log(state, "ime_profile_activated", "ms-pinyin active profile");
            }
        } else if let Some(error) = activation_error {
            log(state, "ime_profile_failed", &format!("{error}"));
        }
    }
}

fn request_repaint(state: &Rc<RefCell<TextState>>) {
    let hwnd = state.borrow().hwnd;
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = PostMessageW(Some(hwnd), NIB_IME_DIRTY, WPARAM(0), LPARAM(0));
    }
}

fn clamp_range(start: i32, end: i32, len: usize) -> (usize, usize) {
    let len = len as i32;
    let start = start.clamp(0, len);
    let end = if end < 0 { len } else { end.clamp(start, len) };
    (start as usize, end as usize)
}

unsafe fn copy_wide(source: &[u16], target: PWSTR, capacity: u32) -> u32 {
    if target.is_null() || capacity == 0 {
        return 0;
    }
    let count = source.len().min(capacity as usize);
    unsafe { std::ptr::copy_nonoverlapping(source.as_ptr(), target.0, count) };
    count as u32
}

fn wide_from_pcwstr(text: &PCWSTR, count: u32) -> Vec<u16> {
    unsafe {
        if count == u32::MAX {
            text.as_wide().to_vec()
        } else if !text.is_null() && count > 0 {
            std::slice::from_raw_parts(text.0, count as usize).to_vec()
        } else {
            Vec::new()
        }
    }
}

#[implement(ITextStoreACP)]
pub struct Store {
    state: Rc<RefCell<TextState>>,
    sink: RefCell<Option<ITextStoreACPSink>>,
}

impl Store {
    pub fn new(state: Rc<RefCell<TextState>>) -> Self {
        Self {
            state,
            sink: RefCell::new(None),
        }
    }
}

impl ITextStoreACP_Impl for Store_Impl {
    fn AdviseSink(
        &self,
        _riid: *const windows::core::GUID,
        punk: Ref<windows::core::IUnknown>,
        _dwmask: u32,
    ) -> windows::core::Result<()> {
        let sink: ITextStoreACPSink = punk.ok()?.cast()?;
        self.state.borrow_mut().sink = Some(sink.clone());
        *self.sink.borrow_mut() = Some(sink);
        self.state.borrow_mut().calls += 1;
        log(&self.state, "AdviseSink", "ITextStoreACPSink accepted");
        Ok(())
    }

    fn UnadviseSink(&self, _punk: Ref<windows::core::IUnknown>) -> windows::core::Result<()> {
        self.state.borrow_mut().sink = None;
        *self.sink.borrow_mut() = None;
        log(&self.state, "UnadviseSink", "");
        Ok(())
    }

    fn RequestLock(&self, dwlockflags: u32) -> windows::core::Result<windows::core::HRESULT> {
        self.state.borrow_mut().calls += 1;
        log(
            &self.state,
            "RequestLock",
            &format!("flags=0x{dwlockflags:X}"),
        );
        let sink = self.sink.borrow().clone();
        if let Some(sink) = sink {
            unsafe { sink.OnLockGranted(TEXT_STORE_LOCK_FLAGS(dwlockflags))? };
            Ok(windows::core::HRESULT(0))
        } else {
            Err(TS_E_NOLOCK.into())
        }
    }

    fn GetStatus(&self) -> windows::core::Result<TS_STATUS> {
        log(&self.state, "GetStatus", "");
        Ok(TS_STATUS::default())
    }

    fn QueryInsert(
        &self,
        acpteststart: i32,
        _acptestend: i32,
        cch: u32,
        pacpresultstart: *mut i32,
        pacpresultend: *mut i32,
    ) -> windows::core::Result<()> {
        let len = self.state.borrow().text.len() as i32;
        let start = acpteststart.clamp(0, len);
        let end = start.saturating_add(cch as i32);
        unsafe {
            if !pacpresultstart.is_null() {
                *pacpresultstart = start;
            }
            if !pacpresultend.is_null() {
                *pacpresultend = end;
            }
        }
        log(
            &self.state,
            "QueryInsert",
            &format!("test={acpteststart} cch={cch} result={start}..{end}"),
        );
        Ok(())
    }

    fn GetSelection(
        &self,
        ulindex: u32,
        ulcount: u32,
        pselection: *mut TS_SELECTION_ACP,
        pcfetched: *mut u32,
    ) -> windows::core::Result<()> {
        if ulindex != 0 && ulindex != TS_DEFAULT_SELECTION {
            unsafe { *pcfetched = 0 };
            return Ok(());
        }
        if ulcount == 0 || pselection.is_null() {
            unsafe { *pcfetched = 0 };
            return Ok(());
        }
        let state = self.state.borrow();
        let start = state.doc_to_acp(state.selection.0.max(0) as usize);
        let end = state.doc_to_acp(state.selection.1.max(0) as usize);
        drop(state);
        log(
            &self.state,
            "GetSelection",
            &format!("index={ulindex} count={ulcount}"),
        );
        unsafe {
            *pselection = TS_SELECTION_ACP {
                acpStart: start,
                acpEnd: end,
                style: TS_SELECTIONSTYLE {
                    ase: if start > end { TS_AE_START } else { TS_AE_END },
                    fInterimChar: BOOL::from(false),
                },
            };
            *pcfetched = 1;
        }
        Ok(())
    }

    fn SetSelection(
        &self,
        ulcount: u32,
        pselection: *const TS_SELECTION_ACP,
    ) -> windows::core::Result<()> {
        if ulcount > 0 && !pselection.is_null() {
            let selection = unsafe { *pselection };
            let mut state = self.state.borrow_mut();
            let len = state.text.len();
            let start_acp = selection.acpStart.clamp(0, len as i32);
            let end_acp = selection.acpEnd.clamp(0, len as i32);
            let start = state.acp_to_doc(start_acp);
            let end = state.acp_to_doc(end_acp);
            state.selection = (start as i32, end as i32);
            state.notified_selection = state.selection;
            state.revision += 1;
            drop(state);
            log(&self.state, "SetSelection", &format!("doc={start}..{end}"));
            request_repaint(&self.state);
        }
        Ok(())
    }

    fn GetText(
        &self,
        acpstart: i32,
        acpend: i32,
        pchplain: PWSTR,
        cchplainreq: u32,
        pcchplainret: *mut u32,
        prgruninfo: *mut TS_RUNINFO,
        cruninforeq: u32,
        pcruninforet: *mut u32,
        pacpnext: *mut i32,
    ) -> windows::core::Result<()> {
        let state = self.state.borrow();
        let (start, end) = clamp_range(acpstart, acpend, state.text.len());
        let len = state.text.len();
        let capacity = if pchplain.is_null() {
            0
        } else {
            cchplainreq as usize
        };
        let copied = (end - start).min(capacity);
        if copied > 0 {
            unsafe { copy_wide(&state.text[start..start + copied], pchplain, cchplainreq) };
        }
        drop(state);
        log(
            &self.state,
            "GetText",
            &format!("request={acpstart}..{acpend} len={len} copied={copied}"),
        );
        unsafe {
            if !pcchplainret.is_null() {
                *pcchplainret = copied as u32;
            }
            if !pcruninforet.is_null() {
                *pcruninforet = 0;
            }
            if !prgruninfo.is_null() && cruninforeq > 0 {
                *prgruninfo = TS_RUNINFO {
                    uCount: copied as u32,
                    r#type: TS_RT_PLAIN,
                };
                if !pcruninforet.is_null() {
                    *pcruninforet = if copied == 0 { 0 } else { 1 };
                }
            }
            if !pacpnext.is_null() {
                *pacpnext = (start + copied) as i32;
            }
        }
        Ok(())
    }

    fn SetText(
        &self,
        _dwflags: u32,
        acpstart: i32,
        acpend: i32,
        pchtext: &PCWSTR,
        cch: u32,
    ) -> windows::core::Result<TS_TEXTCHANGE> {
        let incoming = wide_from_pcwstr(pchtext, cch);
        let mut state = self.state.borrow_mut();
        let (start, old_end) = clamp_range(acpstart, acpend, state.text.len());
        state.text.splice(start..old_end, incoming.iter().copied());
        let new_end = start + incoming.len();
        state.window_end = state.window_start + state.text.len();
        let doc_start = state.window_start + start;
        let doc_old_end = state.window_start + old_end;
        let doc_new_end = state.window_start + new_end;
        state.selection = (doc_new_end as i32, doc_new_end as i32);
        state.notified_selection = state.selection;
        let selection = state.selection;
        state.pending_edits.push(StateEdit {
            start: doc_start,
            old_end: doc_old_end,
            new_end: doc_new_end,
            inserted: incoming.clone(),
            selection,
        });
        state.revision += 1;
        state.calls += 1;
        state.set_text_calls += 1;
        let detail = format!(
            "doc={doc_start}..{doc_old_end} inserted={:?}",
            String::from_utf16_lossy(&incoming)
        );
        drop(state);
        log(&self.state, "SetText", &detail);
        request_repaint(&self.state);
        Ok(TS_TEXTCHANGE {
            acpStart: start as i32,
            acpOldEnd: old_end as i32,
            acpNewEnd: new_end as i32,
        })
    }

    fn GetFormattedText(
        &self,
        _acpstart: i32,
        _acpend: i32,
    ) -> windows::core::Result<windows::Win32::System::Com::IDataObject> {
        Err(E_NOTIMPL.into())
    }

    fn GetEmbedded(
        &self,
        _acppos: i32,
        _rguidservice: *const windows::core::GUID,
        _riid: *const windows::core::GUID,
    ) -> windows::core::Result<windows::core::IUnknown> {
        Err(E_NOINTERFACE.into())
    }

    fn QueryInsertEmbedded(
        &self,
        _pguidservice: *const windows::core::GUID,
        _pformatetc: *const windows::Win32::System::Com::FORMATETC,
    ) -> windows::core::Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn InsertEmbedded(
        &self,
        _dwflags: u32,
        _acpstart: i32,
        _acpend: i32,
        _pdataobject: Ref<windows::Win32::System::Com::IDataObject>,
    ) -> windows::core::Result<TS_TEXTCHANGE> {
        Err(E_NOTIMPL.into())
    }

    fn InsertTextAtSelection(
        &self,
        dwflags: u32,
        pchtext: &PCWSTR,
        cch: u32,
        pacpstart: *mut i32,
        pacpend: *mut i32,
        pchange: *mut TS_TEXTCHANGE,
    ) -> windows::core::Result<()> {
        let incoming = wide_from_pcwstr(pchtext, cch);
        let mut state = self.state.borrow_mut();
        let (start, end) = clamp_range(
            state.doc_to_acp(state.selection.0.max(0) as usize),
            state.doc_to_acp(state.selection.1.max(0) as usize),
            state.text.len(),
        );
        let query_only = dwflags & TS_IAS_QUERYONLY != 0;
        let mut detail = None;
        if !query_only {
            state.text.splice(start..end, incoming.iter().copied());
            let new_end = start + incoming.len();
            state.window_end = state.window_start + state.text.len();
            let doc_start = state.window_start + start;
            let doc_old_end = state.window_start + end;
            let doc_new_end = state.window_start + new_end;
            state.selection = (doc_new_end as i32, doc_new_end as i32);
            state.notified_selection = state.selection;
            let selection = state.selection;
            state.pending_edits.push(StateEdit {
                start: doc_start,
                old_end: doc_old_end,
                new_end: doc_new_end,
                inserted: incoming.clone(),
                selection,
            });
            state.revision += 1;
            detail = Some(format!(
                "doc={doc_start}..{doc_old_end} inserted={:?}",
                String::from_utf16_lossy(&incoming)
            ));
        }
        let new_end = start + incoming.len();
        unsafe {
            if !pacpstart.is_null() {
                *pacpstart = start as i32;
            }
            if !pacpend.is_null() {
                *pacpend = new_end as i32;
            }
            if !pchange.is_null() {
                *pchange = TS_TEXTCHANGE {
                    acpStart: start as i32,
                    acpOldEnd: end as i32,
                    acpNewEnd: new_end as i32,
                };
            }
        }
        drop(state);
        if let Some(detail) = detail {
            log(&self.state, "InsertTextAtSelection", &detail);
            request_repaint(&self.state);
        }
        Ok(())
    }

    fn InsertEmbeddedAtSelection(
        &self,
        _dwflags: u32,
        _pdataobject: Ref<windows::Win32::System::Com::IDataObject>,
        _pacpstart: *mut i32,
        _pacpend: *mut i32,
        _pchange: *mut TS_TEXTCHANGE,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn RequestSupportedAttrs(
        &self,
        _dwflags: u32,
        _cfilterattrs: u32,
        _pafilterattrs: *const windows::core::GUID,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn RequestAttrsAtPosition(
        &self,
        _acppos: i32,
        _cfilterattrs: u32,
        _pafilterattrs: *const windows::core::GUID,
        _dwflags: u32,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn RequestAttrsTransitioningAtPosition(
        &self,
        _acppos: i32,
        _cfilterattrs: u32,
        _pafilterattrs: *const windows::core::GUID,
        _dwflags: u32,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn FindNextAttrTransition(
        &self,
        _acpstart: i32,
        _acphalt: i32,
        _cfilterattrs: u32,
        _pafilterattrs: *const windows::core::GUID,
        _dwflags: u32,
        pacpnext: *mut i32,
        pffound: *mut BOOL,
        _plfoundoffset: *mut i32,
    ) -> windows::core::Result<()> {
        unsafe {
            if !pacpnext.is_null() {
                *pacpnext = 0;
            }
            if !pffound.is_null() {
                *pffound = BOOL::from(false);
            }
        }
        Ok(())
    }

    fn RetrieveRequestedAttrs(
        &self,
        _ulcount: u32,
        _paattrvals: *mut windows::Win32::UI::TextServices::TS_ATTRVAL,
        pcfetched: *mut u32,
    ) -> windows::core::Result<()> {
        unsafe {
            if !pcfetched.is_null() {
                *pcfetched = 0;
            }
        }
        Ok(())
    }

    fn GetEndACP(&self) -> windows::core::Result<i32> {
        let len = self.state.borrow().text.len();
        log(&self.state, "GetEndACP", &format!("len={len}"));
        Ok(len as i32)
    }

    fn GetActiveView(&self) -> windows::core::Result<u32> {
        Ok(0)
    }

    fn GetACPFromPoint(
        &self,
        _vcview: u32,
        ptscreen: *const windows::Win32::Foundation::POINT,
        _dwflags: u32,
    ) -> windows::core::Result<i32> {
        let state = self.state.borrow();
        let point = unsafe { *ptscreen };
        let doc = state.screen_to_doc(point.x, point.y);
        Ok(state.doc_to_acp(doc))
    }

    fn GetTextExt(
        &self,
        _vcview: u32,
        acpstart: i32,
        acpend: i32,
        prc: *mut RECT,
        pfclipped: *mut BOOL,
    ) -> windows::core::Result<()> {
        let state = self.state.borrow();
        let (start, end) = clamp_range(acpstart, acpend, state.text.len());
        let doc_start = state.acp_to_doc(start as i32);
        let doc_end = state.acp_to_doc(end as i32);
        let (x0, y) = state.doc_to_screen(doc_start);
        let (x1, _) = state.doc_to_screen(doc_end);
        let mut rect = RECT {
            left: x0,
            top: y,
            right: x1.max(x0 + 1),
            bottom: y + state.line_height,
        };
        let ext = state.screen_ext;
        let mut clipped = false;
        if state.clip_single_line && ext.left < ext.right {
            clipped = rect.left < ext.left || rect.right > ext.right;
            rect.left = rect.left.clamp(ext.left, ext.right - 1);
            rect.right = rect.right.clamp(rect.left + 1, ext.right);
        }
        drop(state);
        log(
            &self.state,
            "GetTextExt",
            &format!("range={start}..{end} doc={doc_start}..{doc_end}"),
        );
        unsafe {
            if !prc.is_null() {
                *prc = rect;
            }
            if !pfclipped.is_null() {
                *pfclipped = BOOL::from(clipped);
            }
        }
        Ok(())
    }

    fn GetScreenExt(&self, _vcview: u32) -> windows::core::Result<RECT> {
        Ok(self.state.borrow().screen_ext)
    }

    fn GetWnd(&self, _vcview: u32) -> windows::core::Result<HWND> {
        Ok(self.state.borrow().hwnd)
    }
}

#[implement(ITfContextOwnerCompositionSink)]
struct CompositionSink {
    state: Rc<RefCell<TextState>>,
}

fn composition_range(composition: &Ref<ITfCompositionView>) -> Option<(i32, i32)> {
    let view = composition.as_ref()?;
    let range: ITfRange = unsafe { view.GetRange().ok()? };
    let acp: ITfRangeACP = range.cast().ok()?;
    let mut start = 0;
    let mut length = 0;
    unsafe { acp.GetExtent(&mut start, &mut length).ok()? };
    Some((start, start + length))
}

impl ITfContextOwnerCompositionSink_Impl for CompositionSink_Impl {
    fn OnStartComposition(
        &self,
        pcomposition: Ref<ITfCompositionView>,
    ) -> windows::core::Result<BOOL> {
        let range = composition_range(&pcomposition);
        {
            let mut state = self.state.borrow_mut();
            let range = range.map(|(start, end)| {
                (
                    (state.window_start + start as usize) as i32,
                    (state.window_start + end as usize) as i32,
                )
            });
            state.composition = range;
            state.composition_starts += 1;
            state.revision += 1;
            drop(state);
            log(
                &self.state,
                "OnStartComposition",
                &format!("range={range:?}"),
            );
            request_repaint(&self.state);
            Ok(BOOL::from(true))
        }
    }

    fn OnUpdateComposition(
        &self,
        pcomposition: Ref<ITfCompositionView>,
        _prangenew: Ref<ITfRange>,
    ) -> windows::core::Result<()> {
        let range = composition_range(&pcomposition);
        {
            let mut state = self.state.borrow_mut();
            let range = range.map(|(start, end)| {
                (
                    (state.window_start + start as usize) as i32,
                    (state.window_start + end as usize) as i32,
                )
            });
            state.composition = range;
            state.composition_updates += 1;
            state.revision += 1;
        }
        log(
            &self.state,
            "OnUpdateComposition",
            &format!("range={range:?}"),
        );
        request_repaint(&self.state);
        Ok(())
    }

    fn OnEndComposition(
        &self,
        _pcomposition: Ref<ITfCompositionView>,
    ) -> windows::core::Result<()> {
        {
            let mut state = self.state.borrow_mut();
            state.composition = None;
            state.revision += 1;
        }
        log(&self.state, "OnEndComposition", "");
        request_repaint(&self.state);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TsfFocus {
    Editor,
    Overlay,
    None,
}

struct TsfDocument {
    document: ITfDocumentMgr,
    context: ITfContext,
    _store: ITextStoreACP,
    composition_cookie: Option<u32>,
    state: Rc<RefCell<TextState>>,
}

impl TsfDocument {
    fn create(
        manager: &ITfThreadMgr,
        client_id: u32,
        state: Rc<RefCell<TextState>>,
    ) -> windows::core::Result<Self> {
        unsafe {
            log(&state, "tsf_step", "CreateDocumentMgr");
            let document = manager.CreateDocumentMgr()?;
            let store_object: ITextStoreACP = Store::new(state.clone()).into();
            let mut context = None;
            let mut cookie = 0;
            log(&state, "tsf_step", "CreateContext");
            document.CreateContext(client_id, 0, &store_object, &mut context, &mut cookie)?;
            log(&state, "tsf_step", "CreateContext returned");
            let context = context.ok_or_else(|| {
                windows::core::Error::new(
                    windows::Win32::Foundation::E_FAIL,
                    "CreateContext returned no context",
                )
            })?;
            log(&state, "tsf_step", "cast ITfSource");
            let source: ITfSource = context.cast()?;
            log(&state, "tsf_step", "Push");
            document.Push(&context)?;
            let sink: ITfContextOwnerCompositionSink = CompositionSink {
                state: state.clone(),
            }
            .into();
            log(&state, "tsf_step", "AdviseSink composition");
            let composition_cookie =
                match source.AdviseSink(&ITfContextOwnerCompositionSink::IID, &sink) {
                    Ok(cookie) => Some(cookie),
                    Err(error) => {
                        log(&state, "composition_sink_unavailable", &format!("{error}"));
                        None
                    }
                };
            log(
                &state,
                "tsf_step",
                "cast ITfContextOwnerCompositionServices",
            );
            match context.cast::<ITfContextOwnerCompositionServices>() {
                Ok(services) => {
                    state.borrow_mut().composition_services = Some(services);
                    log(
                        &state,
                        "composition_services_ready",
                        "EnumCompositions polling",
                    );
                }
                Err(error) => {
                    log(
                        &state,
                        "composition_services_unavailable",
                        &format!("{error}"),
                    );
                }
            }
            Ok(Self {
                document,
                context,
                _store: store_object,
                composition_cookie,
                state,
            })
        }
    }
}

impl Drop for TsfDocument {
    fn drop(&mut self) {
        unsafe {
            if let Some(cookie) = self.composition_cookie {
                if let Ok(source) = self.context.cast::<ITfSource>() {
                    let _ = source.UnadviseSink(cookie);
                }
            }
            self.state.borrow_mut().composition_services = None;
            let _ = self.document.Pop(0);
        }
    }
}

struct ActiveThread(ITfThreadMgr);

impl Drop for ActiveThread {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Deactivate();
        }
    }
}

pub struct Tsf {
    editor: TsfDocument,
    overlay: TsfDocument,
    keystroke: ITfKeystrokeMgr,
    // Drop the document contexts before deactivating their thread manager.
    manager: ActiveThread,
    hwnd: HWND,
    focus_target: Cell<TsfFocus>,
}

impl Tsf {
    pub fn initialize(
        hwnd: HWND,
        state: Rc<RefCell<TextState>>,
        overlay_state: Rc<RefCell<TextState>>,
    ) -> windows::core::Result<Self> {
        unsafe {
            log(&state, "tsf_step", "CoCreateInstance");
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            log(&state, "tsf_step", "Activate");
            let client_id = manager.Activate()?;
            let manager = ActiveThread(manager);
            let editor = TsfDocument::create(&manager.0, client_id, state.clone())?;
            let overlay = TsfDocument::create(&manager.0, client_id, overlay_state)?;
            let keystroke = manager.0.cast()?;
            let tsf = Self {
                editor,
                overlay,
                keystroke,
                manager,
                hwnd,
                focus_target: Cell::new(TsfFocus::Editor),
            };
            tsf.focus()?;
            activate_requested_profile(&state);
            let focus_valid = tsf.manager.0.GetFocus().is_ok();
            let thread_focus = tsf
                .manager
                .0
                .IsThreadFocus()
                .is_ok_and(|value| value.as_bool());
            log(
                &state,
                "thread_state",
                &format!("focus_valid={focus_valid} thread_focus={thread_focus}"),
            );
            log(
                &state,
                "tsf_ready",
                &format!("client_id={client_id} hwnd=0x{:X}", hwnd.0 as usize),
            );
            Ok(tsf)
        }
    }

    pub fn focus_target(&self) -> TsfFocus {
        self.focus_target.get()
    }

    pub fn set_focus(&self, target: TsfFocus) -> windows::core::Result<()> {
        let document = match target {
            TsfFocus::Editor => Some(&self.editor.document),
            TsfFocus::Overlay => Some(&self.overlay.document),
            TsfFocus::None => None,
        };
        unsafe {
            // The previous association can be null on the first call.
            if document.is_none() {
                let _ = self
                    .manager
                    .0
                    .AssociateFocus(self.hwnd, None::<&ITfDocumentMgr>);
                self.manager.0.SetFocus(None::<&ITfDocumentMgr>)?;
            } else {
                self.manager.0.SetFocus(document)?;
                let _ = self.manager.0.AssociateFocus(self.hwnd, document);
            }
        }
        self.focus_target.set(target);
        Ok(())
    }

    pub fn focus(&self) -> windows::core::Result<()> {
        self.set_focus(TsfFocus::Editor)
    }

    pub fn focus_overlay(&self) -> windows::core::Result<()> {
        self.set_focus(TsfFocus::Overlay)
    }

    pub fn blur(&self) -> windows::core::Result<()> {
        self.set_focus(TsfFocus::None)
    }

    pub fn key_down(
        &self,
        down: bool,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> windows::core::Result<bool> {
        let eaten = unsafe {
            if down {
                self.keystroke.KeyDown(wparam, lparam)?
            } else {
                self.keystroke.KeyUp(wparam, lparam)?
            }
        };
        Ok(eaten.as_bool())
    }

    pub fn notify_text_change(&self, start: i32, old_end: i32, new_end: i32) {
        Self::notify_store_text_change(&self.editor.state, start, old_end, new_end);
    }

    pub fn notify_overlay_text_change(&self, start: i32, old_end: i32, new_end: i32) {
        Self::notify_store_text_change(&self.overlay.state, start, old_end, new_end);
    }

    fn notify_store_text_change(
        state: &Rc<RefCell<TextState>>,
        start: i32,
        old_end: i32,
        new_end: i32,
    ) {
        let sink = state.borrow().sink.clone();
        let Some(sink) = sink else {
            return;
        };
        let (start, old_end, new_end) = {
            let state = state.borrow();
            (
                state.doc_to_acp(start.max(0) as usize),
                // The old endpoint may be past the current window after a deletion.
                (old_end.max(0) as usize).saturating_sub(state.window_start) as i32,
                state.doc_to_acp(new_end.max(0) as usize),
            )
        };
        let change = TS_TEXTCHANGE {
            acpStart: start,
            acpOldEnd: old_end,
            acpNewEnd: new_end,
        };
        let result = unsafe { sink.OnTextChange(TEXT_STORE_TEXT_CHANGE_FLAGS(0), &change) };
        match result {
            Ok(()) => log(
                state,
                "OnTextChange_notify",
                &format!("range={start}..{old_end} new_end={new_end}"),
            ),
            Err(error) => log(
                state,
                "OnTextChange_notify_failed",
                &format!("range={start}..{old_end} new_end={new_end} error={error}"),
            ),
        }
    }

    pub fn notify_selection_change(&self) {
        Self::notify_store_selection_change(&self.editor.state);
    }

    pub fn notify_overlay_selection_change(&self) {
        Self::notify_store_selection_change(&self.overlay.state);
    }

    fn notify_store_selection_change(state: &Rc<RefCell<TextState>>) {
        let sink = state.borrow().sink.clone();
        let Some(sink) = sink else {
            return;
        };
        let selection = state.borrow().selection;
        match unsafe { sink.OnSelectionChange() } {
            Ok(()) => log(
                state,
                "OnSelectionChange_notify",
                &format!("selection={selection:?}"),
            ),
            Err(error) => log(
                state,
                "OnSelectionChange_notify_failed",
                &format!("{error}"),
            ),
        }
    }

    pub fn notify_window_reset(&self, old_len: usize, new_len: usize) {
        let sink = self.editor.state.borrow().sink.clone();
        let Some(sink) = sink else {
            return;
        };
        let change = TS_TEXTCHANGE {
            acpStart: 0,
            acpOldEnd: old_len.min(i32::MAX as usize) as i32,
            acpNewEnd: new_len.min(i32::MAX as usize) as i32,
        };
        let result = unsafe { sink.OnTextChange(TEXT_STORE_TEXT_CHANGE_FLAGS(0), &change) };
        match result {
            Ok(()) => log(
                &self.editor.state,
                "OnTextChange_window_reset",
                &format!("old_len={old_len} new_len={new_len}"),
            ),
            Err(error) => log(
                &self.editor.state,
                "OnTextChange_window_reset_failed",
                &format!("old_len={old_len} new_len={new_len} error={error}"),
            ),
        }
    }
}

impl Drop for Tsf {
    fn drop(&mut self) {
        let _ = self.blur();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_overlay_text_reports_caret_inside_input_bounds() {
        let state = TextState::new(HWND::default(), "");
        {
            let mut state = state.borrow_mut();
            state.set_single_line("甲乙丙丁📝");
            state.screen_ext = RECT {
                left: 100,
                top: 20,
                right: 150,
                bottom: 40,
            };
            state.screen_origin = (100, 20);
            state.advance = 10.0;
            state.line_height = 20;
        }
        let store: ITextStoreACP = Store::new(state).into();
        let mut rect = RECT::default();
        let mut clipped = BOOL::default();
        unsafe { store.GetTextExt(0, 6, 6, &mut rect, &mut clipped).unwrap() };
        assert_eq!((rect.left, rect.right), (149, 150));
        assert!(clipped.as_bool());
        unsafe { store.GetTextExt(0, 1, 1, &mut rect, &mut clipped).unwrap() };
        assert_eq!((rect.left, rect.right), (120, 121));
        assert!(!clipped.as_bool());
    }

    #[test]
    fn single_line_replaces_window_and_places_caret_after_utf16_text() {
        let state = TextState::new(HWND::default(), "old");
        let mut state = state.borrow_mut();
        state.set_window(
            10,
            vec![65, 66],
            (10, 11),
            LineLayout {
                first: 5,
                starts: vec![7],
                ends: vec![12],
                prefix_width: 18.0,
                visual: vec![VisualSegment {
                    start: 10,
                    end: 12,
                    row: 7,
                }],
                caret_visual_row: 7,
            },
        );
        state.caret_line = 5;
        state.composition = Some((10, 11));
        state.pending_edits.push(StateEdit {
            start: 10,
            old_end: 10,
            new_end: 11,
            inserted: vec![65],
            selection: (11, 11),
        });
        let revision = state.revision;

        state.set_single_line("中文📝");

        assert_eq!(state.display(), "中文📝");
        assert_eq!((state.window_start, state.window_end), (0, 4));
        assert_eq!(state.selection, (4, 4));
        assert_eq!(state.notified_selection, state.selection);
        assert_eq!(state.composition, None);
        assert_eq!(state.line_first, 0);
        assert_eq!(state.line_starts, [0]);
        assert_eq!(state.line_ends, [4]);
        assert_eq!(state.line_prefix_width, 0.0);
        assert_eq!((state.caret_line, state.caret_visual_row), (0, 0));
        assert!(state.visual.is_empty());
        assert!(state.pending_edits.is_empty());
        assert_eq!(state.revision, revision + 1);

        state.set_single_line("");
        assert!(state.text.is_empty());
        assert_eq!(state.selection, (0, 0));
        assert_eq!(state.line_ends, [0]);
    }

    #[test]
    fn query_insert_reports_the_extended_character_range() {
        let state = TextState::new(HWND::default(), "abc");
        let store: ITextStoreACP = Store::new(state).into();
        let mut start = 0;
        let mut end = 0;
        unsafe {
            store
                .QueryInsert(1, 1, 2, &mut start, &mut end)
                .expect("query insert");
        }
        assert_eq!((start, end), (1, 3));
    }

    #[test]
    fn maps_document_offsets_to_window_acp() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        let units: Vec<u16> = "a你𝄞b".encode_utf16().collect();
        state.set_window(
            100,
            units,
            (101, 103),
            LineLayout {
                first: 0,
                starts: vec![100],
                ends: vec![105],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        assert_eq!(state.window_len(), 5);
        assert_eq!(state.acp_to_doc(0), 100);
        assert_eq!(state.acp_to_doc(2), 102);
        assert_eq!(state.acp_to_doc(4), 104);
        assert_eq!(state.doc_to_acp(100), 0);
        assert_eq!(state.doc_to_acp(102), 2);
        assert_eq!(state.doc_to_acp(104), 4);
    }

    #[test]
    fn clamps_offsets_at_window_edges() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        state.set_window(
            10,
            vec![0x41; 4],
            (10, 14),
            LineLayout {
                first: 0,
                starts: vec![10],
                ends: vec![14],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        assert_eq!(state.acp_to_doc(-5), 10);
        assert_eq!(state.acp_to_doc(99), 14);
        assert_eq!(state.doc_to_acp(0), 0);
        assert_eq!(state.doc_to_acp(99), 4);
        assert_eq!(state.selection, (10, 14));
    }

    #[test]
    fn maps_absolute_offsets_across_window_lines() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        let units: Vec<u16> = "ab\r\n你x\ny".encode_utf16().collect();
        state.set_window(
            200,
            units,
            (204, 204),
            LineLayout {
                first: 10,
                starts: vec![200, 204, 207],
                ends: vec![202, 205, 208],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        state.caret_line = 11;
        state.screen_origin = (1000, 500);
        state.advance = 10.0;
        state.line_height = 20;

        assert_eq!(state.doc_to_screen(200), (1000, 480));
        assert_eq!(state.doc_to_screen(204), (1000, 500));
        assert_eq!(state.doc_to_screen(207), (1000, 520));
        assert_eq!(state.screen_to_doc(1004, 500), 204);
        assert_eq!(state.screen_to_doc(1005, 500), 204);
        assert_eq!(state.screen_to_doc(1009, 503), 204);
        assert_eq!(state.screen_to_doc(1010, 503), 205);
        assert_eq!(state.screen_to_doc(1015, 520), 208);
    }

    #[test]
    fn screen_mapping_clamps_to_line_text() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        state.set_window(
            0,
            vec![0x41; 4],
            (0, 0),
            LineLayout {
                first: 0,
                starts: vec![0],
                ends: vec![4],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        state.caret_line = 0;
        state.screen_origin = (10, 20);
        state.advance = 8.0;
        state.line_height = 16;
        assert_eq!(state.screen_to_doc(-100, -100), 0);
        assert_eq!(state.screen_to_doc(1000, 1000), 4);
        assert_eq!(state.doc_to_screen(99).0, 42);
    }

    #[test]
    fn maps_cjk_caret_using_double_advance() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        let units: Vec<u16> = "你a".encode_utf16().collect();
        state.set_window(
            0,
            units,
            (1, 1),
            LineLayout {
                first: 0,
                starts: vec![0],
                ends: vec![2],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        state.caret_line = 0;
        state.screen_origin = (100, 20);
        state.advance = 10.0;
        state.line_height = 16;
        assert_eq!(state.doc_to_screen(0).0, 100);
        assert_eq!(state.doc_to_screen(1).0, 120);
        assert_eq!(state.doc_to_screen(2).0, 130);
        assert_eq!(state.screen_to_doc(119, 20), 1);
        assert_eq!(state.screen_to_doc(128, 20), 2);
    }

    #[test]
    fn accounts_for_hidden_prefix_on_window_start() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        let units: Vec<u16> = "ab".encode_utf16().collect();
        state.set_window(
            100,
            units,
            (100, 100),
            LineLayout {
                first: 0,
                starts: vec![0],
                ends: vec![102],
                prefix_width: 40.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        state.caret_line = 0;
        state.screen_origin = (500, 20);
        state.advance = 10.0;
        assert_eq!(state.doc_to_screen(100).0, 900);
        assert_eq!(state.doc_to_screen(101).0, 910);
    }

    #[test]
    fn rebuilt_window_lines_track_inserted_newlines() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        let units: Vec<u16> = "ab\ncd".encode_utf16().collect();
        state.set_window(
            100,
            units,
            (100, 100),
            LineLayout {
                first: 5,
                starts: vec![100, 103],
                ends: vec![102, 105],
                prefix_width: 0.0,
                visual: Vec::new(),
                caret_visual_row: 0,
            },
        );
        state.text.splice(3..3, "xy\n".encode_utf16());
        state.window_end = state.window_start + state.text.len();
        state.rebuild_window_lines();
        state.caret_line = 5;
        state.screen_origin = (200, 300);
        state.advance = 10.0;
        state.line_height = 20;

        assert_eq!(state.line_starts, vec![100, 103, 106]);
        assert_eq!(state.line_ends, vec![102, 105, 108]);
        assert_eq!(state.doc_to_screen(106), (200, 340));
        assert_eq!(state.doc_to_screen(108), (220, 340));
        assert_eq!(state.screen_to_doc(215, 342), 108);
    }

    #[test]
    fn visual_segments_reset_x_and_move_caret_between_wrapped_rows() {
        let state = TextState::new(HWND::default(), "");
        let mut state = state.borrow_mut();
        let units: Vec<u16> = "abcdef".encode_utf16().collect();
        state.set_window(
            0,
            units,
            (4, 4),
            LineLayout {
                first: 0,
                starts: vec![0],
                ends: vec![6],
                prefix_width: 0.0,
                visual: vec![
                    VisualSegment {
                        start: 0,
                        end: 3,
                        row: 0,
                    },
                    VisualSegment {
                        start: 3,
                        end: 6,
                        row: 1,
                    },
                ],
                caret_visual_row: 1,
            },
        );
        state.caret_line = 0;
        state.screen_origin = (100, 40);
        state.advance = 10.0;
        state.line_height = 20;
        assert_eq!(state.doc_to_screen(3), (100, 40));
        assert_eq!(state.doc_to_screen(4), (110, 40));
        assert_eq!(state.doc_to_screen(1), (110, 20));
        assert_eq!(state.screen_to_doc(110, 42), 4);
        assert_eq!(state.screen_to_doc(110, 22), 1);
    }
}
