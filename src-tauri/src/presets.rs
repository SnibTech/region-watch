//! "Start from…": requests and commands already filled in for common uses. Each is only the
//! builder filled in; everything in it can be changed. The request formats were checked
//! against each service's own documentation in December 2026 (see TECHNICAL.md).

use crate::trigger::{Action, Body, Pair, Request, Run};
use serde::Serialize;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug)]
pub struct Preset {
    pub name: &'static str,
    /// What to put in, in a sentence.
    pub note: &'static str,
    pub action: Action,
}

fn pair(name: &str, value: &str) -> Pair {
    Pair { name: name.into(), value: value.into(), secret: false }
}

/// A field of a form is one line on screen: the same JSON, on one line.
fn flat(name: &str, value: &str) -> Pair {
    pair(name, &value.lines().map(str::trim).collect::<Vec<_>>().join(" "))
}

fn json(url: &str, text: &str) -> Action {
    Action::Web(Request { url: url.into(), body: Body::Json { text: text.into() }, ..Request::default() })
}

const SAID: &str = "{{watch.name}} changed: {{percent}}% of the area, {{time.local}}";

pub fn requests() -> Vec<Preset> {
    vec![
        Preset { name: "Plain JSON (as before)", note: "The facts of the change as JSON, to any address. With the pictures, a form with that JSON and both files.", action: Action::Web(Request { url: "https://example.com/your/address".into(), ..Request::default() }) },
        Preset {
            name: "Discord: a message",
            note: "Paste the webhook address from the channel's settings (Integrations, Webhooks) over the example address, then press Test.",
            action: json("https://discord.com/api/webhooks/YOUR_ID/YOUR_TOKEN", &format!("{{\n  \"content\": \"{SAID}\"\n}}")),
        },
        Preset {
            name: "Discord: a message with both pictures",
            note: "Paste the webhook address from the channel's settings (Integrations, Webhooks) over the example address, then press Test.",
            action: Action::Web(Request {
                url: "https://discord.com/api/webhooks/YOUR_ID/YOUR_TOKEN".into(),
                body: Body::Multipart {
                    fields: vec![flat("payload_json", &format!("{{\n  \"content\": \"{SAID}\",\n  \"attachments\": [\n    {{ \"id\": 0, \"filename\": \"before.png\" }},\n    {{ \"id\": 1, \"filename\": \"after.png\" }}\n  ]\n}}"))],
                    before: "files[0]".into(),
                    after: "files[1]".into(),
                },
                ..Request::default()
            }),
        },
        Preset { name: "Slack: a message", note: "Paste the address of an incoming webhook of your Slack app. Slack's webhooks take no pictures.", action: json("https://hooks.slack.com/services/YOUR/WEBHOOK/ADDRESS", &format!("{{\n  \"text\": \"{SAID}\"\n}}")) },
        Preset {
            name: "Telegram: a message",
            note: "Put your bot's token into the address, right after \"bot\", and the chat's id into chat_id.",
            action: json("https://api.telegram.org/botYOUR_TOKEN/sendMessage", &format!("{{\n  \"chat_id\": \"YOUR_CHAT_ID\",\n  \"text\": \"{SAID}\"\n}}")),
        },
        Preset {
            name: "Telegram: both pictures",
            note: "Put your bot's token into the address, right after \"bot\", and the chat's id into chat_id.",
            action: Action::Web(Request {
                url: "https://api.telegram.org/botYOUR_TOKEN/sendMediaGroup".into(),
                body: Body::Multipart {
                    fields: vec![pair("chat_id", "YOUR_CHAT_ID"), flat("media", &format!("[\n  {{ \"type\": \"photo\", \"media\": \"attach://before\", \"caption\": \"{SAID}\" }},\n  {{ \"type\": \"photo\", \"media\": \"attach://after\" }}\n]"))],
                    before: "before".into(),
                    after: "after".into(),
                },
                ..Request::default()
            }),
        },
        Preset {
            name: "ntfy: a notification",
            note: "Put your topic at the end of the address. For a protected topic add a header Authorization with \"Bearer \" and your token.",
            action: Action::Web(Request {
                url: "https://ntfy.sh/YOUR_TOPIC".into(),
                headers: vec![pair("Title", "{{watch.name}} changed"), pair("Tags", "eyes")],
                body: Body::Text { text: "{{percent}}% of the area is different ({{time.local}})".into(), content_type: "text/plain; charset=utf-8".into() },
                ..Request::default()
            }),
        },
        Preset {
            name: "Home Assistant: a webhook trigger",
            note: "Put your Home Assistant's address and the automation's webhook id into the address. The automation reads these as trigger.json.",
            action: json("http://homeassistant.local:8123/api/webhook/YOUR_WEBHOOK_ID", "{\n  \"watch\": \"{{watch.name}}\",\n  \"percent\": {{percent}},\n  \"time\": \"{{time}}\",\n  \"test\": {{test}}\n}"),
        },
    ]
}

