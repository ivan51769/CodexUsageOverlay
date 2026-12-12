use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        },
        UI::Accessibility::*,
    },
    core::VARIANT,
};
use windows_sys::Win32::{
    Foundation::HWND as RawWindow,
    Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT},
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl From<RECT> for Rect {
    fn from(rect: RECT) -> Self {
        Self {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        }
    }
}

impl Rect {
    fn width(self) -> i32 {
        self.right - self.left
    }
    fn height(self) -> i32 {
        self.bottom - self.top
    }
    fn contains(self, other: Rect) -> bool {
        other.left >= self.left
            && other.right <= self.right
            && other.top >= self.top
            && other.bottom <= self.bottom
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Row {
    pub title: String,
    pub bounds: Rect,
    pub space: Rect,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Surface {
    pub composer: Option<Rect>,
    pub frame: Option<Rect>,
    pub toolbar: Vec<Rect>,
    pub active_title: Option<String>,
    pub headers: Vec<String>,
    pub rows: Vec<Row>,
}

struct Element {
    kind: UIA_CONTROLTYPE_ID,
    name: String,
    bounds: Rect,
    selected: bool,
}

fn sidebar_row_bounds(window: Rect, bounds: Rect, dpi: u32) -> bool {
    let scale = |px| px * dpi.max(96) as i32 / 96;
    window.contains(bounds)
        && bounds.left < window.left + scale(140)
        && bounds.right < window.left + window.width() / 2
        && bounds.height() >= scale(18)
        && bounds.height() < scale(68)
}

fn classify(window: Rect, dpi: u32, elements: &[Element]) -> Surface {
    let scale = |px| px * dpi.max(96) as i32 / 96;
    let is_row = |kind| {
        [
            UIA_ListItemControlTypeId,
            UIA_TreeItemControlTypeId,
            UIA_HyperlinkControlTypeId,
            UIA_ButtonControlTypeId,
        ]
        .contains(&kind)
    };
    let composer = elements
        .iter()
        .filter(|e| {
            e.kind == UIA_EditControlTypeId
                && window.contains(e.bounds)
                && e.bounds.width() >= scale(260)
                && e.bounds.top >= window.top + window.height() / 2
                && e.bounds.bottom <= window.bottom
        })
        .max_by_key(|e| (e.bounds.bottom, e.bounds.width()))
        .map(|e| e.bounds);
    let mut selected = elements
        .iter()
        .filter(|e| {
            e.selected && is_row(e.kind) && e.bounds.right <= window.left + window.width() / 2
        })
        .filter_map(|e| crate::context::canonical_title(&e.name));
    let first = selected.next();
    let active_title = first
        .filter(|first| selected.all(|title| title == *first))
        .map(str::to_owned);
    let mut rows = Vec::<Row>::new();
    let valid = |e: &&Element| is_row(e.kind) && sidebar_row_bounds(window, e.bounds, dpi);
    let containers = elements
        .iter()
        .filter(valid)
        .filter(|e| e.kind == UIA_ListItemControlTypeId);
    let remaining = elements
        .iter()
        .filter(valid)
        .filter(|e| e.kind != UIA_ListItemControlTypeId);
    for row in containers.chain(remaining) {
        if let Some(badge) = sidebar_slot(row, elements, dpi)
            && !rows
                .iter()
                .any(|item| item.title == badge.title && item.bounds.contains(badge.bounds))
        {
            rows.push(badge);
        }
    }
    rows.sort_by_key(|row| (row.space.top, row.space.left));
    rows.truncate(24);
    let headers = elements
        .iter()
        .filter(|e| {
            [UIA_TextControlTypeId, UIA_ButtonControlTypeId].contains(&e.kind)
                && window.contains(e.bounds)
                && e.bounds.left >= window.left + scale(200)
                && e.bounds.top <= window.top + scale(108)
                && e.bounds.width() <= window.width() / 2
        })
        .filter_map(|e| crate::context::canonical_title(&e.name))
        .take(12)
        .map(str::to_owned)
        .collect();
    Surface {
        composer,
        frame: None,
        toolbar: Vec::new(),
        active_title,
        headers,
        rows,
    }
}

fn sidebar_slot(row: &Element, elements: &[Element], dpi: u32) -> Option<Row> {
    let scale = |px| px * dpi.max(96) as i32 / 96;
    let text_end = |region: Rect, title: &str| {
        elements
            .iter()
            .filter(|element| {
                element.kind == UIA_TextControlTypeId
                    && element.name.trim() == title
                    && region.contains(element.bounds)
                    && element.bounds.height() > 0
                    && element.bounds.width() > 0
            })
            .map(|element| element.bounds.right)
            .max()
    };
    let name = crate::context::canonical_title(&row.name)?;
    let (title, end) = if let Some(end) = text_end(row.bounds, name) {
        (name, end)
    } else if row.kind == UIA_ListItemControlTypeId {
        // Recent rows may combine their project label and title in the list-item name.
        // A full-width child opener with matching text identifies the title independently.
        let mut openers = elements.iter().filter_map(|element| {
            if element.kind != UIA_ButtonControlTypeId
                || !row.bounds.contains(element.bounds)
                || element.bounds.left > row.bounds.left + scale(24)
                || element.bounds.width() < row.bounds.width() * 2 / 3
            {
                return None;
            }
            let title = crate::context::canonical_title(&element.name)?;
            Some((title, text_end(element.bounds, title)?))
        });
        let first = openers.next()?;
        if openers.any(|next| next != first) {
            return None;
        }
        first
    } else {
        return None;
    };
    let mut right = row.bounds.right - scale(44);
    for action in elements.iter().filter(|element| {
        element.kind == UIA_ButtonControlTypeId
            && element.name.trim() != title
            && row.bounds.contains(element.bounds)
            && element.bounds.left >= end
            && element.bounds.top < row.bounds.bottom
    }) {
        right = right.min(action.bounds.left - scale(6));
    }
    let space = Rect {
        left: end + scale(8),
        right,
        ..row.bounds
    };
    (space.width() >= scale(44)).then(|| Row {
        title: title.to_owned(),
        bounds: row.bounds,
        space,
    })
}

fn cached_element(item: &IUIAutomationElement) -> Option<Element> {
    unsafe {
        if item.CachedIsOffscreen().ok()?.as_bool() {
            return None;
        }
        Some(Element {
            kind: item.CachedControlType().ok()?,
            bounds: item.CachedBoundingRectangle().ok()?.into(),
            name: item
                .CachedName()
                .ok()?
                .to_string()
                .chars()
                .take(192)
                .collect(),
            selected: item
                .GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId)
                .ok()
                .and_then(|value| bool::try_from(&value).ok())
                .unwrap_or(false),
        })
    }
}

fn raw_row_elements(
    item: &IUIAutomationElement,
    cache: &IUIAutomationCacheRequest,
) -> Vec<Element> {
    let mut elements = Vec::new();
    unsafe {
        let Ok(root) = item.BuildUpdatedCache(cache) else {
            return elements;
        };
        let mut pending = vec![root];
        for _ in 0..48 {
            let Some(node) = pending.pop() else { break };
            if let Some(element) = cached_element(&node)
                && [UIA_TextControlTypeId, UIA_ButtonControlTypeId].contains(&element.kind)
            {
                elements.push(element);
            }
            if let Ok(children) = node.GetCachedChildren() {
                for index in (0..children.Length().unwrap_or(0).min(24)).rev() {
                    if let Ok(child) = children.GetElement(index) {
                        pending.push(child);
                    }
                }
            }
        }
    }
    elements
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

pub fn worker(hwnd: usize) -> io::Result<()> {
    io::stdout().write_all(&serde_json::to_vec(&collect(hwnd, false)?)?)
}

fn collect(hwnd: usize, provider_document: bool) -> io::Result<Surface> {
    let raw = hwnd as windows_sys::Win32::Foundation::HWND;
    if !provider_document && unsafe { IsIconic(raw) != 0 || IsWindowVisible(raw) == 0 } {
        return Err(io::Error::other("Codex 窗口未在桌面显示"));
    }
    let pid = crate::desktop::window_pid(raw).ok_or_else(|| io::Error::other("窗口不是桌面端"))?;
    let _host =
        crate::desktop::Desktop::open(pid).ok_or_else(|| io::Error::other("桌面包身份未验证"))?;
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(io::Error::other)?;
        let _apartment = Apartment;
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(io::Error::other)?;
        let mut root = automation
            .ElementFromHandle(HWND(raw))
            .map_err(io::Error::other)?;
        if provider_document {
            let condition = automation
                .CreatePropertyCondition(
                    UIA_ControlTypePropertyId,
                    &VARIANT::from(UIA_DocumentControlTypeId.0),
                )
                .map_err(io::Error::other)?;
            root = root
                .FindFirst(TreeScope_Descendants, &condition)
                .map_err(io::Error::other)?;
        }
        let window = root
            .CurrentBoundingRectangle()
            .map_err(io::Error::other)?
            .into();
        let cache = automation.CreateCacheRequest().map_err(io::Error::other)?;
        cache
            .SetTreeScope(TreeScope_Element)
            .map_err(io::Error::other)?;
        for property in [
            UIA_NamePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_ControlTypePropertyId,
            UIA_SelectionItemIsSelectedPropertyId,
        ] {
            cache.AddProperty(property).map_err(io::Error::other)?;
        }
        let kind = |kind: UIA_CONTROLTYPE_ID| {
            automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
        };
        let edits = kind(UIA_EditControlTypeId).map_err(io::Error::other)?;
        let rows = kind(UIA_ListItemControlTypeId).map_err(io::Error::other)?;
        let texts = kind(UIA_TextControlTypeId).map_err(io::Error::other)?;
        let buttons = kind(UIA_ButtonControlTypeId).map_err(io::Error::other)?;
        let links = kind(UIA_HyperlinkControlTypeId).map_err(io::Error::other)?;
        let tree = kind(UIA_TreeItemControlTypeId).map_err(io::Error::other)?;
        let row_types = automation
            .CreateOrCondition(&rows, &tree)
            .map_err(io::Error::other)?;
        let row_types = automation
            .CreateOrCondition(&row_types, &links)
            .map_err(io::Error::other)?;
        let text_types = automation
            .CreateOrCondition(&texts, &buttons)
            .map_err(io::Error::other)?;
        let condition = automation
            .CreateOrCondition(
                &edits,
                &automation
                    .CreateOrCondition(&row_types, &text_types)
                    .map_err(io::Error::other)?,
            )
            .map_err(io::Error::other)?;
        let array = root
            .FindAllBuildCache(TreeScope_Descendants, &condition, &cache)
            .map_err(io::Error::other)?;
        let mut elements = Vec::new();
        let mut raw_candidates = Vec::new();
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(raw).max(96);
        for index in 0..array.Length().map_err(io::Error::other)?.min(500) {
            let Ok(item) = array.GetElement(index) else {
                continue;
            };
            if let Some(element) = cached_element(&item) {
                if element.kind == UIA_ListItemControlTypeId
                    && sidebar_row_bounds(window, element.bounds, dpi)
                {
                    raw_candidates.push((elements.len(), item));
                }
                elements.push(element);
            }
        }
        let raw_cache = cache.Clone().map_err(io::Error::other)?;
        raw_cache
            .SetAutomationElementMode(AutomationElementMode_None)
            .map_err(io::Error::other)?;
        raw_cache
            .SetTreeScope(TreeScope_Subtree)
            .map_err(io::Error::other)?;
        raw_cache
            .SetTreeFilter(&automation.RawViewCondition().map_err(io::Error::other)?)
            .map_err(io::Error::other)?;
        for (index, item) in raw_candidates.into_iter().take(32) {
            if sidebar_slot(&elements[index], &elements, dpi).is_none() {
                elements.extend(raw_row_elements(&item, &raw_cache));
            }
        }
        let mut result = classify(window, dpi, &elements);
        if let Some(edit) = result.composer {
            result.frame = composer_frame(&automation, &root, &edits, window, edit, dpi);
            result.toolbar = result
                .frame
                .into_iter()
                .flat_map(|frame| {
                    elements.iter().filter(move |element| {
                        element.kind == UIA_ButtonControlTypeId
                            && frame.contains(element.bounds)
                            && element.bounds.top >= edit.bottom - 6
                    })
                })
                .map(|element| element.bounds)
                .collect();
        }
        Ok(result)
    }
}

fn composer_frame(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    edits: &IUIAutomationCondition,
    host: Rect,
    edit: Rect,
    dpi: u32,
) -> Option<Rect> {
    unsafe {
        let scale = |px| px * dpi as i32 / 96;
        let cache = automation.CreateCacheRequest().ok()?;
        cache.SetTreeScope(TreeScope_Element).ok()?;
        cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
        let array = root
            .FindAllBuildCache(TreeScope_Descendants, edits, &cache)
            .ok()?;
        let walker = automation.RawViewWalker().ok()?;
        let live = (0..array.Length().ok()?.min(40))
            .filter_map(|i| array.GetElement(i).ok())
            .find(|item| {
                item.CachedBoundingRectangle()
                    .is_ok_and(|rect| Rect::from(rect) == edit)
            })?;
        let mut current = live;
        for _ in 0..7 {
            current = walker.GetParentElement(&current).ok()?;
            let frame = Rect::from(current.CurrentBoundingRectangle().ok()?);
            if host.contains(frame)
                && frame.contains(edit)
                && frame.width() <= edit.width() + scale(100)
                && frame.height() <= edit.height() + scale(170)
                && frame.bottom >= edit.bottom + scale(20)
            {
                return Some(frame);
            }
        }
        None
    }
}

pub fn read(hwnd: usize) -> Option<Surface> {
    static UIA: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _only_worker = UIA.try_lock().ok()?;
    let mut command = Command::new(std::env::current_exe().ok()?);
    command
        .args(["--surface-worker", &hwnd.to_string()])
        .creation_flags(0x0800_0000)
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let (mut child, job) =
        crate::usage::spawn_limited(&mut command, Some(96 * 1024 * 1024)).ok()?;
    let stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .take(64 * 1024)
            .read_to_end(&mut bytes)
            .ok()
            .map(|_| bytes)
    });
    let deadline = Instant::now() + Duration::from_millis(2200);
    let state = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status.success();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
        thread::sleep(Duration::from_millis(30));
    };
    // A descendant can inherit stdout even after the UIA worker itself exits.
    // Close the job before waiting for EOF so a stray pipe cannot block refresh.
    drop(job);
    let bytes = reader.join().ok()??;
    state.then(|| serde_json::from_slice(&bytes).ok()).flatten()
}

