use mcrepl_jexe::{
    cache,
    classify::{self, Evidence},
    command,
    identity::ProcessIdentity,
    ARTIFACTS, JAR,
};
use std::{
    collections::HashMap,
    ffi::{c_void, OsStr, OsString},
    fs,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex, OnceLock,
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Security::*,
    System::{Diagnostics::ToolHelp::*, Threading::*},
    UI::{Controls::SetWindowTheme, HiDpi::*, WindowsAndMessaging::*},
};

const PRODUCT: &str = env!("MCREPL_PRODUCT_NAME");
const TIMER_DISCOVER: usize = 1;
const TIMER_CLOSE: usize = 2;
const DISCOVER_INTERVAL_MS: u32 = 1500;
const WM_WORK_DONE: u32 = WM_APP + 1;
const WM_PROGRESS: u32 = WM_APP + 2;
const IDC_LIST: i32 = 101;
const IDC_RUN: i32 = 102;
const IDC_DETAILS: i32 = 104;
const CREATE_NO_WINDOW_FLAG: u32 = 0x08000000;
const CLIENT_WIDTH: i32 = 430;
const COMPACT_HEIGHT: i32 = 62;
const PICKER_HEIGHT: i32 = 202;
const DETAILS_HEIGHT: i32 = 140;

struct Progress {
    text: String,
    position: u32,
    total: u32,
}

#[derive(Clone, Debug)]
struct Candidate {
    identity: ProcessIdentity,
    java: PathBuf,
    score: i32,
}

#[derive(Default)]
struct App {
    candidates: Vec<Candidate>,
    running: bool,
    close_requested: bool,
    diagnostics: String,
    picker: bool,
    details: bool,
    status: String,
    progress_position: u32,
    progress_total: u32,
}

impl App {
    /// Unscaled client height without the diagnostics.
    fn base_height(&self) -> i32 {
        if self.picker {
            PICKER_HEIGHT
        } else {
            COMPACT_HEIGHT
        }
    }
}

static APP: OnceLock<Mutex<App>> = OnceLock::new();
static BACKGROUND_BRUSH: OnceLock<usize> = OnceLock::new();
static UI_FONT: AtomicUsize = AtomicUsize::new(0);

