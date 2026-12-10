//! What connects an agent's client to this copy's MCP server, as Settings shows it under the
//! command line's switch: one line for each of three agents' own tools, and the JSON that
//! other clients take. The program named is this very copy.

use serde_json::{json, Value};

/// Shown with an AppImage, whose path is the file the user put somewhere.
pub const APPIMAGE_NOTE: &str = "This is the AppImage file itself: if you move it, or replace it with a file of another name, set the agent up again.";

/// The program an agent's client is to start, and a note where the path can change.
/// An AppImage runs from a folder that is new at every start, so it is named by its file
/// (APPIMAGE); a package's copy is on the PATH and is named plainly.
pub fn program(system: &str, exe: &str, appimage: Option<&str>) -> (String, Option<&'static str>) {
    if let Some(file) = appimage.filter(|f| system == "linux" && !f.is_empty()) {
        return (file.to_string(), Some(APPIMAGE_NOTE));
    }
    if system == "linux" && exe == "/usr/bin/region-watch" {
        return ("region-watch".into(), None);
    }
    // Windows may hand out the long form of a path, which no shell takes
    (exe.strip_prefix(r"\\?\").unwrap_or(exe).to_string(), None)
}

/// The path as one word of a command line. On Windows in double quotes, which PowerShell and
/// the command prompt both take (a path cannot hold one). Elsewhere bare when it is plain,
/// else in double quotes with what a shell would read in them made literal.
pub fn word(system: &str, path: &str) -> String {
    if system == "windows" {
        return format!("\"{path}\"");
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !path.is_empty() && path.chars().all(plain) {
        return path.to_string();
    }
    let mut out = String::from("\"");
    for c in path.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out + "\""
}

/// The entry for a client that takes the `mcpServers` form, the path escaped as JSON wants it.
pub fn entry(path: &str) -> String {
    let path = Value::String(path.to_string());
    format!("{{\n  \"mcpServers\": {{\n    \"region-watch\": {{ \"command\": {path}, \"args\": [\"mcp\"] }}\n  }}\n}}")
}

/// Everything Settings shows: each agent's name and line, in the order shown, then the JSON.
pub fn shown(system: &str, exe: &str, appimage: Option<&str>) -> Value {
    let (path, note) = program(system, exe, appimage);
    let word = word(system, &path);
    json!({
        "agents": [
            { "name": "Claude Code", "line": format!("claude mcp add --scope user region-watch -- {word} mcp") },
            { "name": "Codex (ChatGPT)", "line": format!("codex mcp add region-watch -- {word} mcp") },
            { "name": "Gemini CLI", "line": format!("gemini mcp add -s user region-watch {word} mcp") },
        ],
        "json": entry(&path),
        "note": note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(system: &str, exe: &str, appimage: Option<&str>) -> (String, String, String, String, Option<String>) {
        let s = shown(system, exe, appimage);
        let line = |n: usize, name: &str| {
            assert_eq!(s["agents"][n]["name"], name);
            s["agents"][n]["line"].as_str().unwrap().to_string()
        };
        assert_eq!(s["agents"].as_array().unwrap().len(), 3);
        (line(0, "Claude Code"), line(1, "Codex (ChatGPT)"), line(2, "Gemini CLI"), s["json"].as_str().unwrap().to_string(), s["note"].as_str().map(String::from))
    }

    /// The JSON is real JSON and names the program as the system knows it.
    fn command(json: &str) -> String {
        let v: Value = serde_json::from_str(json).unwrap();
        assert_eq!(v["mcpServers"]["region-watch"]["args"], json!(["mcp"]));
        v["mcpServers"]["region-watch"]["command"].as_str().unwrap().to_string()
    }

    #[test]
    fn on_windows_the_path_is_in_quotes_and_its_backslashes_are_doubled_in_the_json() {
        let exe = r"C:\Users\me\AppData\Local\Region Watch\region-watch.exe";
        let (claude, codex, gemini, json, note) = lines("windows", exe, None);
        assert_eq!(claude, r#"claude mcp add --scope user region-watch -- "C:\Users\me\AppData\Local\Region Watch\region-watch.exe" mcp"#);
        assert_eq!(codex, r#"codex mcp add region-watch -- "C:\Users\me\AppData\Local\Region Watch\region-watch.exe" mcp"#);
        assert_eq!(gemini, r#"gemini mcp add -s user region-watch "C:\Users\me\AppData\Local\Region Watch\region-watch.exe" mcp"#);
        assert!(json.contains(r#""command": "C:\\Users\\me\\AppData\\Local\\Region Watch\\region-watch.exe", "args": ["mcp"]"#), "{json}");
        assert_eq!(command(&json), exe);
        assert_eq!(note, None);
        // the long form of a path is not shown
        assert_eq!(program("windows", r"\\?\C:\rw\region-watch.exe", None).0, r"C:\rw\region-watch.exe");
    }

    #[test]
    fn on_a_mac_the_path_with_its_space_is_one_word() {
        let exe = "/Applications/Region Watch.app/Contents/MacOS/region-watch";
        let (claude, codex, gemini, json, note) = lines("macos", exe, None);
        assert_eq!(claude, r#"claude mcp add --scope user region-watch -- "/Applications/Region Watch.app/Contents/MacOS/region-watch" mcp"#);
        assert_eq!(codex, r#"codex mcp add region-watch -- "/Applications/Region Watch.app/Contents/MacOS/region-watch" mcp"#);
        assert_eq!(gemini, r#"gemini mcp add -s user region-watch "/Applications/Region Watch.app/Contents/MacOS/region-watch" mcp"#);
        assert_eq!(command(&json), exe);
        assert_eq!(note, None);
        // APPIMAGE means nothing on a Mac
        assert_eq!(program("macos", exe, Some("/tmp/x.AppImage")).0, exe);
    }

    #[test]
    fn a_linux_package_is_named_plainly_and_an_appimage_by_its_file_with_a_note() {
        let (claude, codex, gemini, json, note) = lines("linux", "/usr/bin/region-watch", None);
        assert_eq!(claude, "claude mcp add --scope user region-watch -- region-watch mcp");
        assert_eq!(codex, "codex mcp add region-watch -- region-watch mcp");
        assert_eq!(gemini, "gemini mcp add -s user region-watch region-watch mcp");
        assert_eq!((command(&json).as_str(), note), ("region-watch", None));

        // an AppImage runs from a folder that is new each time: its file is what to start
        let file = "/home/me/Apps/Region.Watch_0.6.0_amd64.AppImage";
        let (claude, codex, gemini, json, note) = lines("linux", "/tmp/.mount_RegionAbC/usr/bin/region-watch", Some(file));
        assert_eq!(claude, format!("claude mcp add --scope user region-watch -- {file} mcp"));
        assert_eq!(codex, format!("codex mcp add region-watch -- {file} mcp"));
        assert_eq!(gemini, format!("gemini mcp add -s user region-watch {file} mcp"));
        assert_eq!((command(&json).as_str(), note.as_deref()), (file, Some(APPIMAGE_NOTE)));

        // a copy somewhere else is named by where it is
        assert_eq!(program("linux", "/home/me/region-watch/target/release/region-watch", Some("")).0, "/home/me/region-watch/target/release/region-watch");
    }

    #[test]
    fn what_a_shell_would_read_in_a_path_is_made_literal() {
        assert_eq!(word("linux", "/home/me/My Apps/a$b`c\"d\\e/region-watch"), r#""/home/me/My Apps/a\$b\`c\"d\\e/region-watch""#);
        assert_eq!(word("macos", "/opt/rw's/region-watch"), r#""/opt/rw's/region-watch""#);
        assert_eq!(word("linux", ""), "\"\"");
        let odd = "/home/me/a\"b\\c/region-watch";
        assert_eq!(command(&entry(odd)), odd);
    }
}
