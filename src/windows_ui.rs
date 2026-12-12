use crate::{
    coding::{self, Project},
    identity::{self, AccountProfile, NativeDevice, Role},
    library::{self, AppStatus, InstallResult, Listing},
    personal_library::LibraryState,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ffi::{c_void, OsString},
    mem::{size_of, zeroed},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    thread,
};

#[path = "windows_web.rs"]
mod web;

type Handle = *mut c_void;
type ResultText = Result<(), String>;
type Session = Arc<NativeDevice>;

const WM_CREATE: u32 = 1;
const WM_DESTROY: u32 = 2;
const WM_SIZE: u32 = 5;
const WM_PAINT: u32 = 0x0f;
const WM_CLOSE: u32 = 0x10;
const WM_COMMAND: u32 = 0x111;
const WM_TIMER: u32 = 0x113;
const WM_MOUSEWHEEL: u32 = 0x020a;
const WM_SETFONT: u32 = 0x30;
const WS_CHILD: u32 = 0x40000000;
const WS_VISIBLE: u32 = 0x10000000;
const WS_TABSTOP: u32 = 0x10000;
const ID_SIGN_IN: u16 = 10;
const ID_SIGN_OUT: u16 = 11;
const ID_REMEMBER: u16 = 12;
const ID_FOLDER: u16 = 13;
const ID_REFRESH: u16 = 14;
const ID_PREV: u16 = 15;
const ID_NEXT: u16 = 16;
const ID_COMBO: u16 = 17;
const ID_STAGE: u16 = 18;
const ID_SHARED: u16 = 19;
const ID_CHANGELOG: u16 = 20;
const ID_MODEL: u16 = 21;
const ID_WORKSPACE: u16 = 22;
const ID_STORE: u16 = 23;
const ID_LIBRARY: u16 = 26;
const ID_CODEX_ACCESS: u16 = 27;
const ID_INSTALL_CODEX: u16 = 28;
const ID_CODEX_OUTPUT: u16 = 29;
const ID_CODEX_PROMPT: u16 = 30;
const ID_CODEX_SEND: u16 = 31;
const ID_CODEX_CLOSE: u16 = 32;
const ID_SETUP_BAR: u16 = 33;
const ID_SETUP_COUNT: u16 = 34;
const ID_SEARCH: u16 = 24;
const ID_CODING: u16 = 25;
const FIRST_DETAILS: u16 = 130;
const FIRST_UPDATE: u16 = 140;
const FIRST_OPEN: u16 = 100;
const FIRST_GET: u16 = 120;

#[repr(C)]
struct WindowClass {
    size: u32,
    style: u32,
    procedure: Option<unsafe extern "system" fn(Handle, u32, usize, isize) -> isize>,
    class_extra: i32,
    window_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    class: *const u16,
    small_icon: Handle,
}
#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct Msg {
    hwnd: Handle,
    message: u32,
    w: usize,
    l: isize,
    time: u32,
    pt: Point,
    private: u32,
}
#[repr(C)]
struct Paint {
    dc: Handle,
    erase: i32,
    clip: Rect,
    restore: i32,
    update: i32,
    reserved: [u8; 32],
}
#[repr(C)]
struct Browse {
    hwnd: Handle,
    root: Handle,
    display: *mut u16,
    title: *const u16,
    flags: u32,
    callback: Handle,
    extra: isize,
    image: i32,
}
#[repr(C)]
struct FileName {
    size: u32,
    owner: Handle,
    instance: Handle,
    filter: *const u16,
    custom: Handle,
    custom_size: u32,
    index: u32,
    file: *mut u16,
    file_size: u32,
    file_title: Handle,
    file_title_size: u32,
    initial: *const u16,
    title: *const u16,
    flags: u32,
    offset: u16,
    extension: u16,
    default_ext: *const u16,
    custom_data: isize,
    hook: Handle,
    template: *const u16,
    reserved: Handle,
    reserved_flags: u32,
    extra: u32,
}

#[repr(C)]
struct CommonControls {
    size: u32,
    classes: u32,
}

#[link(name = "comctl32")]
extern "system" {
    fn InitCommonControlsEx(info: *const CommonControls) -> i32;
}
#[link(name = "User32")]
extern "system" {
    fn RegisterClassExW(info: *const WindowClass) -> u16;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Handle,
        menu: Handle,
        instance: Handle,
        params: Handle,
    ) -> Handle;
    fn DefWindowProcW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
    fn IsDialogMessageW(hwnd: Handle, msg: *mut Msg) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn LoadCursorW(instance: Handle, name: *const u16) -> Handle;
    fn ShowWindow(hwnd: Handle, mode: i32) -> i32;
    fn UpdateWindow(hwnd: Handle) -> i32;
    fn DestroyWindow(hwnd: Handle) -> i32;
    fn PostQuitMessage(code: i32);
    fn GetDlgItem(hwnd: Handle, id: i32) -> Handle;
    fn GetWindow(hwnd: Handle, command: u32) -> Handle;
    fn SetParent(child: Handle, new_parent: Handle) -> Handle;
    fn LoadIconW(instance: Handle, name: *const u16) -> Handle;
    fn GetWindowLongW(hwnd: Handle, index: i32) -> i32;
    fn IsWindowEnabled(hwnd: Handle) -> i32;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, max: i32) -> i32;
    fn SetWindowTextW(hwnd: Handle, text: *const u16) -> i32;
    fn EnableWindow(hwnd: Handle, enable: i32) -> i32;
    fn SetFocus(hwnd: Handle) -> Handle;
    fn SendMessageW(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize;
    fn MessageBoxW(hwnd: Handle, text: *const u16, title: *const u16, style: u32) -> i32;
    fn SetTimer(hwnd: Handle, id: usize, millis: u32, cb: Handle) -> usize;
    fn KillTimer(hwnd: Handle, id: usize) -> i32;
    fn InvalidateRect(hwnd: Handle, rect: *const Rect, erase: i32) -> i32;
    fn BeginPaint(hwnd: Handle, paint: *mut Paint) -> Handle;
    fn EndPaint(hwnd: Handle, paint: *const Paint) -> i32;
    fn FillRect(dc: Handle, rect: *const Rect, brush: Handle) -> i32;
    fn GetClientRect(hwnd: Handle, rect: *mut Rect) -> i32;
}
#[link(name = "Gdi32")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> Handle;
    fn DeleteObject(object: Handle) -> i32;
    fn GetStockObject(index: i32) -> Handle;
    fn SetBkMode(dc: Handle, mode: i32) -> i32;
    fn SetTextColor(dc: Handle, color: u32) -> u32;
    fn StretchDIBits(dc: Handle, x: i32, y: i32, width: i32, height: i32,
        source_x: i32, source_y: i32, source_width: i32, source_height: i32,
        pixels: *const u8, bitmap_info: *const u32, use_color: u32, raster_code: u32) -> i32;
}
#[link(name = "Kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "Shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: Handle,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> Handle;
    fn SHBrowseForFolderW(info: *mut Browse) -> Handle;
    fn SHGetPathFromIDListW(pidl: Handle, path: *mut u16) -> i32;
}
#[link(name = "Ole32")]
extern "system" {
    fn CoInitializeEx(reserved: Handle, mode: u32) -> i32;
    fn CoTaskMemFree(ptr: Handle);
    fn CoUninitialize();
}
#[link(name = "Comdlg32")]
extern "system" {
    fn GetOpenFileNameW(info: *mut FileName) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn ctrl(hwnd: Handle, id: u16) -> Handle {
    unsafe { GetDlgItem(BACKING.with(Cell::get).unwrap_or(hwnd), id as i32) }
}
fn control_text(hwnd: Handle, id: u16) -> String {
    let mut value = [0; 4096];
    let len = unsafe { GetWindowTextW(ctrl(hwnd, id), value.as_mut_ptr(), value.len() as i32) };
    String::from_utf16_lossy(&value[..len as usize])
}
fn label(hwnd: Handle, id: u16, text: &str) {
    unsafe {
        SetWindowTextW(ctrl(hwnd, id), wide(text).as_ptr());
    }
}
fn enable(hwnd: Handle, id: u16, on: bool) {
    unsafe {
        EnableWindow(ctrl(hwnd, id), on as i32);
    }
}
fn show(hwnd: Handle, id: u16, on: bool) {
    unsafe {
        ShowWindow(ctrl(hwnd, id), if on { 5 } else { 0 });
    }
}
/// A Yes/No question before any window exists (used by the installer). 6 means Yes.
pub(crate) fn ask_question(title: &str, text: &str) -> i32 {
    ask(null_mut(), title, text, 0x24)
}
fn ask(hwnd: Handle, title: &str, text: &str, style: u32) -> i32 {
    unsafe { MessageBoxW(hwnd, wide(text).as_ptr(), wide(title).as_ptr(), style) }
}
fn browser(url: &str) -> ResultText {
    if !url.starts_with("https://") || url.contains('\0') {
        return Err("The browser link is invalid.".into());
    }
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            1,
        )
    };
    if result as usize > 32 {
        Ok(())
    } else {
        Err("Windows could not open your default browser.".into())
    }
}
fn read_path(buffer: &[u16]) -> PathBuf {
    let end = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    OsString::from_wide(&buffer[..end]).into()
}

/// Appearance: "<style>-<mode>[-<artwork>[-<view>]]": style adult|kids, mode auto|light|dark,
/// view simple|standard|advanced, e.g. "kids-dark-scifi-simple".
fn valid_theme(theme: &str) -> bool {
    let mut parts = theme.split('-');
    matches!(parts.next(), Some("adult" | "kids"))
        && matches!(parts.next(), Some("auto" | "light" | "dark"))
        && parts.next().map_or(true, |art| matches!(art, "none" | "game" | "movies" | "cartoon" | "scifi" | "bangladesh" | "ocean" | "aurora" | "waves" | "mountains" | "dhaka" | "teagarden" | "circuit" | "dinosaurs" | "jungle" | "candy"))
        && parts.next().map_or(true, |view| matches!(view, "simple" | "standard" | "advanced"))
        && parts.next().is_none()
}
/// The look is saved per account ("staff-<seat>"), so people sharing a PC each keep theirs.
fn theme_file(owner: Option<&str>) -> Option<PathBuf> {
    let name = match owner {
        Some(owner) => format!("ui-theme-{}.txt", owner.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).take(80).collect::<String>()),
        None => "ui-theme.txt".into(),
    };
    crate::identity::storage_root().ok().map(|root| root.join(name))
}
fn read_theme(owner: Option<&str>) -> Option<String> {
    theme_file(owner).and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| text.trim().to_owned()).filter(|theme| valid_theme(theme))
}
fn load_theme() -> String {
    read_theme(None).unwrap_or_else(|| "adult-auto".into())
}
/// The account's own look; a first-time account starts from this PC's look, or the role's look:
/// Playful with the Ocean artwork for students, Classic with Aurora for staff.
fn account_theme(owner: &str, student: bool) -> String {
    read_theme(Some(owner)).or_else(|| read_theme(None))
        .unwrap_or_else(|| if student { "kids-auto-ocean-standard".into() } else { "adult-auto-aurora-standard".into() })
}
fn save_theme(owner: Option<&str>, theme: &str) {
    if let Some(path) = theme_file(owner) { let _ = crate::checkout::atomic(&path, theme); }
}

/// Codex keeps the user profile private on Windows, so projects live in
/// a folder on the system drive instead, e.g. C:\TTA Projects\<project>.
fn default_project_folder(project: &str) -> PathBuf {
    let drive = std::env::var("SystemDrive").ok().filter(|drive| drive.len() == 2).unwrap_or_else(|| "C:".into());
    PathBuf::from(format!("{drive}\\")).join("TTA Projects").join(project)
}

fn pick_folder(hwnd: Handle) -> Option<PathBuf> {
    let title = wide("Choose or create a local coding folder");
    let mut text = [0u16; 260];
    let mut info = Browse {
        hwnd,
        root: null_mut(),
        display: text.as_mut_ptr(),
        title: title.as_ptr(),
        flags: 0x41,
        callback: null_mut(),
        extra: 0,
        image: 0,
    };
    let pidl = unsafe { SHBrowseForFolderW(&mut info) };
    if pidl.is_null() {
        return None;
    }
    let mut path = [0u16; 260];
    let ok = unsafe {
        let ok = SHGetPathFromIDListW(pidl, path.as_mut_ptr());
        CoTaskMemFree(pidl);
        ok != 0
    };
    ok.then(|| read_path(&path))
}
fn pick_application(hwnd: Handle) -> Option<PathBuf> {
    let mut input = vec![0u16; 32_768];
    let title = wide("Choose the installed application");
    let filter = wide("Windows executables\0*.exe\0");
    let mut info: FileName = unsafe { zeroed() };
    info.size = size_of::<FileName>() as u32;
    info.owner = hwnd;
    info.title = title.as_ptr();
    info.filter = filter.as_ptr();
    info.file = input.as_mut_ptr();
    info.file_size = input.len() as u32;
    info.flags = 0x00081800; // Existing local file, preserve the app's working directory.
    (unsafe { GetOpenFileNameW(&mut info) } != 0).then(|| read_path(&input))
}

/// A short, stable name for a folder path.
fn short_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes()).iter().take(10).map(|byte| format!("{byte:02x}")).collect()
}

/// Lets the user pick one or more files.
fn pick_files(hwnd: Handle, title: &str, filter: &str) -> Vec<PathBuf> {
    let mut input = vec![0u16; 65_536];
    let title = wide(title);
    let filter = wide(filter);
    let mut info: FileName = unsafe { zeroed() };
    info.size = size_of::<FileName>() as u32;
    info.owner = hwnd;
    info.title = title.as_ptr();
    info.filter = filter.as_ptr();
    info.file = input.as_mut_ptr();
    info.file_size = input.len() as u32;
    // Existing files, several at once, Explorer style, keep the app's working directory.
    info.flags = 0x00081800 | 0x200 | 0x80000;
    if unsafe { GetOpenFileNameW(&mut info) } == 0 { return Vec::new(); }
    let parts: Vec<String> = input.split(|&unit| unit == 0).take_while(|part| !part.is_empty())
        .map(String::from_utf16_lossy).collect();
    match parts.as_slice() {
        [] => Vec::new(),
        [one] => vec![PathBuf::from(one)],
        [folder, names @ ..] => names.iter().map(|name| PathBuf::from(folder).join(name)).collect(),
    }
}

type Catalogue = (Vec<(Listing, AppStatus)>, HashSet<String>, Vec<Project>, Option<AccountProfile>);