#[derive(Default)]
pub struct Tracker {
    window: Option<Target>,
    due: Option<Instant>,
    request: Option<(Target, std::sync::mpsc::Receiver<Option<Surface>>)>,
    value: Option<Surface>,
}

type Target = (usize, Rect, u32);

impl Tracker {
    pub fn refresh(&mut self, window: Option<RawWindow>, enabled: bool) -> Option<&Surface> {
        let window = window.filter(|_| enabled).and_then(|hwnd| unsafe {
            let mut rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
            (GetWindowRect(hwnd, &mut rect) != 0).then_some((
                hwnd as usize,
                Rect {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.bottom,
                },
                windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd),
            ))
        });
        if window != self.window {
            self.window = window;
            self.due = None;
            self.value = None;
        }
        if let Some((target, receiver)) = &self.request {
            let finished = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = finished {
                if Some(*target) == self.window {
                    self.due = Some(
                        Instant::now() + Duration::from_secs(if result.is_some() { 2 } else { 8 }),
                    );
                    self.value = result;
                }
                self.request = None;
            }
        }
        let target = window?;
        if self.request.is_none() && self.due.is_none_or(|time| Instant::now() >= time) {
            let (sender, result) = std::sync::mpsc::channel();
            self.request = Some((target, result));
            thread::spawn(move || {
                let _ = sender.send(read(target.0));
            });
        }
        self.value.as_ref()
    }
}

