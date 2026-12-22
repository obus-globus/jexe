#[derive(Clone, Debug, Default)]
pub struct Evidence<'a> {
    pub command_line: Option<&'a str>,
    pub executable: Option<&'a str>,
    pub parent_executable: Option<&'a str>,
    pub window_title: Option<&'a str>,
}

/// Only the Java launchers can be a game, so nothing else needs its command line read.
pub fn is_java(executable: &str) -> bool {
    let name = executable.rsplit('\\').next().unwrap_or(executable);
    name.eq_ignore_ascii_case("java.exe") || name.eq_ignore_ascii_case("javaw.exe")
}

pub fn score(e: &Evidence<'_>) -> Option<i32> {
    let cmd = e.command_line.unwrap_or("").to_ascii_lowercase();
    let parent = e.parent_executable.unwrap_or("").to_ascii_lowercase();
    let title = e.window_title.unwrap_or("").to_ascii_lowercase();
    if !e.executable.is_some_and(is_java) {
        return None;
    }
    if cmd.contains("org.gradle.launcher.daemon")
        || cmd.contains("gradledaemon")
        || cmd.contains("idea_rt.jar")
        || cmd.contains("org.jetbrains")
    {
        return None;
    }
    let mut s = 0;
    if cmd.contains("net.minecraft.client.main") {
        s += 100;
    }
    if cmd.contains("net.minecraft.server")
        || cmd.contains("minecraft_server")
        || cmd.contains("server.jar")
    {
        s += 90;
    }
    if cmd.contains("--gamedir") || cmd.contains("--version") && cmd.contains("--assetindex") {
        s += 35;
    }
    if cmd.contains("forge")
        || cmd.contains("fabric")
        || cmd.contains("neoforge")
        || cmd.contains("modlauncher")
    {
        s += 20;
    }
    if parent.contains("minecraft")
        || parent.contains("prismlauncher")
        || parent.contains("multimc")
        || parent.contains("curseforge")
    {
        s += 20;
    }
    if title.contains("minecraft") {
        s += 15;
    }
    (s >= 15).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn client_and_headless_server_match() {
        assert!(
            score(&Evidence {
                executable: Some(r"C:\jre\javaw.exe"),
                command_line: Some("java net.minecraft.client.main.Main --gameDir x"),
                ..Default::default()
            })
            .unwrap()
                >= 100
        );
        assert!(score(&Evidence {
            executable: Some(r"C:\jre\java.exe"),
            command_line: Some("java -jar minecraft_server.1.20.jar nogui"),
            ..Default::default()
        })
        .is_some());
    }
    #[test]
    fn gradle_and_unrelated_java_do_not_match() {
        assert_eq!(
            score(&Evidence {
                executable: Some(r"C:\jdk\java.exe"),
                command_line: Some("org.gradle.launcher.daemon.bootstrap.GradleDaemon"),
                window_title: Some("Minecraft docs"),
                ..Default::default()
            }),
            None
        );
        assert_eq!(
            score(&Evidence {
                executable: Some(r"C:\jdk\java.exe"),
                command_line: Some("com.example.Main"),
                ..Default::default()
            }),
            None
        );
    }
    #[test]
    fn java_launchers_are_recognized_by_file_name() {
        for java in [r"C:\jre\bin\javaw.exe", r"D:\JDK\JAVA.EXE", "java.exe"] {
            assert!(is_java(java), "{java}");
        }
        for other in [r"C:\java.exe\notepad.exe", r"C:\bin\notjava.exe", ""] {
            assert!(!is_java(other), "{other}");
        }
    }
    #[test]
    fn game_directory_argument_counts_as_evidence() {
        assert_eq!(
            score(&Evidence {
                executable: Some("javaw.exe"),
                command_line: Some("javaw com.example.Launch --gameDir x"),
                ..Default::default()
            }),
            Some(35)
        );
    }
    #[test]
    fn title_is_fallback_evidence() {
        assert_eq!(
            score(&Evidence {
                executable: Some("javaw.exe"),
                window_title: Some("Minecraft 1.21"),
                ..Default::default()
            }),
            Some(15)
        );
    }
}
