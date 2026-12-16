//! Window-only, event-driven glass. No monitor, picker, border suppression or file path.
use crate::{desktop, wide};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Foundation::{EventRegistrationToken, TimeSpan, TypedEventHandler},
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND as Window},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGIDevice,
            },
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
            RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize,
        },
    },
    core::{Interface, Result as WinResult, factory},
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::InvalidateRect,
    },
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::*,
    },
};

pub const FRAME: u32 = WM_APP + 71;
pub const LOST: u32 = WM_APP + 72;
const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
const STATUS: &str = "CodexUsageOverlay.LiveBackdrop";

thread_local! {
    static LIVE: RefCell<Option<Session>> = const { RefCell::new(None) };
    static GENERATION: Cell<usize> = const { Cell::new(0) };
    static FAULT: Cell<bool> = const { Cell::new(false) };
    // Retain only the empty D3D device between rapid focus changes. Never
    // cache a frame, pool, capture session, texture or source authorization.
    static IDLE_DEVICE: RefCell<Option<(Instant, ID3D11Device, ID3D11DeviceContext)>> = const { RefCell::new(None) };
    static READY: Cell<bool> = const { Cell::new(false) };
    static SUPPORTED: Cell<Option<bool>> = const { Cell::new(None) };
    // On build 26100 destroying the last WGC target and querying support
    // again retained OS handles. Keep just one opaque window identity for
    // the UI lifetime. It owns no frames, device, callback or capture session.
    // It is never reused to grant access or to select a future window.
    static IDLE_IDENTITY: RefCell<Option<GraphicsCaptureItem>> = const { RefCell::new(None) };
    static HOOK_OWNER: Cell<HWND> = const { Cell::new(null_mut()) };
    static HOOK_SOURCE: Cell<HWND> = const { Cell::new(null_mut()) };
    static MOVED: Cell<bool> = const { Cell::new(false) };
}

// Constructed only after the process, package, AUMID, executable, session,
// account and foreground window have all been checked. Hold the process handle.
struct Source {
    window: HWND,
    host: desktop::Desktop,
    #[cfg(test)]
    fixture: bool,
}

impl Source {
    fn verified(pid: u32, window: HWND) -> Option<Self> {
        let host = desktop::Desktop::open(pid)?;
        if !host.same_user() || host.foreground_window() != Some(window) {
            return None;
        }
        let source = Self {
            window,
            host,
            #[cfg(test)]
            fixture: false,
        };
        source.active().then_some(source)
    }

