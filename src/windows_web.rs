use super::*;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use serde::Deserialize;
use std::{borrow::Cow, collections::VecDeque, num::NonZeroIsize, rc::Rc};
use wry::{http, NewWindowResponse, Rect as WebRect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

// Windows maps this synthetic origin to an in-process handler. Nothing listens
// on a network socket and no remote page receives the desktop IPC bridge.
const PAGE: &str = "https://tta-classroom.local.invalid/";
const URL: &str = "tta-classroom://local.invalid/";
const HOST: &str = "tta-classroom.local.invalid";

#[derive(Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "kebab-case", deny_unknown_fields)]
pub(super) enum Command {
    Ready,
    SignIn(bool),
    SignOut,
    Changelog,
    Help,
    Refresh,
    Folder,
    Stage,
    Workspace,
    Opencode,
    Codex,
    InstallCodex,
    Setup,
    ChatPrompt(String),
    ChatClear,
    ChatStop,
    ChatRetry,
    ChatEdit,
    ChatAttach,
    ChatDetach(usize),
    CodeStop,
    CodeAttach,
    UndoChanges,
    ClearChanges,
    OpenUpdate,
    OpenChat(String),
    ForgetChat(String),
    OpenCodeSession(String),
    ChatConsent(bool),
    CodexConsent(bool),
    OpencodeConsent,
    Theme(String),
    OpenFolder,
    OpenPage(String),
    OpenDiagnostics,
    RunSelfTest,
    ProblemSnapshot,
    ReportProblem(ProblemReport),
    OwnKeySave(OwnKeyInput),
    OwnKeyRemove(String),
    OwnKeyUse(String),
    CloneRepo(String),
    RunProject,
    OpenRecent(String),
    CodingPrompt(String),
    CloseCodex,
    Project(String),
    Model(String),
    App(AppCommand),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProblemReport {
    pub(super) text: String,
    pub(super) picture: bool,
    #[serde(default)]
    pub(super) send: bool,
}
/// A staff member's own API key, typed into the portal. Never logged.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OwnKeyInput {
    pub(super) provider: String,
    pub(super) key: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AppCommand {
    pub(super) id: String,
    pub(super) action: StoreAction,
}
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum StoreAction { Open, Add, Install, Update, Web }

struct Hwnd(NonZeroIsize);
impl HasWindowHandle for Hwnd {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // The window thread keeps this HWND alive until after WebView closes.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
    }
}

pub(super) struct View {
    view: WebView,
    commands: Rc<RefCell<VecDeque<Command>>>,
    last: RefCell<Option<String>>,
    _data: tempfile::TempDir,
}

impl View {
    pub(super) fn create(hwnd: Handle) -> Result<Self, String> {
        let window = Hwnd(NonZeroIsize::new(hwnd as isize).ok_or("No Classroom window")?);
        let commands = Rc::new(RefCell::new(VecDeque::new()));
        let queue = Rc::clone(&commands);
        let data = tempfile::Builder::new().prefix("tta-classroom-web-").tempdir()
            .map_err(|_| "Could not create a temporary Classroom web profile.")?;
        let mut context = WebContext::new(Some(data.path().to_owned()));
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_https_scheme(true)
            .with_incognito(true)
            // The default Wry Chromium flags include disabling SmartScreen.
            // Keep the platform defaults for this local-only app.
            .with_additional_browser_args("")
            .with_background_color((250, 248, 242, 255))
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_devtools(false)
            .with_default_context_menus(false)
            .with_browser_accelerator_keys(false)
            .with_initialization_script("window.addEventListener('dragover', e => e.preventDefault()); window.addEventListener('drop', e => e.preventDefault());")
            .with_navigation_handler(|url| url == PAGE)
            .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
            .with_custom_protocol("tta-classroom".into(), |_, request| assets(request))
            .with_ipc_handler(move |message| {
                if message.uri().to_string() == PAGE && message.body().len() <= 32_768 {
                    if let (Ok(command), Ok(mut queue)) =
                        (serde_json::from_str(message.body()), queue.try_borrow_mut())
                    {
                        if queue.len() < 16 {
                            queue.push_back(command);
                        }
                    }
                }
            })
            .with_url(URL)
            .with_bounds(Self::bounds(hwnd))
            .build_as_child(&window)
            .map_err(|error| format!("Windows could not open the Classroom web interface: {error}"))?;
        Ok(Self { view, commands, last: RefCell::new(None), _data: data })
    }

    fn bounds(hwnd: Handle) -> WebRect {
        let mut area: Rect = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area); }
        WebRect {
            position: wry::dpi::PhysicalPosition::new(0, 0).into(),
            size: wry::dpi::PhysicalSize::new(area.right.max(1) as u32, area.bottom.max(1) as u32).into(),
        }
    }

    pub(super) fn resize(&self, hwnd: Handle) {
        let _ = self.view.set_bounds(Self::bounds(hwnd));
    }

    pub(super) fn focus(&self) { let _ = self.view.focus(); }

    pub(super) fn take_commands(&self) -> VecDeque<Command> {
        std::mem::take(&mut *self.commands.borrow_mut())
    }

    pub(super) fn render(&self, state: &serde_json::Value) {
        let state = state.to_string();
        let mut last = self.last.borrow_mut();
        if last.as_ref() == Some(&state) { return; }
        // Encode the string separately from the JSON payload. JS data cannot
        // become executable, including HTML-looking catalogue text.
        if let Ok(encoded) = serde_json::to_string(&state) {
            let script = format!("window.renderClassroom?.(JSON.parse({encoded}))");
            if self.view.evaluate_script(&script).is_ok() {
                *last = Some(state);
            }
        }
    }

    pub(super) fn invalidate(&self) {
        self.last.borrow_mut().take();
    }

    pub(super) fn smoke_click(&self) {
        // A test-only synthetic command checks the actual JS document, hosted
        // assets and WebView-to-Rust message boundary, without launching OAuth.
        let _ = self.view.evaluate_script(
            "if (document.querySelector('[data-command=sign-in]:not(:disabled)') && !document.getElementById('sign-in').hidden && document.getElementById('classroom').hidden && getComputedStyle(document.getElementById('sign-in')).display === 'grid') { window.ipc.postMessage(JSON.stringify({type:'sign-in',value:false})); }"
        );
    }
}