enum Event {
    Catalogue(Option<Session>, Result<Catalogue, String>),
    SignedIn(Result<Option<(NativeDevice, LibraryState, Vec<Project>)>, String>),
    SignedOut(ResultText),
    AppReady(Session, Result<(Listing, AppStatus, Vec<Project>, AppAction), String>),
    ModelOptions(u64, String, Result<Vec<String>, String>),
    CodexFinished(Result<String, String>),
    CodexEvent(crate::stock_codex::CodingEvent),
    ChatDelta(u64, String),
    ChatFinished(u64, Result<(), crate::stock_codex::ChatError>),
    CodeSnapshot(crate::changes::Snapshot),
    UpdateAvailable(String, String),
    SelfTestProgress(String),
    SelfTestDone(String, Option<PathBuf>),
    ReportInbox(bool),
    ReportSent(Result<String, String>),
    OwnKeySaved(&'static str, Result<String, String>),
    /// A cloned or copied project is ready: (TTA project, folder, where it came from).
    ProjectReady(String, Result<(PathBuf, &'static str), String>),
    /// The account's TTA AI allowance, from the TTA server.
    Usage(serde_json::Value),
    ComponentProgress(String),
    ComponentsFinished(Result<PathBuf, String>),
    SetupPhase(Session, &'static str),
    SetupDone(Session, Listing, Result<InstallResult<AppStatus>, String>),
    StagePlan(Result<(String, PathBuf, coding::StagePlan), String>),
    Staged(Result<u64, String>),
    EditorStarted,
    Finished(ResultText, bool),
}
#[derive(Clone, Copy)]
enum AppAction { Open, Add, Install, Update, Details, Coding }

#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryTab { Store, Library }

/// "Ask TTA AI": a plain question-and-answer conversation, no files.
#[derive(Default)]
struct AskChat {
    generation: u64,
    retry_until: Option<std::time::Instant>,
    messages: Vec<(bool, String)>,
    partial: String,
    running: bool,
    project: Option<String>,
    consented_project: Option<String>,
    allow_extra_provider: bool,
    turn: u64,
    /// Set once the conversation is saved to the history.
    id: Option<String>,
    /// Text files attached to the next question: (name, contents).
    files: Vec<(String, String)>,
}

/// Recent Chat and Code work for the Home page, filled in as it is needed.
#[derive(Default)]
struct RecentWork {
    owner: Option<String>,
    chats: Vec<crate::history::Conversation>,
    code_key: Option<(String, PathBuf)>,
    code: Vec<crate::stock_codex::CodeSession>,
}

struct CodexChat {
    project: String,
    folder: PathBuf,
    session: Option<String>,
    output: String,
    sent_prompt: String,
    restore_prompt: Option<String>,
}

struct Window {
    sender: Sender<Event>,
    receiver: Receiver<Event>,
    shared_only: bool,
    smoke: bool,
    entries: Vec<(Listing, AppStatus)>,
    search: String,
    selected_app: Option<String>,
    approved: bool,
    verified: bool,
    busy: bool,
    editor_open: bool,
    page: usize,
    projects: Vec<Project>,
    model_project: Option<String>,
    model_request: u64,
    loading_models: bool,
    codex_open: bool,
    codex_chat: Option<CodexChat>,
    ask: AskChat,
    codex_consented_project: Option<String>,
    codex_allow_extra_provider: bool,
    hosted_launch_consent: Option<String>,
    theme: String,
    recent: std::cell::RefCell<RecentWork>,
    /// Web pages found in the coding folder, refreshed at most every two seconds.
    pages: std::cell::RefCell<(PathBuf, Option<std::time::Instant>, Vec<(String, u64)>)>,
    self_testing: bool,
    /// The portal window as it looked when Report a problem was opened.
    snapshot: Option<Vec<u8>>,
    /// The TTA report inbox answered, so reports can also be sent to TTA.
    report_inbox: bool,
    /// A GitHub clone or project copy is running.
    project_busy: bool,
    usage: Option<serde_json::Value>,
    /// (account, look) so the saved look is read from disk once per account.
    account_look: std::cell::RefCell<Option<(String, String)>>,
    installing_components: bool,
    component_progress: String,
    components_ready: bool,
    setup_running: bool,
    setup_status: String,
    web: Option<web::View>,
    web_ready: bool,
    smoke_complete: bool,
    hosted_models: Vec<String>,
    folder: Option<(String, PathBuf)>,
    device: Option<Session>,
    profile: Option<AccountProfile>,
    library: Option<Arc<LibraryState>>,
    members: HashSet<String>,
    tab: LibraryTab,
    installing: Option<String>,
    /// The project folder before the current or last Code request, for the Changes panel.
    code_snapshot: Option<crate::changes::Snapshot>,
    code_changes: Vec<crate::changes::Change>,
    /// A newer portal release: (version, page).
    update: Option<(String, String)>,
    /// Files just added for Code, which the page mentions in the message box.
    code_attached: Vec<String>,
    attach_counter: u64,
}
thread_local! {
    static GUI: RefCell<Option<Window>> = const { RefCell::new(None) };
    static BACKING: Cell<Option<Handle>> = const { Cell::new(None) };
}

impl Window {
    fn new(shared_only: bool, smoke: bool) -> Self {
        let (sender, receiver) = channel();
        Self {
            sender,
            receiver,
            shared_only,
            smoke,
            entries: if smoke { library::preview_entries() } else { library::placeholders() }.into_iter()
                .map(|app| (app, AppStatus::default())).collect(),
            search: String::new(),
            selected_app: None,
            approved: false,
            verified: false,
            busy: false,
            editor_open: false,
            page: 0,
            projects: Vec::new(),
            model_project: None,
            model_request: 0,
            loading_models: false,
            codex_open: false,
            codex_chat: None,
            ask: AskChat::default(),
            codex_consented_project: None,
            codex_allow_extra_provider: false,
            hosted_launch_consent: None,
            theme: load_theme(),
            recent: Default::default(),
            pages: Default::default(),
            self_testing: false,
            snapshot: None,
            report_inbox: false,
            project_busy: false,
            usage: None,
            account_look: Default::default(),
            installing_components: false,
            component_progress: String::new(),
            components_ready: crate::components::codex_cli_available(),
            setup_running: false,
            setup_status: String::new(),
            web: None,
            web_ready: false,
            smoke_complete: false,
            code_snapshot: None,
            code_changes: Vec::new(),
            update: None,
            code_attached: Vec::new(),
            attach_counter: 0,
            hosted_models: Vec::new(),
            folder: None,
            device: None,
            profile: None,
            library: None,
            members: HashSet::new(),
            tab: LibraryTab::Store,
            installing: None,
        }
    }
    fn is_member(&self, app: &Listing) -> bool {
        self.members.contains(&app.id)
    }
    fn visible_entries(&self) -> impl Iterator<Item = &(Listing, AppStatus)> {
        self.entries.iter().filter(|(app, state)| library::matches_search(app, &self.search)
            && match self.tab {
                LibraryTab::Store => true,
                LibraryTab::Library => self.is_member(app) && state.path.is_some(),
            })
    }
    fn choose_tab(&mut self, hwnd: Handle, tab: LibraryTab) {
        self.tab = tab;
        self.page = 0;
        self.search.clear();
        self.selected_app = None;
        label(hwnd, ID_SEARCH, "");
        self.redraw(hwnd);
    }
    fn remember_app(&mut self, app: &Listing, status: AppStatus) -> Result<(), String> {
        let device = self.device.as_ref().ok_or("Sign in before adding an app.")?;
        let state = self.library.as_ref().ok_or("Your personal Library is unavailable.")?;
        let path = status.path.as_ref().ok_or("Choose the installed app to add it to your Library.")?;
        state.remember_detected(device, app, path)?;
        self.members.insert(app.id.clone());
        if let Some(entry) = self.entries.iter_mut().find(|(entry, _)| entry.id == app.id) {
            entry.1 = status;
        }
        Ok(())
    }
    fn current_device(&self, source: Option<&Session>) -> bool {
        match (self.device.as_ref(), source) {
            (Some(current), Some(source)) => Arc::ptr_eq(current, source),
            (None, None) => true,
            _ => false,
        }
    }
    fn same_device(&self, device: &Session) -> bool {
        self.current_device(Some(device)) && device.active()
    }
    fn clear_app_access(&mut self) {
        self.codex_chat = None;
        self.hosted_launch_consent = None;
        // A new turn number makes any answer still streaming for the old account land nowhere.
        self.ask = AskChat { turn: self.ask.turn + 1, generation: self.ask.generation + 1, ..AskChat::default() };
        self.codex_consented_project = None;
        *self.recent.borrow_mut() = RecentWork::default();
        self.approved = false;
        self.verified = false;
        self.members.clear();
        self.profile = None;
        self.page = 0;
        if self.device.is_some() { self.entries.clear(); }
        self.model_request += 1;
        self.loading_models = false;
    }
    fn current_app(&self, slot: usize) -> Option<(Listing, AppStatus)> {
        self.visible_entries().nth(self.page * 6 + slot).cloned()
    }
    fn status(&self, hwnd: Handle, value: &str) {
        label(hwnd, 1004, value);
    }
    fn redraw(&self, hwnd: Handle) {
        let visible = self.visible_entries().count();
        let signed = self.device.is_some();
        show(hwnd, ID_SIGN_IN, !signed);
        show(hwnd, ID_SIGN_OUT, signed);
        show(hwnd, ID_REMEMBER, !signed && !self.shared_only);
        show(hwnd, ID_SHARED, !signed && !self.shared_only);
        enable(hwnd, ID_SHARED, !self.busy);
        enable(hwnd, ID_SIGN_IN, !self.busy && !self.editor_open && !self.codex_open);
        enable(hwnd, ID_SIGN_OUT, !self.busy && !self.codex_open);
        enable(hwnd, ID_REMEMBER, !self.busy);
        enable(hwnd, ID_FOLDER, !self.busy);
        enable(hwnd, ID_REFRESH, !self.busy && self.installing.is_none());
        enable(hwnd, ID_SEARCH, !self.busy);
        enable(hwnd, ID_STORE, !self.busy && self.tab != LibraryTab::Store);
        enable(hwnd, ID_LIBRARY, !self.busy && self.tab != LibraryTab::Library);
        label(hwnd, 1009, match self.tab {
            LibraryTab::Store => "School-approved apps",
            LibraryTab::Library => "Personal Library",
        });
        let empty_message = match (self.tab, self.device.is_some(), self.search.is_empty()) {
            (_, _, false) => "No apps match your search.",
            (LibraryTab::Library, false, _) => "Sign in to see your personal Library.",
            (LibraryTab::Library, true, _) => "Your Library is empty. Install or add an app from the TTA Store.",
            _ => "No apps are available from the school for this account.",
        };
        label(hwnd, 1010, empty_message);
        show(hwnd, 1010, visible == 0);
        enable(
            hwnd,
            ID_MODEL,
            !self.busy && !self.loading_models && !self.hosted_models.is_empty() && self.verified,
        );
        enable(hwnd, ID_WORKSPACE, !self.busy && self.verified);
        enable(hwnd, ID_CODEX_ACCESS, !self.busy && !self.codex_open && !self.installing_components && self.verified);
        enable(hwnd, ID_INSTALL_CODEX, !self.busy && !self.codex_open && !self.installing_components);
        show(hwnd, ID_CODEX_ACCESS, signed);
        enable(hwnd, ID_CODING, !self.busy && !self.editor_open && self.verified && self.approved
            && self.entries.iter().any(|(app, _)| app.id == "opencode"));
        let selected = self.selected_project(hwnd);
        let write_grant = selected.as_ref().is_some_and(|project| project.permissions.contains("write")
            && self.folder_for(&project.id).is_some());
        enable(
            hwnd,
            ID_STAGE,
            self.verified && write_grant && !self.busy,
        );
        enable(hwnd, ID_PREV, !self.busy && self.page > 0);
        enable(
            hwnd,
            ID_NEXT,
            !self.busy && (self.page + 1) * 6 < visible,
        );
        label(
            hwnd,
            1006,
            &if visible == 0 { "No apps match".to_owned() } else {
                format!("Page {} of {} · {visible} apps", self.page + 1, visible.div_ceil(6))
            },
        );
        for slot in 0..6u16 {
            let app = self.current_app(slot as usize);
            let on = app.is_some();
            for id in [
                FIRST_OPEN + slot,
                FIRST_DETAILS + slot,
                200 + slot,
                210 + slot,
                220 + slot,
            ] {
                show(hwnd, id, on);
            }
            let usable = on && self.approved && self.verified && !self.busy;
            show(hwnd, FIRST_GET + slot, app.as_ref().is_some_and(|(entry, status)|
                self.tab != LibraryTab::Library && status.path.is_none() && !self.is_member(entry)));
            show(hwnd, FIRST_UPDATE + slot, app.as_ref().is_some_and(|(_, status)| status.update_available));
            enable(hwnd, FIRST_OPEN + slot, usable);
            enable(hwnd, FIRST_GET + slot, usable && self.installing.is_none());
            enable(hwnd, FIRST_UPDATE + slot, usable);
            enable(hwnd, FIRST_DETAILS + slot, on && !self.busy);
            if let Some((app, status)) = app {
                let category = match app.id.as_str() {
                    "opencode" => "CODING",
                    "vscode" => "EDITOR",
                    "blender" => "3D DESIGN",
                    "arduino" => "ROBOTICS",
                    "processing" => "CREATIVE CODING",
                    "godot" => "GAME DESIGN",
                    _ => "CLASSROOM APP",
                };
                label(hwnd, 220 + slot, category);
                label(hwnd, 200 + slot, &app.title);
                let detail = match status.installed_version {
                    Some(version) => format!("Installed · {version}"),
                    None if status.path.is_some() => "Installed · Version unknown".to_owned(),
                    None => app.description.clone(),
                };
                label(hwnd, 210 + slot, &detail);
                let member = self.is_member(&app);
                let action = if member { "Open" } else if status.path.is_some() { "Add to Library" } else { "Locate app…" };
                let install = if self.installing.as_deref() == Some(&app.id) { "Installing…" } else { "Install" };
                label(hwnd, FIRST_OPEN + slot, action);
                label(hwnd, FIRST_GET + slot, install);
            }
        }
        self.redraw_native_codex(hwnd);
        let account = if self.verified {
            self.device
                .as_ref()
                .map(|device| {
                    let role = match device.role() {
                        identity::Role::Staff => "Staff",
                        identity::Role::Student => "Student",
                    };
                    let mode = if device.remembered() { "Private PC" } else { "Shared session" };
                    let mut account = self.profile.as_ref().and_then(|value| value.display_name.clone())
                        .map_or_else(|| role.to_owned(), |name| format!("{name} · {role}"));
                    if let Some(student_id) = self.profile.as_ref().and_then(|value| value.student_id.as_ref()) {
                        account.push_str(&format!(" · {student_id}"));
                    }
                    format!("{account} · {mode}")
                })
        } else {
            None
        };
        label(
            hwnd,
            1000,
            account.as_deref().unwrap_or(if self.device.is_some() {
                "Approval could not be verified"
            } else if self.shared_only {
                "Shared PC · Signed out"
            } else {
                "Signed out"
            }),
        );
        unsafe {
            InvalidateRect(hwnd, null(), 1);
        }
    }
    fn project_options(&mut self, hwnd: Handle, projects: Vec<Project>) {
        let selected = self.selected_project(hwnd).map(|project| project.id);
        self.projects = projects;
        let combo = ctrl(hwnd, ID_COMBO);
        unsafe {
            SendMessageW(combo, 0x014b, 0, 0);
        } // CB_RESETCONTENT
        for project in &self.projects {
            unsafe {
                SendMessageW(combo, 0x0143, 0, wide(&project.id).as_ptr() as isize);
            }
        }
        let prior =
            selected.and_then(|id| self.projects.iter().position(|project| project.id == id));
        if let Some(index) = prior.or_else(|| (self.projects.len() == 1).then_some(0)) {
            unsafe {
                SendMessageW(combo, 0x014e, index, 0);
            }
        }
        self.show_folder(hwnd);
        self.restore_folder(hwnd);
    }
    fn selected_project(&self, hwnd: Handle) -> Option<Project> {
        let index = unsafe { SendMessageW(ctrl(hwnd, ID_COMBO), 0x0147, 0, 0) };
        usize::try_from(index)
            .ok()
            .and_then(|index| self.projects.get(index))
            .cloned()
    }
    fn folder_for(&self, id: &str) -> Option<PathBuf> {
        self.folder.as_ref().filter(|(project, _)| project == id).map(|(_, folder)| folder.clone())
    }
    fn selected_folder(&self, hwnd: Handle) -> Option<PathBuf> {
        self.selected_project(hwnd).and_then(|project| self.folder_for(&project.id))
    }
    /// Pick up the folder remembered on this private PC for the selected project.
    fn restore_folder(&mut self, hwnd: Handle) {
        let Some(project) = self.selected_project(hwnd) else { return; };
        if self.folder_for(&project.id).is_some() { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        if let Ok(Some(folder)) = coding::remembered_folder(&device, &project.id) {
            self.folder = Some((project.id, folder));
            self.show_folder(hwnd);
        }
    }
    fn set_folder(&mut self, hwnd: Handle, project: &str, folder: PathBuf) {
        if let Some(device) = self.device.clone().filter(|device| device.active()) {
            let _ = coding::remember_folder(&device, project, &folder);
        }
        if !self.codex_open && self.codex_chat.as_ref().is_some_and(|chat| chat.project == project && chat.folder != folder) {
            self.codex_chat = None;
        }
        self.folder = Some((project.to_owned(), folder));
        self.show_folder(hwnd);
    }
    /// One click: install Codex if needed, pick the approved project and
    /// create a project folder Codex is allowed to use.
    fn run_setup(&mut self, hwnd: Handle) {
        if self.codex_open || self.editor_open { return; }
        self.setup_running = true;
        if !self.components_ready {
            if !self.installing_components {
                self.setup_status = "Installing the coding assistant…".into();
                self.install_codex(hwnd);
            }
            return; // Continues when the install finishes.
        }
        let Some(project) = self.selected_project(hwnd).filter(|project| {
            ["read", "write", "infer"].iter().all(|permission| project.permissions.contains(*permission))
        }) else {
            self.setup_running = false;
            self.setup_status.clear();
            self.status(hwnd, if self.projects.is_empty() {
                "Your school has not approved a coding project for this account yet."
            } else { "Choose your project, then choose Set up everything again." });
            return;
        };
        self.restore_folder(hwnd);
        if self.folder_for(&project.id).is_none() {
            let folder = default_project_folder(&project.id);
            if std::fs::create_dir_all(&folder).is_err() {
                self.setup_running = false;
                self.setup_status.clear();
                self.status(hwnd, &format!("Classroom could not create {}. Choose another folder.", folder.display()));
                return;
            }
            self.set_folder(hwnd, &project.id, folder);
        }
        self.setup_running = false;
        self.setup_status.clear();
        self.status(hwnd, "This PC is ready. Open Code to start building.");
    }
    fn ask_prompt(&mut self, hwnd: Handle, prompt: String) {
        let prompt = prompt.trim().to_owned();
        // Typed questions are limited in the page; retried ones may also carry attached files.
        if self.ask.running || crate::stock_codex::chat_retry_seconds(self.ask.retry_until) > 0 || prompt.is_empty() || prompt.len() > 40_000 { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        let Some(project) = self.selected_project(hwnd)
            .filter(|project| ["read", "infer"].iter().all(|permission| project.permissions.contains(*permission))) else {
            self.status(hwnd, "Chat needs a project your school approved for TTA AI. Ask your teacher.");
            return;
        };
        if self.ask.project.as_ref().is_some_and(|owner| owner != &project.id) {
            self.status(hwnd, "This conversation belongs to another workspace. Switch back or start a new chat.");
            return;
        }
        if self.ask.consented_project.as_ref() != Some(&project.id) {
            // The web interface asks first and sends scoped consent before the question.
            self.status(hwnd, "Confirm the TTA Auto notice to send your question.");
            return;
        }
        let history = crate::stock_codex::chat_history(&self.ask.messages);
        // Attached files go with this question and are kept in the saved conversation.
        let mut prompt = prompt;
        for (name, text) in std::mem::take(&mut self.ask.files) {
            prompt.push_str(&format!("\n\n[Attached file: {name}]\n```\n{text}\n```"));
        }
        self.ask.project = Some(project.id.clone());
        self.ask.messages.push((true, prompt.clone()));
        self.ask.running = true;
        self.ask.partial.clear();
        self.ask.turn += 1;
        let (turn, tx, staff) = (self.ask.turn, self.sender.clone(), device.role() == Role::Staff);
        let allow_extra_provider = self.ask.allow_extra_provider;
        let name = self.profile.as_ref().and_then(|profile| profile.display_name.clone());
        let context = if allow_extra_provider {
            crate::chat_context::build(None, staff, None)
        } else {
            crate::chat_context::build(name.as_deref(), staff, self.usage.as_ref())
        };
        thread::spawn(move || {
            let result = crate::stock_codex::chat_turn(&device, &project.id, &history, &prompt, staff, allow_extra_provider, &context, |text| {
                let _ = tx.send(Event::ChatDelta(turn, text.to_owned()));
            });
            let _ = tx.send(Event::ChatFinished(turn, result));
        });
    }
    /// Adds text or code files to the next Chat question.
    fn attach_to_chat(&mut self, hwnd: Handle) {
        let Some(project) = self.selected_project(hwnd).filter(Project::permits_inference) else { return; };
        if self.ask.project.as_ref().is_some_and(|owner| owner != &project.id) { return; }
        const EACH: u64 = 24_000;
        const TOTAL: usize = 30_000;
        let mut skipped = Vec::new();
        for path in pick_files(hwnd, "Attach files to your question", "Text and code files\0*.txt;*.md;*.csv;*.json;*.html;*.htm;*.css;*.js;*.ts;*.jsx;*.tsx;*.py;*.java;*.c;*.cpp;*.h;*.cs;*.rs;*.go;*.php;*.rb;*.sql;*.xml;*.yml;*.yaml;*.log\0All files\0*.*\0") {
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            let used: usize = self.ask.files.iter().map(|(_, text)| text.len()).sum();
            let text = std::fs::metadata(&path).ok().filter(|meta| meta.len() <= EACH)
                .and_then(|_| std::fs::read(&path).ok()).and_then(|bytes| String::from_utf8(bytes).ok());
            match text {
                Some(text) if used + text.len() <= TOTAL && self.ask.files.len() < 8 => {
                    self.ask.project = Some(project.id.clone());
                    self.ask.files.push((name, text));
                }
                _ => skipped.push(name),
            }
        }
        if !skipped.is_empty() {
            self.status(hwnd, &format!("Chat could not attach {}: it reads text and code files up to about 24 KB in total. To use pictures or bigger files, attach them in Code.", skipped.join(", ")));
        }
    }

    /// Copies chosen files (pictures too) into the project's attachments folder for Code.
    fn attach_to_code(&mut self, hwnd: Handle) {
        let Some(folder) = self.code_folder(hwnd).filter(|folder| folder.is_dir()) else {
            self.status(hwnd, "Choose your project folder first.");
            return;
        };
        let paths = pick_files(hwnd, "Add files to your project", "All files\0*.*\0Pictures\0*.png;*.jpg;*.jpeg;*.gif;*.svg;*.webp\0");
        if paths.is_empty() { return; }
        let target = folder.join("attachments");
        if std::fs::create_dir_all(&target).is_err() {
            self.status(hwnd, "Could not create the attachments folder in your project.");
            return;
        }
        let mut added = Vec::new();
        for path in paths {
            let Some(name) = path.file_name() else { continue };
            let meta = std::fs::metadata(&path);
            if meta.as_ref().map_or(true, |meta| meta.len() > 50 * 1024 * 1024) {
                self.status(hwnd, &format!("{} is larger than 50 MB and was not added.", name.to_string_lossy()));
                continue;
            }
            if std::fs::copy(&path, target.join(name)).is_ok() {
                added.push(format!("attachments/{}", name.to_string_lossy()));
            }
        }
        if !added.is_empty() {
            self.code_attached = added;
            self.attach_counter += 1;
            self.status(hwnd, "Added to your project's attachments folder. They are mentioned in your message.");
        }
    }

    /// Loads this account's saved chats the first time they are needed.
    fn recent_for(&self, device: &NativeDevice) -> std::cell::RefMut<'_, RecentWork> {
        let mut recent = self.recent.borrow_mut();
        let owner = format!("{}:{}", device.role().name(), device.seat());
        if recent.owner.as_deref() != Some(owner.as_str()) {
            *recent = RecentWork { chats: crate::history::load(device), owner: Some(owner), ..RecentWork::default() };
        }
        recent
    }

    fn save_chat(&mut self) {
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        if !self.ask.messages.iter().any(|(mine, _)| *mine) { return; }
        let Some(project) = self.ask.project.clone() else { return; };
        let id = self.ask.id.get_or_insert_with(crate::history::new_id).clone();
        let conversation = crate::history::Conversation {
            id, project, title: crate::history::title(&self.ask.messages),
            updated: crate::history::now(), messages: self.ask.messages.clone(),
        };
        let mut recent = self.recent_for(&device);
        crate::history::upsert(&mut recent.chats, conversation);
        crate::history::save(&device, &recent.chats);
    }

    fn open_saved_chat(&mut self, id: &str) {
        if self.ask.running { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        let saved = self.recent_for(&device).chats.iter().find(|chat| chat.id == id).cloned();
        if let Some(chat) = saved {
            self.ask = AskChat { messages: chat.messages, project: Some(chat.project),
                consented_project: self.ask.consented_project.take(), allow_extra_provider: self.ask.allow_extra_provider,
                turn: self.ask.turn + 1, generation: self.ask.generation + 1,
                id: Some(chat.id), ..AskChat::default() };
        }
    }

    fn forget_chat(&mut self, id: &str) {
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        let mut recent = self.recent_for(&device);
        recent.chats.retain(|chat| chat.id != id);
        crate::history::save(&device, &recent.chats);
        drop(recent);
        if self.ask.id.as_deref() == Some(id) { self.ask.id = None; }
    }

    /// Reopens a saved Codex conversation so the next message continues it.
    fn open_saved_code(&mut self, hwnd: Handle, id: &str) {
        if self.codex_open || self.editor_open || self.installing_components { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        let (Some(project), Some(folder)) = (self.selected_project(hwnd), self.selected_folder(hwnd)) else {
            self.status(hwnd, "Choose your project folder first: Setup & repair.");
            return;
        };
        if !["read", "write", "infer"].iter().all(|permission| project.permissions.contains(*permission)) { return; }
        if self.codex_consented_project.as_ref() != Some(&project.id) {
            self.status(hwnd, "Confirm the TTA Auto notice to continue this project.");
            return;
        }
        let session = self.recent_code(&device, &project.id, &folder).into_iter().find(|session| session.id == id);
        let Some(session) = session else { self.status(hwnd, "That coding conversation is no longer saved on this PC."); return; };
        let mut output = String::new();
        for (mine, text) in &session.transcript {
            crate::onboarding_ui::append(&mut output, &if *mine { format!("You: {text}") } else { text.clone() });
        }
        self.codex_chat = Some(CodexChat {
            project: project.id, folder, session: Some(session.id), output,
            sent_prompt: String::new(), restore_prompt: None,
        });
        self.status(hwnd, "Your earlier coding conversation is open. Send a message to continue it.");
    }

    fn recent_code(&self, device: &NativeDevice, project: &str, folder: &std::path::Path) -> Vec<crate::stock_codex::CodeSession> {
        let mut recent = self.recent_for(device);
        let key = (project.to_owned(), folder.to_owned());
        if recent.code_key.as_ref() != Some(&key) {
            recent.code = crate::stock_codex::recent_sessions(device, project, folder, 8);
            recent.code_key = Some(key);
        }
        recent.code.clone()
    }

    /// The Home page's "Pick up where you left off" lists.
    fn recent_json(&self, hwnd: Handle) -> serde_json::Value {
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return serde_json::json!(null) };
        let code = match (self.selected_project(hwnd), self.selected_folder(hwnd)) {
            (Some(project), Some(folder)) => self.recent_code(&device, &project.id, &folder),
            _ => Vec::new(),
        };
        let chats = self.recent_for(&device).chats.iter().take(8).map(|chat| serde_json::json!({
            "id": chat.id, "title": chat.title, "updated": chat.updated,
            "preview": chat.messages.iter().rev().find(|(mine, _)| !*mine).map(|(_, text)| text.chars().take(140).collect::<String>()),
            "count": chat.messages.len(),
        })).collect::<Vec<_>>();
        let code = code.iter().map(|session| serde_json::json!({
            "id": session.id, "title": session.title, "updated": session.updated,
            "preview": session.transcript.iter().rev().find(|(mine, _)| !*mine).map(|(_, text)| text.chars().take(140).collect::<String>()),
            "count": session.transcript.len(),
        })).collect::<Vec<_>>();
        serde_json::json!({ "chats": chats, "code": code, "saved": device.remembered(),
            "openChat": self.ask.id, "openCode": self.codex_chat.as_ref().and_then(|chat| chat.session.clone()) })
    }

    /// Runs Chat and Code end to end with this sign-in and opens the report.
    fn run_self_test(&mut self, hwnd: Handle) {
        if self.self_testing || self.codex_open { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else {
            self.status(hwnd, "Sign in before running the self-test.");
            return;
        };
        self.self_testing = true;
        self.status(hwnd, "Quick self-test started. It takes about a minute and uses about 3 TTA AI requests.");
        let tx = self.sender.clone();
        thread::spawn(move || {
            let progress = tx.clone();
            let report = crate::self_test::run(&device, false, |text| { let _ = progress.send(Event::SelfTestProgress(text.to_owned())); });
            let _ = tx.send(Event::SelfTestDone(report.summary(), report.path.clone()));
        });
    }
    /// The folder the Code tab is working in.
    fn code_folder(&self, hwnd: Handle) -> Option<PathBuf> {
        self.codex_chat.as_ref().map(|chat| chat.folder.clone()).or_else(|| self.selected_folder(hwnd))
    }
    fn web_pages(&self, folder: &std::path::Path) -> Vec<(String, u64)> {
        let mut cache = self.pages.borrow_mut();
        let fresh = cache.0 == folder && cache.1.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(2));
        if !fresh {
            *cache = (folder.to_path_buf(), Some(std::time::Instant::now()), crate::web_pages::find(folder));
        }
        cache.2.clone()
    }
    fn open_page(&mut self, hwnd: Handle, relative: &str) {
        let Some(page) = self.code_folder(hwnd).and_then(|folder| crate::web_pages::resolve(&folder, relative)) else {
            self.status(hwnd, "That page is no longer in your project folder.");
            return;
        };
        let opened = unsafe {
            ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(&page.display().to_string()).as_ptr(), null(), null(), 1)
        };
        if opened as usize <= 32 {
            self.status(hwnd, "Windows could not open the page in your browser.");
        }
    }
    fn open_project_folder(&mut self, hwnd: Handle) {
        match self.selected_folder(hwnd) {
            Some(folder) if folder.is_dir() => {
                if std::process::Command::new("explorer.exe").arg(&folder).spawn().is_err() {
                    self.status(hwnd, "Windows could not open the project folder.");
                }
            }
            _ => self.status(hwnd, "The project folder is missing. Choose Setup & repair."),
        }
    }
    fn show_folder(&self, hwnd: Handle) {
        let folder = self.selected_project(hwnd).and_then(|project| self.folder_for(&project.id));
        label(hwnd, 1003, &folder.map_or_else(
            || "No local coding folder selected".into(),
            |path| path.display().to_string(),
        ));
    }
    fn set_models(&mut self, hwnd: Handle, aliases: Vec<String>) {
        self.hosted_models = aliases;
        let combo = ctrl(hwnd, ID_MODEL);
        unsafe {
            SendMessageW(combo, 0x014b, 0, 0);
            SendMessageW(
                combo,
                0x0143,
                0,
                wide("Private local Qwen").as_ptr() as isize,
            );
            for alias in &self.hosted_models {
                SendMessageW(combo, 0x0143, 0, wide(if alias == coding::AUTO { coding::AUTO_LABEL } else { alias }).as_ptr() as isize);
            }
            // A hosted launch is an explicit session opt-in. Never replace the private selection.
            SendMessageW(combo, 0x014e, 0, 0);
        }
    }
    fn load_models(&mut self, hwnd: Handle) {
        let Some(project) = self.selected_project(hwnd) else {
            self.model_request += 1;
            self.loading_models = false;
            self.set_models(hwnd, vec![]);
            return;
        };
        let Some(device) = self.device.clone().filter(|_| self.verified) else {
            return;
        };
        self.model_project = Some(project.id.clone());
        self.set_models(hwnd, vec![]);
        self.loading_models = true;
        self.model_request += 1;
        let request = self.model_request;
        self.status(
            hwnd,
            "Checking the approved coding models for this workspace…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = coding::opencode_auto_choices(&device, &project.id);
            let _ = tx.send(Event::ModelOptions(request, project.id, result));
        });
    }
    fn open_workspace(&mut self, hwnd: Handle) {
        let Some(device) = self
            .device
            .as_ref()
            .filter(|_| self.verified)
        else {
            return;
        };
        let url = match device.role() {
            identity::Role::Staff => "https://pilot.thetechacademy.net/ct183/workspace",
            identity::Role::Student => "https://pilot.thetechacademy.net/ct183/student/workspace",
        };
        if let Err(error) = browser(url) {
            self.status(hwnd, &error);
        }
    }
    fn load_catalogue(&mut self, hwnd: Handle) {
        self.busy = true;
        self.status(hwnd, "Checking the school’s approved catalogue…");
        self.redraw(hwnd);
        let (tx, device) = (self.sender.clone(), self.device.clone());
        let member_state = self.library.clone();
        thread::spawn(move || {
            let result = (|| {
                let signed = device.is_some();
                let (store, projects) = match device.as_ref() {
                    Some(device) => (library::store_entries(device)?, account_projects(device)?),
                    None => (library::entries()?, vec![]),
                };
                let mut members = HashSet::new();
                let entries = store.into_iter().map(|app| {
                    let prior = member_state.as_ref().and_then(|state| state.path(&app));
                    let status = match prior {
                        Some(path) => {
                            members.insert(app.id.clone());
                            library::status_for_path(&app, Some(path))
                        }
                        None if signed => library::app_status(&app),
                        None => AppStatus::default(),
                    };
                    (app, status)
                }).collect();
                let profile = device.as_ref().and_then(|device| device.profile().ok());
                Ok((entries, members, projects, profile))
            })();
            let _ = tx.send(Event::Catalogue(device, result));
        });
    }
    fn sign_in(&mut self, hwnd: Handle, restore: bool) {
        if self.busy || self.editor_open || self.codex_open || self.device.is_some() {
            return;
        }
        let remember =
            !self.shared_only && unsafe { SendMessageW(ctrl(hwnd, ID_REMEMBER), 0xf0, 0, 0) } == 1;
        self.busy = true;
        self.status(
            hwnd,
            if restore {
                "Checking for a saved private approval…"
            } else {
                "Complete school Google sign-in in your browser."
            },
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = (|| {
                let identity = if restore {
                    // Code history left by a shared-PC session that never signed out.
                    crate::stock_codex::forget_shared_sessions();
                    identity::restore()?
                } else {
                    Some(identity::sign_in(remember, browser)?)
                };
                let Some(identity) = identity else {
                    return Ok(None);
                };
                match coding::projects(&identity) {
                    Ok(projects) => {
                        let library = LibraryState::open(&identity)?;
                        Ok(Some((identity, library, projects)))
                    }
                    Err(error) => {
                        if !identity.remembered() {
                            let _ = identity::sign_out(&identity);
                        }
                        Err(error)
                    }
                }
            })();
            let _ = tx.send(Event::SignedIn(result));
        });
    }
    fn sign_out(&mut self, hwnd: Handle) {
        if self.codex_open { return; }
        let Some(device) = self.device.clone() else {
            return;
        };
        if ask(
            hwnd,
            "Sign out",
            "End this Classroom session on this PC? Google browser sign-in is separate.",
            0x124,
        ) != 6
        {
            return;
        }
        self.codex_chat = None;
        label(hwnd, ID_CODEX_PROMPT, "");
        label(hwnd, ID_CODEX_OUTPUT, "");
        self.busy = true;
        self.status(hwnd, "Revoking the Classroom session…");
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = identity::sign_out(&device);
            let _ = tx.send(Event::SignedOut(result));
        });
    }
    fn start_action(&mut self, hwnd: Handle, app: Listing, action: AppAction) {
        if matches!(action, AppAction::Open | AppAction::Coding) && library::app_icon_key(&app) == "codex" {
            self.open_codex(hwnd);
            return;
        }
        let Some(device) = self
            .device
            .clone()
            .filter(|_| self.verified && self.approved)
        else {
            return;
        };
        self.selected_app = Some(app.id.clone());
        self.busy = true;
        self.status(
            hwnd,
            "Confirming the enrolled account and current app catalogue…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        let prior = self.library.as_ref().and_then(|state| state.path(&app))
            .or_else(|| self.entries.iter().find(|(entry, _)| entry.id == app.id)
                .and_then(|(_, status)| status.path.clone()));
        thread::spawn(move || {
            let result = (|| {
                let projects = account_projects(&device)?;
                let app = library::refresh_store_listing(&device, &app)?;
                let status = if let Some(path) = prior.and_then(|prior| library::safe_executable(&app, &prior).ok()) {
                    library::status_for_path(&app, Some(path))
                } else { library::app_status(&app) };
                Ok((app, status, projects, action))
            })();
            let _ = tx.send(Event::AppReady(device, result));
        });
    }
    fn setup(&mut self, hwnd: Handle, app: Listing) {
        if self.installing.is_some() { return; }
        let Some(device) = self.device.clone() else { return; };
        self.installing = Some(app.id.clone());
        self.status(hwnd, &format!("Preparing to install {}…", app.title));
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = (|| {
                let verified = library::refresh_store_listing(&device, &app)?;
                library::install_windows_app(&verified, |phase| {
                    let _ = tx.send(Event::SetupPhase(device.clone(), phase));
                }, || device.active())
            })();
            let _ = tx.send(Event::SetupDone(device, app, result));
        });
    }
    fn add_app(&mut self, hwnd: Handle, app: &Listing, found: Option<PathBuf>) {
        let Some(path) = found.or_else(|| pick_application(hwnd)) else { return; };
        let result = (|| {
            let path = library::safe_executable(app, &path)?;
            if ask(hwnd, &format!("Add {} to Library", app.title),
                &format!("Add this installed application?

{}", path.display()), 0x124) != 6 {
                return Ok(false);
            }
            self.remember_app(app, library::status_for_path(app, Some(path)))?;
            Ok::<_, String>(true)
        })();
        match result {
            Ok(true) => {
                self.choose_tab(hwnd, LibraryTab::Library);
                self.status(hwnd, &format!("{} added to your Library.", app.title));
            }
            Ok(false) => {}
            Err(error) => self.status(hwnd, &error),
        }
    }
    fn show_details(hwnd: Handle, app: &Listing, status: &AppStatus) {
        let installed = status.installed_version.as_deref().unwrap_or(if status.path.is_some() { "Unknown version" } else { "Not detected" });
        let published = status.latest_version.as_deref().unwrap_or("Unknown");
        ask(hwnd, &app.title, &format!("{}

Installed: {installed}
Published: {published}

Publisher
{}", app.description, app.publisher_url), 0x40);
    }
    fn open(&mut self, hwnd: Handle, app: Listing, path: Option<PathBuf>, coding: bool) {
        if coding && (self.editor_open || self.codex_open) {
            self.status(hwnd, "Return to the current OpenCode window, or close it to open another.");
            return;
        }
        let discovered = path.is_some();
        if path.is_none() {
            match ask(hwnd,&app.title,
                "No installed app was found. Yes: choose an executable on this PC. No: see installation options.",
                0x123) {
                6 => {}
                7 => { self.setup(hwnd,app); return; }
                _ => return,
            }
        }
        let Some(path) = path.or_else(|| pick_application(hwnd)) else {
            return;
        };
        let path = match library::safe_executable(&app, &path) {
            Ok(path) => path,
            Err(error) => {
                self.status(hwnd, &error);
                return;
            }
        };
        let approved = app.id == "opencode" || discovered && library::verified_direct_open(&app, &path);
        if !approved && ask(
            hwnd,
            &format!("Open {}", app.title),
            &format!("Open this local application?\n\n{}", path.display()),
            0x124,
        ) != 6
        {
            return;
        }
        if !coding {
            match library::open_program(&app, &path) {
                Ok(()) => {
                    if let Some(entry) = self.entries.iter_mut().find(|(entry, _)| entry.id == app.id) {
                        entry.1 = library::status_for_path(&app, Some(path));
                    }
                    self.status(hwnd, &format!("Opened {}.", app.title));
                }
                Err(error) => self.status(hwnd, &error),
            }
            return;
        }
        if let Err(error) = library::check_coding_editor(&path) {
            self.status(hwnd, &error);
            return;
        }
        let Some(project) = self.selected_project(hwnd) else {
            self.status(
                hwnd,
                "Choose an approved workspace before opening OpenCode.",
            );
            return;
        };
        let Some(device) = self.device.clone() else {
            return;
        };
        let remembered = coding::remembered_folder(&device, &project.id).ok().flatten();
        let Some(folder) = self.folder_for(&project.id).or(remembered) else {
            self.status(
                hwnd,
                "Choose a local coding folder first. Nothing was sent to staging.",
            );
            return;
        };
        label(hwnd, 1003, &folder.display().to_string());
        self.folder = Some((project.id.clone(), folder.clone()));
        let index = unsafe { SendMessageW(ctrl(hwnd, ID_MODEL), 0x0147, 0, 0) };
        let mut model = None;
        if index > 0 && self.model_project.as_deref() == Some(project.id.as_str()) {
            let Some(alias) = self.hosted_models.get(index as usize - 1) else {
                return;
            };
            if self.web.is_some() {
                // The page shows its own notice and sends opencode-consent just before this launch.
                if self.hosted_launch_consent.take().as_ref() != Some(&project.id) {
                    self.status(hwnd, "Confirm the hosted AI notice to open OpenCode with this model.");
                    return;
                }
            } else {
                let prompt = "Allow TTA Auto to send project prompts and relevant tool output to providers already approved for this workspace?";
                if ask(hwnd, "Confirm hosted AI", &prompt, 0x124) != 6 {
                    return;
                }
            }
            model = Some(alias.clone());
        }
        // Hosted consent applies only to this launch; a new session defaults to private.
        self.hosted_launch_consent = None;
        unsafe { SendMessageW(ctrl(hwnd, ID_MODEL), 0x014e, 0, 0); }
        self.busy = true;
        self.status(
            hwnd,
            "Starting OpenCode in your selected folder…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let mut started = false;
            let result = coding::launch_project(&device, project, folder, path, model.as_deref(), || {
                started = true;
                let _ = tx.send(Event::EditorStarted);
            });
            let _ = tx.send(Event::Finished(result, started));
        });
    }
    fn review_stage(&mut self, hwnd: Handle) {
        let (Some(device), Some(project)) = (self.device.clone(), self.selected_project(hwnd)) else { return; };
        let Some(folder) = self.folder_for(&project.id) else { return; };
        if !self.verified || !project.permissions.contains("write") {
            return;
        }
        self.busy = true;
        self.status(
            hwnd,
            "Checking which local files would go to private staging…",
        );
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = coding::plan_stage(&device, &project.id, &folder)
                .map(|plan| (project.id, folder, plan));
            let _ = tx.send(Event::StagePlan(result));
        });
    }
    fn submit_stage(&mut self, hwnd: Handle, id: String, folder: PathBuf, plan: coding::StagePlan) {
        if plan.files.is_empty() {
            self.status(hwnd, "No local files changed. Nothing was uploaded.");
            return;
        }
        let files = plan.files.join("\n");
        if files.len() > 10_000 {
            self.status(
                hwnd,
                "Too many paths to review in this window. Use a smaller staging change.",
            );
            return;
        }
        let confirmation=format!("Upload these paths from your local folder to the private staging workspace {id}?\n\n{files}");
        if ask(hwnd, "Review staging files", &confirmation, 0x124) != 6 {
            return;
        }
        let Some(device) = self.device.clone() else {
            return;
        };
        self.busy = true;
        self.status(hwnd, "Uploading the confirmed paths to private staging…");
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = coding::stage_project(&device, &id, &folder, plan);
            let _ = tx.send(Event::Staged(result));
        });
    }
    fn redraw_native_codex(&self, hwnd: Handle) {
        let chat = self.codex_chat.as_ref().filter(|_| self.web.is_none());
        for id in [ID_CODEX_OUTPUT, ID_CODEX_PROMPT, ID_CODEX_SEND, ID_CODEX_CLOSE] {
            show(hwnd, id, chat.is_some());
            enable(hwnd, id, id == ID_CODEX_OUTPUT || !self.codex_open);
        }
        let steps = self.setup_steps(hwnd);
        let count = steps.iter().filter(|step| **step).count();
        label(hwnd, ID_SETUP_COUNT, &format!("{count} of 5 steps complete · {}", crate::onboarding_ui::setup_next(steps)));
        unsafe { SendMessageW(ctrl(hwnd, ID_SETUP_BAR), 0x0402, count, 0); } // PBM_SETPOS
        let Some(chat) = chat else { return; };
        for slot in 0..6 {
            for base in [FIRST_OPEN, FIRST_GET, FIRST_DETAILS, FIRST_UPDATE, 200, 210, 220] {
                show(hwnd, base + slot, false);
            }
        }
        show(hwnd, 1010, false);
        let output = format!("{} · {}\r\n\r\n{}", chat.project, chat.folder.display(),
            chat.output.replace('\n', "\r\n"));
        label(hwnd, ID_CODEX_OUTPUT, &output);
        const EM_SETSEL: u32 = 0x00b1;
        const EM_SCROLLCARET: u32 = 0x00b7;
        unsafe {
            let end = output.encode_utf16().count();
            SendMessageW(ctrl(hwnd, ID_CODEX_OUTPUT), EM_SETSEL, end, end as isize);
            SendMessageW(ctrl(hwnd, ID_CODEX_OUTPUT), EM_SCROLLCARET, 0, 0);
        }
    }

    fn setup_steps(&self, hwnd: Handle) -> [bool; 5] {
        let signed = self.device.as_ref().is_some_and(|device| device.active()) && self.verified;
        let project = self.selected_project(hwnd).filter(|project| {
            self.approved && ["read", "write", "infer"].iter().all(|permission| project.permissions.contains(*permission))
        });
        [signed, self.components_ready, project.is_some(),
            project.as_ref().is_some_and(|project| self.folder_for(&project.id).is_some()),
            self.codex_chat.is_some()]
    }

    fn install_codex(&mut self, hwnd: Handle) {
        if self.installing_components || self.codex_open { return; }
        self.installing_components = true;
        self.component_progress = "Checking Codex CLI requirements…".into();
        self.redraw(hwnd);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let result = crate::components::install_codex_cli(|progress| {
                let _ = tx.send(Event::ComponentProgress(crate::onboarding_ui::component_progress(progress)));
            });
            let _ = tx.send(Event::ComponentsFinished(result));
        });
    }

    fn open_codex(&mut self, hwnd: Handle) {
        let access = crate::stock_codex::device_access(self.device.as_deref());
        if access != crate::stock_codex::Access::Ready {
            self.status(hwnd, access.message());
            return;
        }
        if self.codex_open || self.editor_open || self.installing_components { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        let Some(project) = self.selected_project(hwnd).filter(|project| {
            ["read", "write", "infer"].iter().all(|permission| project.permissions.contains(*permission))
        }) else {
            self.status(hwnd, "Choose an approved coding workspace. Ask your pilot administrator if none are listed.");
            return;
        };
        let Some(folder) = self.folder_for(&project.id)
            .or_else(|| coding::remembered_folder(&device, &project.id).ok().flatten()) else {
            self.status(hwnd, "Choose the local folder for this workspace first.");
            return;
        };
        if self.codex_chat.as_ref().is_some_and(|chat| chat.project == project.id && chat.folder == folder) {
            self.status(hwnd, "Your coding session is open below.");
            return;
        }
        if !crate::components::codex_cli_available() {
            self.status(hwnd, "Codex CLI setup is incomplete. Choose Install / update Codex CLI.");
            return;
        }
        let disclosure = crate::onboarding_ui::AUTO_CODE_NOTICE;
        if self.codex_consented_project.as_ref() != Some(&project.id) {
            // The web interface shows its own notice and sends scoped consent first.
            if self.web.is_some() || ask(hwnd, "Open Codex with TTA Auto", disclosure, 0x124) != 6 {
                self.status(hwnd, "Confirm the TTA Auto notice to start Codex.");
                return;
            }
            self.codex_consented_project = Some(project.id.clone());
            self.codex_allow_extra_provider = false;
        }
        self.folder = Some((project.id.clone(), folder.clone()));
        self.show_folder(hwnd);
        self.codex_chat = Some(CodexChat {
            project: project.id, folder, session: None, output: String::new(),
            sent_prompt: String::new(), restore_prompt: None,
        });
        self.status(hwnd, "Your local coding session is open. Classroom checks model access when you send.");
    }

    fn coding_prompt(&mut self, hwnd: Handle, prompt: String) {
        let prompt = prompt.trim();
        if self.codex_open || self.editor_open || self.installing_components
            || prompt.is_empty() || prompt.len() > crate::onboarding_ui::MAX_PROMPT_BYTES { return; }
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return; };
        let Some(selected) = self.selected_project(hwnd) else { return; };
        let folder = self.selected_folder(hwnd);
        let Some(chat) = self.codex_chat.as_mut() else { return; };
        if selected.id != chat.project || folder.as_ref() != Some(&chat.folder)
            || self.codex_consented_project.as_ref() != Some(&chat.project) { return; }
        chat.sent_prompt = prompt.to_owned();
        chat.restore_prompt = None;
        crate::onboarding_ui::append(&mut chat.output, &format!("You: {prompt}"));
        let (project, folder, session) = (chat.project.clone(), chat.folder.clone(), chat.session.clone());
        let allow_extra_provider = self.codex_allow_extra_provider;
        self.codex_open = true;
        self.status(hwnd, "Codex is working in your selected local folder…");
        self.code_changes.clear();
        let tx = self.sender.clone();
        let prompt = prompt.to_owned();
        let store = crate::identity::storage_root().ok().map(|root| root.join("code-snapshots")
            .join(short_hash(&folder.display().to_string())));
        thread::spawn(move || {
            if let Some(store) = store {
                let _ = tx.send(Event::CodeSnapshot(crate::changes::Snapshot::take(&folder, &store)));
            }
            let result = crate::stock_codex::run_turn(
                &device, &project, &folder, &prompt, session.as_deref(), device.role() == Role::Staff, allow_extra_provider,
                |event| { let _ = tx.send(Event::CodexEvent(event)); },
            );
            let _ = tx.send(Event::CodexFinished(result));
        });
    }

    fn web_render(&self, hwnd: Handle) {
        let Some(web) = &self.web else { return; };
        let signed = self.device.as_ref().is_some_and(|device| device.active());
        let approved = signed && self.approved && self.verified;
        let can_apps = approved && !self.busy;
        let selected = self.selected_project(hwnd);
        let selected_id = selected.as_ref().map(|project| project.id.as_str());
        let chat_matches_project = self.ask.project.as_deref().is_none_or(|owner| Some(owner) == selected_id);
        let controls = [
            ("sign-in", ID_SIGN_IN), ("sign-out", ID_SIGN_OUT), ("refresh", ID_REFRESH),
            ("folder", ID_FOLDER), ("stage", ID_STAGE), ("workspace", ID_WORKSPACE),
            ("opencode", ID_CODING), ("codex", ID_CODEX_ACCESS),
        ].into_iter().map(|(action, id)| {
            let enabled = unsafe { IsWindowEnabled(ctrl(hwnd, id)) != 0 };
            let allowed = match action {
                "sign-in" => enabled && self.device.is_none(),
                "sign-out" | "refresh" => enabled && self.device.is_some(),
                "folder" | "opencode" | "codex" => enabled && approved && selected.is_some()
                    && (!(action == "opencode" || action == "codex") || !(self.editor_open || self.codex_open)),
                _ => enabled && approved,
            };
            (action, allowed)
        }).chain([("changelog", true), ("help", true),
            ("setup", approved && !self.busy && !self.codex_open && !self.editor_open
                && !self.installing_components && !self.setup_running),
            ("open-folder", approved && selected.as_ref().is_some_and(|project| self.folder_for(&project.id).is_some())),
            ("run-project", approved && selected.as_ref().is_some_and(|project| self.folder_for(&project.id).is_some())),
            ("coding-prompt", approved && self.components_ready && !self.codex_open && !self.editor_open
                && !self.installing_components
                && selected.as_ref().is_some_and(|project| self.folder_for(&project.id).is_some())),
            ("chat-prompt", approved && !self.ask.running && chat_matches_project
                && selected.as_ref().is_some_and(Project::permits_inference)),
            ("chat-clear", approved && !self.ask.running && (!self.ask.messages.is_empty() || !self.ask.files.is_empty())),
            ("install-codex", !self.installing_components && !self.codex_open),
            ("close-codex", !self.codex_open && self.codex_chat.is_some()),
            ("chat-attach", approved && !self.ask.running && chat_matches_project && selected.as_ref().is_some_and(Project::permits_inference)),
            ("chat-retry", approved && !self.ask.running && chat_matches_project && self.ask.messages.iter().any(|(mine, _)| *mine)),
            ("chat-edit", approved && !self.ask.running && self.ask.messages.iter().any(|(mine, _)| *mine)),
            ("chat-stop", approved && self.ask.running),
            ("code-stop", approved && self.codex_open),
            ("code-attach", approved && !self.codex_open
                && selected.as_ref().is_some_and(|project| self.folder_for(&project.id).is_some())),
            ("undo-changes", approved && !self.codex_open && !self.code_changes.is_empty()
                && self.code_snapshot.as_ref().is_some_and(|snapshot| snapshot.can_undo())),
            ("clear-changes", true),
            ("open-update", self.update.is_some()),
            ("open-diagnostics", true),
            ("report-problem", true),
            ("run-self-test", approved && !self.self_testing && !self.codex_open && self.components_ready),
        ]).collect::<std::collections::BTreeMap<_, _>>();
        let apps = if approved {
            self.entries.iter().map(|(app, status)| {
                let key = library::app_icon_key(app);
                serde_json::json!({
                    "id": app.id, "name": app.title,
                    "description": if key == "codex" { "Coding assistant, built into Classroom" } else { app.description.as_str() },
                    "icon": crate::app_icons::png(key).map(|_| key), "member": self.is_member(app),
                    "installed": status.path.is_some(), "version": status.installed_version,
                    "latest": status.latest_version, "update": status.update_available,
                    "web": library::is_web_app(app),
                    // Classroom installs and runs the Codex CLI itself (Code tab).
                    "builtIn": key == "codex",
                })
            }).collect::<Vec<_>>()
        } else { Vec::new() };
        let projects = if approved { self.projects.iter().map(|project| &project.id).collect::<Vec<_>>() }
            else { Vec::new() };
        let models = if approved { ["Private local Qwen"].into_iter()
            .chain(self.hosted_models.iter().map(|alias| if alias == coding::AUTO { coding::AUTO_LABEL } else { alias.as_str() })).collect::<Vec<_>>() }
            else { Vec::new() };
        let model_index = unsafe { SendMessageW(ctrl(hwnd, ID_MODEL), 0x0147, 0, 0) };
        let selected_model = usize::try_from(model_index).ok().and_then(|index| models.get(index));
        let account = self.device.as_ref().filter(|device| device.active() && self.verified);
        let role = account.map(|device| match device.role() {
            identity::Role::Staff => "Staff",
            identity::Role::Student => "Student",
        });
        let account_name = self.profile.as_ref().and_then(|profile| profile.display_name.as_deref());
        let account_mode = account.zip(role).map(|(device, role)| {
            format!("{role} · {}", if device.remembered() { "Private PC" } else { "Shared session" })
        });
        let can_review_stage = approved && selected.as_ref().is_some_and(|project| project.permissions.contains("write"));
        let setup = self.setup_steps(hwnd);
        let state = serde_json::json!({
            "setup": crate::onboarding_ui::SETUP_LABELS.into_iter().zip(setup)
                .map(|(name, complete)| serde_json::json!({"name": name, "complete": complete})).collect::<Vec<_>>(),
            "setupNext": crate::onboarding_ui::setup_next(setup),
            "version": crate::VERSION, "signedIn": self.device.is_some(), "sharedOnly": self.shared_only,
            "status": control_text(hwnd, 1004), "account": if signed { control_text(hwnd, 1000) } else { "Signed out".into() },
            "accountName": if account.is_some() { account_name.or(role) } else { None }, "accountMode": account_mode,
            "studentId": if role == Some("Student") { self.profile.as_ref().and_then(|profile| profile.student_id.as_deref()) } else { None },
            "canReviewStage": can_review_stage, "hasWorkspace": approved && !projects.is_empty(),
            "folder": if approved { selected.as_ref().and_then(|project| self.folder_for(&project.id))
                .map(|folder| folder.display().to_string()).unwrap_or_default() } else { String::new() },
            "defaultFolder": if approved { selected.as_ref().map(|project| default_project_folder(&project.id).display().to_string()) } else { None },
            "ready": {"tools": self.components_ready, "project": setup[2], "folder": setup[3]},
            "setupRunning": self.setup_running,
            "recent": if approved { self.recent_json(hwnd) } else { serde_json::json!(null) },
            "theme": match account { Some(device) => self.cached_account_theme(device), None => self.theme.clone() },
            "role": role.map(str::to_ascii_lowercase),
            "chatConsented": selected_id.is_some() && self.ask.consented_project.as_deref() == selected_id,
            "codexConsented": selected_id.is_some() && self.codex_consented_project.as_deref() == selected_id,
            "chatMatchesProject": chat_matches_project,
            "chat": if approved { Some(serde_json::json!({
                "messages": self.ask.messages.iter().map(|(user, text)| serde_json::json!({"me": user, "text": text})).collect::<Vec<_>>(),
                "partial": self.ask.partial, "running": self.ask.running, "generation": self.ask.generation,
                "retryUntilMs": self.ask.retry_until.map(|until| {
                    let now = std::time::SystemTime::now();
                    let remaining = until.saturating_duration_since(std::time::Instant::now());
                    (now + remaining).duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
                }),
                "files": self.ask.files.iter().map(|(name, text)| serde_json::json!({"name": name, "size": text.len()})).collect::<Vec<_>>(),
            })) } else { None },
            "changes": if approved { serde_json::json!({"files": self.code_changes,
                "canUndo": self.code_snapshot.as_ref().is_some_and(|snapshot| snapshot.can_undo())}) } else { serde_json::json!(null) },
            "attached": {"files": self.code_attached, "counter": self.attach_counter},
            "update": self.update.as_ref().map(|(version, _)| version),
            "setupStatus": if self.installing_components { self.component_progress.clone() } else { self.setup_status.clone() },
            "apps": apps, "controls": controls, "editorOpen": self.editor_open, "canApps": can_apps, "installing": self.installing,
            "projects": projects, "selectedProject": if approved { selected_id } else { None },
            "models": models, "selectedModel": selected_model, "canSelectProject": can_apps,
            "componentProgress": self.component_progress,
            "codex": if approved { self.codex_chat.as_ref().filter(|chat| Some(chat.project.as_str()) == selected_id
                && self.selected_folder(hwnd).as_ref() == Some(&chat.folder)).map(|chat| serde_json::json!({
                "folder": chat.folder.display().to_string(), "output": chat.output, "running": self.codex_open,
                "restorePrompt": chat.restore_prompt, "preparing": chat.session.is_none(),
            })) } else { None },
            "reportInbox": self.report_inbox,
            "ownKeys": if role == Some("Staff") { Some(crate::own_keys::status()) } else { None },
            "recentProjects": if approved { crate::projects::recent() } else { Vec::new() },
            "projectBusy": self.project_busy,
            "usage": if approved { self.usage.clone() } else { None },
            "pages": if approved { self.code_folder(hwnd).filter(|folder| folder.is_dir())
                .map(|folder| self.web_pages(&folder)).unwrap_or_default().into_iter()
                .map(|(path, updated)| serde_json::json!({"path": path, "updated": updated})).collect::<Vec<_>>() } else { Vec::new() },
            "canSelectModel": can_apps && !self.loading_models && !self.hosted_models.is_empty(),
        });
        web.render(&state);
    }

    fn web_progress(&mut self, hwnd: Handle) {
        let Some(web) = &self.web else { return; };
        for command in web.take_commands() {
            use web::Command::*;
            match command {
                Ready => {
                    self.web_ready = true;
                    let tx = self.sender.clone();
                    thread::spawn(move || { let _ = tx.send(Event::ReportInbox(crate::stock_codex::report_inbox_live())); });
                    if !self.smoke {
                        let tx = self.sender.clone();
                        thread::spawn(move || {
                            if let Some((version, page)) = crate::update_check::check() { let _ = tx.send(Event::UpdateAvailable(version, page)); }
                        });
                    }
                    self.refresh_usage();
                    if let Some(web) = &self.web { web.invalidate(); }
                    if self.smoke {
                        self.web_render(hwnd);
                        if let Some(web) = &self.web { web.smoke_click(); }
                    }
                }
                SignIn(false) if self.smoke => self.smoke_complete = true,
                _ if self.smoke => {}
                Changelog => { ask(hwnd, &format!("The Tech Academy AI Portal {}", crate::VERSION), crate::CHANGELOG, 0x40); }
                Help => {
                    if let Err(error) = browser("https://pilot.thetechacademy.net/ct183/desktop/") {
                        self.status(hwnd, &error);
                    }
                }
                Theme(theme) => if valid_theme(&theme) {
                    let owner = self.device.as_ref().filter(|device| device.active() && self.verified)
                        .map(|device| format!("{}-{}", device.role().name(), device.seat()));
                    save_theme(owner.as_deref(), &theme);
                    match owner { Some(owner) => *self.account_look.borrow_mut() = Some((owner, theme)), None => self.theme = theme }
                },
                _ if self.busy => {}
                SignIn(remember) => {
                    unsafe { SendMessageW(ctrl(hwnd, ID_REMEMBER), 0xf1, remember as usize, 0); }
                    self.sign_in(hwnd, false);
                }
                SignOut => self.sign_out(hwnd),
                Refresh if self.installing.is_none() && self.device.is_some() => self.load_catalogue(hwnd),
                InstallCodex => self.install_codex(hwnd),
                _ if !self.verified || !self.approved || !self.device.as_ref().is_some_and(|device| device.active()) => {}
                Project(id) => {
                    let position = if id.is_empty() {
                        Some(usize::MAX) // CB_SETCURSEL -1 deselects the workspace.
                    } else {
                        self.projects.iter().position(|project| project.id == id)
                    };
                    if let Some(index) = position {
                        unsafe { SendMessageW(ctrl(hwnd, ID_COMBO), 0x014e, index, 0); }
                        self.show_folder(hwnd);
                        self.restore_folder(hwnd);
                        self.load_models(hwnd);
                    }
                }
                Model(alias) if !self.loading_models => {
                    let index = if alias == "Private local Qwen" {
                        Some(0)
                    } else {
                        let alias = if alias == coding::AUTO_LABEL { coding::AUTO } else { &alias };
                        self.hosted_models.iter().position(|model| model == alias).map(|index| index + 1)
                    };
                    if let Some(index) = index { unsafe { SendMessageW(ctrl(hwnd, ID_MODEL), 0x014e, index, 0); } }
                }
                Folder => self.choose_folder(hwnd),
                Stage => self.review_stage(hwnd),
                Workspace => self.open_workspace(hwnd),
                Codex => self.open_codex(hwnd),
                Setup => self.run_setup(hwnd),
                ChatConsent(allow_extra_provider) => {
                    self.ask.consented_project = self.selected_project(hwnd).map(|project| project.id);
                    self.ask.allow_extra_provider = allow_extra_provider;
                }
                CodexConsent(allow_extra_provider) => {
                    self.codex_consented_project = self.selected_project(hwnd).map(|project| project.id);
                    self.codex_allow_extra_provider = allow_extra_provider;
                }
                ChatPrompt(prompt) => self.ask_prompt(hwnd, prompt),
                OpencodeConsent => self.hosted_launch_consent = self.selected_project(hwnd).map(|project| project.id),
                OpenChat(id) => self.open_saved_chat(&id),
                ForgetChat(id) if !self.ask.running => self.forget_chat(&id),
                OpenCodeSession(id) => self.open_saved_code(hwnd, &id),
                ChatClear if !self.ask.running => self.ask = AskChat { turn: self.ask.turn + 1, generation: self.ask.generation + 1,
                    consented_project: self.ask.consented_project.take(), allow_extra_provider: self.ask.allow_extra_provider,
                    ..AskChat::default() },
                ChatStop if self.ask.running => {
                    // Later events for this turn are ignored; what arrived so far is kept.
                    self.ask.turn += 1;
                    self.ask.running = false;
                    let answer = std::mem::take(&mut self.ask.partial);
                    self.ask.messages.push((false, if answer.trim().is_empty() { "*(You stopped this answer. Click Retry to ask again.)*".into() }
                        else { format!("{answer}\n\n*(Stopped.)*") }));
                    self.save_chat();
                }
                ChatRetry if !self.ask.running && crate::stock_codex::chat_retry_seconds(self.ask.retry_until) == 0
                    && self.selected_project(hwnd).is_some_and(|project| self.ask.project.as_ref() == Some(&project.id)) => {
                    if let Some(at) = self.ask.messages.iter().rposition(|(mine, _)| *mine) {
                        let (_, question) = self.ask.messages[at].clone();
                        self.ask.messages.truncate(at);
                        self.ask_prompt(hwnd, question);
                    }
                }
                ChatEdit if !self.ask.running => {
                    // The page has already put the question back in the box.
                    if let Some(at) = self.ask.messages.iter().rposition(|(mine, _)| *mine) {
                        self.ask.messages.truncate(at);
                        self.save_chat();
                    }
                }
                ChatAttach if !self.ask.running => self.attach_to_chat(hwnd),
                ChatDetach(index) if index < self.ask.files.len() => { self.ask.files.remove(index); }
                CodeStop if self.codex_open => {
                    crate::stock_codex::stop_code();
                    self.status(hwnd, "Stopping the assistant…");
                }
                CodeAttach if !self.codex_open => self.attach_to_code(hwnd),
                UndoChanges if !self.codex_open => {
                    if let Some(snapshot) = &self.code_snapshot {
                        match snapshot.undo() {
                            Ok(count) => {
                                self.code_changes.clear();
                                self.status(hwnd, &format!("Undone: {count} file{} put back as before the last request.", if count == 1 { "" } else { "s" }));
                            }
                            Err(error) => self.status(hwnd, &error),
                        }
                    }
                }
                ClearChanges => self.code_changes.clear(),
                OpenUpdate => {
                    let page = self.update.as_ref().map_or(crate::update_check::RELEASE_PAGE.to_owned(), |(_, page)| page.clone());
                    let _ = std::process::Command::new("explorer.exe").arg(page).spawn();
                }
                OpenFolder => self.open_project_folder(hwnd),
                OpenPage(page) => self.open_page(hwnd, &page),
                RunSelfTest => self.run_self_test(hwnd),
                ProblemSnapshot => self.snapshot = crate::feedback::capture(hwnd),
                ReportProblem(report) => {
                    let picture = if report.picture { self.snapshot.take() } else { None };
                    self.snapshot = None;
                    let role = match self.device.as_ref().map(|device| device.role()) {
                        Some(Role::Staff) => "Staff",
                        Some(_) => "Student",
                        None => "Signed out",
                    };
                    match crate::feedback::save(&report.text, role, picture.as_deref()) {
                        Ok(folder) => {
                            let sending = report.send && self.report_inbox;
                            let project = self.selected_project(hwnd).map(|project| project.id);
                            match (sending, self.device.clone(), project) {
                                (true, Some(device), Some(project)) => {
                                    self.status(hwnd, "Problem report saved on this PC. Sending it to the TTA team…");
                                    let body = crate::feedback::upload_body(&folder, role, &report.text);
                                    let tx = self.sender.clone();
                                    thread::spawn(move || {
                                        let _ = tx.send(Event::ReportSent(crate::stock_codex::send_report(&device, &project, body)));
                                    });
                                }
                                (true, _, _) => self.status(hwnd, "Problem report saved on this PC. Sign in and choose a project to send reports to TTA."),
                                _ => self.status(hwnd, "Problem report saved on this PC. Nothing was sent anywhere."),
                            }
                            let _ = std::process::Command::new("explorer.exe").arg(&folder).spawn();
                        }
                        Err(error) => self.status(hwnd, &error),
                    }
                }
                OwnKeySave(input) => match (self.device.as_ref().map(|device| device.role()), crate::own_keys::Provider::parse(&input.provider)) {
                    (Some(Role::Staff), Some(provider)) => {
                        self.status(hwnd, &format!("Checking your {} key with the provider…", provider.label()));
                        let tx = self.sender.clone();
                        thread::spawn(move || {
                            let _ = tx.send(Event::OwnKeySaved(provider.label(), crate::own_keys::save(provider, &input.key)));
                        });
                    }
                    _ => self.status(hwnd, "Own API keys are available to signed-in staff only."),
                },
                OwnKeyRemove(name) => match crate::own_keys::Provider::parse(&name).map(crate::own_keys::remove) {
                    Some(Ok(())) => { self.codex_consented_project = None; self.status(hwnd, "Key removed from this PC. Code uses the TTA allowance."); self.web_render(hwnd); }
                    Some(Err(error)) => self.status(hwnd, &error),
                    None => {}
                },
                OwnKeyUse(name) if !self.codex_open && self.device.as_ref().is_some_and(|device| device.role() == Role::Staff) => {
                    match crate::own_keys::choose(&name) {
                        Ok(()) => {
                            self.codex_consented_project = None;
                            self.status(hwnd, if name == "tta" { "Code now uses the TTA allowance." } else { "Code now uses your own API key." });
                            self.web_render(hwnd);
                        }
                        Err(error) => self.status(hwnd, &error),
                    }
                }
                RunProject => self.run_project(hwnd),
                CloneRepo(link) if !self.project_busy && !self.codex_open => match self.selected_project(hwnd) {
                    Some(project) => {
                        self.project_busy = true;
                        self.status(hwnd, "Downloading the project from GitHub…");
                        let tx = self.sender.clone();
                        thread::spawn(move || {
                            let result = crate::projects::clone_github(&link, |_| {}).map(|path| (path, "github"));
                            let _ = tx.send(Event::ProjectReady(project.id, result));
                        });
                        self.web_render(hwnd);
                    }
                    None => self.status(hwnd, "Choose an approved coding workspace first."),
                },
                OpenRecent(path) if !self.codex_open => {
                    let known = crate::projects::recent().iter().any(|row| row["path"] == path.as_str());
                    match self.selected_project(hwnd) {
                        Some(project) if known => {
                            let folder = PathBuf::from(&path);
                            crate::projects::remember(&folder, "recent");
                            self.set_folder(hwnd, &project.id, folder);
                            self.status(hwnd, &format!("Opened {path}."));
                            self.web_render(hwnd);
                        }
                        _ => self.status(hwnd, "That project is no longer on this PC."),
                    }
                }
                OpenDiagnostics => match crate::diagnostics::folder() {
                    Some(folder) if std::process::Command::new("explorer.exe").arg(&folder).spawn().is_ok() => {}
                    _ => self.status(hwnd, "Windows could not open the diagnostics folder."),
                },
                CodingPrompt(prompt) => {
                    // Open or keep only the session for the selected project and folder.
                    self.open_codex(hwnd);
                    self.coding_prompt(hwnd, prompt);
                }
                CloseCodex if !self.codex_open => self.codex_chat = None,
                Opencode if !self.editor_open && !self.codex_open && self.selected_project(hwnd).is_some() => {
                    if let Some((app, _)) = self.entries.iter().find(|(app, _)| app.id == "opencode").cloned() {
                        self.start_action(hwnd, app, AppAction::Coding);
                    }
                }
                App(request) => {
                    let Some((app, status)) = self.entries.iter().find(|(app, _)| app.id == request.id).cloned() else { continue; };
                    use web::StoreAction::*;
                    // Codex is built in: the page opens the Code tab, never a download.
                    if library::app_icon_key(&app) == "codex" { continue; }
                    if library::is_web_app(&app) {
                        if matches!(request.action, Web) {
                            if let Err(error) = browser(&app.publisher_url) { self.status(hwnd, &error); }
                            else { self.status(hwnd, &format!("{} opened in your browser.", app.title)); }
                        }
                        continue;
                    }
                    let action = match request.action {
                        Open if self.is_member(&app) && status.path.is_some() => AppAction::Open,
                        Add if !self.is_member(&app) || status.path.is_none() => AppAction::Add,
                        Install if status.path.is_none() && self.installing.is_none() => AppAction::Install,
                        Update if status.update_available => AppAction::Update,
                        _ => continue,
                    };
                    if self.installing.as_deref() != Some(&app.id) { self.start_action(hwnd, app, action); }
                }
                _ => {}
            }
        }
        self.web_render(hwnd);
    }

    fn cached_account_theme(&self, device: &NativeDevice) -> String {
        let owner = format!("{}-{}", device.role().name(), device.seat());
        let mut cache = self.account_look.borrow_mut();
        if let Some((cached, theme)) = cache.as_ref() { if *cached == owner { return theme.clone(); } }
        let theme = account_theme(&owner, device.role() == identity::Role::Student);
        *cache = Some((owner, theme.clone()));
        theme
    }

    /// Asks the TTA server for this account's allowance, in the background.
    fn refresh_usage(&self) {
        let Some(device) = self.device.clone().filter(|device| device.active()) else { return };
        let tx = self.sender.clone();
        thread::spawn(move || {
            if let Ok(value) = device.request("usage", None, None) { let _ = tx.send(Event::Usage(value)); }
        });
    }

    /// Run: opens a web page, or starts a Node or Python project in its own console window.
    fn run_project(&mut self, hwnd: Handle) {
        let Some(folder) = self.code_folder(hwnd).filter(|folder| folder.is_dir()) else {
            self.status(hwnd, "Open a project first.");
            return;
        };
        match crate::projects::run_plan(&folder) {
            Err(message) => self.status(hwnd, &message),
            Ok(crate::projects::RunPlan::Page(page)) => {
                let _ = std::process::Command::new("explorer.exe").arg(&page).spawn();
                self.status(hwnd, &format!("Opened {} in your browser.", page.display()));
            }
            Ok(crate::projects::RunPlan::Console { what, tool, command }) => {
                if !crate::projects::tool_installed(tool) {
                    let (name, url) = if tool == "node" { ("Node.js", "https://nodejs.org/en/download") }
                        else { ("Python", "https://www.python.org/downloads/windows/") };
                    if ask(hwnd, "Needs another program", &format!("To run {what}, this PC needs {name}, which isn't installed.\n\nOpen the official {name} download page? After installing it, close and reopen the portal, then choose Run again."), 0x24) == 6 {
                        let _ = browser(url);
                    }
                    return;
                }
                if ask(hwnd, "Run this project?", &format!("Run {what}?\n\nThis runs the project's own commands on this PC in a new window:\n{command}\n\nOnly run projects you trust. Close that window to stop it."), 0x24) != 6 {
                    return;
                }
                use std::os::windows::process::CommandExt;
                let started = std::process::Command::new("cmd.exe")
                    .raw_arg(format!("/k title TTA project & cd /d \"{}\" & {command}", folder.display()))
                    .creation_flags(0x0000_0010)
                    .spawn();
                crate::diagnostics::log(&format!("Run project: {what} in {} ({})", folder.display(), if started.is_ok() { "started" } else { "failed" }));
                self.status(hwnd, if started.is_ok() { "The project is starting in a new window. If it shows a web address, open it in your browser." }
                    else { "Windows could not start the project." });
            }
        }
    }

    fn choose_folder(&mut self, hwnd: Handle) {
        let Some(project) = self.selected_project(hwnd) else {
            self.status(hwnd, "Choose an approved coding workspace first.");
            return;
        };
        if let Some(folder) = pick_folder(hwnd) {
            let home = std::env::var_os("USERPROFILE").filter(|home| !home.is_empty()).map(PathBuf::from);
            if home.is_some_and(|home| folder.starts_with(home)) {
                let target = crate::projects::projects_root();
                let question = format!("The coding assistant can't work inside your Windows user folder (Documents, Desktop, Downloads or OneDrive).\n\nCopy \"{}\" to {} and work on the copy? The original stays as it is.",
                    folder.display(), target.display());
                if ask(hwnd, "Copy this project?", &question, 0x24) != 6 {
                    self.status(hwnd, "Nothing was copied. Choose a folder outside your user folder, such as C:\\TTA Projects.");
                    return;
                }
                self.project_busy = true;
                self.status(hwnd, &format!("Copying the project to {}…", target.display()));
                let tx = self.sender.clone();
                let id = project.id.clone();
                thread::spawn(move || {
                    let _ = tx.send(Event::ProjectReady(id, crate::projects::copy_project(&folder).map(|path| (path, "copy"))));
                });
                self.web_render(hwnd);
                return;
            }
            crate::projects::remember(&folder, "folder");
            self.set_folder(hwnd, &project.id, folder);
            self.status(hwnd, "Project folder saved. Files stay on this PC.");
            self.redraw(hwnd);
        }
    }

    fn progress(&mut self, hwnd: Handle) {
        while let Ok(event) = self.receiver.try_recv() {
            match &event {
                Event::Catalogue(device, _) if !self.current_device(device.as_ref()) => continue,
                Event::AppReady(device, _) if !self.current_device(Some(device)) => continue,
                Event::ModelOptions(request, _, _) if *request != self.model_request => continue,
                _ => {}
            }
            if !matches!(&event, Event::Finished(_, true) | Event::SetupPhase(..) | Event::SetupDone(..) | Event::ModelOptions(..) | Event::CodexFinished(..)
                | Event::ChatDelta(..) | Event::ChatFinished(..) | Event::SelfTestProgress(..) | Event::SelfTestDone(..) | Event::ReportInbox(..) | Event::ReportSent(..) | Event::OwnKeySaved(..) | Event::ProjectReady(..) | Event::Usage(..)
                | Event::CodeSnapshot(..) | Event::UpdateAvailable(..)) {
                self.busy = false;
            }
            match event {
                Event::Catalogue(device, Ok((entries, members, projects, profile))) if device.as_ref().is_none_or(|device| device.active()) => {
                    self.approved = true;
                    self.verified = self.device.is_some();
                    self.entries = entries;
                    self.members = members;
                    self.profile = profile;
                    self.page = self.page.min(self.visible_entries().count().max(1).div_ceil(6) - 1);
                    self.project_options(hwnd, projects);
                    self.status(
                        hwnd,
                        if self.entries.is_empty() {
                            "No apps are currently enabled by the school."
                        } else if self.device.is_some() {
                            "Choose an app or your approved coding workspace."
                        } else {
                            "Sign in to open a school-approved app."
                        },
                    );
                    if self.device.is_some() {
                        self.load_models(hwnd);
                    }
                }
                Event::Catalogue(_, result) => {
                    let error = result.err().unwrap_or_else(|| "This Classroom sign-in ended.".into());
                    self.clear_app_access();
                    self.status(hwnd, &format!("{error} App controls stay disabled until Refresh succeeds."));
                }
                Event::SignedIn(Ok(Some((device, library, projects)))) => {
                    self.verified = true;
                    self.device = Some(Arc::new(device));
                    self.library = Some(Arc::new(library));
                    self.project_options(hwnd, projects);
                    self.load_catalogue(hwnd);
                }
                Event::SignedIn(Ok(None)) => self.load_catalogue(hwnd),
                Event::SignedIn(Err(error)) => {
                    self.verified = false;
                    self.status(hwnd, &error);
                }
                Event::SignedOut(Ok(())) => {
                    crate::stock_codex::forget_shared_sessions();
                    self.device = None;
                    self.profile = None;
                    self.library = None;
                    self.members.clear();
                    self.tab = LibraryTab::Store;
                    self.search.clear();
                    label(hwnd, ID_SEARCH, "");
                    self.verified = false;
                    self.approved = false;
                    self.selected_app = None;
                    self.entries = library::placeholders().into_iter().map(|app| (app, AppStatus::default())).collect();
                    self.page = 0;
                    self.folder = None;
                    label(hwnd, 1003, "No local coding folder selected");
                    self.project_options(hwnd, Vec::new());
                    self.model_project = None;
                    self.model_request += 1;
                    self.loading_models = false;
                    self.set_models(hwnd, Vec::new());
                    unsafe {
                        SendMessageW(ctrl(hwnd, ID_REMEMBER), 0xf1, 0, 0);
                    }
                    unsafe { SetFocus(ctrl(hwnd, ID_SIGN_IN)); }
                    self.status(hwnd, if self.editor_open {
                        "Signed out. Close OpenCode before switching accounts."
                    } else {
                        "Signed out of Classroom. Sign out of Google separately on a shared PC."
                    });
                }
                Event::SignedOut(Err(error)) => {
                    self.clear_app_access();
                    self.library = None;
                    self.status(hwnd, &format!("{error} Local access is closed. Retry Sign out."));
                }
                Event::AppReady(device, Ok((app, status, projects, action))) if device.active() => {
                    self.project_options(hwnd, projects);
                    if let Some(entry) = self.entries.iter_mut().find(|(entry, _)| entry.id == app.id) {
                        entry.1 = status.clone();
                    }
                    if status.path.is_none() { self.members.remove(&app.id); }
                    match action {
                        AppAction::Install if status.path.is_none() => self.setup(hwnd, app),
                        AppAction::Add | AppAction::Install => self.add_app(hwnd, &app, status.path),
                        AppAction::Open if status.path.is_some() => self.open(hwnd, app, status.path, false),
                        AppAction::Open => self.add_app(hwnd, &app, None),
                        AppAction::Coding => self.open(hwnd, app, status.path, true),
                        AppAction::Details => Self::show_details(hwnd, &app, &status),
                        AppAction::Update if status.update_available => {
                            if ask(hwnd, &format!("Update {}", app.title),
                                "Open the official publisher page to install the newer version?", 0x124) == 6 {
                                if let Err(error) = browser(library::update_publisher(&app)) { self.status(hwnd, &error); }
                            }
                        }
                        AppAction::Update => self.status(hwnd, "A newer version could not be verified. Use Open for your installed app."),
                    }
                }
                Event::CodexEvent(event) => {
                    if let Some(chat) = &mut self.codex_chat {
                        crate::onboarding_ui::append_coding_event(&mut chat.output, event);
                    }
                }
                Event::CodeSnapshot(snapshot) => self.code_snapshot = Some(snapshot),
                Event::UpdateAvailable(version, page) => { self.update = Some((version, page)); self.web_render(hwnd); }
                Event::CodexFinished(result) => {
                    self.codex_open = false;
                    self.code_changes = self.code_snapshot.as_ref().map(|snapshot| snapshot.changes()).unwrap_or_default();
                    self.refresh_usage();
                    if let Some(chat) = &mut self.codex_chat {
                        match result {
                            Ok(session) => {
                                self.recent.borrow_mut().code_key = None;
                                chat.session = Some(session);
                                chat.sent_prompt.clear();
                                self.status(hwnd, "Codex finished. Project files remain in your local folder.");
                            }
                            Err(error) if error.starts_with("You stopped the assistant") => {
                                let error = if self.code_changes.is_empty() { "You stopped the assistant. No files were changed.".to_owned() } else { error };
                                crate::onboarding_ui::append(&mut chat.output, &error);
                                chat.restore_prompt = Some(std::mem::take(&mut chat.sent_prompt));
                                if let Some(prompt) = &chat.restore_prompt { label(hwnd, ID_CODEX_PROMPT, prompt); }
                                self.status(hwnd, "Stopped.");
                            }
                            Err(error) => {
                                crate::onboarding_ui::append(&mut chat.output, &error);
                                chat.restore_prompt = Some(std::mem::take(&mut chat.sent_prompt));
                                if let Some(prompt) = &chat.restore_prompt { label(hwnd, ID_CODEX_PROMPT, prompt); }
                                self.status(hwnd, "Codex stopped. Check the message in your coding session.");
                            }
                        }
                    }
                }
                Event::ChatDelta(turn, text) if turn == self.ask.turn => {
                    if self.ask.partial.len() < 65_536 { self.ask.partial.push_str(&text); }
                }
                Event::SelfTestProgress(text) => self.status(hwnd, &text),
                Event::ReportInbox(live) => { self.report_inbox = live; self.web_render(hwnd); }
                Event::ReportSent(Ok(id)) => self.status(hwnd, &format!("Report sent to the TTA team (reference {id}). Thank you.")),
                Event::ReportSent(Err(error)) => self.status(hwnd, &error),
                Event::OwnKeySaved(label, Ok(model)) => {
                    self.codex_consented_project = None;
                    self.status(hwnd, &format!("Your {label} key works. Code now uses it with {model}; charges go to your own {label} account."));
                    self.web_render(hwnd);
                }
                Event::OwnKeySaved(_, Err(error)) => { self.status(hwnd, &error); self.web_render(hwnd); }
                Event::Usage(value) => { self.usage = Some(value); self.web_render(hwnd); }
                Event::ProjectReady(project, result) => {
                    self.project_busy = false;
                    match result {
                        Ok((folder, source)) => {
                            crate::projects::remember(&folder, source);
                            self.set_folder(hwnd, &project, folder.clone());
                            self.status(hwnd, &format!("{} is ready in {}. Ask the assistant what to do with it.",
                                if source == "github" { "The GitHub project" } else { "The copy" }, folder.display()));
                        }
                        Err(error) => self.status(hwnd, &error),
                    }
                    self.web_render(hwnd);
                }
                Event::SelfTestDone(summary, report) => {
                    self.self_testing = false;
                    self.status(hwnd, &summary);
                    if let Some(report) = report {
                        let _ = std::process::Command::new("notepad.exe").arg(report).spawn();
                    }
                }
                Event::ChatFinished(turn, result) if turn == self.ask.turn => {
                    self.ask.running = false;
                    self.refresh_usage();
                    let answer = std::mem::take(&mut self.ask.partial);
                    if !answer.trim().is_empty() { self.ask.messages.push((false, answer)); }
                    if let Err(error) = result {
                        self.ask.retry_until = error.retry_after.map(|delay| std::time::Instant::now() + delay);
                        self.ask.messages.push((false, format!("\u{26a0} {}", error.message)));
                    }
                    self.save_chat();
                }
                Event::ChatDelta(..) | Event::ChatFinished(..) => {}
                Event::ComponentProgress(progress) => {
                    self.component_progress = progress;
                    if self.web.is_none() { self.status(hwnd, &self.component_progress); }
                }
                Event::ComponentsFinished(result) => {
                    self.installing_components = false;
                    self.components_ready = crate::components::codex_cli_available();
                    self.component_progress = match result {
                        Ok(_) => "Codex CLI is ready.".into(),
                        Err(error) => format!("{error} Choose Set up everything to retry."),
                    };
                    self.status(hwnd, &self.component_progress);
                    if self.setup_running {
                        if self.components_ready { self.run_setup(hwnd); } else { self.setup_running = false; }
                    }
                }
                Event::ModelOptions(_, id, result) => {
                    self.loading_models = false;
                    if self.model_project.as_deref() == Some(id.as_str()) {
                        match result {
                            Ok(aliases) => {
                                let info = if aliases.is_empty() { "Private local Qwen is available for this workspace." }
                                    else { "Private local Qwen is selected. Choose TTA Auto to use approved school AI in OpenCode." };
                                self.set_models(hwnd, aliases);
                                self.status(hwnd, info);
                            }
                            Err(_)=>self.status(hwnd,"Hosted choices could not be verified. You can try the private local model."),
                        }
                    }
                }
                Event::AppReady(_, result) => {
                    let error = result.err().unwrap_or_else(|| "This Classroom sign-in ended.".into());
                    self.clear_app_access();
                    self.status(hwnd, &format!("{error} Refresh the catalogue to check access again."));
                }
                Event::SetupPhase(device, phase) => {
                    if self.same_device(&device) { self.status(hwnd, phase); }
                }
                Event::SetupDone(device, app, result) => {
                    self.installing = None;
                    if self.same_device(&device) {
                        match result {
                            Ok(InstallResult::Installed(status)) => match self.remember_app(&app, status) {
                                Ok(()) => {
                                    self.choose_tab(hwnd, LibraryTab::Library);
                                    self.status(hwnd, &format!("{} installed and added to your Library.", app.title));
                                }
                                Err(error) => self.status(hwnd, &error),
                            },
                            Ok(InstallResult::Locate) => {
                                self.status(hwnd, "When setup is complete, choose Locate app to add the installed copy.");
                            }
                            Ok(InstallResult::Publisher) => {
                                if ask(hwnd, "Official publisher",
                                    "Open the publisher’s website to finish installing? Then use Locate app.", 0x124) == 6 {
                                    if let Err(error) = browser(&app.publisher_url) { self.status(hwnd, &error); }
                                }
                            }
                            Ok(InstallResult::Cancelled) => self.status(hwnd, "Installation cancelled."),
                            Ok(InstallResult::Blocked) => self.status(hwnd, "Windows stopped installation for a policy or integrity check."),
                            Err(error) => self.status(hwnd, &error),
                        }
                    }
                }
                Event::StagePlan(Ok((id, folder, plan))) => {
                    self.submit_stage(hwnd, id, folder, plan)
                }
                Event::StagePlan(Err(error)) | Event::Staged(Err(error)) => {
                    self.status(hwnd, &error)
                }
                Event::Staged(Ok(revision)) => self.status(
                    hwnd,
                    &format!("Private staging confirmed revision {revision}."),
                ),
                Event::EditorStarted => {
                    self.editor_open = true;
                    self.status(hwnd, "OpenCode is open. You can still use the Classroom library.");
                }
                Event::Finished(result, _) => {
                    self.editor_open = false;
                    if !self.busy {
                        match result {
                            Ok(()) => self.status(hwnd, "OpenCode closed. Your local project stays in its chosen folder."),
                            Err(error) => self.status(hwnd, &error),
                        }
                    }
                }
            }
            self.redraw(hwnd);
        }
    }
}