    fn active(&self) -> bool {
        let w = self.window;
        #[cfg(test)]
        if self.fixture {
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(w, &mut pid);
                return pid == std::process::id() && IsWindowVisible(w) != 0 && IsIconic(w) == 0;
            }
        }
        let (mut cloaked, mut affinity) = (0u32, 0u32);
        self.host.alive()
            && self.host.foreground_window() == Some(w)
            && unsafe {
                DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4) >= 0
                    && cloaked == 0
                    && GetWindowDisplayAffinity(w, &mut affinity) != 0
                    && affinity == WDA_NONE
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Crop {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn bounds(w: HWND) -> Option<RECT> {
    let mut r = unsafe { std::mem::zeroed() };
    (unsafe { GetWindowRect(w, &mut r) } != 0).then_some(r)
}

impl Crop {
    fn in_frame(r: RECT, host: RECT, size: SizeInt32) -> Option<Self> {
        let (w, h) = (r.right.checked_sub(r.left)?, r.bottom.checked_sub(r.top)?);
        if !(1..=4096).contains(&w)
            || !(1..=256).contains(&h)
            || host.right.checked_sub(host.left)? != size.Width
            || host.bottom.checked_sub(host.top)? != size.Height
            || r.left < host.left
            || r.top < host.top
            || r.right > host.right
            || r.bottom > host.bottom
        {
            return None;
        }
        Some(Self {
            x: (r.left - host.left) as u32,
            y: (r.top - host.top) as u32,
            w: w as u32,
            h: h as u32,
        })
    }

    // PMv2 coordinates are already physical pixels, including on negative-origin monitors.
    fn current(bar: HWND, host: HWND, size: SizeInt32) -> Option<Self> {
        let r = bounds(bar)?;
        let mut frame: RECT = unsafe { std::mem::zeroed() };
        if unsafe {
            DwmGetWindowAttribute(
                host,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut frame).cast(),
                size_of::<RECT>() as u32,
            )
        } >= 0
            && let Some(area) = Self::in_frame(r, frame, size)
        {
            return Some(area);
        }
        Self::in_frame(r, bounds(host)?, size)
    }

    fn source_box(self) -> D3D11_BOX {
        D3D11_BOX {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
            front: 0,
            back: 1,
        }
    }
}

fn allowed_size(size: SizeInt32) -> bool {
    (1..=8192).contains(&size.Width)
        && (1..=8192).contains(&size.Height)
        && size.Width * size.Height <= 16_777_216
}

// windows-rs caches agile activation factories. Uninitializing the last
// apartment between two focus changes invalidates those cached pointers.
// Balance RoInitialize once per UI loop, independently of the frame pool.
pub struct Runtime;
impl Runtime {
    pub fn enter() -> Option<Self> {
        unsafe {
            RoInitialize(RO_INIT_SINGLETHREADED).ok()?;
        }
        READY.set(true);
        Some(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        READY.set(false);
        drop(IDLE_DEVICE.take());
        drop(LIVE.take());
        drop(IDLE_IDENTITY.take());
        SUPPORTED.set(None);
        unsafe {
            RoUninitialize();
        }
    }
}

// Windows owns the capture pool. The only texture we allocate or map is the
// rectangular area under the bar. No whole-window CPU copy is ever made.
struct Staging {
    texture: ID3D11Texture2D,
    area: Crop,
    pixels: Vec<u32>,
    valid: bool,
}

impl Staging {
    fn new(device: &ID3D11Device, area: Crop) -> Option<Self> {
        let info = D3D11_TEXTURE2D_DESC {
            Width: area.w,
            Height: area.h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut texture = None;
        unsafe {
            device
                .CreateTexture2D(&info, None, Some(&mut texture))
                .ok()?;
        }
        Some(Self {
            texture: texture?,
            area,
            pixels: vec![0; (area.w * area.h) as usize],
            valid: false,
        })
    }

    fn read(&mut self, dc: &ID3D11DeviceContext, frame: &Direct3D11CaptureFrame) -> Option<bool> {
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface().ok()?.cast().ok()?;
        let input: ID3D11Texture2D = unsafe { access.GetInterface().ok()? };
        let mut info = D3D11_TEXTURE2D_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let region = self.area.source_box();
        unsafe {
            input.GetDesc(&mut info);
            if info.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                || region.right > info.Width
                || region.bottom > info.Height
            {
                return None;
            }
            dc.CopySubresourceRegion(&self.texture, 0, 0, 0, 0, &input, 0, Some(&region));
            dc.Map(&self.texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
        }
        let mut changed = !self.valid;
        let valid = !mapped.pData.is_null()
            && mapped.RowPitch >= self.area.w * 4
            && mapped.RowPitch % 4 == 0;
        if valid {
            for (i, row) in self
                .pixels
                .chunks_exact_mut(self.area.w as usize)
                .enumerate()
            {
                let line = unsafe {
                    std::slice::from_raw_parts(
                        mapped
                            .pData
                            .cast::<u8>()
                            .add(i * mapped.RowPitch as usize)
                            .cast::<u32>(),
                        row.len(),
                    )
                };
                if row != line {
                    row.copy_from_slice(line);
                    changed = true;
                }
            }
        }
        unsafe {
            dc.Unmap(&self.texture, 0);
        }
        self.valid = valid && self.pixels.iter().any(|p| p >> 24 != 0);
        valid.then_some(changed)
    }
}

struct Session {
    bar: HWND,
    source: Source,
    generation: usize,
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    item: GraphicsCaptureItem,
    arrived: Option<EventRegistrationToken>,
    closed: Option<EventRegistrationToken>,
    pending: Arc<AtomicBool>,
    hooks: [HWINEVENTHOOK; 3],
    device: ID3D11Device,
    dc: ID3D11DeviceContext,
    native: IDirect3DDevice,
    size: SizeInt32,
    stage: Option<Staging>,
    waiting: Option<Instant>,
}

fn device() -> WinResult<(ID3D11Device, ID3D11DeviceContext, IDirect3DDevice)> {
    if let Some((when, device, dc)) = IDLE_DEVICE.take()
        && when.elapsed() < Duration::from_secs(2)
        && unsafe { device.GetDeviceRemovedReason() }.is_ok()
    {
        let dxgi: IDXGIDevice = device.cast()?;
        let native = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi)? }.cast()?;
        return Ok((device, dc, native));
    }
    let (mut device, mut dc) = (None, None);
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut dc),
        )?;
        let device = device.ok_or_else(windows::core::Error::empty)?;
        let dxgi: IDXGIDevice = device.cast()?;
        let native = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
        Ok((device, dc.ok_or_else(windows::core::Error::empty)?, native))
    }
}