#[test]
fn hidden_window_does_not_abandon_a_busy_uia_worker() {
    let target = (
        1,
        Rect {
            left: 0,
            top: 0,
            right: 320,
            bottom: 150,
        },
        96,
    );
    let (sender, result) = std::sync::mpsc::channel();
    let mut tracker = Tracker {
        window: Some(target),
        request: Some((target, result)),
        ..Tracker::default()
    };
    assert!(tracker.refresh(None, false).is_none());
    assert!(tracker.request.is_some());
    drop(sender);
    assert!(tracker.refresh(None, false).is_none());
    assert!(tracker.request.is_none());
}

pub fn anchor(
    window: RawWindow,
    surface: Option<&Surface>,
    position: &str,
    lines: bool,
) -> Option<(i32, i32, i32, i32)> {
    let (x, y, w, h) = crate::overlay_geometry(window)?;
    let height = if lines { 2 * h } else { h };
    if position.eq_ignore_ascii_case("TitleBar") {
        return Some((x, y, w, height));
    }
    let surface = surface?;
    let composer = surface.composer?;
    let mut host: windows_sys::Win32::Foundation::RECT = unsafe { std::mem::zeroed() };
    if unsafe { GetWindowRect(window, &mut host) } == 0 {
        return None;
    }
    let gap =
        unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(window) }.max(96) as i32 * 6 / 96;
    let width = w.min(composer.width() - 2 * gap);
    if width < 260 {
        return None;
    }
    let inside = position.eq_ignore_ascii_case("ComposerInside")
        || position.eq_ignore_ascii_case("BottomCapsules");
    if inside && let Some(frame) = surface.frame {
        let top = frame.bottom - height - gap;
        if top >= composer.bottom {
            let mut free = vec![(frame.left + gap, frame.right - gap)];
            for control in surface
                .toolbar
                .iter()
                .filter(|control| control.top < top + height && control.bottom > top)
            {
                free = free
                    .into_iter()
                    .flat_map(|(left, right)| {
                        [
                            (left, right.min(control.left - gap)),
                            (left.max(control.right + gap), right),
                        ]
                        .into_iter()
                        .filter(move |(left, right)| right > left)
                    })
                    .collect();
            }
            if let Some((left, right)) = free.into_iter().max_by_key(|(left, right)| right - left)
                && right - left >= 260
            {
                let width = width.min(right - left);
                return Some((left + (right - left - width) / 2, top, width, height));
            }
        }
    }
    let top = surface.frame.unwrap_or(composer).bottom + gap;
    if top <= host.top + h || top + height >= host.bottom {
        return None;
    }
    Some((
        composer.left + (composer.width() - width) / 2,
        top,
        width,
        height,
    ))
}

