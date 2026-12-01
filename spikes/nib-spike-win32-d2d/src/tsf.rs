use std::cell::RefCell;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use windows::core::{implement, Interface, Ref, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Com::{
    CoCreateInstance, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::TextServices::{
    CLSID_TF_InputProcessorProfiles, CLSID_TF_ThreadMgr, ITextStoreACP, ITextStoreACPSink,
    ITextStoreACP_Impl, ITfCompositionView, ITfContext, ITfContextOwnerCompositionServices,
    ITfContextOwnerCompositionSink, ITfContextOwnerCompositionSink_Impl, ITfDocumentMgr,
    ITfInputProcessorProfiles, ITfKeystrokeMgr, ITfRange, ITfRangeACP, ITfSource, ITfThreadMgr,
    TEXT_STORE_LOCK_FLAGS, TEXT_STORE_TEXT_CHANGE_FLAGS, TS_AE_END, TS_AE_START,
    TS_DEFAULT_SELECTION, TS_E_NOLOCK, TS_IAS_QUERYONLY, TS_RT_PLAIN, TS_RUNINFO,
    TS_SELECTIONSTYLE, TS_SELECTION_ACP, TS_STATUS, TS_TEXTCHANGE,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const NIB_IME_DIRTY: u32 = WM_APP + 0x4E;

pub struct TextState {
    pub text: Vec<u16>,
    pub selection: (i32, i32),
    pub composition: Option<(i32, i32)>,
    pub revision: u64,
    pub hwnd: HWND,
    pub screen_origin: (i32, i32),
    pub screen_ext: RECT,
    pub line_height: i32,
    pub advance: f32,
    pub started: Instant,
    pub log_path: Option<PathBuf>,
    pub calls: u64,
    pub set_text_calls: u64,
    pub composition_starts: u64,
    pub composition_updates: u64,
    pub composition_services: Option<ITfContextOwnerCompositionServices>,
    pub composition_polls: u64,
    pub composition_refreshing: bool,
    pub last_text: String,
    pub sink: Option<ITextStoreACPSink>,
}

impl TextState {
    pub fn new(hwnd: HWND, initial: &str) -> Rc<RefCell<Self>> {
        let log_path = std::env::var_os("NIB_IME_LOG").map(PathBuf::from);
        let state = Rc::new(RefCell::new(Self {
            text: initial.encode_utf16().collect(),
            selection: (
                initial.encode_utf16().count() as i32,
                initial.encode_utf16().count() as i32,
            ),
            composition: None,
            revision: 0,
            hwnd,
            screen_origin: (0, 0),
            screen_ext: RECT::default(),
            line_height: 22,
            advance: 7.8,
            started: Instant::now(),
            log_path,
            calls: 0,
            set_text_calls: 0,
            composition_starts: 0,
            composition_updates: 0,
            composition_services: None,
            composition_polls: 0,
            composition_refreshing: false,
            last_text: initial.to_string(),
            sink: None,
        }));
        log(&state, "tsf_state_created", initial);
        state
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
        match profiles.ActivateLanguageProfile(&clsid, 0x0804, &profile) {
            Ok(()) => log(state, "ime_profile_activated", "ms-pinyin"),
            Err(error) => log(state, "ime_profile_failed", &format!("{error}")),
        }
        let mut langid = 0u16;
        let mut active = GUID::zeroed();
        if profiles
            .GetActiveLanguageProfile(&clsid, &mut langid, &mut active)
            .is_ok()
        {
            log(
                state,
                "ime_profile_active",
                &format!("langid=0x{langid:04X} profile={active:?}"),
            );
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
        _cch: u32,
        pacpresultstart: *mut i32,
        pacpresultend: *mut i32,
    ) -> windows::core::Result<()> {
        unsafe {
            *pacpresultstart = acpteststart;
            *pacpresultend = acpteststart;
        }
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
        let (start, end) = state.selection;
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
            let start = selection.acpStart.clamp(0, len as i32);
            let end = selection.acpEnd.clamp(start, len as i32);
            state.selection = (start, end);
            state.revision += 1;
            drop(state);
            log(&self.state, "SetSelection", &format!("{start}..{end}"));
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
        let source = state.text[start..end].to_vec();
        let len = state.text.len();
        drop(state);
        log(
            &self.state,
            "GetText",
            &format!("request={acpstart}..{acpend} len={len}"),
        );
        let copied = unsafe { copy_wide(&source, pchplain, cchplainreq) };
        unsafe {
            if !pcchplainret.is_null() {
                *pcchplainret = copied;
            }
            if !pcruninforet.is_null() {
                *pcruninforet = 0;
            }
            if !prgruninfo.is_null() && cruninforeq > 0 {
                *prgruninfo = TS_RUNINFO {
                    uCount: source.len() as u32,
                    r#type: TS_RT_PLAIN,
                };
                if !pcruninforet.is_null() {
                    *pcruninforet = if source.is_empty() { 0 } else { 1 };
                }
            }
            if !pacpnext.is_null() {
                *pacpnext = end as i32;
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
        state.selection = (new_end as i32, new_end as i32);
        state.revision += 1;
        state.calls += 1;
        state.set_text_calls += 1;
        let text = String::from_utf16_lossy(&state.text);
        state.last_text = text.clone();
        let detail = format!(
            "range={start}..{old_end} inserted={:?} text={:?}",
            String::from_utf16_lossy(&incoming),
            text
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
        let (start, end) = clamp_range(state.selection.0, state.selection.1, state.text.len());
        let query_only = dwflags & TS_IAS_QUERYONLY != 0;
        let mut detail = None;
        if !query_only {
            state.text.splice(start..end, incoming.iter().copied());
            let new_end = start + incoming.len();
            state.selection = (new_end as i32, new_end as i32);
            state.revision += 1;
            state.last_text = String::from_utf16_lossy(&state.text);
            detail = Some(format!(
                "range={start}..{end} inserted={:?}",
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
        let x = unsafe { (*ptscreen).x - state.screen_origin.0 };
        let index = (x as f32 / state.advance.max(1.0)).round() as i32;
        Ok(index.clamp(0, state.text.len() as i32))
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
        let origin = state.screen_origin;
        let line_height = state.line_height;
        let advance = state.advance;
        drop(state);
        log(
            &self.state,
            "GetTextExt",
            &format!("range={start}..{end} origin={origin:?}"),
        );
        let x0 = origin.0 + (start as f32 * advance).round() as i32;
        let x1 = origin.0 + (end as f32 * advance).round() as i32;
        unsafe {
            if !prc.is_null() {
                *prc = RECT {
                    left: x0,
                    top: origin.1,
                    right: x1.max(x0 + 1),
                    bottom: origin.1 + line_height,
                };
            }
            if !pfclipped.is_null() {
                *pfclipped = BOOL::from(false);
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
            state.composition = range;
            state.composition_starts += 1;
        }
        log(
            &self.state,
            "OnStartComposition",
            &format!("range={range:?}"),
        );
        request_repaint(&self.state);
        Ok(BOOL::from(true))
    }

    fn OnUpdateComposition(
        &self,
        pcomposition: Ref<ITfCompositionView>,
        _prangenew: Ref<ITfRange>,
    ) -> windows::core::Result<()> {
        let range = composition_range(&pcomposition);
        {
            let mut state = self.state.borrow_mut();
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

pub struct Tsf {
    manager: ITfThreadMgr,
    document: ITfDocumentMgr,
    _context: ITfContext,
    _store: ITextStoreACP,
    keystroke: ITfKeystrokeMgr,
    client_id: u32,
    hwnd: HWND,
    composition_cookie: Option<u32>,
    state: Rc<RefCell<TextState>>,
}

impl Tsf {
    pub fn initialize(hwnd: HWND, state: Rc<RefCell<TextState>>) -> windows::core::Result<Self> {
        unsafe {
            let _ = OleInitialize(None);
            let _coinit = COINIT_APARTMENTTHREADED;
            log(&state, "tsf_step", "CoCreateInstance");
            let manager: ITfThreadMgr =
                CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
            log(&state, "tsf_step", "Activate");
            let client_id = manager.Activate()?;
            activate_requested_profile(&state);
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
            log(&state, "tsf_step", "Push");
            document.Push(&context)?;
            log(&state, "tsf_step", "SetFocus");
            manager.SetFocus(&document)?;
            match manager.AssociateFocus(hwnd, &document) {
                Ok(_) => log(&state, "associate_focus", "ok"),
                Err(error) => {
                    log(&state, "associate_focus_failed", &format!("{error}"));
                }
            }
            let focus_valid = manager.GetFocus().is_ok();
            let thread_focus = manager
                .IsThreadFocus()
                .map(|value| value.as_bool())
                .unwrap_or(false);
            log(
                &state,
                "thread_state",
                &format!("focus_valid={focus_valid} thread_focus={thread_focus}"),
            );

            log(&state, "tsf_step", "cast ITfSource");
            let source: ITfSource = context.cast()?;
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
            log(&state, "tsf_step", "cast ITfKeystrokeMgr");
            let keystroke: ITfKeystrokeMgr = manager.cast()?;
            log(
                &state,
                "tsf_ready",
                &format!(
                    "client_id={client_id} context_cookie={cookie} composition_cookie={composition_cookie:?} hwnd=0x{:X}",
                    hwnd.0 as usize
                ),
            );
            Ok(Self {
                manager,
                document,
                _context: context,
                _store: store_object,
                keystroke,
                client_id,
                hwnd,
                composition_cookie,
                state,
            })
        }
    }

    pub fn focus(&self) -> windows::core::Result<()> {
        unsafe {
            self.manager.SetFocus(&self.document)?;
            let _ = self.manager.AssociateFocus(self.hwnd, &self.document);
        }
        Ok(())
    }

    pub fn blur(&self) -> windows::core::Result<()> {
        unsafe { self.manager.SetFocus(None::<&ITfDocumentMgr>) }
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
        let sink = self.state.borrow().sink.clone();
        let Some(sink) = sink else {
            return;
        };
        let change = TS_TEXTCHANGE {
            acpStart: start,
            acpOldEnd: old_end,
            acpNewEnd: new_end,
        };
        let result = unsafe { sink.OnTextChange(TEXT_STORE_TEXT_CHANGE_FLAGS(0), &change) };
        match result {
            Ok(()) => log(
                &self.state,
                "OnTextChange_notify",
                &format!("range={start}..{old_end} new_end={new_end}"),
            ),
            Err(error) => log(
                &self.state,
                "OnTextChange_notify_failed",
                &format!("range={start}..{old_end} new_end={new_end} error={error}"),
            ),
        }
    }
}

impl Drop for Tsf {
    fn drop(&mut self) {
        unsafe {
            let _ = self.manager.SetFocus(None::<&ITfDocumentMgr>);
            let _ = self.document.Pop(0);
            if let Some(cookie) = self.composition_cookie {
                if let Ok(source) = self._context.cast::<ITfSource>() {
                    let _ = source.UnadviseSink(cookie);
                }
            }
            let _ = self.manager.Deactivate();
        }
        let _ = self.client_id;
    }
}