fn account_projects(session: &Session) -> Result<Vec<Project>, String> {
    coding::projects(session)
}

fn child(
    hwnd: Handle,
    class: &str,
    title: &str,
    id: u16,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    style: u32,
) {
    let child = unsafe {
        CreateWindowExW(
            0,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            x,
            y,
            w,
            h,
            hwnd,
            id as usize as Handle,
            GetModuleHandleW(null()),
            null_mut(),
        )
    };
    unsafe {
        SendMessageW(child, WM_SETFONT, GetStockObject(17) as usize, 1);
    }
}
fn populate(hwnd: Handle) {
    child(
        hwnd,
        "STATIC",
        &format!("The Tech Academy AI Portal  ·  {}", crate::VERSION),
        1001,
        191,
        22,
        360,
        28,
        0,
    );
    child(hwnd, "STATIC", "Signed out", 1000, 191, 55, 335, 23, 0);
    child(
        hwnd,
        "BUTTON",
        "Continue with Google",
        ID_SIGN_IN,
        573,
        22,
        168,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Sign out / switch",
        ID_SIGN_OUT,
        573,
        22,
        168,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Remember on this private PC",
        ID_REMEMBER,
        535,
        60,
        211,
        23,
        WS_TABSTOP | 3,
    );
    child(
        hwnd,
        "BUTTON",
        "Use shared PC",
        ID_SHARED,
        749,
        58,
        125,
        27,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Refresh library",
        ID_REFRESH,
        749,
        22,
        125,
        30,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "Your coding folder",
        1002,
        25,
        98,
        500,
        20,
        0,
    );
    child(
        hwnd,
        "STATIC",
        "No local coding folder selected",
        1003,
        25,
        125,
        572,
        24,
        0,
    );
    child(
        hwnd,
        "BUTTON",
        "Choose local folder…",
        ID_FOLDER,
        695,
        105,
        179,
        36,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "BUTTON",
        "Stage selected folder…",
        ID_STAGE,
        695,
        156,
        179,
        29,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "Approved coding workspace",
        1005,
        25,
        163,
        280,
        24,
        0,
    );
    child(
        hwnd,
        "COMBOBOX",
        "",
        ID_COMBO,
        280,
        156,
        399,
        200,
        WS_TABSTOP | 0x200000 | 3,
    );
    child(hwnd, "STATIC", "Coding model", 1007, 25, 207, 280, 23, 0);
    child(
        hwnd,
        "COMBOBOX",
        "",
        ID_MODEL,
        280,
        198,
        399,
        180,
        WS_TABSTOP | 0x200000 | 3,
    );
    child(
        hwnd,
        "BUTTON",
        "Open pilot workspace",
        ID_WORKSPACE,
        695,
        198,
        179,
        29,
        WS_TABSTOP,
    );
    child(hwnd, "BUTTON", "TTA Store", ID_STORE, 24, 243, 105, 29, WS_TABSTOP);
    child(hwnd, "BUTTON", "Library", ID_LIBRARY, 136, 243, 105, 29, WS_TABSTOP);
    child(hwnd, "STATIC", "Search apps", 1008, 259, 246, 88, 24, 0);
    child(hwnd, "EDIT", "", ID_SEARCH, 350, 243, 329, 29, WS_TABSTOP | 0x00800000 | 0x80);
    child(hwnd, "STATIC", "", 1009, 24, 283, 450, 25, 0);
    child(hwnd, "BUTTON", "Open Codex with TTA Auto", ID_CODEX_ACCESS, 695, 275, 179, 28, WS_TABSTOP);
    child(hwnd, "BUTTON", "Install / update Codex CLI", ID_INSTALL_CODEX, 462, 610, 274, 28, WS_TABSTOP);
    child(hwnd, "msctls_progress32", "", ID_SETUP_BAR, 25, 640, 205, 12, 0);
    child(hwnd, "STATIC", "", ID_SETUP_COUNT, 246, 640, 620, 18, 0);
    unsafe { SendMessageW(ctrl(hwnd, ID_SETUP_BAR), 0x0406, 0, 5); } // PBM_SETRANGE32
    child(hwnd, "STATIC", "", 1010, 24, 340, 850, 30, 0);
    child(hwnd, "EDIT", "", ID_CODEX_OUTPUT, 24, 308, 850, 208,
        WS_TABSTOP | 0x00800000 | 0x00200000 | 0x0800 | 0x0040 | 0x0004);
    child(hwnd, "EDIT", "", ID_CODEX_PROMPT, 24, 527, 850, 40,
        WS_TABSTOP | 0x00800000 | 0x0004);
    child(hwnd, "BUTTON", "Send to Codex", ID_CODEX_SEND, 745, 575, 129, 28, WS_TABSTOP);
    child(hwnd, "BUTTON", "Close coding session", ID_CODEX_CLOSE, 24, 575, 155, 28, WS_TABSTOP);
    child(hwnd, "BUTTON", "OpenCode workspace…", ID_CODING, 695, 243, 179, 29, WS_TABSTOP);
    for slot in 0..6u16 {
        let x = 24 + 289 * i32::from(slot % 3);
        let y = 308 + 146 * i32::from(slot / 3);
        child(hwnd, "STATIC", "", 220 + slot, x + 12, y + 15, 177, 20, 0);
        child(hwnd, "STATIC", "", 200 + slot, x + 12, y + 47, 244, 24, 0);
        child(hwnd, "STATIC", "", 210 + slot, x + 12, y + 78, 250, 36, 0);
        child(
            hwnd,
            "BUTTON",
            "Open",
            FIRST_OPEN + slot,
            x + 12,
            y + 102,
            94,
            30,
            WS_TABSTOP,
        );
        for (id, caption, offset) in [
            (FIRST_GET, "Install", 111),
            (FIRST_UPDATE, "Update", 111),
            (FIRST_DETAILS, "Details", 186),
        ] {
            child(hwnd, "BUTTON", caption, id + slot, x + offset, y + 102, 70, 30, WS_TABSTOP);
        }
    }
    child(
        hwnd, "BUTTON", "Previous", ID_PREV, 24, 610, 108, 28, WS_TABSTOP,
    );
    child(
        hwnd, "BUTTON", "Next", ID_NEXT, 142, 610, 108, 28, WS_TABSTOP,
    );
    child(hwnd, "STATIC", "", 1006, 272, 616, 205, 24, 0);
    child(
        hwnd,
        "BUTTON",
        "What’s new",
        ID_CHANGELOG,
        748,
        610,
        126,
        28,
        WS_TABSTOP,
    );
    child(
        hwnd,
        "STATIC",
        "Checking the school catalogue…",
        1004,
        25,
        655,
        850,
        52,
        0,
    );
}
fn panel(dc: Handle, color: u32, x: i32, y: i32, width: i32, height: i32) {
    let rect = Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}