#[derive(Default)]
pub struct Sidebar(Vec<Badge>);
struct Badge {
    window: RawWindow,
    previous: Option<(Rect, String)>,
}

impl Sidebar {
    pub fn render(
        &mut self,
        surface: Option<&Surface>,
        summaries: &std::collections::HashMap<String, crate::context::Summary>,
        stage: u8,
    ) {
        let mut cursor = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let cursor_known = unsafe { GetCursorPos(&mut cursor) != 0 };
        let entries = surface
            .into_iter()
            .flat_map(|surface| &surface.rows)
            .filter(|row| {
                cursor_known
                    && !(row.bounds.left <= cursor.x
                        && cursor.x < row.bounds.right
                        && row.bounds.top <= cursor.y
                        && cursor.y < row.bounds.bottom)
            })
            .filter_map(|row| Some((row.space, summaries.get(&row.title)?.sidebar(stage)?)));
        let mut count = 0;
        for (rect, text) in entries {
            if count == self.0.len() {
                let Some(badge) = Badge::new() else {
                    break;
                };
                self.0.push(badge);
            }
            let badge = &mut self.0[count];
            if badge
                .previous
                .as_ref()
                .is_none_or(|(old, label)| *old != rect || *label != text)
            {
                unsafe {
                    SetWindowTextW(badge.window, crate::wide(&text).as_ptr());
                    SetWindowPos(
                        badge.window,
                        HWND_TOPMOST,
                        rect.left,
                        rect.top,
                        rect.width(),
                        rect.height(),
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    InvalidateRect(badge.window, std::ptr::null(), 1);
                }
                badge.previous = Some((rect, text));
            }
            count += 1;
        }
        for badge in &mut self.0[count..] {
            if badge.previous.take().is_some() {
                unsafe {
                    ShowWindow(badge.window, SW_HIDE);
                }
            }
        }
    }
}

impl Badge {
    fn new() -> Option<Self> {
        let class_name = crate::wide("CodexUsageOverlayNativeSidebar");
        unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                hInstance: module,
                lpfnWndProc: Some(sidebar_proc),
                lpszClassName: class_name.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                module,
                std::ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            SetLayeredWindowAttributes(window, 0, 225, LWA_ALPHA);
            Some(Self {
                window,
                previous: None,
            })
        }
    }
}