// The capture session only lives while the host is foreground. Keep a
// lightweight wakeup for restores, focus changes and motion even in solid mode.
pub struct HostWatch {
    pid: u32,
    hooks: [HWINEVENTHOOK; 3],
}

impl HostWatch {
    pub fn new(pid: u32) -> Self {
        unsafe extern "system" fn wake(
            _: HWINEVENTHOOK, event: u32, _: HWND, object: i32, child: i32, _: u32, _: u32,
        ) {
            if event != EVENT_OBJECT_LOCATIONCHANGE || (object == OBJID_WINDOW && child == 0) {
                MOVED.set(true);
            }
        }
        let mut watch = Self { pid, hooks: [null_mut(); 3] };
        if pid != 0 {
            for (slot, (start, end, process)) in watch.hooks.iter_mut().zip([
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, pid),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, pid),
            ]) {
                *slot = unsafe {
                    SetWinEventHook(start, end, null_mut(), Some(wake), process, 0, WINEVENT_OUTOFCONTEXT)
                };
            }
        }
        watch
    }

    pub fn follow(&mut self, pid: u32) {
        if self.pid != pid { *self = Self::new(pid); }
    }
}

impl Drop for HostWatch {
    fn drop(&mut self) {
        for hook in self.hooks {
            if !hook.is_null() { unsafe { UnhookWinEvent(hook); } }
        }
    }
}