fn draw_bitmap(dc: Handle, bitmap: &[u8], x: i32, y: i32, width: i32, height: i32) {
    if bitmap.len() < 54 { return; }
    let mut info = [0u32; 10];
    for (word, bytes) in info.iter_mut().zip(bitmap[14..54].chunks_exact(4)) {
        *word = u32::from_le_bytes(bytes.try_into().expect("embedded BMP header"));
    }
    unsafe {
        StretchDIBits(dc, x, y, width, height, 0, 0, info[1] as i32, info[2] as i32,
            bitmap[54..].as_ptr(), info.as_ptr(), 0, 0x00cc0020);
    }
}

fn brand_logo(dc: Handle) {
    draw_bitmap(dc, include_bytes!("../assets/tta-logo.bmp"), 26, 21, 144, 61);
}

fn app_icon(dc: Handle, app: &Listing, x: i32, y: i32) {
    if let Some(bitmap) = crate::app_icons::bmp(library::app_icon_key(app)) {
        draw_bitmap(dc, bitmap, x, y, 38, 38);
    } else {
        panel(dc, 0x00ffffff, x, y, 38, 38);
        panel(dc, 0x00a38d4f, x + 8, y + 9, 22, 20);
        panel(dc, 0x00ffffff, x + 11, y + 14, 16, 12);
    }
}
unsafe extern "system" fn window_proc(hwnd: Handle, msg: u32, w: usize, l: isize) -> isize {
    if msg == 0x138 {
        SetBkMode(w as Handle, 1);
        SetTextColor(w as Handle, 0x00201f23);
        return GetStockObject(5) as isize;
    }
    if msg == WM_PAINT {
        let mut paint: Paint = zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        let mut rect: Rect = zeroed();
        GetClientRect(hwnd, &mut rect);
        panel(dc, 0x00f9f7f5, 0, 0, rect.right, rect.bottom);
        panel(dc, 0x00ffffff, 14, 12, 870, 137);
        panel(dc, 0x0046e2ee, 14, 12, 870, 4);
        brand_logo(dc);
        GUI.with(|cell| {
            let Ok(state) = cell.try_borrow() else { return; };
            let Some(view) = state.as_ref() else { return; };
            for slot in 0..6 {
                let Some((app, _)) = view.current_app(slot) else { break; };
                let x = 24 + 289 * (slot % 3) as i32;
                let y = 308 + 146 * (slot / 3) as i32;
                if view.selected_app.as_deref() == Some(&app.id) {
                    panel(dc, 0x00a38d4f, x - 2, y - 2, 277, 144);
                }
                panel(dc, 0x00ffffff, x, y, 273, 140);
                app_icon(dc, &app, x + 220, y + 11);
            }
        });
        EndPaint(hwnd, &paint);
        return 0;
    }
    if msg == WM_SIZE {
        GUI.with(|cell| {
            if let Ok(data) = cell.try_borrow() {
                if let Some(web) = data.as_ref().and_then(|model| model.web.as_ref()) { web.resize(hwnd); }
            }
        });
    }
    if msg == WM_DESTROY {
        GUI.with(|cell| {
            if let Ok(mut data) = cell.try_borrow_mut() {
                if let Some(model) = data.as_mut() { model.web.take(); }
            }
        });
        KillTimer(hwnd, 1);
        PostQuitMessage(0);
        return 0;
    }
    if matches!(msg, WM_CREATE | WM_COMMAND | WM_TIMER | WM_CLOSE | WM_MOUSEWHEEL) {
        let outcome=GUI.with(|cell| {
            let mut data=cell.try_borrow_mut().ok()?;
            let model=data.as_mut()?;
            match msg {
                WM_CREATE=>{
                    populate(hwnd);
                    model.set_models(hwnd,Vec::new());
                    model.redraw(hwnd);
                }
                WM_TIMER=>{
                    model.progress(hwnd);
                    model.web_progress(hwnd);
                }
                WM_MOUSEWHEEL if !model.busy => {
                    let delta = ((w >> 16) & 0xffff) as i16;
                    if delta > 0 { model.page = model.page.saturating_sub(1); }
                    else if delta < 0 && (model.page + 1) * 6 < model.visible_entries().count() { model.page += 1; }
                    model.redraw(hwnd);
                }
                WM_CLOSE=>{
                    if model.busy || model.editor_open || model.codex_open {
                        model.status(hwnd,"Finish the current operation or close the coding app before closing Classroom.");
                    } else if model.device.as_ref().is_some_and(|device|!device.remembered()) {
                        model.sign_out(hwnd);
                    } else {DestroyWindow(hwnd);}
                }
                WM_COMMAND if !model.busy=>{
                    let id=(w&0xffff) as u16;
                    match id {
                        ID_SEARCH if (w>>16)&0xffff==0x0300 => {
                            let mut input = [0u16; 160];
                            let size = GetWindowTextW(ctrl(hwnd, ID_SEARCH), input.as_mut_ptr(), input.len() as i32);
                            model.search = String::from_utf16_lossy(&input[..size.max(0) as usize]);
                            model.page = 0;
                            model.redraw(hwnd);
                        }
                        ID_SIGN_IN=>model.sign_in(hwnd,false),
                        ID_SIGN_OUT=>model.sign_out(hwnd),
                        ID_SHARED=>{
                            model.shared_only=true;
                            model.status(hwnd,"Shared mode is active. This session will not use a saved approval.");
                            model.redraw(hwnd);
                        }
                        ID_REFRESH if model.installing.is_none()=>model.load_catalogue(hwnd),
                        ID_CHANGELOG=>{ask(hwnd,&format!("The Tech Academy AI Portal {}",crate::VERSION),crate::CHANGELOG,0x40);},
                        ID_STAGE=>model.review_stage(hwnd),
                        ID_STORE=>model.choose_tab(hwnd,LibraryTab::Store),
                        ID_LIBRARY=>model.choose_tab(hwnd,LibraryTab::Library),
                        ID_COMBO if (w>>16)&0xffff==1=>{
                            model.show_folder(hwnd);
                            model.load_models(hwnd);
                        },
                        ID_WORKSPACE=>model.open_workspace(hwnd),
                        ID_CODEX_ACCESS=>{ model.open_codex(hwnd); model.redraw(hwnd); },
                        ID_INSTALL_CODEX=>model.install_codex(hwnd),
                        ID_CODEX_SEND => {
                            let prompt = control_text(hwnd, ID_CODEX_PROMPT);
                            if prompt.trim().len() > crate::onboarding_ui::MAX_PROMPT_BYTES {
                                model.status(hwnd, "Use a shorter prompt, up to 8,000 characters.");
                            } else {
                                model.coding_prompt(hwnd, prompt);
                                if model.codex_open { label(hwnd, ID_CODEX_PROMPT, ""); }
                            }
                            model.redraw(hwnd);
                        }
                        ID_CODEX_CLOSE if !model.codex_open => {
                            model.codex_chat = None;
                            label(hwnd, ID_CODEX_PROMPT, "");
                            model.redraw(hwnd);
                        }
                        ID_CODING=>if let Some((app,_))=model.entries.iter().find(|(app,_)| app.id == "opencode").cloned() {
                            model.start_action(hwnd,app,AppAction::Coding);
                        },
                        ID_PREV if model.page>0=>{model.page-=1; model.redraw(hwnd);}
                        ID_NEXT if (model.page+1)*6<model.visible_entries().count()=>{model.page+=1; model.redraw(hwnd);}
                        ID_FOLDER=>model.choose_folder(hwnd),
                        FIRST_OPEN..=105=>if let Some((app,_))=model.current_app((id-FIRST_OPEN) as usize) {
                            let action = if model.is_member(&app) { AppAction::Open } else { AppAction::Add };
                            if model.installing.as_deref() != Some(&app.id) { model.start_action(hwnd,app,action); }
                        },
                        FIRST_GET..=125=>if let Some((app,_))=model.current_app((id-FIRST_GET) as usize) {
                            if model.installing.is_none() { model.start_action(hwnd,app,AppAction::Install); }
                        },
                        FIRST_DETAILS..=135=>if let Some((app,status))=model.current_app((id-FIRST_DETAILS) as usize) {
                            if model.device.is_some() { model.start_action(hwnd,app,AppAction::Details); }
                            else {
                                model.selected_app = Some(app.id.clone());
                                model.redraw(hwnd);
                                Window::show_details(hwnd,&app,&status);
                            }
                        },
                        FIRST_UPDATE..=145=>if let Some((app,status))=model.current_app((id-FIRST_UPDATE) as usize) {
                            if status.update_available { model.start_action(hwnd,app,AppAction::Update); }
                        },
                        _=>{}
                    }
                }
                _=>{}
            }
            Some(0)
        });
        if let Some(result) = outcome {
            return result;
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

// Check actual HWNDs from the normal window procedure without displaying a window
// or starting catalogue requests, browser sign-in, or saved-device restoration.
unsafe fn verify_hidden_controls(hwnd: Handle) -> ResultText {
    let visible = |id| {
        let handle = ctrl(hwnd, id);
        !handle.is_null() && GetWindowLongW(handle, -16) as u32 & WS_VISIBLE != 0
    };
    for id in [ID_SIGN_IN, ID_FOLDER, ID_REFRESH, ID_CHANGELOG, ID_SEARCH] {
        if !visible(id) {
            return Err(format!("Expected Classroom control {id} is missing."));
        }
    }
    for id in [ID_SIGN_OUT, ID_SHARED, ID_REMEMBER] {
        if ctrl(hwnd, id).is_null() || visible(id) {
            return Err(format!("Signed-out shared Classroom control {id} is incorrect."));
        }
    }
    let control_text = |id| {
        let mut buffer = [0; 128];
        let count = GetWindowTextW(ctrl(hwnd, id), buffer.as_mut_ptr(), buffer.len() as i32) as usize;
        String::from_utf16_lossy(&buffer[..count])
    };
    if !visible(ID_STORE) || !visible(ID_LIBRARY) || control_text(ID_STORE) != "TTA Store"
        || control_text(ID_LIBRARY) != "Library" {
        return Err("The Store and personal Library controls are not available.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_LIBRARY as usize, 0);
    if visible(200) || !control_text(1010).contains("Sign in") {
        return Err("The signed-out personal Library exposed an app.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_STORE as usize, 0);
    let placeholders = library::placeholders();
    if placeholders.len() != 6 {
        return Err("Expected six built-in classroom apps.".into());
    }
    for (slot, app) in placeholders.iter().enumerate() {
        let slot = slot as u16;
        if !visible(200 + slot) || control_text(200 + slot) != app.title {
            return Err(format!("Missing Classroom tile {}.", app.title));
        }
        for id in [FIRST_OPEN + slot, FIRST_GET + slot] {
            if !visible(id) || IsWindowEnabled(ctrl(hwnd, id)) != 0 {
                return Err(format!("Signed-out Classroom tile action {id} is incorrect."));
            }
        }
    }
    if visible(FIRST_UPDATE) { return Err("An unknown version incorrectly offers Update.".into()); }
    if !visible(ID_NEXT) || IsWindowEnabled(ctrl(hwnd, ID_NEXT)) == 0 {
        return Err("The seventh Classroom title cannot be reached.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_NEXT as usize, 0);
    if control_text(200) != "Krita" { return Err("The second library page did not open.".into()); }
    SetWindowTextW(ctrl(hwnd, ID_SEARCH), wide("Blender").as_ptr());
    if control_text(200) != "Blender" || visible(201) {
        return Err("Searching did not isolate the matching installed app tile.".into());
    }
    GUI.with(|cell| {
        let mut data = cell.borrow_mut();
        let view = data.as_mut().expect("initialized Classroom window");
        let (_, blender) = view.entries.iter_mut().find(|(app, _)| app.id == "blender").expect("fixture Blender");
        blender.path = Some(PathBuf::from(r"C:\fixture\blender.exe"));
        blender.installed_version = Some("4.1".into());
        blender.latest_version = Some("4.2".into());
        blender.update_available = true;
        view.members.insert("blender".into());
        view.redraw(hwnd);
    });
    if !visible(FIRST_UPDATE) || visible(FIRST_GET) || control_text(FIRST_OPEN) != "Open" {
        return Err("An older installed app must show Open and a separate Update action.".into());
    }
    SendMessageW(hwnd, WM_COMMAND, ID_LIBRARY as usize, 0);
    if control_text(200) != "Blender" || visible(201) {
        return Err("The Library did not isolate the recorded installed app.".into());
    }
    GUI.with(|cell| {
        let mut data = cell.borrow_mut();
        let view = data.as_mut().expect("initialized Classroom window");
        view.model_project = Some("second-project".into());
        view.model_request = 2;
        view.loading_models = true;
        view.redraw(hwnd);
        if IsWindowEnabled(ctrl(hwnd, ID_REFRESH)) == 0 || IsWindowEnabled(ctrl(hwnd, ID_SIGN_OUT)) == 0 {
            return Err("Waiting for model choices disabled general controls.".into());
        }
        view.sender.send(Event::ModelOptions(1, "first-project".into(), Ok(vec!["stale".into()])))
            .map_err(|_| "Could not inject stale model completion.")?;
        view.progress(hwnd);
        if !view.loading_models || !view.hosted_models.is_empty() {
            return Err("A stale model lookup modified the active project.".into());
        }
        view.sender.send(Event::ModelOptions(2, "second-project".into(), Ok(vec!["eligible".into()])))
            .map_err(|_| "Could not inject current model completion.")?;
        view.progress(hwnd);
        if view.loading_models || view.busy || view.hosted_models != ["eligible"] {
            return Err("The current model lookup did not finish cleanly.".into());
        }
        Ok(())
    })
}

// Keep the common native control state for both views, but do not leave
// invisible native controls in the embedded view's focus or tab order.
unsafe fn stash_controls(hwnd: Handle, instance: Handle) -> ResultText {
    let mut children = Vec::new();
    let mut child = GetWindow(hwnd, 5); // GW_CHILD
    while !child.is_null() {
        let next = GetWindow(child, 2); // GW_HWNDNEXT
        if (10..=1010).contains(&GetWindowLongW(child, -12)) { // GWL_ID
            children.push(child);
        }
        child = next;
    }
    let backing = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_CHILD,
        0, 0, 1, 1, hwnd, null_mut(), instance, null_mut());
    if backing.is_null() { return Err("Could not create the Classroom control host.".into()); }
    for child in children { SetParent(child, backing); }
    BACKING.with(|cell| cell.set(Some(backing)));
    Ok(())
}

unsafe fn restore_controls(hwnd: Handle) {
    if let Some(backing) = BACKING.with(Cell::take) {
        let mut child = GetWindow(backing, 5);
        while !child.is_null() {
            let next = GetWindow(child, 2);
            SetParent(child, hwnd);
            child = next;
        }
        DestroyWindow(backing);
    }
    SetWindowTextW(hwnd, wide("The Tech Academy AI Portal — basic view (WebView2 unavailable)").as_ptr());
    InvalidateRect(hwnd, null(), 1);
}

pub fn run() -> ResultText {
    let smoke = std::env::args_os().any(|arg| arg == "--smoke-hidden" || arg == "--smoke-native-fallback");
    let shared_only = smoke || std::env::args_os().any(|arg| arg == "--shared");
    GUI.with(|cell| *cell.borrow_mut() = Some(Window::new(shared_only, smoke)));
    unsafe {
        InitCommonControlsEx(&CommonControls {
            size: size_of::<CommonControls>() as u32,
            classes: 0x20, // ICC_PROGRESS_CLASS
        });
        let initialized = CoInitializeEx(null_mut(), 2) >= 0;
        let result: ResultText = (|| {
            let instance = GetModuleHandleW(null());
            let class = wide("TTAClassroomNative");
            let window = WindowClass {
                size: size_of::<WindowClass>() as u32,
                style: 0,
                procedure: Some(window_proc),
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: LoadIconW(instance, 101usize as *const u16),
                cursor: LoadCursorW(null_mut(), 32512 as *const u16),
                background: 6usize as Handle,
                menu: null(),
                class: class.as_ptr(),
                small_icon: LoadIconW(instance, 101usize as *const u16),
            };
            if RegisterClassExW(&window) == 0 {
                return Err("Windows could not register the Classroom window.".into());
            }
            let hwnd = CreateWindowExW(
                0x10000,
                class.as_ptr(),
                wide("The Tech Academy AI Portal").as_ptr(),
                0x00cf0000,
                i32::MIN,
                i32::MIN,
                910,
                750,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err("Windows could not open Classroom.".into());
            }
            let native_only = std::env::args_os().any(|arg| arg == "--smoke-native-fallback");
            if native_only {
                let result = verify_hidden_controls(hwnd);
                DestroyWindow(hwnd);
                return result;
            }
            let web = web::View::create(hwnd);
            let mut web_available = web.is_ok();
            if smoke && !web_available {
                DestroyWindow(hwnd);
                return Err(web.err().expect("WebView2 error"));
            }
            match web {
                Ok(view) => {
                    if let Err(error) = stash_controls(hwnd, instance) {
                        DestroyWindow(hwnd);
                        return Err(error);
                    }
                    GUI.with(|cell| cell.borrow_mut().as_mut().expect("window").web = Some(view));
                }
                Err(_) => restore_controls(hwnd),
            }
            SetTimer(hwnd, 1, 80, null_mut());
            if !smoke {
                GUI.with(|cell| {
                    let mut data = cell.borrow_mut();
                    let model = data.as_mut().expect("window");
                    if model.shared_only { model.load_catalogue(hwnd); } else { model.sign_in(hwnd, true); }
                });
                ShowWindow(hwnd, 5);
                if web_available {
                    GUI.with(|cell| {
                        if let Some(web) = cell.borrow().as_ref().and_then(|model| model.web.as_ref()) { web.focus(); }
                    });
                } else {
                    SetFocus(ctrl(hwnd, ID_SIGN_IN));
                }
                UpdateWindow(hwnd);
            }
            let mut msg: Msg = zeroed();
            let start = std::time::Instant::now();
            loop {
                let result = GetMessageW(&mut msg, null_mut(), 0, 0);
                if result < 0 {
                    return Err("Windows stopped the Classroom message loop.".into());
                }
                if result == 0 {
                    break;
                }
                if web_available || IsDialogMessageW(hwnd, &mut msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if smoke {
                    let done = GUI.with(|cell| cell.borrow().as_ref().is_some_and(|model| model.smoke_complete));
                    if done || start.elapsed() > std::time::Duration::from_secs(15) {
                        DestroyWindow(hwnd);
                        return if done { Ok(()) } else { Err("WebView2 did not complete its signed-out HTML and IPC smoke test.".into()) };
                    }
                } else if web_available && start.elapsed() > std::time::Duration::from_secs(15) {
                    let ready = GUI.with(|cell| cell.borrow().as_ref().is_some_and(|model| model.web_ready));
                    if !ready {
                        GUI.with(|cell| { cell.borrow_mut().as_mut().expect("window").web.take(); });
                        restore_controls(hwnd);
                        SetFocus(ctrl(hwnd, ID_SIGN_IN));
                        web_available = false;
                    }
                }
            }
            Ok(())
        })();
        if initialized {
            CoUninitialize();
        }
        if !smoke {
            if let Err(message) = &result {
                ask(null_mut(), "The Tech Academy AI Portal", message, 0x10);
            }
        }
        result
    }
}