impl Drop for Badge {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
        }
    }
}

unsafe extern "system" fn sidebar_proc(window: RawWindow, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe {
        if msg != WM_PAINT {
            return DefWindowProcW(window, msg, wp, lp);
        }
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        let mut rect = std::mem::zeroed();
        GetClientRect(window, &mut rect);
        let mut text = [0u16; 128];
        let len = GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32);
        draw_badge(
            dc,
            rect,
            windows_sys::Win32::UI::HiDpi::GetDpiForWindow(window),
            &text[..len.max(0) as usize],
        );
        EndPaint(window, &paint);
    }
    0
}

fn draw_badge(
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    rect: windows_sys::Win32::Foundation::RECT,
    dpi: u32,
    text: &[u16],
) {
    crate::draw_overlay(dc, rect, rect, dpi.max(96) * 3 / 4, text);
}

#[cfg(test)]
fn accessible_sidebar_fixture() -> (Rect, Element, Element, Element) {
    let window = Rect {
        left: 0,
        top: 0,
        right: 1680,
        bottom: 1234,
    };
    let row = Rect {
        left: 10,
        top: 195,
        right: 462,
        bottom: 234,
    };
    let title = Rect {
        left: 20,
        top: 202,
        right: 230,
        bottom: 226,
    };
    let action = Rect {
        left: 394,
        top: 201,
        right: 420,
        bottom: 227,
    };
    let element = |kind, name: &str, bounds| Element {
        kind,
        name: name.to_owned(),
        bounds,
        selected: false,
    };
    (
        window,
        element(UIA_ListItemControlTypeId, "示例会话", row),
        element(UIA_TextControlTypeId, "示例会话", title),
        element(UIA_ButtonControlTypeId, "更多操作", action),
    )
}

