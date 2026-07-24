use std::{ffi::OsString, path::Path};

pub fn attach_args(jar: &Path, pid: u32) -> Vec<OsString> {
    vec![
        "-jar".into(),
        jar.as_os_str().into(),
        "attach".into(),
        pid.to_string().into(),
    ]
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constructs_exact_argument_vectors() {
        let j = Path::new(r"C:\Unicode 路径\mcrepl.jar");
        let a = Path::new(r"C:\x y\a.mcrepl");
        assert_eq!(
            attach_args(j, 17),
            vec!["-jar", r"C:\Unicode 路径\mcrepl.jar", "attach", "17"]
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