fn run(program: &str, args: &[&str]) -> Action {
    Action::Command(Run { program: program.into(), args: args.iter().map(|a| a.to_string()).collect(), limit_s: 60, ..Run::default() })
}

/// `system`: "windows", "macos" or "linux".
pub fn commands(system: &str) -> Vec<Preset> {
    let (windows, mac) = (system == "windows", system == "macos");
    let mut all = Vec::new();
    all.push(Preset {
        name: "Play a sound",
        note: "Any sound file of the kind the command plays works.",
        action: if windows {
            run("powershell", &["-NoProfile", "-Command", "(New-Object Media.SoundPlayer 'C:\\Windows\\Media\\notify.wav').PlaySync()"])
        } else if mac {
            run("afplay", &["/System/Library/Sounds/Glass.aiff"])
        } else {
            run("paplay", &["/usr/share/sounds/freedesktop/stereo/complete.oga"])
        },
    });
    if windows {
        all.push(Preset { name: "Run a PowerShell script", note: "Put the path of your script in the third row. The rows after it reach the script as its arguments.", action: run("powershell", &["-NoProfile", "-File", "C:\\Scripts\\on-change.ps1", "{{watch.name}}", "{{percent}}", "{{after}}"]) });
    } else {
        all.push(Preset { name: "Run a shell script", note: "Put the path of your script in the first row. The rows after it reach the script as $1, $2 and $3.", action: run("/bin/sh", &["/path/to/on-change.sh", "{{watch.name}}", "{{percent}}", "{{after}}"]) });
    }
    all.push(Preset {
        name: "Run a Python script",
        note: "Put the path of your script in the first row. The rows after it reach the script as sys.argv[1] and on.",
        action: run(if windows { "python" } else { "python3" }, &[if windows { "C:\\Scripts\\on-change.py" } else { "/path/to/on-change.py" }, "{{watch.name}}", "{{percent}}", "{{after}}"]),
    });
    all.push(Preset { name: "Open a file or app", note: "Opens the after picture as a double-click would. Put any file, folder or app in its place.", action: run(if windows { "explorer" } else if mac { "open" } else { "xdg-open" }, &["{{after}}"]) });
    all.push(Preset {
        name: "Copy the after picture to a folder",
        note: "Put a folder that exists in the second row.",
        action: if windows { run("xcopy", &["{{after}}", "C:\\Users\\Public\\Pictures", "/Y"]) } else { run("cp", &["{{after}}", "/path/to/folder/"]) },
    });
    all.push(Preset {
        name: "Run an agent",
        note: if windows { AGENT_WINDOWS } else { AGENT },
        action: Action::Command(Run {
            program: "claude".into(),
            args: std::iter::once(&"-p").chain([AGENT_PROMPT].iter()).chain(AGENT_LOCK).map(|a| a.to_string()).collect(),
            // started in the watch's picture folder, which is all it can read
            folder: "{{folder}}".into(),
            limit_s: 300,
            ..Run::default()
        }),
    });
    all
}