#[test]
fn sidebar_requires_the_exact_title_from_the_raw_view() {
    let (window, row, title, action) = accessible_sidebar_fixture();
    let mut elements = vec![row, action];
    assert!(classify(window, 120, &elements).rows.is_empty());
    elements.push(title);
    let result = classify(window, 120, &elements);
    assert_eq!(result.rows.len(), 1);
    let badge = &result.rows[0];
    assert_eq!(badge.space.left, 240);
    assert_eq!(badge.space.right, 387);
    if let Some(directory) = std::env::var_os("CODEX_SIDEBAR_TEST_CAPTURES") {
        let directory = std::path::PathBuf::from(directory);
        for (file, after) in [("before.bmp", false), ("after.bmp", true)] {
            crate::preview::bitmap(
                directory.join(file).into_os_string(),
                472,
                39,
                |dc| unsafe {
                    use windows_sys::Win32::Graphics::Gdi::*;
                    let canvas = windows_sys::Win32::Foundation::RECT {
                        left: 0,
                        top: 0,
                        right: 472,
                        bottom: 39,
                    };
                    let background = CreateSolidBrush(0xf4f4f4);
                    FillRect(dc, &canvas, background);
                    DeleteObject(background);
                    SetBkMode(dc, TRANSPARENT as i32);
                    let previous = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                    let title = crate::wide("示例会话");
                    TextOutW(dc, 20, 10, title.as_ptr(), title.len() as i32 - 1);
                    let actions = crate::wide("···");
                    TextOutW(dc, 402, 10, actions.as_ptr(), actions.len() as i32 - 1);
                    SelectObject(dc, previous);
                    if after {
                        let rect = windows_sys::Win32::Foundation::RECT {
                            left: badge.space.left,
                            top: 0,
                            right: badge.space.right,
                            bottom: 39,
                        };
                        draw_badge(dc, rect, 120, &crate::wide("25%")[..3]);
                    }
                },
            )
            .unwrap();
        }
    }
    elements[2].name = "其他标题".to_owned();
    assert!(classify(window, 120, &elements).rows.is_empty());

    elements[0].name = "项目 示例会话".to_owned();
    elements[2].name = "示例会话".to_owned();
    elements.push(Element {
        kind: UIA_ButtonControlTypeId,
        name: "示例会话".to_owned(),
        bounds: Rect {
            left: 18,
            top: 201,
            right: 415,
            bottom: 227,
        },
        selected: false,
    });
    let result = classify(window, 120, &elements);
    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0].title, "示例会话");
    assert_eq!(result.rows[0].bounds, elements[0].bounds);
}