/// Background scenes drawn by ci/make-backgrounds.py; one per Appearance choice.
fn artwork(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "/art/game.svg" => include_bytes!("classroom_web/art/game.svg"),
        "/art/movies.svg" => include_bytes!("classroom_web/art/movies.svg"),
        "/art/cartoon.svg" => include_bytes!("classroom_web/art/cartoon.svg"),
        "/art/scifi.svg" => include_bytes!("classroom_web/art/scifi.svg"),
        "/art/bangladesh.svg" => include_bytes!("classroom_web/art/bangladesh.svg"),
        "/art/ocean.svg" => include_bytes!("classroom_web/art/ocean.svg"),
        "/art/aurora.svg" => include_bytes!("classroom_web/art/aurora.svg"),
        "/art/waves.svg" => include_bytes!("classroom_web/art/waves.svg"),
        "/art/mountains.svg" => include_bytes!("classroom_web/art/mountains.svg"),
        "/art/dhaka.svg" => include_bytes!("classroom_web/art/dhaka.svg"),
        "/art/teagarden.svg" => include_bytes!("classroom_web/art/teagarden.svg"),
        "/art/circuit.svg" => include_bytes!("classroom_web/art/circuit.svg"),
        "/art/dinosaurs.svg" => include_bytes!("classroom_web/art/dinosaurs.svg"),
        "/art/jungle.svg" => include_bytes!("classroom_web/art/jungle.svg"),
        "/art/candy.svg" => include_bytes!("classroom_web/art/candy.svg"),
        _ => return None,
    })
}

fn assets(request: http::Request<Vec<u8>>) -> http::Response<Cow<'static, [u8]>> {
    let uri = request.uri();
    // Wry normally rewrites the request back to the original custom scheme
    // before dispatch; handle both its synthetic HTTPS and custom form.
    let known_origin = matches!((uri.scheme_str(), uri.authority().map(|name| name.as_str())),
        (Some("https"), Some(HOST)) | (Some("tta-classroom"), Some("local.invalid")));
    let file: Option<(&str, &'static [u8])> = if request.method() != http::Method::GET || !known_origin || uri.query().is_some() {
        None
    } else {
        match uri.path() {
            "/" => Some(("text/html; charset=utf-8", include_bytes!("classroom_web/index.html"))),
            "/classroom.css" => Some(("text/css; charset=utf-8", include_bytes!("classroom_web/classroom.css"))),
            "/classroom.js" => Some(("text/javascript; charset=utf-8", include_bytes!("classroom_web/classroom.js"))),
            "/brand.png" => Some(("image/png", include_bytes!("../assets/tta-logo.png"))),
            path => artwork(path).map(|bytes| ("image/svg+xml", bytes)).or_else(|| path.strip_prefix("/icons/").and_then(|key| key.strip_suffix(".png"))
                .and_then(crate::app_icons::png)
                .map(|bytes| ("image/png", bytes))),
        }
    };
    let (status, kind, bytes) = file.map_or((404, "text/plain", &b"Not found"[..]), |(kind, bytes)| (200, kind, bytes));
    http::Response::builder().status(status).header("Content-Type", kind)
        .header("Cache-Control", "no-store").header("X-Content-Type-Options", "nosniff")
        .body(Cow::Borrowed(bytes)).expect("static asset response")
}