pub fn run() {
    APP.set(Mutex::new(App::default())).ok();
    unsafe {
        // One launcher at a time: a second launch brings the running one to the front.
        let lock = wide("Local\\mcrepl-jexe-launcher");
        let _instance = CreateMutexW(null(), 1, lock.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let class = wide("McReplLauncherWindow");
            let existing = FindWindowW(class.as_ptr(), null());
            if !existing.is_null() {
                ShowWindow(existing, SW_RESTORE);
                SetForegroundWindow(existing);
            }
            return;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let background = CreateSolidBrush(rgb(25, 27, 31));
        BACKGROUND_BRUSH.set(background as usize).ok();
        replace_font(GetDpiForSystem());
        let instance = GetModuleHandleW(null());
        let class = wide("McReplLauncherWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: background,
            ..zeroed()
        };
        RegisterClassW(&wc);
        let title = wide(PRODUCT);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            scale_for_dpi(CLIENT_WIDTH, GetDpiForSystem()),
            scale_for_dpi(106, GetDpiForSystem()),
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        let mut msg = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let old_font = replace_font(GetDpiForWindow(hwnd));
            if old_font != 0 {
                DeleteObject(old_font as _);
            }
            {
                let mut app = APP.get().unwrap().lock().unwrap();
                app.status = "Waiting for Minecraft…".into();
                app.progress_total = 1;
            }
            // resize_window below places the controls and gives them their font.
            control(
                hwnd,
                "LISTBOX",
                "",
                WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32,
                IDC_LIST,
            );
            control(hwnd, "BUTTON", "Run", BS_DEFPUSHBUTTON as u32, IDC_RUN);
            control(
                hwnd,
                "EDIT",
                "",
                (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL,
                IDC_DETAILS,
            );
            let dark = wide("DarkMode_Explorer");
            SetWindowTheme(GetDlgItem(hwnd, IDC_DETAILS), dark.as_ptr(), null());
            resize_window(hwnd);
            SetTimer(hwnd, TIMER_DISCOVER, DISCOVER_INTERVAL_MS, None);
            discover_and_update(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_DISCOVER => {
            discover_and_update(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_CLOSE => {
            KillTimer(hwnd, TIMER_CLOSE);
            DestroyWindow(hwnd);
            0
        }
        WM_DPICHANGED => {
            let suggested = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let old_font = replace_font((wp & 0xffff) as u32);
            layout_controls(hwnd);
            if old_font != 0 {
                DeleteObject(old_font as _);
            }
            resize_window(hwnd);
            InvalidateRect(hwnd, null(), 1);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            if id == IDC_RUN || (id == IDC_LIST && ((wp >> 16) as u16) == LBN_DBLCLK as u16) {
                start_selected(hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            if x >= scale(hwnd, 382) && y <= scale(hwnd, 36) {
                let mut app = APP.get().unwrap().lock().unwrap();
                app.details = !app.details;
                if app.details {
                    set_diagnostics(hwnd, &app.diagnostics);
                }
                let shown = app.details;
                drop(app);
                ShowWindow(
                    GetDlgItem(hwnd, IDC_DETAILS),
                    if shown { SW_SHOW } else { SW_HIDE },
                );
                resize_window(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_PROGRESS => {
            let progress = Box::from_raw(lp as *mut Progress);
            let mut app = APP.get().unwrap().lock().unwrap();
            app.status = progress.text;
            app.progress_position = progress.position;
            app.progress_total = progress.total;
            drop(app);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_WORK_DONE => {
            let result = Box::from_raw(lp as *mut Result<String, String>);
            let (status, detail, succeeded) = match *result {
                Ok(s) => ("Completed successfully.", s, true),
                Err(e) => ("Could not complete the run.", e, false),
            };
            let mut app = APP.get().unwrap().lock().unwrap();
            app.status = status.into();
            app.diagnostics = detail.clone();
            app.progress_position = if succeeded {
                ARTIFACTS.len() as u32 + 2
            } else {
                0
            };
            app.progress_total = ARTIFACTS.len() as u32 + 2;
            let has_candidates = !app.candidates.is_empty();
            let close_requested = app.close_requested;
            drop(app);
            if close_requested {
                DestroyWindow(hwnd);
                return 0;
            }
            set_diagnostics(hwnd, &detail);
            APP.get().unwrap().lock().unwrap().running = false;
            InvalidateRect(hwnd, null(), 0);
            if succeeded {
                KillTimer(hwnd, TIMER_DISCOVER);
                SetTimer(hwnd, TIMER_CLOSE, 1000, None);
            } else {
                // Offer Run again, also when the single match was started automatically.
                if has_candidates {
                    APP.get().unwrap().lock().unwrap().picker = true;
                    ShowWindow(GetDlgItem(hwnd, IDC_LIST), SW_SHOW);
                    ShowWindow(GetDlgItem(hwnd, IDC_RUN), SW_SHOW);
                    resize_window(hwnd);
                }
                SetTimer(hwnd, TIMER_DISCOVER, DISCOVER_INTERVAL_MS, None);
            }
            0
        }
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut client: RECT = zeroed();
            GetClientRect(hwnd, &mut client);
            FillRect(dc, &client, *BACKGROUND_BRUSH.get().unwrap() as _);
            SelectObject(dc, UI_FONT.load(Ordering::Relaxed) as _);
            SetBkMode(dc, 1);
            let app = APP.get().unwrap().lock().unwrap();
            SetTextColor(dc, rgb(235, 237, 240));
            let mut status_rect = RECT {
                left: scale(hwnd, 14),
                top: scale(hwnd, 8),
                right: scale(hwnd, 378),
                bottom: scale(hwnd, 35),
            };
            let status = wide(&app.status);
            DrawTextW(
                dc,
                status.as_ptr(),
                -1,
                &mut status_rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
            SetTextColor(dc, rgb(139, 198, 155));
            let mut info_rect = RECT {
                left: scale(hwnd, 388),
                top: scale(hwnd, 8),
                right: scale(hwnd, 416),
                bottom: scale(hwnd, 35),
            };
            let info = wide("i");
            DrawTextW(
                dc,
                info.as_ptr(),
                -1,
                &mut info_rect,
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
            );
            let track = RECT {
                left: scale(hwnd, 14),
                top: scale(hwnd, 44),
                right: scale(hwnd, 416),
                bottom: scale(hwnd, 48),
            };
            let track_brush = CreateSolidBrush(rgb(52, 56, 63));
            FillRect(dc, &track, track_brush);
            DeleteObject(track_brush as _);
            if app.progress_total > 0 && app.progress_position > 0 {
                let width = scale(hwnd, 402) * app.progress_position.min(app.progress_total) as i32
                    / app.progress_total as i32;
                let fill = RECT {
                    right: scale(hwnd, 14) + width,
                    ..track
                };
                let accent = CreateSolidBrush(rgb(80, 177, 108));
                FillRect(dc, &fill, accent);
                DeleteObject(accent as _);
            }
            drop(app);
            EndPaint(hwnd, &paint);
            0
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let dc = wp as HDC;
            SetTextColor(dc, rgb(224, 227, 231));
            SetBkColor(dc, rgb(25, 27, 31));
            *BACKGROUND_BRUSH.get().unwrap() as _
        }
        WM_CLOSE => {
            // A run in progress finishes (or reverts) first; WM_WORK_DONE then closes the window.
            let mut app = APP.get().unwrap().lock().unwrap();
            if app.running {
                app.close_requested = true;
                app.status = "Closing after the current run…".into();
                drop(app);
                InvalidateRect(hwnd, null(), 0);
            } else {
                drop(app);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn control(hwnd: HWND, class: &str, text: &str, style: u32, id: i32) {
    let class = wide(class);
    let text = wide(text);
    CreateWindowExW(
        0,
        class.as_ptr(),
        text.as_ptr(),
        WS_CHILD | style,
        0,
        0,
        0,
        0,
        hwnd,
        id as _,
        GetModuleHandleW(null()),
        null(),
    );
}
unsafe fn set_text(hwnd: HWND, text: &str) {
    let w = wide(text);
    SetWindowTextW(hwnd, w.as_ptr());
}
unsafe fn set_diagnostics(hwnd: HWND, text: &str) {
    set_text(GetDlgItem(hwnd, IDC_DETAILS), &text.replace('\n', "\r\n"));
}

unsafe fn resize_window(hwnd: HWND) {
    let app = APP.get().unwrap().lock().unwrap();
    let client_height = app.base_height() + if app.details { DETAILS_HEIGHT } else { 0 };
    drop(app);
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: scale(hwnd, CLIENT_WIDTH),
        bottom: scale(hwnd, client_height),
    };
    AdjustWindowRectExForDpi(
        &mut rect,
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        0,
        0,
        GetDpiForWindow(hwnd),
    );
    SetWindowPos(
        hwnd,
        null_mut(),
        0,
        0,
        rect.right - rect.left,
        rect.bottom - rect.top,
        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
    layout_controls(hwnd);
}

unsafe fn layout_controls(hwnd: HWND) {
    let base = APP.get().unwrap().lock().unwrap().base_height();
    let font = UI_FONT.load(Ordering::Relaxed);
    for id in [IDC_LIST, IDC_RUN, IDC_DETAILS] {
        SendMessageW(GetDlgItem(hwnd, id), WM_SETFONT, font, 1);
    }
    let place = |id, x, y, width, height| {
        MoveWindow(
            GetDlgItem(hwnd, id),
            scale(hwnd, x),
            scale(hwnd, y),
            scale(hwnd, width),
            scale(hwnd, height),
            1,
        );
    };
    place(IDC_LIST, 18, 65, 398, 96);
    place(IDC_RUN, 332, 170, 84, 26);
    place(IDC_DETAILS, 14, base + 8, 402, DETAILS_HEIGHT - 16);
}

unsafe fn replace_font(dpi: u32) -> usize {
    let face = wide("Segoe UI");
    let font = CreateFontW(
        -scale_for_dpi(16, dpi),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        face.as_ptr(),
    );
    UI_FONT.swap(font as usize, Ordering::Relaxed)
}

unsafe fn scale(hwnd: HWND, value: i32) -> i32 {
    scale_for_dpi(value, GetDpiForWindow(hwnd))
}

fn scale_for_dpi(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

unsafe fn discover_and_update(hwnd: HWND) {
    if APP.get().unwrap().lock().unwrap().running {
        return;
    }
    let candidates = discover();
    let mut app = APP.get().unwrap().lock().unwrap();
    let changed = app
        .candidates
        .iter()
        .map(|c| &c.identity)
        .collect::<Vec<_>>()
        != candidates.iter().map(|c| &c.identity).collect::<Vec<_>>();
    if !changed {
        return;
    }
    app.candidates = candidates;
    let list = GetDlgItem(hwnd, IDC_LIST);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for c in &app.candidates {
        let label = format!(
            "Minecraft — PID {} — {} (confidence {})",
            c.identity.pid,
            c.java.display(),
            c.score
        );
        let w = wide(&label);
        SendMessageW(list, LB_ADDSTRING, 0, w.as_ptr() as _);
    }
    match app.candidates.len() {
        0 => {
            app.picker = false;
            app.status = "Waiting for Minecraft…".into();
            app.progress_position = 0;
            app.progress_total = 1;
            ShowWindow(list, SW_HIDE);
            ShowWindow(GetDlgItem(hwnd, IDC_RUN), SW_HIDE);
            drop(app);
            resize_window(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
        1 => {
            app.picker = false;
            app.status = "Minecraft found. Preparing…".into();
            SendMessageW(list, LB_SETCURSEL, 0, 0);
            drop(app);
            resize_window(hwnd);
            InvalidateRect(hwnd, null(), 0);
            start_selected(hwnd);
        }
        n => {
            app.picker = true;
            app.status = format!("{n} Minecraft instances found. Choose one:");
            ShowWindow(list, SW_SHOW);
            ShowWindow(GetDlgItem(hwnd, IDC_RUN), SW_SHOW);
            SendMessageW(list, LB_SETCURSEL, 0, 0);
            drop(app);
            resize_window(hwnd);
            InvalidateRect(hwnd, null(), 0);
        }
    }
}

unsafe fn start_selected(hwnd: HWND) {
    let mut app = APP.get().unwrap().lock().unwrap();
    if app.running || app.candidates.is_empty() {
        return;
    }
    let idx = SendMessageW(GetDlgItem(hwnd, IDC_LIST), LB_GETCURSEL, 0, 0);
    if idx == LB_ERR as isize {
        return;
    }
    let c = app.candidates[idx as usize].clone();
    app.running = true;
    drop(app);
    KillTimer(hwnd, TIMER_DISCOVER);
    let hwnd_value = hwnd as usize;
    thread::spawn(move || {
        let report = |text: String, position: u32, total: u32| unsafe {
            PostMessageW(
                hwnd_value as HWND,
                WM_PROGRESS,
                0,
                Box::into_raw(Box::new(Progress {
                    text,
                    position,
                    total,
                })) as _,
            );
        };
        let result = execute(c, report);
        persist_last_result(&result);
        unsafe {
            PostMessageW(
                hwnd_value as HWND,
                WM_WORK_DONE,
                0,
                Box::into_raw(Box::new(result)) as _,
            );
        }
    });
}

fn persist_last_result(result: &Result<String, String>) {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let dir = Path::new(&local).join("mcREPL").join("apps");
    let _ = fs::create_dir_all(&dir);
    let text = match result {
        Ok(s) => format!("success\n{s}\n"),
        Err(e) => format!("failure\n{e}\n"),
    };
    let _ = fs::write(dir.join("last-run.log"), text);
}

fn execute<F>(candidate: Candidate, mut report: F) -> Result<String, String>
where
    F: FnMut(String, u32, u32),
{
    let mut diagnostics = Vec::new();
    let total = ARTIFACTS.len() as u32 + 2;
    report("Extracting embedded files…".into(), 0, total);
    validate_identity(&candidate)
        .map_err(|e| format!("Selected process changed or exited: {e}"))?;
    let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?;
    let target_temp = Path::new(&local).join("Temp");
    let mut entries = Vec::with_capacity(ARTIFACTS.len() + 1);
    entries.push(JAR);
    entries.extend_from_slice(ARTIFACTS);
    let paths = cache::install(Path::new(&local), &entries).map_err(|e| format!("Cache: {e}"))?;
    report("Injecting mcREPL…".into(), 1, total);
    let jar = &paths[0];
    let state_dir = Path::new(&local)
        .join("mcREPL")
        .join("apps")
        .join(".attach-state");
    fs::create_dir_all(&state_dir).map_err(|e| format!("Attachment state: {e}"))?;
    prune_attach_state(&state_dir);
    let state = state_dir.join(format!("attached-{}", candidate.identity.key(&JAR.hash)));
    // Attachment is judged by a read-only probe before any change; toggle results are for toggles.
    validate_identity(&candidate).map_err(|e| format!("Game exited: {e}"))?;
    let attached = state.exists()
        && invoke(
            &candidate.java,
            &command::info_args(jar, candidate.identity.pid),
            &target_temp,
        )
        .is_ok();
    if !attached {
        let _ = fs::remove_file(&state);
        validate_identity(&candidate).map_err(|e| format!("Game exited: {e}"))?;
        let output = invoke(
            &candidate.java,
            &command::attach_args(jar, candidate.identity.pid),
            &target_temp,
        )
        .map_err(|e| format!("Attach failed: {e}"))?;
        diagnostics.push(format!("attach: {output}"));
        fs::write(&state, b"attached").map_err(|e| e.to_string())?;
    }
    report("mcREPL ready.".into(), 2, total);
    let toggle = |artifact: &Path| {
        invoke(
            &candidate.java,
            &command::toggle_args(jar, candidate.identity.pid, artifact),
            &target_temp,
        )
    };
    // Resident modules changed so far and how; a later failure reverts each of them.
    let mut changed: Vec<(&Path, command::ResidentChange)> = Vec::new();
    for (index, artifact) in paths[1..].iter().enumerate() {
        report(
            format!("Running module {} of {}…", index + 1, ARTIFACTS.len()),
            index as u32 + 2,
            total,
        );
        let outcome = command::run_when_ready(
            || {
                validate_identity(&candidate)
                    .map_err(|e| command::InvocationError::message(format!("Game exited: {e}")))?;
                toggle(artifact)
            },
            || {
                report(
                    "Waiting for Minecraft to finish starting…".into(),
                    index as u32 + 2,
                    total,
                );
                thread::sleep(std::time::Duration::from_millis(1_500));
                Ok(())
            },
        );
        let output = match outcome {
            Ok(output) => output,
            Err(failure) => {
                let mut message = format!("Run failed: {failure}");
                for (done, change) in changed.iter().rev() {
                    let reverted = validate_identity(&candidate)
                        .map_err(command::InvocationError::message)
                        .and_then(|()| {
                            invoke(
                                &candidate.java,
                                &command::revert_args(jar, candidate.identity.pid, done, *change),
                                &target_temp,
                            )
                        });
                    match reverted {
                        Ok(_) => message.push_str(&format!("\nReverted {}", done.display())),
                        Err(e) => {
                            message.push_str(&format!("\nCould not revert {}: {e}", done.display()))
                        }
                    }
                }
                return Err(message);
            }
        };
        if let Some(change) = command::resident_change(&output) {
            changed.push((artifact, change));
        }
        diagnostics.push(format!("run {}: {output}", artifact.display()));
        report(
            format!("Finished module {} of {}.", index + 1, ARTIFACTS.len()),
            index as u32 + 3,
            total,
        );
    }
    Ok(format!(
        "PID {}: executed {} artifact(s).\n{}",
        candidate.identity.pid,
        ARTIFACTS.len(),
        diagnostics.join("\n")
    ))
}

/// Removes records of attachments to processes that have exited (or whose PID was reused).
fn prune_attach_state(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let mut parts = name.strip_prefix("attached-").unwrap_or("").splitn(3, '-');
        let pid = parts.next().and_then(|pid| pid.parse::<u32>().ok());
        let creation = parts
            .next()
            .and_then(|time| u64::from_str_radix(time, 16).ok());
        let (Some(pid), Some(creation)) = (pid, creation) else {
            continue;
        };
        let alive = query_process(pid).is_some_and(|p| p.identity.creation_time == creation);
        if !alive {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn invoke(
    java: &Path,
    args: &[OsString],
    target_temp: &Path,
) -> Result<String, command::InvocationError> {
    let out = Command::new(java)
        .args(args)
        .env("TEMP", target_temp)
        .env("TMP", target_temp)
        .env("TMPDIR", target_temp)
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| command::InvocationError::message(format!("{}: {e}", java.display())))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(if stdout.is_empty() {
            "mcREPL completed".into()
        } else {
            stdout
        })
    } else {
        Err(command::InvocationError::process(
            out.status.code(),
            &stdout,
            &stderr,
        ))
    }
}

fn validate_identity(c: &Candidate) -> Result<(), String> {
    let now = query_process(c.identity.pid).ok_or("process unavailable")?;
    if now.identity != c.identity {
        return Err("PID was reused".into());
    }
    if !same_user(c.identity.pid) {
        return Err("target is not owned by the current user".into());
    }
    Ok(())
}

fn discover() -> Vec<Candidate> {
    let titles = window_titles();
    let processes = all_processes();
    let paths: HashMap<u32, &Path> = processes
        .iter()
        .map(|(p, _)| (p.identity.pid, p.executable.as_path()))
        .collect();
    let mut out = Vec::new();
    for (process, parent_pid) in &processes {
        let pid = process.identity.pid;
        let executable = process.executable.to_string_lossy();
        if !classify::is_java(&executable) || !same_user(pid) {
            continue;
        }
        let command_line = command_line(pid);
        let parent = paths.get(parent_pid).map(|path| path.to_string_lossy());
        let evidence = Evidence {
            command_line: command_line.as_deref(),
            executable: Some(&executable),
            parent_executable: parent.as_deref(),
            window_title: titles.get(&pid).map(String::as_str),
        };
        if let Some(score) = classify::score(&evidence) {
            out.push(Candidate {
                identity: process.identity.clone(),
                java: process.executable.clone(),
                score,
            })
        }
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.score));
    out
}

/// Closes a process, token, or snapshot handle when it goes out of scope.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct Process {
    identity: ProcessIdentity,
    executable: PathBuf,
}

/// Every process that can be queried, with its parent's PID.
fn all_processes() -> Vec<(Process, u32)> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return vec![];
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut out = vec![];
        let mut ok = Process32FirstW(snapshot.0, &mut entry);
        while ok != 0 {
            if let Some(process) = query_process(entry.th32ProcessID) {
                out.push((process, entry.th32ParentProcessID))
            }
            ok = Process32NextW(snapshot.0, &mut entry);
        }
        out
    }
}

fn open_process(pid: u32) -> Option<Handle> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    (!handle.is_null()).then(|| Handle(handle))
}

fn query_process(pid: u32) -> Option<Process> {
    let process = open_process(pid)?;
    unsafe {
        let mut path = vec![0u16; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        let (mut created, mut exited, mut kernel, mut user) =
            (zeroed::<FILETIME>(), zeroed(), zeroed(), zeroed());
        if GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) == 0 {
            return None;
        }
        Some(Process {
            identity: ProcessIdentity {
                pid,
                creation_time: ((created.dwHighDateTime as u64) << 32)
                    | created.dwLowDateTime as u64,
            },
            executable: PathBuf::from(OsString::from_wide(&path[..len as usize])),
        })
    }
}

const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        class: u32,
        info: *mut c_void,
        len: u32,
        returned: *mut u32,
    ) -> i32;
}

/// A zeroed buffer of at least `bytes` bytes, aligned for the pointer-bearing structures that
/// Windows writes at its start.
fn aligned_buffer(bytes: u32) -> Vec<u64> {
    vec![0; (bytes as usize).div_ceil(size_of::<u64>())]
}

fn command_line(pid: u32) -> Option<String> {
    let process = open_process(pid)?;
    unsafe {
        let mut needed = 0;
        NtQueryInformationProcess(
            process.0,
            PROCESS_COMMAND_LINE_INFORMATION,
            null_mut(),
            0,
            &mut needed,
        );
        if (needed as usize) < size_of::<UNICODE_STRING>() {
            return None;
        }
        let mut buffer = aligned_buffer(needed);
        if NtQueryInformationProcess(
            process.0,
            PROCESS_COMMAND_LINE_INFORMATION,
            buffer.as_mut_ptr() as _,
            needed,
            &mut needed,
        ) < 0
        {
            return None;
        }
        let text = &*(buffer.as_ptr() as *const UNICODE_STRING);
        if text.Buffer.is_null() {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            text.Buffer,
            (text.Length / 2) as usize,
        )))
    }
}

fn same_user(pid: u32) -> bool {
    let Some(process) = open_process(pid) else {
        return false;
    };
    unsafe {
        token_user(process.0)
            .zip(token_user(GetCurrentProcess()))
            .is_some_and(|(a, b)| user_sids_equal(&a, &b))
    }
}

/// The process's `TOKEN_USER`, followed by the SID it points to.
unsafe fn token_user(process: HANDLE) -> Option<Vec<u64>> {
    let mut token = null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
        return None;
    }
    let token = Handle(token);
    let mut needed = 0;
    GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut needed);
    if (needed as usize) < size_of::<TOKEN_USER>() {
        return None;
    }
    let mut user = aligned_buffer(needed);
    let ok = GetTokenInformation(
        token.0,
        TokenUser,
        user.as_mut_ptr() as _,
        needed,
        &mut needed,
    );
    (ok != 0).then_some(user)
}

/// Compares two buffers that [`token_user`] returned.
unsafe fn user_sids_equal(a: &[u64], b: &[u64]) -> bool {
    let sid = |user: &[u64]| (*(user.as_ptr() as *const TOKEN_USER)).User.Sid;
    EqualSid(sid(a), sid(b)) != 0
}

fn window_titles() -> HashMap<u32, String> {
    unsafe extern "system" fn cb(hwnd: HWND, param: LPARAM) -> i32 {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let n = GetWindowTextLengthW(hwnd);
            if n == 0 {
                return 1;
            }
            let mut b = vec![0u16; n as usize + 1];
            GetWindowTextW(hwnd, b.as_mut_ptr(), b.len() as i32);
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            (*(param as *mut HashMap<u32, String>))
                .insert(pid, String::from_utf16_lossy(&b[..n as usize]));
            1
        }
    }
    let mut m = HashMap::new();
    unsafe {
        EnumWindows(Some(cb), &mut m as *mut _ as _);
    }
    m
}
fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hmodule;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        char_set: u32,
        output_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face: *const u16,
    ) -> Hgdiobj;
}
type Hgdiobj = *mut c_void;
type Hmodule = *mut c_void;
const fn rgb(red: u32, green: u32, blue: u32) -> u32 {
    red | (green << 8) | (blue << 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_identity_of_a_process() {
        let pid = std::process::id();
        let process = query_process(pid).unwrap();
        assert_eq!(process.identity.pid, pid);
        assert_ne!(process.identity.creation_time, 0);
        let own = std::env::current_exe().unwrap();
        assert_eq!(process.executable.file_name(), own.file_name());
        assert!(same_user(pid));
        assert!(all_processes()
            .iter()
            .any(|(found, _)| found.identity == process.identity));
    }

    #[test]
    fn reads_the_command_line_of_a_process() {
        let own = std::env::current_exe().unwrap();
        let name = own.file_stem().unwrap().to_string_lossy().into_owned();
        assert!(command_line(std::process::id()).unwrap().contains(&name));
    }

    #[test]
    fn a_missing_process_has_no_identity() {
        // The idle process, PID 0, can never be opened.
        assert!(query_process(0).is_none());
        assert!(command_line(0).is_none());
        assert!(!same_user(0));
    }
}