#[test]
fn sidebar_real_provider_probe_when_requested() {
    let Ok(hwnd) = std::env::var("CODEX_SIDEBAR_PROVIDER_HWND") else {
        return;
    };
    let hwnd = hwnd.parse().expect("numeric Codex window handle");
    let surface = collect(hwnd, true).expect("read the verified Codex UIA document");
    println!(
        "Real Codex document, non-display probe. Composer: {}, safe geometry: {}",
        surface.composer.is_some(),
        surface.rows.len()
    );
    assert!(
        surface
            .rows
            .iter()
            .all(|row| row.bounds.contains(row.space))
    );
    assert!(!surface.rows.is_empty());
    let threads = crate::usage::thread_list().expect("real indexed Codex sessions");
    let indexed = threads["data"].as_array().expect("thread/list data array");
    let matching = surface
        .rows
        .iter()
        .filter(|row| {
            indexed.iter().any(|entry| {
                entry["name"]
                    .as_str()
                    .is_some_and(|name| name.trim() == row.title)
            })
        })
        .count();
    let indexed_paths = indexed
        .iter()
        .filter(|entry| {
            entry["name"]
                .as_str()
                .is_some_and(|name| surface.rows.iter().any(|row| row.title == name.trim()))
        })
        .filter_map(|entry| entry["path"].as_str().filter(|path| !path.is_empty()))
        .collect::<Vec<_>>();
    let recent_paths = indexed_paths
        .iter()
        .filter(|path| {
            std::fs::metadata(path)
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|modified| {
                    modified
                        .elapsed()
                        .is_ok_and(|elapsed| elapsed <= Duration::from_secs(3600))
                })
        })
        .count();
    let badges = surface
        .rows
        .iter()
        .filter(|row| {
            crate::context::read(&threads, &row.title)
                .and_then(|summary| summary.sidebar(0))
                .is_some()
        })
        .count();
    let supported_paths = indexed_paths
        .iter()
        .filter_map(|path| crate::context::probe_indexed_path(path))
        .collect::<Vec<_>>();
    let token_sources = supported_paths
        .iter()
        .filter(|&&has_tokens| has_tokens)
        .count();
    let ambiguous = surface
        .rows
        .iter()
        .filter(|row| {
            indexed
                .iter()
                .filter(|entry| {
                    entry["name"]
                        .as_str()
                        .is_some_and(|name| name.trim() == row.title)
                })
                .filter_map(|entry| entry["id"].as_str())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                > 1
        })
        .count();
    println!(
        "Indexed sessions: {}; exact sidebar matches: {matching}; matching paths: {}; recently written paths: {recent_paths}; real recent-session badges eligible: {badges}",
        indexed.len(),
        indexed_paths.len()
    );
    println!(
        "Matching paths under the current sessions root: {}; with a context token sample: {token_sources}",
        supported_paths.len()
    );
    println!("Provider rows with more than one indexed thread identity: {ambiguous}");
}