unsafe extern "system" fn on_focus(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // OUTOFCONTEXT callbacks run on the installing message thread. Don't
    // touch any other app or close COM objects inside a system callback.
    let owner = HOOK_OWNER.get();
    if owner.is_null() {
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE {
        if window == HOOK_SOURCE.get() && object == OBJID_WINDOW && child == 0 {
            MOVED.set(true);
        }
        return;
    }
    if (event == EVENT_SYSTEM_FOREGROUND && window != HOOK_SOURCE.get())
        || (event == EVENT_SYSTEM_MINIMIZESTART && window == HOOK_SOURCE.get())
    {
        unsafe {
            MOVED.set(true);
            PostMessageW(owner, LOST, GENERATION.get(), 2);
        }
    }
}

impl Session {
    fn begin(bar: HWND, source: Source) -> Option<Self> {
        if !READY.get() || !source.active() || source.window == bar {
            return None;
        }
        if !SUPPORTED.get().unwrap_or_else(|| {
            let supported = GraphicsCaptureSession::IsSupported().unwrap_or(false);
            SUPPORTED.set(Some(supported));
            supported
        }) {
            return None;
        }
        let factory = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
        // CreateForWindow binds this item to the specific window, never a monitor.
        if !source.active() {
            return None;
        }
        let item: GraphicsCaptureItem =
            unsafe { factory.CreateForWindow(Window(source.window)).ok()? };
        drop(IDLE_IDENTITY.take());
        let size = item.Size().ok()?;
        if !allowed_size(size) || Crop::current(bar, source.window, size).is_none() {
            return None;
        }
        let (device, dc, native) = device().ok()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&native, FORMAT, 2, size).ok()?;
        let session = pool.CreateCaptureSession(&item).ok()?;
        let generation = GENERATION.get().wrapping_add(1);
        GENERATION.set(generation);
        let mut state = Self {
            bar,
            source,
            generation,
            session,
            pool,
            item,
            device,
            dc,
            native,
            size,
            pending: Arc::new(AtomicBool::new(false)),
            arrived: None,
            closed: None,
            hooks: [null_mut(); 3],
            stage: None,
            waiting: Some(Instant::now()),
        };
        // Never request borderless permission. Keep Windows' capture indicator.
        state.session.SetIsCursorCaptureEnabled(false).ok()?;
        state.session.SetIncludeSecondaryWindows(false).ok()?;
        state
            .session
            .SetMinUpdateInterval(TimeSpan { Duration: 500_000 })
            .ok()?;
        if state.session.IsCursorCaptureEnabled().ok()?
            || state.session.IncludeSecondaryWindows().ok()?
            || !state.session.IsBorderRequired().ok()?
        {
            return None;
        }
        let destination = bar as usize;
        let pending = state.pending.clone();
        state.arrived = Some(
            state
                .pool
                .FrameArrived(&TypedEventHandler::new(move |_, _| {
                    if !pending.swap(true, Ordering::AcqRel) {
                        unsafe {
                            PostMessageW(destination as HWND, FRAME, generation, 0);
                        }
                    }
                    Ok(())
                }))
                .ok()?,
        );
        state.closed = Some(
            state
                .item
                .Closed(&TypedEventHandler::new(move |_, _| {
                    unsafe {
                        PostMessageW(destination as HWND, LOST, generation, 1);
                    }
                    Ok(())
                }))
                .ok()?,
        );
        HOOK_OWNER.set(bar);
        HOOK_SOURCE.set(state.source.window);
        let pid = state.source.host.pid;
        for (slot, (event, pid)) in state.hooks.iter_mut().zip([
            (EVENT_SYSTEM_FOREGROUND, 0),
            (EVENT_SYSTEM_MINIMIZESTART, pid),
            (EVENT_OBJECT_LOCATIONCHANGE, pid),
        ]) {
            *slot = unsafe {
                SetWinEventHook(
                    event,
                    event,
                    null_mut(),
                    Some(on_focus),
                    pid,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            if slot.is_null() {
                return None;
            }
        }
        if !state.source.active() {
            return None;
        }
        state.session.StartCapture().ok()?;
        Some(state)
    }

    fn next(&mut self) -> Option<bool> {
        self.pending.store(false, Ordering::Release);
        let mut frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(e) if e.code().is_ok() => return Some(false),
            Err(_) => return None,
        };
        if let Ok(newer) = self.pool.TryGetNextFrame() {
            let _ = frame.Close();
            frame = newer;
        }
        let size = frame.ContentSize().ok()?;
        if !allowed_size(size) {
            return None;
        }
        if size != self.size {
            frame.Close().ok()?;
            self.stage = None;
            self.size = size;
            self.waiting = Some(Instant::now());
            self.pool.Recreate(&self.native, FORMAT, 2, size).ok()?;
            return Some(true);
        }
        let Some(area) = Crop::current(self.bar, self.source.window, size) else {
            self.waiting.get_or_insert_with(Instant::now);
            return Some(self.stage.take().is_some());
        };
        if MOVED.get() && self.stage.as_ref().is_some_and(|s| s.area != area) {
            // The host moved before the layout pass moved our popup. Don't
            // copy from the old screen position during this transition.
            frame.Close().ok()?;
            self.waiting.get_or_insert_with(Instant::now);
            self.stage = None;
            return Some(true);
        }
        if self.stage.as_ref().is_none_or(|s| s.area != area) {
            self.stage = Some(Staging::new(&self.device, area)?);
        }
        let changed = self.stage.as_mut()?.read(&self.dc, &frame)?;
        let _ = frame.Close();
        if !self.stage.as_ref()?.valid {
            // A newly-created or resized surface can produce an empty
            // frame. Keep the fallback until a valid frame or the deadline.
            self.stage = None;
            let had_image = self.waiting.is_none();
            self.waiting.get_or_insert_with(Instant::now);
            return Some(had_image);
        }
        self.waiting = None;
        Some(changed)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        HOOK_OWNER.set(null_mut());
        HOOK_SOURCE.set(null_mut());
        for hook in self.hooks {
            if !hook.is_null() {
                unsafe {
                    UnhookWinEvent(hook);
                }
            }
        }
        if let Some(token) = self.arrived.take() {
            let _ = self.pool.RemoveFrameArrived(token);
        }
        if let Some(token) = self.closed.take() {
            let _ = self.item.RemoveClosed(token);
        }
        let _ = self.session.Close();
        let _ = self.pool.Close();
        self.stage = None;
        unsafe {
            self.dc.ClearState();
            self.dc.Flush();
        }
        let _ = self.native.Close();
        if READY.get() && !FAULT.get() {
            IDLE_DEVICE.set(Some((Instant::now(), self.device.clone(), self.dc.clone())));
            IDLE_IDENTITY.set(Some(self.item.clone()));
        }
    }
}

fn status(bar: HWND, value: usize) {
    let key = wide(STATUS);
    unsafe {
        if value == 0 {
            RemovePropW(bar, key.as_ptr());
        } else if GetPropW(bar, key.as_ptr()) as usize != value {
            SetPropW(bar, key.as_ptr(), value as *mut _);
        }
    }
}

fn store_live(session: Session) {
    LIVE.with(|slot| {
        slot.replace(Some(session));
    });
}

pub fn active() -> bool {
    LIVE.with(|slot| slot.borrow().is_some())
}

pub fn take_moved() -> bool {
    MOVED.take()
}

pub fn redraw(bar: HWND) {
    // A per-pixel layered popup can have no invalid region even after
    // InvalidateRect. Commit frame arrivals explicitly, not on a paint timer.
    if unsafe { IsWindowVisible(bar) } != 0
        && !crate::present_layer(
            bar,
            unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(bar) }.max(96),
        )
    {
        unsafe {
            InvalidateRect(bar, null(), 0);
        }
    }
}

