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
    sync::{Mutex, OnceLock},
    thread,
};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    System::{Diagnostics::ToolHelp::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

const PRODUCT: &str = env!("MCREPL_PRODUCT_NAME");
const TIMER_DISCOVER: usize = 1;
const WM_WORK_DONE: u32 = WM_APP + 1;
const IDC_LIST: i32 = 101;
const IDC_RUN: i32 = 102;
const IDC_DETAILS: i32 = 103;
const CREATE_NO_WINDOW_FLAG: u32 = 0x08000000;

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
    diagnostics: String,
}
static APP: OnceLock<Mutex<App>> = OnceLock::new();

pub fn run() {
    APP.set(Mutex::new(App::default())).ok();
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = wide("McReplLauncherWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (5 + 1) as _,
            ..zeroed()
        };
        RegisterClassW(&wc);
        let title = wide(PRODUCT);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            520,
            360,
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
            let font = GetStockObject(DEFAULT_GUI_FONT);
            control(
                hwnd,
                "STATIC",
                "Waiting for Minecraft…",
                WS_CHILD | WS_VISIBLE,
                18,
                16,
                470,
                24,
                100,
                font,
            );
            control(
                hwnd,
                "LISTBOX",
                "",
                WS_CHILD | WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32,
                18,
                48,
                470,
                120,
                IDC_LIST,
                font,
            );
            control(
                hwnd,
                "BUTTON",
                "Run",
                WS_CHILD | BS_DEFPUSHBUTTON as u32,
                398,
                178,
                90,
                30,
                IDC_RUN,
                font,
            );
            control(
                hwnd,
                "BUTTON",
                "Diagnostics",
                WS_CHILD | WS_VISIBLE | BS_AUTOCHECKBOX as u32 | BS_PUSHLIKE as u32,
                18,
                178,
                110,
                30,
                IDC_DETAILS,
                font,
            );
            control(
                hwnd,
                "EDIT",
                "",
                WS_CHILD
                    | WS_BORDER
                    | ES_MULTILINE as u32
                    | ES_READONLY as u32
                    | ES_AUTOVSCROLL as u32
                    | WS_VSCROLL,
                18,
                218,
                470,
                94,
                104,
                font,
            );
            SetTimer(hwnd, TIMER_DISCOVER, 1500, None);
            discover_and_update(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_DISCOVER => {
            discover_and_update(hwnd);
            0
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            if id == IDC_RUN || (id == IDC_LIST && ((wp >> 16) as u16) == LBN_DBLCLK as u16) {
                start_selected(hwnd);
            }
            if id == IDC_DETAILS {
                let shown = IsWindowVisible(GetDlgItem(hwnd, 104)) != 0;
                if !shown {
                    let diagnostics = APP.get().unwrap().lock().unwrap().diagnostics.clone();
                    set_text(GetDlgItem(hwnd, 104), &diagnostics);
                }
                ShowWindow(GetDlgItem(hwnd, 104), if shown { SW_HIDE } else { SW_SHOW });
            }
            0
        }
        WM_WORK_DONE => {
            let result = Box::from_raw(lp as *mut Result<String, String>);
            let (status, detail) = match *result {
                Ok(s) => ("Completed successfully.", s),
                Err(e) => ("Could not complete the run.", e),
            };
            set_text(GetDlgItem(hwnd, 100), status);
            APP.get().unwrap().lock().unwrap().diagnostics = detail.clone();
            append_diag(hwnd, &detail);
            APP.get().unwrap().lock().unwrap().running = false;
            SetTimer(hwnd, TIMER_DISCOVER, 1500, None);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn control(
    hwnd: HWND,
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    font: Hgdiobj,
) {
    let c = wide(class);
    let t = wide(text);
    let ctl = CreateWindowExW(
        0,
        c.as_ptr(),
        t.as_ptr(),
        style,
        x,
        y,
        w,
        h,
        hwnd,
        id as _,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(ctl, WM_SETFONT, font as _, 1);
}
unsafe fn set_text(hwnd: HWND, text: &str) {
    let w = wide(text);
    SetWindowTextW(hwnd, w.as_ptr());
}
unsafe fn append_diag(hwnd: HWND, text: &str) {
    let edit = GetDlgItem(hwnd, 104);
    set_text(edit, text);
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
            set_text(GetDlgItem(hwnd, 100), "Waiting for Minecraft…");
            ShowWindow(list, SW_HIDE);
            ShowWindow(GetDlgItem(hwnd, IDC_RUN), SW_HIDE);
        }
        1 => {
            set_text(GetDlgItem(hwnd, 100), "Minecraft found. Preparing…");
            SendMessageW(list, LB_SETCURSEL, 0, 0);
            drop(app);
            start_selected(hwnd);
        }
        n => {
            set_text(
                GetDlgItem(hwnd, 100),
                &format!("{n} Minecraft instances found. Choose one:"),
            );
            ShowWindow(list, SW_SHOW);
            ShowWindow(GetDlgItem(hwnd, IDC_RUN), SW_SHOW);
            SendMessageW(list, LB_SETCURSEL, 0, 0);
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
    set_text(GetDlgItem(hwnd, 100), "Running mcREPL artifact…");
    let hwnd_value = hwnd as usize;
    thread::spawn(move || {
        let result = execute(c);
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

fn execute(candidate: Candidate) -> Result<String, String> {
    let mut diagnostics = Vec::new();
    validate_identity(&candidate)
        .map_err(|e| format!("Selected process changed or exited: {e}"))?;
    let local = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?;
    let target_temp = Path::new(&local).join("Temp");
    let mut entries = Vec::with_capacity(ARTIFACTS.len() + 1);
    entries.push(JAR);
    entries.extend_from_slice(ARTIFACTS);
    let paths =
        cache::install(Path::new(&local), PRODUCT, &entries).map_err(|e| format!("Cache: {e}"))?;
    let jar = &paths[0];
    let state_dir = Path::new(&local)
        .join("mcREPL")
        .join("apps")
        .join(".attach-state");
    fs::create_dir_all(&state_dir).map_err(|e| format!("Attachment state: {e}"))?;
    let state = state_dir.join(format!("attached-{}", candidate.identity.key(&JAR.hash)));
    let mut retry_stale_attachment = state.exists();
    if !retry_stale_attachment {
        let output = invoke(
            &candidate.java,
            &command::attach_args(jar, candidate.identity.pid),
            &target_temp,
        )
        .map_err(|e| format!("Attach failed: {e}"))?;
        diagnostics.push(format!("attach: {output}"));
        fs::write(&state, b"attached").map_err(|e| e.to_string())?;
    }
    for artifact in &paths[1..] {
        validate_identity(&candidate).map_err(|e| format!("Game exited: {e}"))?;
        match invoke(
            &candidate.java,
            &command::run_args(jar, candidate.identity.pid, artifact),
            &target_temp,
        ) {
            Ok(output) => {
                diagnostics.push(format!("run {}: {output}", artifact.display()));
                retry_stale_attachment = false;
            }
            Err(first) => {
                if !retry_stale_attachment {
                    return Err(format!("Run failed: {first}"));
                }
                retry_stale_attachment = false;
                let _ = fs::remove_file(&state);
                validate_identity(&candidate)
                    .map_err(|e| format!("Run failed ({first}); process is stale: {e}"))?;
                let attached = invoke(
                    &candidate.java,
                    &command::attach_args(jar, candidate.identity.pid),
                    &target_temp,
                )
                .map_err(|e| format!("Reattach after stale discovery failed: {e}"))?;
                diagnostics.push(format!("reattach: {attached}"));
                fs::write(&state, b"attached").map_err(|e| e.to_string())?;
                let output = invoke(
                    &candidate.java,
                    &command::run_args(jar, candidate.identity.pid, artifact),
                    &target_temp,
                )
                .map_err(|e| format!("Retry failed: {e}"))?;
                diagnostics.push(format!("run {} (retry): {output}", artifact.display()));
            }
        }
    }
    Ok(format!(
        "PID {}: executed {} artifact(s).\n{}",
        candidate.identity.pid,
        ARTIFACTS.len(),
        diagnostics.join("\n")
    ))
}

fn invoke(java: &Path, args: &[OsString], target_temp: &Path) -> Result<String, String> {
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
        .map_err(|e| format!("{}: {e}", java.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(if stdout.is_empty() {
            "mcREPL completed".into()
        } else {
            stdout
        })
    } else {
        Err(format!(
            "exit {:?}; stdout: {}; stderr: {}",
            out.status.code(),
            stdout,
            stderr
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
    let raw = all_processes();
    let paths: HashMap<u32, PathBuf> = raw
        .iter()
        .map(|p| (p.identity.pid, p.java.clone()))
        .collect();
    let mut out = Vec::new();
    for p in raw {
        if !same_user(p.identity.pid) {
            continue;
        }
        let parent = paths
            .get(&p.parent_pid)
            .map(|x| x.to_string_lossy().into_owned());
        let title = titles.get(&p.identity.pid).cloned();
        let executable = p.java.to_string_lossy();
        let ev = Evidence {
            command_line: p.command_line.as_deref(),
            executable: Some(&executable),
            parent_executable: parent.as_deref(),
            window_title: title.as_deref(),
        };
        if let Some(score) = classify::score(&ev) {
            out.push(Candidate {
                identity: p.identity,
                java: p.java,
                score,
            })
        }
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.score));
    out
}

struct RawProcess {
    identity: ProcessIdentity,
    parent_pid: u32,
    java: PathBuf,
    command_line: Option<String>,
}
fn all_processes() -> Vec<RawProcess> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return vec![];
        }
        let mut pe: PROCESSENTRY32W = zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut out = vec![];
        let mut ok = Process32FirstW(snap, &mut pe);
        while ok != 0 {
            if let Some(mut p) = query_process(pe.th32ProcessID) {
                p.parent_pid = pe.th32ParentProcessID;
                out.push(p)
            }
            ok = Process32NextW(snap, &mut pe);
        }
        CloseHandle(snap);
        out
    }
}
fn query_process(pid: u32) -> Option<RawProcess> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        if QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) == 0 {
            CloseHandle(h);
            return None;
        }
        buf.truncate(len as usize);
        let mut ct = zeroed();
        let mut et = zeroed();
        let mut kt = zeroed();
        let mut ut = zeroed();
        if GetProcessTimes(h, &mut ct, &mut et, &mut kt, &mut ut) == 0 {
            CloseHandle(h);
            return None;
        }
        let creation = ((ct.dwHighDateTime as u64) << 32) | ct.dwLowDateTime as u64;
        let command_line = query_command_line(h);
        CloseHandle(h);
        Some(RawProcess {
            identity: ProcessIdentity {
                pid,
                creation_time: creation,
            },
            parent_pid: 0,
            java: PathBuf::from(OsString::from_wide(&buf)),
            command_line,
        })
    }
}

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}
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
unsafe fn query_command_line(h: HANDLE) -> Option<String> {
    let mut needed = 0;
    NtQueryInformationProcess(h, 60, null_mut(), 0, &mut needed);
    if needed == 0 {
        return None;
    }
    let mut b = vec![0u8; needed as usize];
    if NtQueryInformationProcess(h, 60, b.as_mut_ptr() as _, needed, &mut needed) < 0 {
        return None;
    }
    let u = &*(b.as_ptr() as *const UnicodeString);
    if u.buffer.is_null() {
        return None;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(
        u.buffer,
        (u.length / 2) as usize,
    )))
}

fn same_user(pid: u32) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return false;
        }
        let current = GetCurrentProcess();
        let result = token_user(p)
            .zip(token_user(current))
            .is_some_and(|(a, b)| EqualSid(a.as_ptr() as _, b.as_ptr() as _) != 0);
        CloseHandle(p);
        result
    }
}
unsafe fn token_user(process: HANDLE) -> Option<Vec<u8>> {
    let mut token = null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
        return None;
    }
    let mut n = 0;
    GetTokenInformation(token, TokenUser, null_mut(), 0, &mut n);
    let mut b = vec![0u8; n as usize];
    let ok = GetTokenInformation(token, TokenUser, b.as_mut_ptr() as _, n, &mut n);
    if ok == 0 {
        CloseHandle(token);
        return None;
    }
    let tu = &*(b.as_ptr() as *const TOKEN_USER);
    let sid_len = GetLengthSid(tu.User.Sid) as usize;
    let mut sid = vec![0u8; sid_len];
    CopySid(sid_len as u32, sid.as_mut_ptr() as _, tu.User.Sid);
    CloseHandle(token);
    Some(sid)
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
    fn GetStockObject(object: i32) -> Hgdiobj;
}
type Hgdiobj = *mut c_void;
type Hmodule = *mut c_void;
const DEFAULT_GUI_FONT: i32 = 17;
