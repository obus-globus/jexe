use std::{ffi::OsString, path::Path};

pub fn attach_args(jar: &Path, pid: u32) -> Vec<OsString> {
    vec![
        "-jar".into(),
        jar.as_os_str().into(),
        "attach".into(),
        pid.to_string().into(),
    ]
}
pub fn info_args(jar: &Path, pid: u32) -> Vec<OsString> {
    vec![
        "-jar".into(),
        jar.as_os_str().into(),
        "info".into(),
        pid.to_string().into(),
    ]
}

/// Only a preparation failure thrown by the CLI itself proves a toggle is safe to retry.
/// HTTP execution errors may contain the same words inside the submitted code's error text.
#[derive(Debug)]
pub struct InvocationError {
    message: String,
    target_not_ready: bool,
}

impl InvocationError {
    pub fn message(message: String) -> Self {
        Self {
            message,
            target_not_ready: false,
        }
    }

    pub fn process(code: Option<i32>, stdout: &str, stderr: &str) -> Self {
        let target_not_ready = code == Some(1)
            && stderr.lines().any(|line| {
                line.starts_with(concat!(
                "Exception in thread \"main\" ",
                "dev.mcrepl.universal.TargetReadiness$TargetNotReadyException: target-not-ready "
            ))
            });
        Self {
            message: format!("exit {code:?}; stdout: {stdout}; stderr: {stderr}"),
            target_not_ready,
        }
    }
}

impl std::fmt::Display for InvocationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}

pub fn run_when_ready(
    mut invoke: impl FnMut() -> Result<String, InvocationError>,
    mut wait: impl FnMut() -> Result<(), InvocationError>,
) -> Result<String, InvocationError> {
    loop {
        match invoke() {
            Err(failure) if failure.target_not_ready => wait()?,
            outcome => return outcome,
        }
    }
}

pub fn toggle_args(jar: &Path, pid: u32, artifact: &Path) -> Vec<OsString> {
    vec![
        "-jar".into(),
        jar.as_os_str().into(),
        "toggle".into(),
        pid.to_string().into(),
        artifact.as_os_str().into(),
    ]
}

/// How a `toggle` changed a resident REPL. A one-shot REPL leaves nothing installed and
/// reports neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResidentChange {
    Installed,
    Uninstalled,
}

pub fn resident_change(output: &str) -> Option<ResidentChange> {
    if output.contains("\"status\":\"uninstalled\"") {
        Some(ResidentChange::Uninstalled)
    } else if output.contains("\"installed\":true") {
        Some(ResidentChange::Installed)
    } else {
        None
    }
}

/// The command that undoes `change` for `artifact`: an explicit `uninstall` or `run`, so a
/// revert moves the REPL in a known direction whatever state it is in by then.
pub fn revert_args(jar: &Path, pid: u32, artifact: &Path, change: ResidentChange) -> Vec<OsString> {
    let command = match change {
        ResidentChange::Installed => "uninstall",
        ResidentChange::Uninstalled => "run",
    };
    vec![
        "-jar".into(),
        jar.as_os_str().into(),
        command.into(),
        pid.to_string().into(),
        artifact.as_os_str().into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_resident_toggles_from_one_shot_runs() {
        assert_eq!(
            resident_change(r#"{"ok":true,"result":"on","installed":true}"#),
            Some(ResidentChange::Installed)
        );
        assert_eq!(
            resident_change(r#"{"ok":true,"status":"uninstalled","identity":"Fullbright"}"#),
            Some(ResidentChange::Uninstalled)
        );
        assert_eq!(resident_change(r#"{"ok":true,"result":"saved","installed":false}"#), None);
        assert_eq!(
            resident_change(r#"{"ok":true,"result":"{\"installed\":true}","installed":false}"#),
            None
        );
    }

    #[test]
    fn reverts_in_an_explicit_direction() {
        let (j, a) = (Path::new("mcrepl.jar"), Path::new("a.mcrepl"));
        assert_eq!(revert_args(j, 17, a, ResidentChange::Installed)[2], "uninstall");
        assert_eq!(revert_args(j, 17, a, ResidentChange::Uninstalled)[2], "run");
        assert_eq!(revert_args(j, 17, a, ResidentChange::Installed)[4], "a.mcrepl");
    }
    #[test]
    fn never_replays_execution_or_transport_failures() {
        let messages = [
            "Exception in thread \"main\" java.io.IOException: HTTP 500: target-not-ready",
            "Exception in thread \"main\" java.io.IOException: HTTP 504: running-result-unknown",
            "Exception in thread \"main\" java.net.SocketException: Connection reset",
            "Exception in thread \"main\" java.io.IOException: HTTP 409: already-installed",
        ];
        for message in messages {
            let mut side_effects = 0;
            let result = run_when_ready(
                || {
                    side_effects += 1;
                    Err(InvocationError::process(Some(1), "", message))
                },
                || panic!("ambiguous failure must not retry"),
            );
            assert!(result.is_err());
            assert_eq!(side_effects, 1);
        }
    }

    #[test]
    fn retries_only_cli_preparation_not_ready() {
        let mut calls = 0;
        let mut waits = 0;
        let result = run_when_ready(|| {
            calls += 1;
            if calls == 1 {
                Err(InvocationError::process(Some(1), "",
                    "Exception in thread \"main\" dev.mcrepl.universal.TargetReadiness$TargetNotReadyException: target-not-ready after 30000ms"))
            } else {
                Ok("installed".into())
            }
        }, || { waits += 1; Ok(()) }).unwrap();
        assert_eq!(result, "installed");
        assert_eq!(calls, 2);
        assert_eq!(waits, 1);
    }

    #[test]
    fn constructs_exact_argument_vectors() {
        let j = Path::new(r"C:\Unicode 路径\mcrepl.jar");
        let a = Path::new(r"C:\x y\a.mcrepl");
        assert_eq!(
            attach_args(j, 17),
            vec!["-jar", r"C:\Unicode 路径\mcrepl.jar", "attach", "17"]
        );
        assert_eq!(
            info_args(j, 17),
            vec!["-jar", r"C:\Unicode 路径\mcrepl.jar", "info", "17"]
        );
        assert_eq!(
            toggle_args(j, 17, a),
            vec![
                "-jar",
                r"C:\Unicode 路径\mcrepl.jar",
                "toggle",
                "17",
                r"C:\x y\a.mcrepl"
            ]
        );
    }
}
