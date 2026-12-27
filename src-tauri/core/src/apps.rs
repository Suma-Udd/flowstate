//! What is known about the app the text goes into.

/// `C:\Tools\Code.exe` -> `code.exe`
pub fn executable_name(path: &str) -> String {
    path.trim().rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
}

/// `Code.exe` -> `Code`
pub fn label(exe: &str) -> &str {
    match exe.len().checked_sub(4) {
        Some(at) if exe.is_char_boundary(at) && exe[at..].eq_ignore_ascii_case(".exe") => &exe[..at],
        _ => exe,
    }
}

const TERMINALS: [&str; 6] = [
    "windowsterminal.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "wezterm-gui.exe",
    "alacritty.exe",
];
const EDITORS: [&str; 10] = [
    "code.exe",
    "cursor.exe",
    "windsurf.exe",
    "devenv.exe",
    "idea64.exe",
    "pycharm64.exe",
    "webstorm64.exe",
    "rider64.exe",
    "zed.exe",
    "sublime_text.exe",
];

pub fn is_terminal(executable: &str) -> bool {
    TERMINALS.contains(&executable_name(executable).as_str())
}

pub fn is_editor(executable: &str) -> bool {
    EDITORS.contains(&executable_name(executable).as_str())
}

/// How cleaned text should look in the app it is pasted into.
pub struct Profile {
    pub label: &'static str,
    pub rules: [&'static str; 3],
}

pub fn profile(executable: &str) -> Profile {
    match executable_name(executable).as_str() {
        "code.exe" => Profile {
            label: "code editor",
            rules: [
                "Preserve code, identifiers, casing, symbols, punctuation, and line breaks.",
                "Do not correct or add punctuation inside code.",
                "Only clean obvious dictated prose surrounding code.",
            ],
        },
        "windowsterminal.exe" => Profile {
            label: "terminal",
            rules: [
                "Return a bare command only.",
                "Never add Markdown, code fences, commentary, a shell prompt, or a trailing period.",
                "Preserve flags, slashes, quotes, pipes, redirects, environment variables, and casing.",
            ],
        },
        "discord.exe" => Profile {
            label: "Discord",
            rules: [
                "Use casual conversational formatting and light, natural punctuation.",
                "Do not make the message formal.",
                "Never add a greeting, signoff, emoji, or reaction unless it was dictated.",
            ],
        },
        "chrome.exe" => Profile {
            label: "browser",
            rules: [
                "Use neutral plain text suitable for a browser text field.",
                "Preserve URLs, search queries, form values, and paragraph breaks.",
                "Do not add Markdown or a signoff.",
            ],
        },
        "notepad.exe" => Profile {
            label: "Notepad",
            rules: [
                "Use clean plain text with normal grammar and punctuation.",
                "Preserve paragraph breaks, lists, and line breaks.",
                "Do not add Markdown decoration or a signoff.",
            ],
        },
        _ => Profile {
            label: "plain text",
            rules: [
                "Use clear, natural prose.",
                "Fix grammar and punctuation without changing the meaning or structure.",
                "Preserve paragraph breaks and list structure when the speaker dictated them.",
            ],
        },
    }
}

/// Name and kind of an app for the Insights list.
pub fn known_app(exe: Option<&str>) -> (String, &'static str) {
    let Some(exe) = exe.filter(|exe| !exe.is_empty()) else {
        return ("Unknown app".into(), "other");
    };
    let stem = label(exe);
    let (name, category) = match stem.to_lowercase().as_str() {
        "code" => ("Visual Studio Code", "editor"),
        "code - insiders" => ("VS Code Insiders", "editor"),
        "cursor" => ("Cursor", "editor"),
        "devenv" => ("Visual Studio", "editor"),
        "idea64" => ("IntelliJ IDEA", "editor"),
        "chrome" => ("Google Chrome", "browser"),
        "msedge" => ("Microsoft Edge", "browser"),
        "firefox" => ("Firefox", "browser"),
        "opera" => ("Opera", "browser"),
        "brave" => ("Brave", "browser"),
        "discord" => ("Discord", "chat"),
        "slack" => ("Slack", "chat"),
        "telegram" => ("Telegram", "chat"),
        "whatsapp" => ("WhatsApp", "chat"),
        "teams" => ("Microsoft Teams", "chat"),
        "obsidian" => ("Obsidian", "notes"),
        "notepad" => ("Notepad", "notes"),
        "onenote" => ("OneNote", "notes"),
        "notion" => ("Notion", "notes"),
        "windowsterminal" => ("Windows Terminal", "terminal"),
        "powershell" | "pwsh" => ("PowerShell", "terminal"),
        "cmd" => ("Command Prompt", "terminal"),
        _ => (stem, "other"),
    };
    (name.to_string(), category)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_program_name() {
        assert_eq!(executable_name(r"C:\Program Files\Code\Code.exe "), "code.exe");
        assert_eq!(label("Code.EXE"), "Code");
        assert_eq!(label("ü"), "ü");
        assert_eq!(profile(r"D:\Discord.exe").label, "Discord");
        assert_eq!(known_app(Some("pwsh.exe")), ("PowerShell".into(), "terminal"));
        assert_eq!(known_app(Some("Foo.exe")), ("Foo".into(), "other"));
    }
}