pub fn stop(bar: HWND) {
    if let Some(session) = LIVE.take() {
        crate::glass_layer::purge();
        redraw(bar);
        drop(session);
    }
    status(bar, if FAULT.get() { 4 } else { 0 });
}

pub fn reset(bar: HWND) {
    FAULT.set(false);
    stop(bar);
}

pub fn fail(bar: HWND) {
    // Never loop on driver, permission, protection or transport failures.
    FAULT.set(true);
    drop(IDLE_DEVICE.take());
    drop(IDLE_IDENTITY.take());
    stop(bar);
}

fn start(bar: HWND, source: Source) {
    let w = source.window;
    if let Some(session) = Session::begin(bar, source) {
        if session.source.active() {
            store_live(session);
            status(bar, 2);
        }
    } else if unsafe { GetForegroundWindow() } == w {
        fail(bar);
    }
}

pub fn sync(bar: HWND, pid: u32, window: Option<HWND>, enabled: bool) {
    IDLE_DEVICE.with(|slot| {
        let mut idle = slot.borrow_mut();
        if idle.as_ref().is_some_and(|(when, ..)| when.elapsed() >= Duration::from_secs(2)) {
            idle.take();
        }
    });
    let target = window
        .filter(|&w| enabled && unsafe { w == GetForegroundWindow() && IsWindowVisible(bar) != 0 });
    if let Some(mut session) = LIVE.take() {
        if target == Some(session.source.window)
            && session.source.host.pid == pid
            && session.source.active()
        {
            let timed_out = session
                .waiting
                .is_some_and(|t| t.elapsed() > Duration::from_secs(3));
            let old = session.stage.as_ref().map(|s| s.area);
            let moved =
                old.is_some() && old != Crop::current(bar, session.source.window, session.size);
            if moved {
                session.stage = None;
                session.waiting = Some(Instant::now());
                crate::glass_layer::purge();
                status(bar, 2);
                redraw(bar);
            }
            store_live(session);
            if timed_out {
                fail(bar);
            }
            return;
        }
        store_live(session);
        stop(bar);
    }
    if !enabled {
        reset(bar);
        return;
    }
    if FAULT.get() {
        return;
    }
    status(bar, 1);
    if let Some(w) = target {
        if let Some(source) = Source::verified(pid, w) {
            start(bar, source);
        } else if unsafe { GetForegroundWindow() } == w {
            fail(bar);
        }
    }
}

pub fn message(bar: HWND, msg: u32, generation: usize, reason: isize) {
    let Some(mut session) = LIVE.take() else {
        return;
    };
    if session.generation != generation || session.bar != bar {
        store_live(session);
        return;
    }
    if reason == 1 && session.source.active() {
        store_live(session);
        fail(bar);
        return;
    }
    if reason != 0 || !session.source.active() || unsafe { IsWindowVisible(bar) } == 0 {
        store_live(session);
        stop(bar);
        return;
    }
    if msg == LOST {
        store_live(session);
        return;
    }
    let changed = session.next();
    let eligible = session.source.active();
    store_live(session);
    if !eligible {
        stop(bar);
        return;
    }
    match changed {
        Some(true) => redraw(bar),
        Some(false) => {}
        None => fail(bar),
    }
}

pub fn draw(bar: HWND, w: i32, h: i32, render: impl FnOnce(&[u32])) -> bool {
    LIVE.with(|slot| {
        let current = slot.borrow();
        let Some(session) = current.as_ref() else {
            return false;
        };
        let Some(stage) = session.stage.as_ref().filter(|s| s.valid) else {
            return false;
        };
        if session.bar != bar
            || (stage.area.w, stage.area.h) != (w as u32, h as u32)
            || !session.source.active()
            || Some(stage.area) != Crop::current(bar, session.source.window, session.size)
        {
            return false;
        }
        render(&stage.pixels);
        true
    })
}

pub fn painted(bar: HWND, live: bool) {
    if active() {
        status(bar, if live { 3 } else { 2 });
    }
}

#[cfg(test)]
#[path = "backdrop_tests.rs"]
mod tests;