/// What the agent is asked. It reads this as words, not as code, so a value stays the one
/// argument it is; but the watch's name is then part of what the agent is told.
const AGENT_PROMPT: &str = "The watched area \"{{watch.name}}\" on my screen changed by {{percent}}%. Look at the picture {{after}} and say in one or two sentences what it shows now.";
/// What keeps the agent to reading inside its folder whatever Claude Code is set up to
/// allow on this computer: none of the user's, the folder's or its parents' settings and
/// CLAUDE.md files, Read as the only tool, no MCP servers or tools, and whatever is not
/// allowed refused instead of asked for. Tried with Claude Code 2.1.333 (see TECHNICAL.md).
const AGENT_LOCK: &[&str] = &["--setting-sources=", "--tools", "Read", "--strict-mcp-config", "--disallowedTools", "mcp__*", "--permission-mode", "dontAsk"];
const AGENT: &str = "Starts Claude Code with the prompt in the second row, in the folder of this watch's pictures. The rows after the prompt leave it one tool, reading files, and leave out your own Claude Code settings, so it can read what is in that folder and do nothing else; settings an organisation manages still apply. Its answer is kept in History. If claude is not found, put its full path in the first row. The prompt carries the watch's name, and the agent sees whatever the picture shows, so text in either reaches it as words: give an agent no more rights than the task needs. An agent can take minutes, and while it runs, the watch's next changes skip all their actions: put the agent last and raise the quiet time. For another agent, put its command and options in place of these.";
const AGENT_WINDOWS: &str = "Starts Claude Code with the prompt in the second row, in the folder of this watch's pictures. The rows after the prompt leave it one tool, reading files, and leave out your own Claude Code settings, so it can read what is in that folder and do nothing else; settings an organisation manages still apply. Its answer is kept in History. If claude is not found, put its full path in the first row. The prompt carries the watch's name, and the agent sees whatever the picture shows, so text in either reaches it as words: give an agent no more rights than the task needs. An agent can take minutes, and while it runs, the watch's next changes skip all their actions: put the agent last and raise the quiet time. For another agent, put its command and options in place of these. An agent installed as a .cmd file (through npm) cannot take values: use the one installed as an .exe.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trigger::{build, command, Fact, Trigger};

    fn fact() -> Fact {
        Fact { watch_id: "w1".into(), watch_name: "Door \"A\"\nrear".into(), time: 1_750_000_000_000, percent: 12.34, w: 30, h: 20, before: "no-such-before.png".into(), after: "no-such-after.png".into(), test: false }
    }

    fn checked(action: &Action) -> Action {
        let mut t = Trigger { actions: vec![action.clone()], ..Trigger::default() };
        t.check().unwrap_or_else(|e| panic!("{action:?}: {e}"));
        assert_eq!(&t.actions[0], action, "a preset is already as the check leaves it");
        t.actions.remove(0)
    }

    #[test]
    fn every_request_to_start_from_is_valid_and_sends_what_the_service_reads() {
        let all = requests();
        let built: Vec<_> = all
            .iter()
            .map(|p| {
                let Action::Web(r) = checked(&p.action) else { panic!() };
                (p.name, build(&r, &fact()))
            })
            .collect();
        let of = |name: &str| &built.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("{name}")).1;
        let text = |name: &str| String::from_utf8(of(name).body.clone().unwrap()).unwrap();
        let kind = |name: &str| of(name).headers.iter().find(|h| h.0 == "Content-Type").map(|h| h.1.clone()).unwrap_or_default();
        let said = "Door \"A\"\nrear changed: 12.3% of the area, ";

        let plain: serde_json::Value = serde_json::from_str(&text("Plain JSON (as before)")).unwrap();
        assert_eq!((plain["app"].as_str(), plain["watch"]["name"].as_str(), plain["percent"].as_f64()), (Some("Region Watch"), Some("Door \"A\"\nrear"), Some(12.3)));

        let discord: serde_json::Value = serde_json::from_str(&text("Discord: a message")).unwrap();
        assert!(discord["content"].as_str().unwrap().starts_with(said), "{discord}");
        assert_eq!((of("Discord: a message").method.as_str(), kind("Discord: a message").as_str()), ("POST", "application/json"));

        let with = text("Discord: a message with both pictures");
        assert!(kind("Discord: a message with both pictures").starts_with("multipart/form-data; boundary="));
        assert!(with.contains("name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{"), "{with}");
        let payload: serde_json::Value = serde_json::from_str(with.split("\r\n\r\n").nth(1).unwrap().split("\r\n--").next().unwrap()).unwrap();
        assert!(payload["content"].as_str().unwrap().starts_with(said));
        assert_eq!(payload["attachments"], serde_json::json!([{ "id": 0, "filename": "before.png" }, { "id": 1, "filename": "after.png" }]));

        let slack: serde_json::Value = serde_json::from_str(&text("Slack: a message")).unwrap();
        assert!(slack["text"].as_str().unwrap().starts_with(said));

        let telegram: serde_json::Value = serde_json::from_str(&text("Telegram: a message")).unwrap();
        assert_eq!(telegram["chat_id"], "YOUR_CHAT_ID");
        assert!(telegram["text"].as_str().unwrap().starts_with(said));
        assert!(of("Telegram: a message").url.ends_with("/botYOUR_TOKEN/sendMessage"));

        let group = text("Telegram: both pictures");
        assert!(group.contains("name=\"chat_id\"\r\n\r\nYOUR_CHAT_ID\r\n"), "{group}");
        let media: serde_json::Value = serde_json::from_str(group.split("name=\"media\"\r\nContent-Type: application/json\r\n\r\n").nth(1).unwrap().split("\r\n--").next().unwrap()).unwrap();
        assert_eq!((media[0]["media"].as_str(), media[1]["media"].as_str(), media[0]["type"].as_str()), (Some("attach://before"), Some("attach://after"), Some("photo")));
        assert!(media[0]["caption"].as_str().unwrap().starts_with(said));

        let ntfy = of("ntfy: a notification");
        assert_eq!(ntfy.url, "https://ntfy.sh/YOUR_TOPIC");
        assert!(ntfy.headers.contains(&("Title".into(), "Door \"A\"rear changed".into(), false)), "the line end is gone from the header: {:?}", ntfy.headers);
        assert!(text("ntfy: a notification").starts_with("12.3% of the area is different ("));
        assert_eq!(kind("ntfy: a notification"), "text/plain; charset=utf-8");

        let home: serde_json::Value = serde_json::from_str(&text("Home Assistant: a webhook trigger")).unwrap();
        assert_eq!(home, serde_json::json!({ "watch": "Door \"A\"\nrear", "percent": 12.3, "time": "2025-06-15T15:06:40Z", "test": false }));
    }

    #[test]
    fn with_the_picture_files_there_the_forms_carry_them_under_the_right_names() {
        let dir = std::env::temp_dir().join(format!("region-watch-presets-{}", crate::store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut f = fact();
        f.before = dir.join("b.png");
        f.after = dir.join("a.png");
        std::fs::write(&f.before, b"BEFORE-BYTES").unwrap();
        std::fs::write(&f.after, b"AFTER-BYTES").unwrap();
        for (name, first, second) in [("Discord: a message with both pictures", "files[0]", "files[1]"), ("Telegram: both pictures", "before", "after")] {
            let Action::Web(r) = requests().into_iter().find(|p| p.name == name).unwrap().action else { panic!() };
            let body = String::from_utf8_lossy(&build(&r, &f).body.unwrap()).into_owned();
            assert!(body.contains(&format!("name=\"{first}\"; filename=\"before.png\"\r\nContent-Type: image/png\r\n\r\nBEFORE-BYTES\r\n")), "{name}: {body}");
            assert!(body.contains(&format!("name=\"{second}\"; filename=\"after.png\"\r\nContent-Type: image/png\r\n\r\nAFTER-BYTES\r\n")), "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_command_to_start_from_is_valid_on_every_system() {
        for system in ["windows", "macos", "linux"] {
            let all = commands(system);
            assert_eq!(all.len(), 6, "{system}");
            for p in &all {
                let Action::Command(run) = checked(&p.action) else { panic!() };
                let cmd = command(&run, &fact());
                let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
                assert_eq!(args.len(), run.args.len(), "{}: one row, one argument", p.name);
                assert!(!args.iter().any(|a| a.contains("{{")), "{}: {args:?}", p.name);
                if run.args.iter().any(|a| a == "{{watch.name}}") {
                    assert!(args.contains(&"Door \"A\"\nrear".to_string()), "{}: the name arrives whole", p.name);
                }
            }
        }
    }

    #[test]
    fn the_agent_gets_its_prompt_as_one_argument_with_the_name_and_the_after_picture() {
        for system in ["windows", "macos", "linux"] {
            let p = commands(system).into_iter().find(|p| p.name == "Run an agent").unwrap();
            assert!(p.note.contains("The prompt carries the watch's name"), "{system}");
            assert!(p.note.contains("put its full path in the first row") && p.note.contains("skip all their actions"), "{system}");
            assert_eq!(p.note.contains(".cmd"), system == "windows");
            let Action::Command(run) = checked(&p.action) else { panic!() };
            assert_eq!(crate::trigger::reads_again(&run.program, &run.args), None, "an agent reads its prompt as words");
            assert_eq!(run.limit_s, 300);
            let mut there = fact();
            there.after = std::path::Path::new("pics").join("w1").join("5_after.png");
            assert_eq!(command(&run, &there).get_current_dir(), Some(std::path::Path::new("pics").join("w1").as_path()), "it starts in the watch's picture folder");
            let args: Vec<String> = command(&run, &fact()).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            assert_eq!(args[0], "-p");
            assert_eq!(&args[2..], ["--setting-sources=", "--tools", "Read", "--strict-mcp-config", "--disallowedTools", "mcp__*", "--permission-mode", "dontAsk"], "behind the prompt: one tool, none of the user's settings, nothing asked for");
            assert!(!args.iter().any(|a| a.is_empty() || a.contains("allowedTools") && !a.contains("disallowed") || a.contains("bypass") || a.contains("add-dir")), "nothing that lets it read or do more");
            assert!(p.note.contains("leave out your own Claude Code settings") && p.note.contains("settings an organisation manages still apply"), "{system}");
            assert_eq!(args[1], "The watched area \"Door \"A\"\nrear\" on my screen changed by 12.3%. Look at the picture no-such-after.png and say in one or two sentences what it shows now.");
        }
    }

    #[test]
    fn an_agent_that_is_a_cmd_file_is_refused_its_prompt() {
        let Action::Command(mut run) = commands("windows").into_iter().find(|p| p.name == "Run an agent").unwrap().action else { panic!() };
        run.program = "C:\\Users\\me\\AppData\\Roaming\\npm\\claude.cmd".into();
        let mut t = Trigger { actions: vec![Action::Command(run)], ..Trigger::default() };
        assert!(t.check().unwrap_err().starts_with("A .bat or .cmd file is run by cmd.exe"));
    }
}