#[test]
fn geometry_requires_clear_sidebar_space() {
    let window = Rect {
        left: 0,
        top: 0,
        right: 1200,
        bottom: 850,
    };
    let row = Rect {
        left: 10,
        top: 100,
        right: 280,
        bottom: 135,
    };
    let title = Rect { right: 201, ..row };
    let composer = Rect {
        left: 300,
        top: 720,
        right: 1100,
        bottom: 820,
    };
    let elements = [
        Element {
            kind: UIA_ListItemControlTypeId,
            name: "A".into(),
            bounds: row,
            selected: true,
        },
        Element {
            kind: UIA_TextControlTypeId,
            name: "A".into(),
            bounds: title,
            selected: false,
        },
        Element {
            kind: UIA_EditControlTypeId,
            name: String::new(),
            bounds: composer,
            selected: false,
        },
    ];
    let result = classify(window, 96, &elements);
    assert_eq!(result.active_title.as_deref(), Some("A"));
    assert_eq!(result.composer, Some(composer));
    assert!(result.rows.is_empty());
}

#[test]
fn sidebar_offline_badge_preserves_hover_buttons_and_scale() {
    for dpi in [96, 192] {
        let s = (dpi / 96) as i32;
        let rect = |left, top, right, bottom| Rect {
            left: left * s,
            top: top * s,
            right: right * s,
            bottom: bottom * s,
        };
        let window = rect(-900, 0, 500, 850);
        let rows = rect(-885, 95, -565, 130);
        let title = rect(-872, 100, -755, 121);
        let button = rect(-640, 97, -612, 125);
        let elements = [
            Element {
                kind: UIA_TreeItemControlTypeId,
                name: "同一标题".into(),
                bounds: rows,
                selected: true,
            },
            Element {
                kind: UIA_ListItemControlTypeId,
                name: "同一标题".into(),
                bounds: rows,
                selected: false,
            },
            Element {
                kind: UIA_TextControlTypeId,
                name: "同一标题".into(),
                bounds: title,
                selected: false,
            },
            Element {
                kind: UIA_ButtonControlTypeId,
                name: "更多操作".into(),
                bounds: button,
                selected: false,
            },
        ];
        let surface = classify(window, dpi, &elements);
        assert_eq!(surface.active_title.as_deref(), Some("同一标题"));
        assert_eq!(surface.rows.len(), 1);
        assert_eq!(surface.rows[0].space, rect(-747, 95, -646, 130));
    }
}
