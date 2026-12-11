//! Triggers: when a recorded change counts, and what happens then.
//!
//! Conditions (`Trigger`) decide whether a change fires: it has to last, turn to or away from
//! a colour, fall inside the chosen hours, and respect the quiet time and an hourly cap.
//! Actions (`Action`) are what fires besides the desktop notification: a web address is
//! called, or a program is run.
//!
//! Safety rules kept here:
//! - A program is started directly with its arguments as a list. No shell reads them, and
//!   nothing from the screen or the network is ever put on the command line; the values of
//!   the change are handed over as environment variables.
//! - A web address may carry a secret in its path or query. Outside the edit screen of the
//!   desktop window only `masked` forms of it are shown or written to the log.
//! - Only the desktop window can create or change actions. The page for other devices
//!   (`web.rs`) never sees more than `Action::word`.

use crate::fill::{self, As, Values};
use crate::Held as _;
use std::collections::VecDeque;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use image::RgbaImage;
use serde::{Deserialize, Serialize};

/// With a web address or a program, a watch never fires more often than this.
pub const MIN_QUIET_S: u64 = 5;
/// And never more than this many times in an hour. A flickering region must not run away.
pub const HOURLY_CAP: usize = 30;
pub const MAX_ACTIONS: usize = 5;
pub const MAX_ARGS: usize = 20;
const WEB_TIMEOUT: Duration = Duration::from_secs(10);
/// A failed call is tried again after these waits, then given up.
const WEB_RETRIES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// How much of a program's output is kept in the log.
const OUTPUT_KEPT: usize = 2000;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Trigger {
    /// The change has to stay for this long before it counts. 0 counts it at once.
    pub hold_s: u64,
    pub colour: Option<ColourRule>,
    pub hours: Option<Hours>,
    pub actions: Vec<Action>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ColourRule {
    /// False: fires when the area turns to the colour. True: when it turns away from it.
    pub away: bool,
    pub rgb: [u8; 3],
    /// How far a pixel may be from the colour, per channel, and still count as it.
    pub tolerance: u8,
    /// The colour has to cover at least this much of the area, in percent.
    pub share: f32,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Hours {
    /// Minutes after midnight, local time. `from` after `to` means through the night.
    pub from: u16,
    pub to: u16,
    /// Monday first. For a night span, the day is the one it started on.
    pub days: [bool; 7],
}

/// A name with a value: a parameter, a header, a form field, an environment variable.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Pair {
    pub name: String,
    pub value: String,
    /// A header whose value is shown as dots in the window once it is saved.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
}

/// What a web request carries.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Body {
    /// The facts of the change as JSON, as every version has sent them; with `pictures`
    /// of the request, a multipart form with that JSON and both pictures.
    #[default]
    Standard,
    None,
    /// A JSON text with places for values, which are escaped for JSON.
    Json { text: String },
    /// Fields, sent as `application/x-www-form-urlencoded`.
    Form {
        #[serde(default)]
        fields: Vec<Pair>,
    },
    /// Fields and, under the field names given, the before and after pictures as files.
    Multipart {
        #[serde(default)]
        fields: Vec<Pair>,
        #[serde(default)]
        before: String,
        #[serde(default)]
        after: String,
    },
    /// Any text, with the content type to say what it is.
    Text {
        text: String,
        #[serde(default, rename = "contentType")]
        content_type: String,
    },
}

/// A web request. A file from before the request builder holds only `url` and `pictures`,
/// and reads as what it always was: a POST of the standard body.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Request {
    pub url: String,
    pub pictures: bool,
    pub method: String,
    pub params: Vec<Pair>,
    pub headers: Vec<Pair>,
    pub body: Body,
}

impl Default for Request {
    fn default() -> Self {
        Request { url: String::new(), pictures: false, method: "POST".into(), params: Vec::new(), headers: Vec::new(), body: Body::Standard }
    }
}

/// A command to run. The key `program` is from when the screen called it that.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Run {
    pub program: String,
    /// One entry is one argument, whatever it holds.
    pub args: Vec<String>,
    /// The folder it runs in. Empty: wherever the app runs.
    pub folder: String,
    pub env: Vec<Pair>,
    /// Stopped after this many seconds. 0 in an older file means the usual minute.
    pub limit_s: u64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    Web(Request),
    Command(Run),
}

/// Said under a web request that would carry a secret where everyone on the way can read it.
pub const PLAIN: &str = "This address starts with http://, so what is ticked Secret travels unencrypted, and anyone on the network between here and there can read it. Use https:// if the server has it.";

/// A warning for this action, when it has one: a web request to a plain http:// address on
/// another computer that carries a header or a parameter ticked Secret. Not a refusal: a
/// device at home may speak nothing else. An address on this computer goes over no network.
pub fn warning(action: &Action) -> Option<&'static str> {
    let Action::Web(request) = action else { return None };
    // the address as it is sent, read by the parser the request itself uses: the host this
    // looks at is the host that is asked. Cut by hand, "http://a.example\@localhost/" would
    // look local. An address that parser cannot read is never sent; it counts as not local.
    let url = fill::fill(&request.url, &Values::sample(true), As::Url);
    let plain = url.trim_start().get(..5).is_some_and(|start| start.eq_ignore_ascii_case("http:"));
    let here = match url.parse::<http::Uri>() {
        Ok(uri) if uri.scheme_str() == Some("http") => {
            // [::1], 127.0.0.1, localhost
            let host = uri.host().unwrap_or_default();
            let name = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host).trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost") || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
        }
        Ok(_) => return None, // https, or nothing that is sent
        Err(_) if plain => false,
        Err(_) => return None,
    };
    // every row of a request that can be marked secret: the window offers the tick on headers
    // and parameters; a field of a form marked so in the settings file counts as well
    let fields: &[Pair] = match &request.body {
        Body::Form { fields } | Body::Multipart { fields, .. } => fields,
        _ => &[],
    };
    let secret = request.headers.iter().chain(&request.params).chain(fields).any(|p| p.secret && !p.name.trim().is_empty());
    (secret && !here).then_some(PLAIN)
}

pub const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];
/// Rows of one kind (parameters, headers, fields, environment) in one action.
pub const MAX_ROWS: usize = 20;
/// The longest body text that is kept.
pub const MAX_BODY: usize = 64 * 1024;
pub const MAX_LIMIT_S: u64 = 600;

impl Action {
    #[cfg(test)]
    pub fn web(url: &str, pictures: bool) -> Action {
        Action::Web(Request { url: url.into(), pictures, ..Request::default() })
    }

    #[cfg(test)]
    pub fn command(program: &str, args: &[&str]) -> Action {
        Action::Command(Run { program: program.into(), args: args.iter().map(|a| a.to_string()).collect(), ..Run::default() })
    }

    /// All that anything outside the desktop window's edit screen is told about an action.
    pub fn word(&self) -> &'static str {
        match self {
            Action::Web(_) => "Web request",
            Action::Command(_) => "Command",
        }
    }

    /// For lists and the log: enough to recognise the action, nothing secret.
    pub fn label(&self) -> String {
        match self {
            Action::Web(r) => masked(&fill::fill(&r.url, &Values::sample(false), As::Url)),
            Action::Command(c) => Path::new(&c.program).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "command".into()),
        }
    }
}

/// Rows from the window: empty ones dropped, the rest named and their places for values known.
fn rows(list: &mut Vec<Pair>, what: &str, values: &Values) -> Result<(), String> {
    list.retain(|p| !(p.name.trim().is_empty() && p.value.is_empty()));
    if list.len() > MAX_ROWS {
        return Err(format!("At most {MAX_ROWS} {what}s."));
    }
    for p in list.iter_mut() {
        p.name = p.name.trim().to_string();
        if p.name.is_empty() {
            return Err(format!("A {what} needs a name."));
        }
        fill::check(&p.value, values)?;
    }
    Ok(())
}

/// A JSON text with its values filled in must still be JSON. Says where it is not.
fn json_ok(text: &str, values: &Values) -> Result<(), String> {
    fill::check(text, values)?;
    serde_json::from_str::<serde_json::Value>(&fill::fill(text, values, As::Json)).map(|_| ()).map_err(|e| {
        let said = e.to_string();
        let what = said.split(" at line ").next().unwrap_or(&said).to_string();
        format!("The body is not valid JSON at line {}: {what}. (A value inside quotes needs no escaping; that is done for you.)", e.line())
    })
}

/// A field's text that is JSON once its values are in: its values are then escaped for JSON.
fn json_like(text: &str) -> bool {
    let t = text.trim_start();
    (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<serde_json::Value>(&fill::fill(text, &Values::sample(false), As::Json)).is_ok()
}

impl Request {
    fn check(&mut self) -> Result<(), String> {
        let values = Values::sample(false);
        self.url = self.url.trim().to_string();
        self.method = self.method.trim().to_ascii_uppercase();
        if !METHODS.contains(&self.method.as_str()) {
            return Err("Choose how to send the request: GET, POST, PUT, PATCH or DELETE.".into());
        }
        fill::check(&self.url, &values)?;
        let tried = fill::fill(&self.url, &values, As::Url);
        let ok = tried.parse::<http::Uri>().ok().is_some_and(|u| matches!(u.scheme_str(), Some("http" | "https")) && u.host().is_some_and(|h| !h.is_empty()));
        if !ok {
            return Err("A web address has to start with http:// or https://.".into());
        }
        rows(&mut self.params, "parameter", &values)?;
        for p in &self.params {
            fill::check(&p.name, &values)?;
        }
        rows(&mut self.headers, "header", &values)?;
        for h in &self.headers {
            let name = http::HeaderName::from_bytes(h.name.as_bytes()).map_err(|_| format!("\"{}\" cannot be the name of a header.", h.name))?;
            if ["host", "content-length", "transfer-encoding", "connection"].contains(&name.as_str()) {
                return Err(format!("The header {} is set by the app itself.", h.name));
            }
            if http::HeaderValue::from_str(&fill::fill(&h.value, &values, As::Header)).is_err() {
                return Err(format!("The value of the header {} holds characters a header cannot carry.", h.name));
            }
        }
        let bare = matches!(self.method.as_str(), "GET" | "DELETE");
        if bare && self.body != Body::None {
            return Err(format!("A {} request carries no body here: choose \"No body\".", self.method));
        }
        match &mut self.body {
            Body::Standard | Body::None => {}
            Body::Json { text } => {
                if text.len() > MAX_BODY {
                    return Err("The body is too long.".into());
                }
                json_ok(text, &values)?;
            }
            Body::Form { fields } => rows(fields, "field", &values)?,
            Body::Multipart { fields, before, after } => {
                rows(fields, "field", &values)?;
                *before = before.trim().to_string();
                *after = after.trim().to_string();
                if [&*before, &*after].iter().any(|n| n.contains(['"', '\r', '\n'])) {
                    return Err("The field name of a picture cannot hold quotes or line ends.".into());
                }
            }
            Body::Text { text, content_type } => {
                if text.len() > MAX_BODY {
                    return Err("The body is too long.".into());
                }
                fill::check(text, &values)?;
                *content_type = content_type.trim().to_string();
                if content_type.is_empty() {
                    *content_type = "text/plain; charset=utf-8".into();
                }
                if http::HeaderValue::from_str(content_type).is_err() {
                    return Err("That content type holds characters a header cannot carry.".into());
                }
            }
        }
        Ok(())
    }
}

/// How one interpreter reads the options in front of its script, as far as the guard needs it.
struct Options {
    /// One-letter options whose argument is code.
    code: &'static [char],
    /// Long options whose argument is code, attached with `=` or as the next argument.
    long_code: &'static [&'static str],
    /// One-letter options that always take a value: what follows the letter in the same
    /// argument is that value, and with nothing behind it the value is the next argument.
    valued: &'static [char],
    /// One-letter options that name what is run (`python -m module`): the rest belongs to it.
    runs: &'static [char],
    /// One-letter options known to take no value at all.
    plain: &'static [char],
}

/// What one argument that starts with a dash is, for `reads_code`.
#[derive(PartialEq, Debug)]
enum Kind {
    /// Its argument is code.
    Code,
    /// It names what is run: everything behind it is that program's own.
    Runs,
    /// It takes no value, or carries its value in itself.
    Plain,
    /// It may take the next argument as its value: there is no telling.
    Open,
}

impl Options {
    fn kind(&self, arg: &str) -> Kind {
        if let Some(long) = arg.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or_default();
            if self.long_code.iter().any(|c| c.trim_start_matches('-') == name) {
                return Kind::Code;
            }
            return if long.contains('=') || name.starts_with("no-") { Kind::Plain } else { Kind::Open };
        }
        // a group of letters, read as the program reads it: from the left
        let mut open = false;
        let letters: Vec<char> = arg[1..].chars().collect();
        for (n, c) in letters.iter().enumerate() {
            if self.code.contains(c) {
                return Kind::Code;
            }
            if self.runs.contains(c) {
                return Kind::Runs;
            }
            if self.valued.contains(c) {
                // the rest of the group is its value; with no rest, the next argument is
                return if n + 1 == letters.len() || open { Kind::Open } else { Kind::Plain };
            }
            if !self.plain.contains(c) {
                // a letter this table does not know: it may take a value, and what follows it
                // in the group may be that value or more letters. Looked at as letters, so a
                // code letter among them counts; a value that holds one is refused for nothing.
                open = true;
            }
        }
        if open { Kind::Open } else { Kind::Plain }
    }

    /// Is one of the arguments in front of the script an option whose argument is code?
    ///
    /// Where the script begins cannot always be told: behind an option that may take a value,
    /// the next word is that value or the script. Then both are assumed, and the search goes
    /// on one word further. That refuses a few harmless commands (a script that has an option
    /// of its own named like the interpreter's code option, right behind such a word), and
    /// lets no code option through: no argument is ever skipped unread.
    fn reads_code(&self, args: &[String]) -> bool {
        // every option so far is known to take no further argument
        let mut sure = true;
        for a in args {
            let word = !a.starts_with('-') || a == "-";
            if word || a == "--" {
                if sure {
                    return false; // the script, or the end of the options: the rest is the script's own
                }
                sure = true; // the value of the option before it, or the script: one more word is looked at
                continue;
            }
            match self.kind(a) {
                Kind::Code => return true,
                Kind::Runs => return false,
                Kind::Plain => {}
                Kind::Open => sure = false,
            }
        }
        false
    }
}

const PYTHON: Options = Options { code: &['c'], long_code: &[], valued: &['W', 'X'], runs: &['m'], plain: &['b', 'B', 'd', 'E', 'i', 'I', 'O', 'P', 'q', 'R', 's', 'S', 'u', 'v', 'x', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '.'] };
const NODE: Options = Options { code: &['e', 'p'], long_code: &["eval", "print"], valued: &['r', 'C'], runs: &[], plain: &['c', 'i', 'v', 'h'] };
const PERL: Options = Options { code: &['e', 'E'], long_code: &[], valued: &['I', 'M', 'm'], runs: &[], plain: &['a', 'c', 'n', 'p', 's', 'S', 't', 'T', 'u', 'U', 'v', 'w', 'W', 'X'] };
// -W, -K, -x, -T and -0 take a value only when it is attached, and -We is -W -e: they are
// left unknown, so the letters behind them are read as letters
const RUBY: Options = Options { code: &['e'], long_code: &[], valued: &['r', 'I', 'C', 'E', 'F'], runs: &[], plain: &['a', 'c', 'd', 'l', 'n', 'p', 's', 'S', 'v', 'w', 'y', 'h'] };
const PHP: Options = Options { code: &['r', 'B', 'R', 'E'], long_code: &["run", "process-begin", "process-code", "process-end"], valued: &['d', 'c', 'z', 't', 'S'], runs: &['f', 'F'], plain: &['n', 'a', 'q', 'C', 'H', 'e', 's', 'w', 'v', 'm', 'i', 'l'] };
const OSASCRIPT: Options = Options { code: &['e'], long_code: &[], valued: &['l', 's'], runs: &[], plain: &['i'] };

/// What PowerShell is handed as commands, if anything. It takes any beginning of an
/// option's name that is long enough to be only that option (-c, -com, -noprof, -nonint),
/// and only a -File in front of the script makes the rest plain arguments: behind the
/// script, "-File" is one of the script's own. An option this table does not know is not
/// guessed at: Windows PowerShell runs it as a command, and for pwsh there is no telling
/// whether it takes the next argument.
fn powershell(old: bool, args: &[String]) -> Option<&'static str> {
    // the full name, and the shortest beginning PowerShell takes for it
    const VALUED: [(&str, &str); 11] = [("executionpolicy", "ex"), ("windowstyle", "w"), ("workingdirectory", "wo"), ("inputformat", "inp"), ("outputformat", "o"), ("configurationname", "config"), ("configurationfile", "configurationf"), ("settingsfile", "settings"), ("custompipename", "cus"), ("psconsolefile", "psc"), ("version", "v")];
    const SWITCHES: [(&str, &str); 11] = [("noprofileloadtime", "noprofilel"), ("noprofile", "nop"), ("nologo", "nol"), ("noninteractive", "noni"), ("noexit", "noe"), ("sta", "sta"), ("mta", "mta"), ("login", "l"), ("interactive", "i"), ("help", "h"), ("skipprofilesonnonwindows", "skip")];
    let is = |name: &str, (full, least): (&str, &str)| full.starts_with(name) && name.starts_with(least);
    let mut args = args.iter();
    while let Some(a) = args.next() {
        let Some(name) = a.strip_prefix(['-', '/']).map(|n| n.trim_start_matches('-').trim_end_matches(':').to_ascii_lowercase()) else {
            // the first word that is no option: a script for pwsh, commands for Windows PowerShell
            return old.then_some("Without -File, PowerShell reads its arguments as commands");
        };
        let name = name.as_str();
        // -ex… and -ep are the execution policy, though they begin like -EncodedCommand
        if VALUED.iter().any(|v| is(name, *v)) || ["ep", "wd", "if", "of"].contains(&name) {
            args.next();
        } else if is(name, ("file", "f")) {
            return None;
        } else if is(name, ("command", "c")) || is(name, ("encodedcommand", "e")) || name == "ec" || is(name, ("commandwithargs", "commandw")) || name == "cwa" || is(name, ("encodedarguments", "encodeda")) || name == "ea" {
            return Some("With -Command, PowerShell reads its arguments as commands");
        } else if !SWITCHES.iter().any(|s| is(name, *s)) && name != "?" {
            return Some("PowerShell is given an option Region Watch does not know, so it cannot tell whether what follows is read as commands");
        }
    }
    old.then_some("Without -File, PowerShell reads its arguments as commands")
}

/// wsl hands its arguments to a shell in Linux, unless -e or --exec says to start the
/// program directly: then that program is what counts.
fn wsl(args: &[String]) -> Option<&'static str> {
    let shell = Some("wsl hands its arguments to a shell inside Linux, which reads them a second time");
    let mut n = 0;
    while n < args.len() {
        match args[n].as_str() {
            "-e" | "--exec" => return args.get(n + 1).and_then(|program| reads_again(program, &args[n + 2..])),
            "-d" | "--distribution" | "-u" | "--user" | "--cd" => n += 2,
            a if a.starts_with('-') && a != "--" => n += 1,
            _ => return shell,
        }
    }
    shell
}

/// Why this command reads its arguments a second time, when it does: then a value in an
/// argument could be read as more than the one argument it is.
pub fn reads_again(program: &str, args: &[String]) -> Option<&'static str> {
    // Windows drops dots and spaces at the end of a name: "run.bat." starts run.bat
    let name = Path::new(program.trim_end_matches(['.', ' '])).file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    let flag = |flags: &[&str]| args.iter().any(|a| flags.contains(&a.to_ascii_lowercase().as_str()));
    if name.ends_with(".bat") || name.ends_with(".cmd") {
        return Some("A .bat or .cmd file is run by cmd.exe, which reads the arguments a second time");
    }
    if stem == "cmd" {
        return Some("cmd.exe reads its arguments a second time");
    }
    if stem == "powershell" || stem == "pwsh" {
        return powershell(stem == "powershell", args);
    }
    if ["sh", "bash", "zsh", "dash", "ksh", "fish", "ash", "csh", "tcsh"].contains(&stem) && args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c')) {
        return Some("With -c, a shell reads its argument as commands");
    }
    if ["ssh", "plink"].contains(&stem) {
        return Some("The computer at the other end runs what ssh hands over through its shell");
    }
    if stem == "wsl" {
        return wsl(args);
    }
    let code = match stem {
        s if s.starts_with("python") || s == "py" || s == "pyw" => PYTHON.reads_code(args),
        "node" | "nodejs" | "deno" | "bun" => NODE.reads_code(args) || flag(&["eval"]),
        s if s.starts_with("perl") => PERL.reads_code(args),
        s if s.starts_with("ruby") => RUBY.reads_code(args),
        s if s.starts_with("php") => PHP.reads_code(args),
        "osascript" => OSASCRIPT.reads_code(args),
        _ => false,
    };
    if code {
        return Some("With that option, the program reads its argument as code");
    }
    // a command that only starts another one: what it starts is what counts
    if ["env", "sudo", "doas", "nice", "nohup", "timeout", "time", "stdbuf", "setsid", "xargs", "busybox", "caffeinate", "start"].contains(&stem) {
        return args.iter().enumerate().filter(|(_, a)| !a.starts_with('-')).find_map(|(i, a)| reads_again(a, &args[i + 1..]));
    }
    None
}

impl Run {
    fn check(&mut self) -> Result<(), String> {
        let values = Values::sample(true);
        // "Copy as path" hands the path over in quotes; they are not part of it
        let name = self.program.trim();
        self.program = name.strip_prefix('"').and_then(|n| n.strip_suffix('"')).unwrap_or(name).trim().to_string();
        if self.program.is_empty() {
            return Err("Choose the command to run.".into());
        }
        if self.args.len() > MAX_ARGS {
            return Err(format!("A command can have up to {MAX_ARGS} arguments."));
        }
        for arg in &self.args {
            fill::check(arg, &values)?;
        }
        if let Some(why) = reads_again(&self.program, &self.args).filter(|_| self.args.iter().any(|a| fill::has_places(a))) {
            return Err(format!("{why}, so a value from the change cannot go into its arguments. Read the REGION_WATCH_… environment values inside it instead."));
        }
        self.folder = self.folder.trim().to_string();
        fill::check(&self.folder, &values)?;
        rows(&mut self.env, "environment value", &values)?;
        for e in &self.env {
            if e.name.contains(['=', '\0']) || e.name.chars().any(char::is_whitespace) {
                return Err(format!("\"{}\" cannot be the name of an environment value.", e.name));
            }
            if e.name.to_ascii_uppercase().starts_with("REGION_WATCH_") {
                return Err("Names that start with REGION_WATCH_ are the app's own.".into());
            }
        }
        self.limit_s = if self.limit_s == 0 { COMMAND_TIMEOUT.as_secs() } else { self.limit_s.min(MAX_LIMIT_S) };
        Ok(())
    }

    fn limit(&self) -> Duration {
        if self.limit_s == 0 { COMMAND_TIMEOUT } else { Duration::from_secs(self.limit_s.min(MAX_LIMIT_S)) }
    }
}

impl Trigger {
    /// Makes a trigger that came from the window safe to keep, or says what is wrong with it.
    pub fn check(&mut self) -> Result<(), String> {
        self.hold_s = self.hold_s.min(3600);
        if let Some(c) = &mut self.colour {
            if !c.share.is_finite() {
                return Err("Set how much of the area the colour has to cover.".into());
            }
            c.share = c.share.clamp(1.0, 100.0);
        }
        if let Some(h) = &mut self.hours {
            h.from = h.from.min(1439);
            h.to = h.to.min(1439);
            if !h.days.contains(&true) {
                return Err("Pick at least one day for the hours.".into());
            }
        }
        if self.actions.len() > MAX_ACTIONS {
            return Err(format!("A watch can have up to {MAX_ACTIONS} actions."));
        }
        for action in &mut self.actions {
            match action {
                Action::Web(request) => request.check()?,
                Action::Command(run) => run.check()?,
            }
        }
        Ok(())
    }

    /// The quiet time that really applies: never shorter than the floor once something
    /// besides the notification can fire.
    pub fn quiet(&self, quiet_s: u64) -> Duration {
        Duration::from_secs(if self.actions.is_empty() { quiet_s } else { quiet_s.max(MIN_QUIET_S) })
    }
}

/// A web address with everything after the host hidden: "https://hooks.example.com/…".
pub fn masked(url: &str) -> String {
    match url.parse::<http::Uri>() {
        Ok(u) => match (u.scheme_str(), u.host()) {
            (Some(scheme), Some(host)) => format!("{scheme}://{host}/…"),
            _ => "web address".into(),
        },
        Err(_) => "web address".into(),
    }
}

/// Takes every trace of the address out of a text that is about to be shown or logged.
fn without_secret(text: &str, url: &str) -> String {
    let mut out = text.replace(url, &masked(url));
    if let Ok(u) = url.parse::<http::Uri>() {
        if let Some(rest) = u.path_and_query().map(|p| p.as_str()).filter(|p| p.len() > 1) {
            out = out.replace(rest, "/…");
        }
    }
    out
}

// ---------- conditions ----------

/// How much of the picture is the colour, in percent.
pub fn colour_share(img: &RgbaImage, rgb: [u8; 3], tolerance: u8) -> f32 {
    let total = img.width() as u64 * img.height() as u64;
    if total == 0 {
        return 0.0;
    }
    let hits = img.as_raw().chunks_exact(4).filter(|p| (0..3).all(|i| p[i].abs_diff(rgb[i]) <= tolerance)).count();
    100.0 * hits as f32 / total as f32
}

/// Whether the change is the one the colour rule waits for.
pub fn colour_ok(rule: &ColourRule, before: &RgbaImage, after: &RgbaImage) -> bool {
    let was = colour_share(before, rule.rgb, rule.tolerance) >= rule.share;
    let is = colour_share(after, rule.rgb, rule.tolerance) >= rule.share;
    if rule.away {
        was && !is
    } else {
        !was && is
    }
}

/// `minute` of the day and `weekday` (0 is Monday) in local time.
pub fn in_hours(hours: &Hours, minute: u16, weekday: usize) -> bool {
    let day = |d: usize| hours.days[d % 7];
    if hours.from == hours.to {
        day(weekday) // from 09:00 to 09:00 is the whole day, not one minute
    } else if hours.from < hours.to {
        day(weekday) && minute >= hours.from && minute < hours.to
    } else {
        // through the night: the evening belongs to today, the morning to yesterday's span
        (minute >= hours.from && day(weekday)) || (minute < hours.to && day(weekday + 6))
    }
}

/// Remembers when a watch fired, for the hourly cap.
#[derive(Default)]
pub struct Fired(VecDeque<Instant>);

impl Fired {
    pub fn full(&mut self, now: Instant) -> bool {
        while self.0.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(3600)) {
            self.0.pop_front();
        }
        self.0.len() >= HOURLY_CAP
    }
    pub fn add(&mut self, now: Instant) {
        self.0.push_back(now);
    }
}

/// Why a recorded change did not fire. Shown in the history.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Skip {
    Colour,
    Hours,
    Quiet,
    Cap,
}

impl Skip {
    pub fn text(self) -> &'static str {
        match self {
            Skip::Colour => "Not the colour",
            Skip::Hours => "Outside the hours",
            Skip::Quiet => "Quiet after an alert",
            Skip::Cap => "Hourly limit",
        }
    }
}

/// What a change is checked against, apart from the pictures.
pub struct Moment {
    pub minute: u16,
    pub weekday: usize,
    /// How long ago this watch last fired.
    pub since_last: Option<Duration>,
    pub cap_full: bool,
}

/// Decides whether a recorded change fires. The order is the order a person would ask in.
pub fn decide(trigger: &Trigger, quiet_s: u64, before: &RgbaImage, after: &RgbaImage, at: &Moment) -> Result<(), Skip> {
    if trigger.colour.as_ref().is_some_and(|rule| !colour_ok(rule, before, after)) {
        return Err(Skip::Colour);
    }
    if trigger.hours.as_ref().is_some_and(|h| !in_hours(h, at.minute, at.weekday)) {
        return Err(Skip::Hours);
    }
    if at.since_last.is_some_and(|d| d < trigger.quiet(quiet_s)) {
        return Err(Skip::Quiet);
    }
    if !trigger.actions.is_empty() && at.cap_full {
        return Err(Skip::Cap);
    }
    Ok(())
}

/// Local time as the conditions want it: minute of the day, and the weekday with Monday as 0.
pub fn local_now() -> (u16, usize) {
    use chrono::{Datelike as _, Timelike as _};
    let now = chrono::Local::now();
    ((now.hour() * 60 + now.minute()) as u16, now.weekday().num_days_from_monday() as usize)
}

// ---------- actions ----------

/// The change an action is told about.
#[derive(Clone, Debug)]
pub struct Fact {
    pub watch_id: String,
    pub watch_name: String,
    /// Milliseconds since 1970.
    pub time: i64,
    pub percent: f32,
    pub w: u32,
    pub h: u32,
    pub before: std::path::PathBuf,
    pub after: std::path::PathBuf,
    /// True for the Test button.
    pub test: bool,
}

impl Fact {
    /// The folder the two pictures are in: the watch's own.
    pub fn folder(&self) -> &Path {
        self.after.parent().unwrap_or(Path::new(""))
    }
}

/// One line of a watch's trigger log.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    /// When the action ran, milliseconds since 1970.
    pub time: i64,
    /// The change it belongs to (its time), so the history can show them together.
    pub change: i64,
    pub word: String,
    pub label: String,
    pub ok: bool,
    pub result: String,
    pub ms: u64,
    pub test: bool,
}

/// What a Test shows besides the one line every run leaves: what went out and what came back.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub sent: String,
    pub got: String,
}

/// Runs one action and says how it went. Blocks until it is done or given up.
pub fn run(action: &Action, fact: &Fact) -> Done {
    run_shown(action, fact).0
}

/// The same, with what a Test shows.
pub fn run_shown(action: &Action, fact: &Fact) -> (Done, Shown) {
    let started = Instant::now();
    let (said, shown) = match action {
        // the Test button answers at once: one try
        Action::Web(request) => send(request, fact, if fact.test { &[] } else { &WEB_RETRIES }),
        Action::Command(run) => execute(run, fact, run.limit()),
    };
    let (ok, result) = match said {
        Ok(text) => (true, text),
        Err(text) => (false, text),
    };
    (Done { time: crate::store::now_ms(), change: fact.time, word: action.word().into(), label: action.label(), ok, result, ms: started.elapsed().as_millis() as u64, test: fact.test }, shown)
}

/// What a web address is sent.
pub fn payload(fact: &Fact) -> serde_json::Value {
    let when = chrono::DateTime::from_timestamp_millis(fact.time).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    serde_json::json!({
        "app": "Region Watch",
        "test": fact.test,
        "watch": { "id": fact.watch_id, "name": fact.watch_name },
        "time": when,
        "timeMs": fact.time,
        "percent": (fact.percent as f64 * 10.0).round() / 10.0,
        "picture": { "width": fact.w, "height": fact.h },
    })
}

/// The body of a POST with the facts and both pictures, and its content type.
fn multipart(fact: &Fact) -> (Vec<u8>, String) {
    let boundary = format!("region-watch-{}", fact.time);
    let mut body = Vec::new();
    let mut part = |name: &str, file: Option<&str>, kind: &str, bytes: &[u8]| {
        let file = file.map(|f| format!("; filename=\"{f}\"")).unwrap_or_default();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"{file}\r\nContent-Type: {kind}\r\n\r\n").as_bytes());
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    };
    part("event", None, "application/json", payload(fact).to_string().as_bytes());
    for (name, path) in [("before", &fact.before), ("after", &fact.after)] {
        if let Ok(bytes) = std::fs::read(path) {
            part(name, Some(&format!("{name}.png")), "image/png", &bytes);
        }
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (body, format!("multipart/form-data; boundary={boundary}"))
}

/// How much of an answer's body is read, and how much of it a Test shows.
const ANSWER_READ: u64 = 64 * 1024;
const ANSWER_SHOWN: usize = 2000;
/// How much of a refusal's body goes into the log.
const ANSWER_LOGGED: usize = 200;

/// A request as it goes out.
pub struct Built {
    pub method: String,
    pub url: String,
    /// Name, value, and whether the value is a secret.
    pub headers: Vec<(String, String, bool)>,
    pub body: Option<Vec<u8>>,
    /// The body as a Test shows it: text as it is, pictures as a word.
    pub body_shown: String,
}

/// One multipart form: text fields, then files.
fn form_data(boundary: &str, fields: &[(String, String, Option<&str>)], files: &[(&str, &str, &Path)]) -> Vec<u8> {
    let mut body = Vec::new();
    let clean = |s: &str| s.replace(['"', '\r', '\n'], "_");
    for (name, value, kind) in fields {
        let kind = kind.map(|k| format!("\r\nContent-Type: {k}")).unwrap_or_default();
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"{kind}\r\n\r\n", clean(name)).as_bytes());
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    for (name, file, path) in files {
        if let Ok(bytes) = std::fs::read(path) {
            body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{file}\"\r\nContent-Type: image/png\r\n\r\n", clean(name)).as_bytes());
            body.extend_from_slice(&bytes);
            body.extend_from_slice(b"\r\n");
        }
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

/// The request with the values of this change written in, each for the place it lands in.
pub fn build(request: &Request, fact: &Fact) -> Built {
    let values = Values::of(fact, false);
    let mut url = fill::fill(&request.url, &values, As::Url);
    for p in &request.params {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&fill::encoded(&fill::fill(&p.name, &values, As::Plain)));
        url.push('=');
        url.push_str(&fill::encoded(&fill::fill(&p.value, &values, As::Plain)));
    }
    let boundary = format!("region-watch-{}", fact.time);
    let multipart_kind = format!("multipart/form-data; boundary={boundary}");
    let (body, kind, body_shown): (Option<Vec<u8>>, Option<String>, String) = match &request.body {
        Body::Standard if request.pictures => {
            let (body, kind) = multipart(fact);
            (Some(body), Some(kind), format!("event: {}\nbefore: before.png\nafter: after.png", payload(fact)))
        }
        Body::Standard => {
            let text = payload(fact).to_string();
            (Some(text.clone().into_bytes()), Some("application/json".into()), text)
        }
        Body::None => (None, None, String::new()),
        Body::Json { text } => {
            let text = fill::fill(text, &values, As::Json);
            (Some(text.clone().into_bytes()), Some("application/json".into()), text)
        }
        Body::Form { fields } => {
            let text = fields.iter().map(|f| format!("{}={}", fill::encoded(&f.name), fill::encoded(&fill::fill(&f.value, &values, As::Plain)))).collect::<Vec<_>>().join("&");
            (Some(text.clone().into_bytes()), Some("application/x-www-form-urlencoded".into()), text)
        }
        Body::Multipart { fields, before, after } => {
            let filled: Vec<(String, String, Option<&str>)> = fields
                .iter()
                .map(|f| if json_like(&f.value) { (f.name.clone(), fill::fill(&f.value, &values, As::Json), Some("application/json")) } else { (f.name.clone(), fill::fill(&f.value, &values, As::Plain), None) })
                .collect();
            let mut files: Vec<(&str, &str, &Path)> = Vec::new();
            if !before.is_empty() {
                files.push((before, "before.png", &fact.before));
            }
            if !after.is_empty() {
                files.push((after, "after.png", &fact.after));
            }
            let shown = filled.iter().map(|(n, v, _)| format!("{n}: {v}")).chain(files.iter().map(|(n, f, _)| format!("{n}: {f}"))).collect::<Vec<_>>().join("\n");
            (Some(form_data(&boundary, &filled, &files)), Some(multipart_kind), shown)
        }
        Body::Text { text, content_type } => {
            let text = fill::fill(text, &values, As::Plain);
            (Some(text.clone().into_bytes()), Some(if content_type.is_empty() { "text/plain; charset=utf-8".into() } else { content_type.clone() }), text)
        }
    };
    // the app's own two first; a header of the same name from the window takes their place
    let mut headers: Vec<(String, String, bool)> = vec![("User-Agent".into(), "Region Watch".into(), false)];
    if let Some(kind) = kind {
        headers.push(("Content-Type".into(), kind, false));
    }
    for h in &request.headers {
        headers.retain(|(name, _, _)| !name.eq_ignore_ascii_case(&h.name));
        headers.push((h.name.clone(), fill::fill(&h.value, &values, As::Header), h.secret));
    }
    Built { method: request.method.clone(), url, headers, body, body_shown }
}

/// The first `most` characters of a text.
fn start(text: &str, most: usize) -> &str {
    text.char_indices().nth(most).map_or(text, |(i, _)| &text[..i])
}

/// Sending it twice does no harm: the same request leaves the same state.
fn repeatable(method: &str) -> bool {
    matches!(method, "GET" | "PUT" | "DELETE")
}

/// The request never left this computer, so sending it again cannot double anything.
fn never_sent(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::HostNotFound | ureq::Error::ConnectionFailed) || matches!(e, ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused)
}

/// Sends the request. An answer that says "not now" (429, 5xx) is asked again after a
/// wait; a plain no (other 4xx) is not. No answer at all is asked again only when that
/// cannot double anything: a GET, PUT or DELETE, or a request that never left. A POST or
/// PATCH that may have arrived is not repeated, so a message is not posted twice.
fn send(request: &Request, fact: &Fact, retries: &[Duration]) -> (Result<String, String>, Shown) {
    let built = build(request, fact);
    let agent = crate::net::agent(WEB_TIMEOUT, false);
    // nothing secret in what is shown or logged: not the address past its host, not a secret header
    // every secret value, as typed and as it is written into the address, longest first
    let values = Values::of(fact, false);
    let mut secrets: Vec<String> = built.headers.iter().filter(|h| h.2).map(|h| h.1.clone()).collect();
    for p in request.params.iter().filter(|p| p.secret) {
        let value = fill::fill(&p.value, &values, As::Plain);
        secrets.push(fill::encoded(&value));
        secrets.push(value);
    }
    secrets.retain(|v| v.len() >= 4);
    secrets.sort_by_key(|v| std::cmp::Reverse(v.len()));
    let hide = |text: &str| {
        let mut out = without_secret(&without_secret(text, &built.url), &request.url);
        for value in &secrets {
            out = out.replace(value.as_str(), "••••");
        }
        out
    };
    let mut shown = Shown::default();
    shown.sent = format!(
        "{} {}\n{}{}",
        built.method,
        masked(&built.url),
        built.headers.iter().map(|(n, v, secret)| format!("{n}: {}\n", if *secret { "••••" } else { v })).collect::<String>(),
        if built.body_shown.is_empty() { String::new() } else { format!("\n{}", start(&hide(&built.body_shown), ANSWER_SHOWN)) }
    );
    let mut tries = 0;
    let said = loop {
        tries += 1;
        let began = Instant::now();
        let mut ask = http::Request::builder().method(built.method.as_str()).uri(&built.url);
        for (name, value, _) in &built.headers {
            ask = ask.header(name, value);
        }
        let answer = match &built.body {
            Some(body) => ask.body(&body[..]).map_err(|e| ureq::Error::Http(e)).and_then(|r| agent.run(r)),
            None => ask.body(()).map_err(|e| ureq::Error::Http(e)).and_then(|r| agent.run(r)),
        };
        let last = tries > retries.len();
        let why = match answer {
            Ok(mut response) => {
                let code = response.status().as_u16();
                let mut bytes = Vec::new();
                let _ = std::io::Read::read_to_end(&mut std::io::Read::take(response.body_mut().as_reader(), ANSWER_READ), &mut bytes);
                let text = hide(String::from_utf8_lossy(&bytes).trim());
                shown.got = format!("{code} {} · {} ms{}", response.status().canonical_reason().unwrap_or(""), began.elapsed().as_millis(), if text.is_empty() { String::new() } else { format!("\n\n{}", start(&text, ANSWER_SHOWN)) });
                if (200..300).contains(&code) {
                    break Ok(if tries == 1 { format!("Answered {code}") } else { format!("Answered {code} on try {tries}") });
                }
                let told = if (300..400).contains(&code) {
                    // not followed (see `net::agent`): say where it points, by host only
                    let to = response.headers().get("location").and_then(|l| l.to_str().ok()).map(masked).filter(|m| m.contains("://"));
                    format!("Answered {code}: it points to {}, and that is not followed. Put the final address in.", to.unwrap_or_else(|| "another address".into()))
                } else if text.is_empty() {
                    format!("Answered {code}")
                } else {
                    format!("Answered {code}: {}", start(&text, ANSWER_LOGGED))
                };
                if code != 429 && code < 500 {
                    break Err(told);
                }
                told
            }
            Err(e) => {
                let told = hide(&format!("No answer: {e}"));
                shown.got = told.clone();
                if !repeatable(&built.method) && !never_sent(&e) {
                    break Err(format!("{told} (not sent again: it may have arrived)"));
                }
                told
            }
        };
        if last {
            break Err(if retries.is_empty() { why } else { format!("{why} (gave up after {tries} tries)") });
        }
        std::thread::sleep(retries[tries - 1]);
    };
    (said, shown)
}

/// As every version before the request builder called a web address.
#[cfg(test)]
fn call(url: &str, pictures: bool, fact: &Fact, retries: &[Duration]) -> Result<String, String> {
    send(&Request { url: url.into(), pictures, ..Request::default() }, fact, retries).0
}

/// The command as it will be started: each argument one argument with its values written in
/// as they are, the folder and the extra environment, and the facts in the environment.
/// No shell is involved: a value can never become a second argument or be read as code.
pub fn command(run: &Run, fact: &Fact) -> Command {
    let values = Values::of(fact, true);
    let mut cmd = Command::new(&run.program);
    cmd.args(run.args.iter().map(|a| fill::fill(a, &values, As::Plain)));
    if !run.folder.is_empty() {
        cmd.current_dir(fill::fill(&run.folder, &values, As::Plain));
    }
    for e in &run.env {
        cmd.env(&e.name, fill::fill(&e.value, &values, As::Plain));
    }
    cmd.env("REGION_WATCH_NAME", &fact.watch_name)
        .env("REGION_WATCH_ID", &fact.watch_id)
        .env("REGION_WATCH_TIME", fact.time.to_string())
        .env("REGION_WATCH_PERCENT", format!("{:.1}", fact.percent))
        .env("REGION_WATCH_BEFORE", &fact.before)
        .env("REGION_WATCH_AFTER", &fact.after)
        .env("REGION_WATCH_FOLDER", fact.folder())
        .env("REGION_WATCH_TEST", if fact.test { "1" } else { "0" });
    // An app started from Finder or the Dock has a short PATH without Homebrew's folders, so
    // "python3" or "terminal-notifier" would not be found, here or by the program itself; and
    // one started by the desktop need not have the user's own ~/.local/bin, where "claude" is.
    #[cfg(unix)]
    cmd.env("PATH", with_usual(own_path(run, &values).or_else(|| std::env::var_os("PATH")), &usual(std::env::consts::OS, std::env::var_os("HOME").as_deref())));
    cmd
}

/// Where command line tools usually are besides what every app is given: Homebrew's folders
/// on a Mac, and on a Mac and on Linux the user's own `~/.local/bin`.
#[cfg_attr(not(unix), allow(dead_code))]
fn usual(system: &str, home: Option<&std::ffi::OsStr>) -> Vec<std::path::PathBuf> {
    let mut dirs: Vec<std::path::PathBuf> = if system == "macos" { vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()] } else { Vec::new() };
    if let Some(home) = home.filter(|h| !h.is_empty() && system != "windows") {
        dirs.push(std::path::Path::new(home).join(".local").join("bin"));
    }
    dirs
}

/// Does the command name a picture of the change in its arguments, folder or environment?
fn names_a_picture(run: &Run) -> bool {
    names_any(run, &["before", "after"])
}

fn names_any(run: &Run, values: &[&str]) -> bool {
    let names = |text: &str| values.iter().any(|f| fill::names(text, f));
    run.args.iter().any(|a| names(a)) || names(&run.folder) || run.env.iter().any(|e| names(&e.value))
}

/// Does the action hand the change's pictures on: a request that sends them along, a
/// command that is given their files?
pub fn uses_pictures(action: &Action) -> bool {
    match action {
        Action::Command(run) => names_a_picture(run),
        Action::Web(request) => match &request.body {
            Body::Standard => request.pictures,
            Body::Multipart { before, after, .. } => !before.trim().is_empty() || !after.trim().is_empty(),
            _ => false,
        },
    }
}

/// What is written down in place of running an action whose pictures are not there:
/// sending or handing over files that do not exist, or the ones of an earlier change,
/// would be wrong. An action that uses no picture runs all the same: the change is real.
pub fn without_pictures(action: &Action, fact: &Fact, why: &str) -> Option<Done> {
    uses_pictures(action).then(|| Done {
        time: crate::store::now_ms(),
        change: fact.time,
        word: action.word().into(),
        label: action.label(),
        ok: false,
        result: format!("Not run: the pictures of this change could not be saved ({why})"),
        ms: 0,
        test: fact.test,
    })
}

/// Is the action a command that is handed the watch's picture folder? Then the folder has
/// to be there, also for a test of a watch that was never saved.
pub fn names_the_folder(action: &Action) -> bool {
    matches!(action, Action::Command(run) if names_any(run, &["folder"]))
}

/// Why Test cannot run this action now, when it cannot: a command that is handed a picture
/// file, while the watch has none yet. (A web request sends its form without the files.)
pub fn no_test(action: &Action, saved: bool, picture_there: bool) -> Option<&'static str> {
    match action {
        Action::Command(run) if !picture_there && names_a_picture(run) => Some(if saved { "This watch has no picture yet, and the command is handed one. Test it after the watch's first look." } else { "Save the watch first: the command is handed the watch's picture, and there is none before it is saved." }),
        _ => None,
    }
}

/// A PATH given in the command's own Environment rows: that one is built on, not replaced.
#[cfg_attr(not(unix), allow(dead_code))]
fn own_path(run: &Run, values: &Values) -> Option<std::ffi::OsString> {
    run.env.iter().rev().find(|e| e.name == "PATH").map(|e| fill::fill(&e.value, values, As::Plain).into())
}

/// PATH with the usual folders added behind what is there, each once.
#[cfg_attr(not(unix), allow(dead_code))]
fn with_usual(path: Option<std::ffi::OsString>, usual: &[std::path::PathBuf]) -> std::ffi::OsString {
    let mut dirs: Vec<std::path::PathBuf> = path.as_deref().map(|p| std::env::split_paths(p).collect()).unwrap_or_default();
    for dir in usual.iter().cloned() {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| path.unwrap_or_default())
}

fn execute(run: &Run, fact: &Fact, limit: Duration) -> (Result<String, String>, Shown) {
    let cmd = command(run, fact);
    let mut shown = Shown::default();
    shown.sent = std::iter::once(cmd.get_program().to_string_lossy().into_owned()).chain(cmd.get_args().enumerate().map(|(i, a)| format!("{}: {}", i + 1, a.to_string_lossy()))).collect::<Vec<_>>().join("\n");
    if let Some(dir) = cmd.get_current_dir() {
        shown.sent.push_str(&format!("\nin {}", dir.display()));
    }
    let began = Instant::now();
    // `proc::run` stops it with everything it started when the time is up, and never waits
    // for output that something left behind still holds open.
    let ended = match crate::proc::run(cmd, limit, crate::proc::KEPT) {
        Ok(ended) => ended,
        Err(e) => {
            shown.got = format!("Could not start it: {e}");
            return (Err(shown.got.clone()), shown);
        }
    };
    let status = ended.status;
    let mut printed = ended.out;
    printed.extend(ended.err);
    let printed = String::from_utf8_lossy(&printed);
    let printed = printed.trim();
    let from = printed.char_indices().rev().nth(OUTPUT_KEPT - 1).map(|(i, _)| i).unwrap_or(0);
    let tail = if printed.is_empty() { String::new() } else { format!(": {}", &printed[from..]) };
    let how = match status {
        None => format!("Stopped after {} seconds", limit.as_secs()),
        Some(s) => format!("Ended with code {}", s.code().map(|c| c.to_string()).unwrap_or_else(|| "?".into())),
    };
    shown.got = format!("{how} · {:.1} s{}", began.elapsed().as_secs_f32(), if printed.is_empty() { String::new() } else { format!("\n\n{}", &printed[from..]) });
    (if status.is_some_and(|s| s.success()) { Ok(format!("{how}{tail}")) } else { Err(format!("{how}{tail}")) }, shown)
}

// ---------- the log ----------

const LOG: &str = "triggers.jsonl";

/// One at a time at the log: actions write to it from their own threads while the hourly
/// clean-up rewrites it.
static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn append(dir: &Path, done: &Done) {
    use std::io::Write as _;
    let _one = LOG_LOCK.held();
    let _ = std::fs::create_dir_all(dir);
    // what a server or a command answered can hold what is nobody else's
    if let (Ok(mut f), Ok(line)) = (crate::store::private::append(&dir.join(LOG)), serde_json::to_string(done)) {
        let _ = writeln!(f, "{line}");
    }
}

/// What the watch in `dir` did, newest first.
pub fn read(dir: &Path, limit: usize) -> Vec<Done> {
    let _one = LOG_LOCK.held();
    crate::store::last_lines(&dir.join(LOG), limit).iter().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Drops log lines older than `cutoff` (milliseconds since 1970).
pub fn sweep(dir: &Path, cutoff: i64) {
    let _one = LOG_LOCK.held();
    let Ok(text) = std::fs::read_to_string(dir.join(LOG)) else { return };
    let keep: String = text.lines().filter(|l| serde_json::from_str::<Done>(l).is_ok_and(|d| d.time >= cutoff)).map(|l| format!("{l}\n")).collect();
    if keep.len() != text.len() {
        let _ = crate::store::rewrite(&dir.join(LOG), &keep.lines().collect::<Vec<_>>());
    }
}

/// Drops what the log says the actions of these changes did, when the changes are deleted.
pub fn forget(dir: &Path, changes: &std::collections::HashSet<i64>) {
    let _one = LOG_LOCK.held();
    let Ok(text) = std::fs::read_to_string(dir.join(LOG)) else { return };
    let keep: Vec<&str> = text.lines().filter(|l| !serde_json::from_str::<Done>(l).is_ok_and(|d| !d.test && changes.contains(&d.change))).collect();
    if keep.len() != text.lines().count() {
        let _ = crate::store::rewrite(&dir.join(LOG), &keep);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn plain(rgb: [u8; 3]) -> RgbaImage {
        RgbaImage::from_pixel(10, 10, Rgba([rgb[0], rgb[1], rgb[2], 255]))
    }

    /// The left `columns` of ten are `rgb`, the rest black.
    fn part(rgb: [u8; 3], columns: u32) -> RgbaImage {
        RgbaImage::from_fn(10, 10, |x, _| if x < columns { Rgba([rgb[0], rgb[1], rgb[2], 255]) } else { Rgba([0, 0, 0, 255]) })
    }

    const RED: [u8; 3] = [220, 20, 60];
    const BLUE: [u8; 3] = [65, 105, 225];

    fn fact() -> Fact {
        Fact { watch_id: "w1".into(), watch_name: "Build; rm -rf / $(whoami) `id` & del".into(), time: 1_800_000_000_000, percent: 12.34, w: 10, h: 10, before: "C:/pics/w1/1_before.png".into(), after: "C:/pics/w1/1_after.png".into(), test: false }
    }

    fn at(minute: u16, weekday: usize) -> Moment {
        Moment { minute, weekday, since_last: None, cap_full: false }
    }

    #[test]
    fn colour_share_counts_pixels_within_the_tolerance() {
        assert_eq!(colour_share(&part(RED, 3), RED, 0), 30.0);
        assert_eq!(colour_share(&plain([225, 25, 55]), RED, 5), 100.0);
        assert_eq!(colour_share(&plain([226, 25, 55]), RED, 5), 0.0);
        assert_eq!(colour_share(&RgbaImage::new(0, 0), RED, 5), 0.0);
    }

    #[test]
    fn turns_to_and_turns_away_are_opposites() {
        let to = ColourRule { away: false, rgb: RED, tolerance: 10, share: 50.0 };
        let away = ColourRule { away: true, ..to.clone() };
        assert!(colour_ok(&to, &plain(BLUE), &plain(RED)));
        assert!(!colour_ok(&to, &plain(RED), &plain(BLUE)));
        assert!(!colour_ok(&to, &plain(RED), &plain(RED)), "it was the colour already");
        assert!(!colour_ok(&to, &plain(BLUE), &part(RED, 4)), "40% is not half");
        assert!(colour_ok(&to, &part(RED, 4), &part(RED, 5)));
        assert!(colour_ok(&away, &plain(RED), &plain(BLUE)));
        assert!(!colour_ok(&away, &plain(BLUE), &plain(RED)));
        assert!(!colour_ok(&away, &plain(BLUE), &plain([0, 0, 0])), "it was never the colour");
    }

    #[test]
    fn hours_by_day_and_through_the_night() {
        let weekdays = [true, true, true, true, true, false, false];
        let office = Hours { from: 9 * 60, to: 17 * 60, days: weekdays };
        assert!(in_hours(&office, 9 * 60, 0));
        assert!(in_hours(&office, 16 * 60 + 59, 4));
        assert!(!in_hours(&office, 17 * 60, 4), "the end is not included");
        assert!(!in_hours(&office, 8 * 60 + 59, 0));
        assert!(!in_hours(&office, 12 * 60, 5), "not on Saturday");

        let night = Hours { from: 22 * 60, to: 6 * 60, days: weekdays };
        assert!(in_hours(&night, 23 * 60, 4), "Friday evening");
        assert!(in_hours(&night, 5 * 60, 5), "Saturday morning still belongs to Friday night");
        assert!(!in_hours(&night, 23 * 60, 5), "Saturday evening starts no span");
        assert!(!in_hours(&night, 5 * 60, 0), "Monday morning would belong to Sunday night");
        assert!(in_hours(&night, 5 * 60, 1));
        assert!(!in_hours(&night, 12 * 60, 2));
    }

    #[test]
    fn the_hourly_cap_forgets_after_an_hour() {
        let start = Instant::now();
        let mut fired = Fired::default();
        for i in 0..HOURLY_CAP {
            assert!(!fired.full(start));
            fired.add(start + Duration::from_secs(i as u64));
        }
        assert!(fired.full(start + Duration::from_secs(3599)));
        assert!(!fired.full(start + Duration::from_secs(3600)), "the first one is an hour old");
    }

    #[test]
    fn a_change_is_checked_in_order() {
        let web = Action::web("https://example.com/hook", false);
        let rule = ColourRule { away: false, rgb: RED, tolerance: 10, share: 50.0 };
        let hours = Hours { from: 540, to: 1020, days: [true; 7] };
        let t = Trigger { hold_s: 0, colour: Some(rule), hours: Some(hours), actions: vec![web] };
        let (blue, red) = (plain(BLUE), plain(RED));
        assert_eq!(decide(&t, 30, &blue, &red, &at(600, 0)), Ok(()));
        assert_eq!(decide(&t, 30, &red, &blue, &at(600, 0)), Err(Skip::Colour));
        assert_eq!(decide(&t, 30, &blue, &red, &at(100, 0)), Err(Skip::Hours));
        let soon = Moment { since_last: Some(Duration::from_secs(29)), ..at(600, 0) };
        assert_eq!(decide(&t, 30, &blue, &red, &soon), Err(Skip::Quiet));
        let later = Moment { since_last: Some(Duration::from_secs(30)), ..at(600, 0) };
        assert_eq!(decide(&t, 30, &blue, &red, &later), Ok(()));
        let capped = Moment { cap_full: true, ..at(600, 0) };
        assert_eq!(decide(&t, 30, &blue, &red, &capped), Err(Skip::Cap));
        // a watch that only notifies has no cap and no floor, as before triggers existed
        let plain_watch = Trigger::default();
        assert_eq!(decide(&plain_watch, 0, &blue, &red, &Moment { since_last: Some(Duration::ZERO), cap_full: true, ..at(0, 0) }), Ok(()));
    }

    #[test]
    fn actions_put_a_floor_under_the_quiet_time() {
        let with = Trigger { actions: vec![Action::command("x", &[])], ..Trigger::default() };
        assert_eq!(with.quiet(0), Duration::from_secs(MIN_QUIET_S));
        assert_eq!(with.quiet(300), Duration::from_secs(300));
        assert_eq!(Trigger::default().quiet(0), Duration::ZERO);
    }

    #[test]
    fn a_web_address_is_shown_without_its_secret() {
        let url = "https://hooks.example.com/services/T000/SECRET-TOKEN?key=abc123";
        assert_eq!(masked(url), "https://hooks.example.com/…");
        assert_eq!(masked("not an address"), "web address");
        let action = Action::web(url, true);
        assert_eq!(action.label(), "https://hooks.example.com/…");
        let error = format!("No answer: io: failed to reach {url} (path /services/T000/SECRET-TOKEN?key=abc123)");
        let shown = without_secret(&error, url);
        assert!(!shown.contains("SECRET") && !shown.contains("abc123"), "{shown}");
        assert!(shown.contains("hooks.example.com"));
    }

    #[test]
    fn a_program_gets_its_arguments_as_they_are_and_the_facts_in_the_environment() {
        let args = vec!["--note".to_string(), "a b; echo $HOME && calc.exe | %PATH% \"quoted\"".to_string()];
        let cmd = command(&Run { program: "C:/tools/notify.exe".into(), args: args.clone(), ..Run::default() }, &fact());
        assert_eq!(cmd.get_program(), "C:/tools/notify.exe");
        let got: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(got, args, "no shell, no splitting, no expanding");
        let env: std::collections::HashMap<String, String> = cmd.get_envs().filter_map(|(k, v)| Some((k.to_string_lossy().to_string(), v?.to_string_lossy().to_string()))).collect();
        assert_eq!(env["REGION_WATCH_NAME"], "Build; rm -rf / $(whoami) `id` & del", "the name stays one value");
        assert_eq!(env["REGION_WATCH_PERCENT"], "12.3");
        assert_eq!(env["REGION_WATCH_TIME"], "1800000000000");
        assert_eq!(env["REGION_WATCH_AFTER"], "C:/pics/w1/1_after.png");
        assert_eq!(env["REGION_WATCH_FOLDER"], "C:/pics/w1");
        assert_eq!(env["REGION_WATCH_TEST"], "0");
        // the name of the watch is nowhere on the command line
        assert!(!got.iter().any(|a| a.contains("whoami")));
    }

    #[test]
    fn a_trigger_from_the_window_is_checked() {
        let mut t = Trigger { hold_s: 999_999, ..Trigger::default() };
        t.actions.push(Action::web("  https://example.com/x  ", false));
        assert_eq!(t.check(), Ok(()));
        assert_eq!(t.hold_s, 3600);
        assert_eq!(t.actions[0], Action::web("https://example.com/x", false));
        for bad in ["file:///etc/passwd", "ftp://example.com/x", "example.com/hook", "javascript:alert(1)", ""] {
            let mut t = Trigger { actions: vec![Action::web(bad, false)], ..Trigger::default() };
            assert!(t.check().is_err(), "{bad}");
        }
        let mut t = Trigger { actions: vec![Action::command("  ", &[])], ..Trigger::default() };
        assert!(t.check().is_err());
        let mut t = Trigger { actions: vec![Action::command("x", &[]); MAX_ACTIONS + 1], ..Trigger::default() };
        assert!(t.check().is_err());
        let mut t = Trigger { hours: Some(Hours { from: 0, to: 60, days: [false; 7] }), ..Trigger::default() };
        assert!(t.check().is_err());
    }

    #[test]
    fn the_message_for_a_web_address_has_the_facts() {
        let v = payload(&fact());
        assert_eq!(v["app"], "Region Watch");
        assert_eq!(v["watch"]["id"], "w1");
        assert_eq!(v["percent"], 12.3);
        assert_eq!(v["time"], "2027-01-15T08:00:00Z");
        assert_eq!(v["test"], false);
        let (body, kind) = multipart(&fact());
        let text = String::from_utf8_lossy(&body);
        assert!(kind.starts_with("multipart/form-data; boundary=region-watch-"));
        assert!(text.contains("name=\"event\"") && text.trim_end().ends_with("--"));
    }

    #[test]
    fn a_web_address_is_called_and_a_refusal_is_reported() {
        // a tiny server on this computer: first answers 500, then 200, then 404
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (i, mut request) in server.incoming_requests().enumerate() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                log.held().push((request.method().to_string(), request.url().to_string(), body));
                let code = [500, 200, 404][i.min(2)];
                let _ = request.respond(tiny_http::Response::empty(code));
            }
        });
        let url = format!("http://127.0.0.1:{port}/hook/SECRET?token=abc");
        let quick = [Duration::from_millis(10), Duration::from_millis(10)];
        assert_eq!(call(&url, false, &fact(), &quick), Ok("Answered 200 on try 2".into()));
        assert_eq!(call(&url, false, &fact(), &quick), Err("Answered 404".into()), "a plain no is not asked again");
        let seen = seen.held();
        assert_eq!(seen.len(), 3);
        assert_eq!((seen[0].0.as_str(), seen[0].1.as_str()), ("POST", "/hook/SECRET?token=abc"));
        let sent: serde_json::Value = serde_json::from_str(&seen[0].2).unwrap();
        assert_eq!(sent["watch"]["name"], fact().watch_name);

        // nobody listening: tried three times, and the secret is not in what is reported
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let gone = format!("http://127.0.0.1:{closed}/hook/SECRET?token=abc");
        let said = call(&gone, false, &fact(), &quick).unwrap_err();
        assert!(said.starts_with("No answer") && said.ends_with("(gave up after 3 tries)"), "{said}");
        assert!(!said.contains("SECRET") && !said.contains("abc"), "{said}");
    }

    #[test]
    fn a_program_is_run_stopped_when_too_slow_and_reported() {
        // the test program itself: `--list` prints the test names and ends well
        let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let run = |program: &str, args: &[&str], limit: u64| execute(&Run { program: program.into(), args: args.iter().map(|a| a.to_string()).collect(), ..Run::default() }, &fact(), Duration::from_secs(limit)).0;
        let ok = run(&me, &["--list"], 30).unwrap();
        assert!(ok.starts_with("Ended with code 0: "), "{ok}");
        assert!(ok.chars().count() <= OUTPUT_KEPT + 30);
        let bad = run(&me, &["--no-such-flag"], 30).unwrap_err();
        assert!(bad.starts_with("Ended with code "), "{bad}");
        let missing = run("C:/no/such/program-anywhere", &[], 5).unwrap_err();
        assert!(missing.starts_with("Could not start it"), "{missing}");
    }

    #[test]
    fn actions_saved_before_the_builders_read_as_what_they_were() {
        let old = r#"{"holdS":0,"actions":[{"kind":"web","url":"https://example.com/hook?k=1","pictures":true},{"kind":"command","program":"C:/tools/notify.exe","args":["--now","a b"]}]}"#;
        let mut t: Trigger = serde_json::from_str(old).unwrap();
        assert_eq!(t.actions, vec![Action::web("https://example.com/hook?k=1", true), Action::command("C:/tools/notify.exe", &["--now", "a b"])]);
        t.check().unwrap();
        let Action::Web(r) = &t.actions[0] else { panic!() };
        assert_eq!((r.method.as_str(), &r.body, r.pictures), ("POST", &Body::Standard, true));
        let built = build(r, &fact());
        assert_eq!((built.method.as_str(), built.url.as_str()), ("POST", "https://example.com/hook?k=1"));
        assert!(built.headers.iter().any(|h| h.0 == "Content-Type" && h.1.starts_with("multipart/form-data; boundary=")));
        let plain = build(&Request { pictures: false, ..r.clone() }, &fact());
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&plain.body.unwrap()).unwrap(), payload(&fact()), "the same JSON as ever");
        let Action::Command(c) = &t.actions[1] else { panic!() };
        assert_eq!((c.limit(), c.folder.as_str(), c.env.len()), (COMMAND_TIMEOUT, "", 0));
        let got: Vec<_> = command(c, &fact()).get_args().map(|a| a.to_string_lossy().to_string()).collect();
        assert_eq!(got, ["--now", "a b"]);
        // and written back, a newer file still says what kind each is, under the old keys
        let again: serde_json::Value = serde_json::to_value(&t).unwrap();
        assert_eq!((again["actions"][0]["kind"].as_str(), again["actions"][0]["url"].as_str(), again["actions"][1]["program"].as_str()), (Some("web"), Some("https://example.com/hook?k=1"), Some("C:/tools/notify.exe")));
        assert_eq!(serde_json::from_value::<Trigger>(again).unwrap(), t);
    }

    fn pair(name: &str, value: &str, secret: bool) -> Pair {
        Pair { name: name.into(), value: value.into(), secret }
    }

    #[test]
    fn a_request_is_built_with_each_value_written_for_its_place() {
        let mut f = fact();
        f.watch_name = "A \"b\" & c=d?\r\nX-Evil: 1 {{time}}".into();
        let mut t = Trigger {
            actions: vec![Action::Web(Request {
                url: " https://example.com/w/{{watch.name}}?fixed=1 ".into(),
                method: "put".into(),
                params: vec![pair("name", "{{watch.name}}", false), pair("", "", false), pair("p c", "{{percent}}", false)],
                headers: vec![pair("X-Watch", "{{watch.name}}", false), pair("Authorization", "Bearer tok-12345", true), pair("content-type", "application/vnd.x+json", false)],
                body: Body::Json { text: "{\n  \"name\": \"{{watch.name}}\",\n  \"n\": {{percent}}\n}".into() },
                ..Request::default()
            })],
            ..Trigger::default()
        };
        t.check().unwrap();
        let Action::Web(r) = &t.actions[0] else { panic!() };
        assert_eq!((r.method.as_str(), r.params.len()), ("PUT", 2), "the empty row is dropped");
        let b = build(r, &f);
        assert_eq!(b.url, "https://example.com/w/A%20%22b%22%20%26%20c%3Dd%3F%0D%0AX-Evil%3A%201%20%7B%7Btime%7D%7D?fixed=1&name=A%20%22b%22%20%26%20c%3Dd%3F%0D%0AX-Evil%3A%201%20%7B%7Btime%7D%7D&p%20c=12.3");
        assert!(b.url.parse::<http::Uri>().is_ok());
        assert_eq!(b.headers, vec![("User-Agent".to_string(), "Region Watch".to_string(), false), ("X-Watch".into(), "A \"b\" & c=d?X-Evil: 1 {{time}}".into(), false), ("Authorization".into(), "Bearer tok-12345".into(), true), ("content-type".into(), "application/vnd.x+json".into(), false)], "one line each, and the typed content type takes the place of the app's");
        let body: serde_json::Value = serde_json::from_slice(b.body.as_ref().unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({ "name": f.watch_name, "n": 12.3 }));

        let form = build(&Request { url: "https://example.com/".into(), body: Body::Form { fields: vec![pair("who", "{{watch.name}}", false), pair("a b", "1+1", false)] }, ..Request::default() }, &f);
        assert_eq!(String::from_utf8(form.body.unwrap()).unwrap(), "who=A%20%22b%22%20%26%20c%3Dd%3F%0D%0AX-Evil%3A%201%20%7B%7Btime%7D%7D&a%20b=1%2B1");
        assert!(form.headers.contains(&("Content-Type".into(), "application/x-www-form-urlencoded".into(), false)));
        let text = build(&Request { url: "https://example.com/".into(), body: Body::Text { text: "{{watch.name}}!".into(), content_type: "text/markdown".into() }, ..Request::default() }, &f);
        assert_eq!(String::from_utf8(text.body.unwrap()).unwrap(), format!("{}!", f.watch_name));
        let none = build(&Request { url: "https://example.com/".into(), method: "GET".into(), body: Body::None, ..Request::default() }, &f);
        assert!(none.body.is_none() && !none.headers.iter().any(|h| h.0 == "Content-Type"));
    }

    #[test]
    fn a_request_that_cannot_work_is_refused_when_saving() {
        let said = |r: Request| Trigger { actions: vec![Action::Web(r)], ..Trigger::default() }.check().unwrap_err();
        let base = || Request { url: "https://example.com/x".into(), ..Request::default() };
        assert!(said(Request { method: "TRACE".into(), ..base() }).contains("GET, POST, PUT, PATCH or DELETE"));
        assert!(said(Request { url: "https://example.com/{{watch.nam}}".into(), ..base() }).contains("{{watch.nam}}"));
        assert!(said(Request { url: "{{watch.name}}".into(), ..base() }).contains("http://"), "the address itself is typed, not a value");
        assert!(said(Request { url: "ftp://example.com".into(), ..base() }).contains("http://"));
        assert!(said(Request { headers: vec![pair("Bad Name", "x", false)], ..base() }).contains("cannot be the name of a header"));
        assert!(said(Request { headers: vec![pair("Host", "evil.example", false)], ..base() }).contains("set by the app"));
        assert!(said(Request { headers: vec![pair("", "value without a name", false)], ..base() }).contains("needs a name"));
        assert!(said(Request { params: vec![pair("a", "{{nope}}", false)], ..base() }).contains("{{nope}}"));
        assert!(said(Request { method: "GET".into(), ..base() }).contains("No body"), "a GET with the standard body");
        let bad = said(Request { body: Body::Json { text: "{\n  \"a\": \"{{watch.name}}\",\n  \"b\": oops\n}".into() }, ..base() });
        assert!(bad.contains("not valid JSON at line 3"), "{bad}");
        assert!(said(Request { body: Body::Json { text: "{\"a\": {{watch.name}}}".into() }, ..base() }).contains("not valid JSON"), "a name outside quotes is caught with the sample name");
        assert!(said(Request { body: Body::Json { text: "{\"a\": \"{{before}}\"}".into() }, ..base() }).contains("{{before}}"), "no picture paths in a request");
        assert!(said(Request { body: Body::Multipart { fields: vec![], before: "a\"b".into(), after: String::new() }, ..base() }).contains("field name of a picture"));
        assert!(said(Request { params: vec![pair("a", "b", false); MAX_ROWS + 1], ..base() }).contains("At most"));
    }

    #[test]
    fn a_test_shows_what_was_sent_and_what_came_back_without_the_secrets() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let token = request.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string()).unwrap_or_default();
                let code = if request.url().contains("no") { 403 } else { 200 };
                let _ = request.respond(tiny_http::Response::from_string(format!("  you sent {token} to {}  ", "x".repeat(5000))).with_status_code(code));
            }
        });
        let request = Request {
            url: format!("http://127.0.0.1:{port}/hook/PATHSECRET"),
            params: vec![pair("key", "PARAMSECRET", false)],
            headers: vec![pair("Authorization", "Bearer HEADERSECRET", true), pair("X-Note", "open {{watch.id}}", false)],
            body: Body::Json { text: "{\"n\":{{percent}}}".into() },
            ..Request::default()
        };
        let mut f = fact();
        f.test = true;
        let (done, shown) = run_shown(&Action::Web(request.clone()), &f);
        assert!(done.ok && done.result == "Answered 200" && done.test, "{done:?}");
        assert_eq!(done.label, "http://127.0.0.1/…");
        assert!(shown.sent.starts_with("POST http://127.0.0.1/…\nUser-Agent: Region Watch\nContent-Type: application/json\nAuthorization: ••••\nX-Note: open w1\n\n{\"n\":12.3}"), "{}", shown.sent);
        assert!(shown.got.starts_with("200 OK · ") && shown.got.contains("you sent •••• to xxxx"), "{}", &shown.got[..120]);
        assert!(shown.got.chars().count() < ANSWER_SHOWN + 60, "only the first part of the answer");
        for text in [&shown.sent, &shown.got, &done.result, &done.label] {
            assert!(!["PATHSECRET", "PARAMSECRET", "HEADERSECRET"].iter().any(|s| text.contains(s)), "{text}");
        }
        // a refusal keeps a short piece of the answer in the log, again without the secret
        let no = Request { url: format!("http://127.0.0.1:{port}/no/PATHSECRET"), ..request };
        let (done, _) = run_shown(&Action::Web(no), &f);
        assert!(!done.ok && done.result.starts_with("Answered 403: you sent •••• to xxx") && done.result.chars().count() <= ANSWER_LOGGED + 20, "{}", done.result);
    }

    #[test]
    fn a_request_that_may_have_arrived_is_only_sent_again_when_that_is_harmless() {
        // a server that takes the request and hangs up without an answer
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let taken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = taken.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut buffer = [0u8; 2048];
                let _ = std::io::Read::read(&mut &stream, &mut buffer);
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let quick = [Duration::from_millis(10), Duration::from_millis(10)];
        let ask = |method: &str, body: Body| send(&Request { url: format!("http://127.0.0.1:{port}/x"), method: method.into(), body, ..Request::default() }, &fact(), &quick).0.unwrap_err();
        let post = ask("POST", Body::Standard);
        assert!(post.starts_with("No answer") && post.ends_with("(not sent again: it may have arrived)"), "{post}");
        assert_eq!(taken.swap(0, std::sync::atomic::Ordering::SeqCst), 1, "a POST is not posted twice");
        let patch = ask("PATCH", Body::Standard);
        assert!(patch.ends_with("(not sent again: it may have arrived)"), "{patch}");
        assert_eq!(taken.swap(0, std::sync::atomic::Ordering::SeqCst), 1);
        for (method, body) in [("GET", Body::None), ("PUT", Body::Standard), ("DELETE", Body::None)] {
            let said = ask(method, body);
            assert!(said.ends_with("(gave up after 3 tries)"), "{method}: {said}");
            assert_eq!(taken.swap(0, std::sync::atomic::Ordering::SeqCst), 3, "{method}");
        }
    }

    #[test]
    fn an_answer_that_points_elsewhere_is_reported_and_never_followed() {
        // the place a redirect points to: must never hear from us
        let other = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let other_port = other.server_addr().to_ip().unwrap().port();
        let reached = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = reached.clone();
        std::thread::spawn(move || {
            for request in other.incoming_requests() {
                log.held().push(request.headers().iter().map(|h| format!("{}: {}", h.field, h.value)).collect::<Vec<_>>().join("\n"));
                let _ = request.respond(tiny_http::Response::empty(200));
            }
        });
        let first = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = first.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for request in first.incoming_requests() {
                let code = if request.url().contains("307") { 307 } else { 302 };
                let to = tiny_http::Header::from_bytes("Location", format!("http://localhost:{other_port}/taken/PATHSECRET?k=QUERYSECRET")).unwrap();
                let _ = request.respond(tiny_http::Response::empty(code).with_header(to));
            }
        });
        let quick = [Duration::from_millis(10), Duration::from_millis(10)];
        for (method, path) in [("POST", "a"), ("POST", "307"), ("GET", "b"), ("PUT", "307")] {
            let request = Request {
                url: format!("http://127.0.0.1:{port}/{path}"),
                method: method.into(),
                headers: vec![pair("X-Api-Key", "HEADERSECRET", true), pair("Authorization", "Bearer AUTHSECRET", true)],
                body: if method == "GET" { Body::None } else { Body::Standard },
                ..Request::default()
            };
            let (said, shown) = send(&request, &fact(), &quick);
            let said = said.unwrap_err();
            assert!(said.starts_with("Answered 30") && said.contains("it points to http://localhost/…, and that is not followed"), "{method} {path}: {said}");
            assert!(!said.contains("SECRET") && !shown.got.contains("SECRET"), "{said} / {}", shown.got);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(reached.held().is_empty(), "the other host heard: {:?}", reached.held());
    }

    #[test]
    fn a_secret_parameter_is_dotted_out_wherever_the_answer_repeats_it() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let _ = request.respond(tiny_http::Response::from_string("bad token tok/en+SECRET (tok%2Fen%2BSECRET), wait was true").with_status_code(401));
            }
        });
        let request = Request { url: format!("http://127.0.0.1:{port}/x"), params: vec![pair("token", "tok/en+SECRET", true), pair("wait", "true", false)], ..Request::default() };
        let (said, shown) = send(&request, &fact(), &[]);
        assert_eq!(said.unwrap_err(), "Answered 401: bad token •••• (••••), wait was true");
        assert!(!shown.got.contains("SECRET") && !shown.sent.contains("SECRET"), "{} / {}", shown.sent, shown.got);
    }

    #[test]
    fn a_path_from_the_environment_rows_is_built_on() {
        let run = Run { program: "x".into(), env: vec![pair("PATH", "/my/tools:/opt/homebrew/bin", false)], ..Run::default() };
        let own = own_path(&run, &Values::of(&fact(), true));
        assert_eq!(own.as_deref(), Some(std::ffi::OsStr::new("/my/tools:/opt/homebrew/bin")));
        assert_eq!(own_path(&Run::default(), &Values::of(&fact(), true)), None);
        if cfg!(unix) {
            assert_eq!(with_usual(own, &usual("macos", None)), "/my/tools:/opt/homebrew/bin:/usr/local/bin");
        }
    }

    /// Not a test of its own: the program for the test below. Says its last argument and
    /// two values of its environment, as JSON.
    #[test]
    #[ignore]
    fn says_what_it_was_given() {
        let args: Vec<String> = std::env::args().collect();
        println!("GIVEN{}NEVIG", serde_json::json!({ "count": args.len(), "last": args.last(), "extra": std::env::var("EXTRA").ok(), "name": std::env::var("REGION_WATCH_NAME").ok(), "dir": std::env::current_dir().ok() }));
    }

    #[test]
    fn a_name_full_of_trouble_reaches_a_command_as_one_argument() {
        let mut f = fact();
        f.watch_name = "x \"q\" 'a' ; & | $(whoami) `id` %PATH% ^ < > \\\" end\\\nsecond line\ttab".into();
        let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let dir = std::env::temp_dir();
        let mut t = Trigger {
            actions: vec![Action::Command(Run {
                program: me,
                args: ["--ignored", "--exact", "--nocapture", "trigger::tests::says_what_it_was_given", "name={{watch.name}}|{{percent}}"].map(String::from).to_vec(),
                folder: dir.to_string_lossy().into_owned(),
                env: vec![pair("EXTRA", "{{watch.name}} / {{after}}", false)],
                limit_s: 0,
            })],
            ..Trigger::default()
        };
        t.check().unwrap();
        let Action::Command(run) = &t.actions[0] else { panic!() };
        assert_eq!(run.limit_s, 60);
        let (said, shown) = execute(run, &f, Duration::from_secs(30));
        let said = said.unwrap();
        let given: serde_json::Value = serde_json::from_str(said.split("GIVEN").nth(1).unwrap().split("NEVIG").next().unwrap()).unwrap();
        assert_eq!(given["count"], 6, "five arguments and the program: the name added none");
        assert_eq!(given["last"], format!("name={}|12.3", f.watch_name), "whole, to the last character");
        assert_eq!(given["extra"], format!("{} / C:/pics/w1/1_after.png", f.watch_name));
        assert_eq!(given["name"], f.watch_name);
        assert_eq!(std::fs::canonicalize(given["dir"].as_str().unwrap()).unwrap(), std::fs::canonicalize(&dir).unwrap());
        assert!(shown.sent.contains("\n5: name=x \"q\" 'a' ;") && shown.sent.contains("\nin "), "{}", shown.sent);
        assert!(shown.got.starts_with("Ended with code 0 · "), "{}", shown.got);
    }

    #[test]
    fn an_action_that_uses_the_pictures_is_not_run_when_they_could_not_be_saved() {
        let fact = fact();
        let why = "No space left on device";
        let pictures = [
            Action::web("https://example.com/hook", true),
            Action::Web(Request { url: "https://example.com/up".into(), body: Body::Multipart { fields: vec![], before: "old".into(), after: String::new() }, ..Request::default() }),
            Action::Web(Request { url: "https://example.com/up".into(), body: Body::Multipart { fields: vec![], before: String::new(), after: "new".into() }, ..Request::default() }),
            Action::command("python3", &["look.py", "{{after}}"]),
            Action::Command(Run { program: "x".into(), env: vec![pair("OLD", "{{before}}", false)], ..Run::default() }),
        ];
        for action in &pictures {
            assert!(uses_pictures(action), "{}", action.label());
            let done = without_pictures(action, &fact, why).unwrap();
            assert_eq!((done.ok, done.change, done.ms, done.result.as_str()), (false, fact.time, 0, "Not run: the pictures of this change could not be saved (No space left on device)"));
            assert_eq!((done.word.as_str(), done.label), (action.word(), action.label()), "written down under the action's own name");
        }
        // the others say that it changed, which is true: they run
        for action in [
            Action::web("https://example.com/hook", false),
            Action::Web(Request { url: "https://example.com/x".into(), body: Body::Json { text: "{\"p\": {{percent}}}".into() }, ..Request::default() }),
            Action::Web(Request { url: "https://example.com/up".into(), body: Body::Multipart { fields: vec![pair("a", "b", false)], before: " ".into(), after: String::new() }, ..Request::default() }),
            Action::command("notify-send", &["{{watch.name}}", "{{percent}}"]),
            Action::command("claude", &["-p", "look"]),
        ] {
            assert!(!uses_pictures(&action) && without_pictures(&action, &fact, why).is_none(), "{}", action.label());
        }
    }

    #[test]
    fn a_secret_sent_over_plain_http_to_another_computer_gets_a_warning_and_is_still_saved() {
        let with = |url: &str, header: Option<bool>, param: Option<bool>| {
            let mut r = Request { url: url.into(), ..Request::default() };
            r.headers.extend(header.map(|secret| pair("Authorization", "Bearer abc", secret)));
            r.params.extend(param.map(|secret| pair("token", "abc", secret)));
            Action::Web(r)
        };
        for url in ["http://example.com/hook", "HTTP://Example.com", "http://192.168.1.20:8123/api/webhook/x", "http://nas.local/notify", "http://user@example.com/x", "http://localhost.example.com/", "http://[2001:db8::1]:8080/x", "http://127.0.0.1.example.com/"] {
            assert_eq!(warning(&with(url, Some(true), None)), Some(PLAIN), "{url}: a secret header");
            assert_eq!(warning(&with(url, None, Some(true))), Some(PLAIN), "{url}: a secret parameter");
            assert_eq!(warning(&with(url, Some(false), Some(false))), None, "{url}: nothing secret");
            assert_eq!(warning(&with(url, None, None)), None, "{url}");
        }
        // encrypted, or never leaving this computer
        for url in ["https://example.com/hook", "http://localhost:8080/x", "http://LOCALHOST/", "http://127.0.0.1:1880/in", "http://127.8.9.1/", "http://[::1]:3000/x", "http://app.localhost/x", "http://localhost./x", "", "example.com"] {
            assert_eq!(warning(&with(url, Some(true), Some(true))), None, "{url}");
        }
        assert_eq!(warning(&Action::command("curl", &["http://example.com"])), None);
        // the host is the one the request's own parser finds, not one cut out by hand: an
        // address that only looks local, or that the parser reads differently, is not local
        for url in ["http://evil.example\\@localhost/", "http:/example.com", "http://localhost@evil.example/", "http://evil.example#@localhost/", "http://evil.example?@127.0.0.1/", "http:\\\\evil.example/", " http://example.com/x", "http://{{watch.name}}/x"] {
            assert_eq!(warning(&with(url, Some(true), None)), Some(PLAIN), "{url}");
            // and where the parser does read a host, it is not this computer
            if let Ok(uri) = url.parse::<http::Uri>() {
                assert!(!matches!(uri.host(), Some("localhost" | "127.0.0.1")), "{url}: sent to {:?}", uri.host());
            }
        }
        // a field of a form marked secret counts like a header
        let field = |secret| vec![pair("password", "abc", secret)];
        let form = |body| Action::Web(Request { url: "http://example.com/login".into(), body, ..Request::default() });
        assert_eq!(warning(&form(Body::Form { fields: field(true) })), Some(PLAIN));
        assert_eq!(warning(&form(Body::Multipart { fields: field(true), before: String::new(), after: String::new() })), Some(PLAIN));
        assert_eq!(warning(&form(Body::Form { fields: field(false) })), None);
        // a warning, not a refusal
        let mut t = Trigger { actions: vec![with("http://192.168.1.20:8123/api", Some(true), None)], ..Trigger::default() };
        t.check().unwrap();
        assert_eq!(warning(&t.actions[0]), Some(PLAIN));
    }

    /// Each of these was run against the real program (Windows PowerShell 5.1, Python 3.12,
    /// Node, Perl 5, Ruby 3.2, PHP 8.3) on 2026-12-10: the refused ones ran the code.
    #[test]
    fn no_option_in_front_of_the_code_hides_it() {
        let why = |program: &str, args: &[&str]| reads_again(program, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        for (program, args) in [
            // PowerShell: a switch by a beginning of its name, and switches it has
            ("pwsh", vec!["-noprof", "-c", "x"]),
            ("pwsh", vec!["-nonint", "-noprof", "-com", "x"]),
            ("pwsh", vec!["-nolog", "-noex", "-c", "x"]),
            ("pwsh", vec!["-Interactive", "-c", "x"]),
            ("pwsh", vec!["-i", "-NoProfileLoadTime", "-c", "x"]),
            ("pwsh", vec!["-wi", "hidden", "-c", "x"]),
            ("pwsh", vec!["--noprofile", "--command", "x"]),
            // an option nobody knows, in front of anything
            ("pwsh", vec!["-unknownthing", "-c", "x"]),
            ("pwsh", vec!["-unknownthing", "s.ps1", "x"]),
            ("powershell", vec!["-unknownthing", "-File", "s.ps1", "x"]),
            // a letter that takes a value, at the end of a group: the value is the next argument
            ("python3", vec!["-BW", "ignore", "-c", "x"]),
            ("python3", vec!["-X", "dev", "-c", "x"]),
            ("python3", vec!["-q", "-c", "x"]),
            // Ruby's -W and -K take a value only when it is attached
            ("ruby", vec!["-W", "-e", "x"]),
            ("ruby", vec!["-We", "x"]),
            ("ruby", vec!["-W2", "-e", "x"]),
            ("ruby", vec!["-K", "-e", "x"]),
            ("ruby", vec!["-x", "-e", "x"]),
            ("ruby", vec!["-r", "set", "-e", "x"]),
            ("ruby", vec!["-I", "lib", "-e", "x"]),
            ("ruby", vec!["--disable", "gems", "-e", "x"]),
            ("ruby", vec!["--disable=gems", "-e", "x"]),
            ("php", vec!["--run", "x"]),
            ("php", vec!["-B", "x"]),
            ("php", vec!["-R", "x"]),
            ("php", vec!["-E", "x"]),
            ("php", vec!["-nr", "x"]),
            ("php", vec!["-d", "display_errors=1", "-r", "x"]),
            ("php", vec!["--define", "a=b", "--run", "x"]),
            ("php", vec!["--no-php-ini", "-r", "x"]),
            ("osascript", vec!["-s", "h", "-e", "x"]),
            ("osascript", vec!["-l", "JavaScript", "-e", "x"]),
            ("node", vec!["--title", "x", "-e", "x"]),
            ("node", vec!["--env-file", "f.env", "-e", "x"]),
            ("node", vec!["--no-warnings", "-e", "x"]),
            ("node", vec!["--title", "x", "--eval", "x"]),
            ("perl", vec!["-I", "lib", "-e", "x"]),
            ("perl", vec!["-Ilib", "-e", "x"]),
            ("perl", vec!["-Mstrict", "-e", "x"]),
            ("perl", vec!["-i.bak", "-e", "x"]),
            ("perl", vec!["-s", "-E", "x"]),
            // wsl starts the program itself with -e, and that program is looked at
            ("wsl", vec!["-e", "bash", "-c", "x"]),
            ("wsl", vec!["-d", "Ubuntu", "--exec", "python3", "-c", "x"]),
            ("wsl", vec!["-d", "Ubuntu", "bash", "-e", "x"]),
            ("wsl", vec!["--", "prog", "x"]),
        ] {
            assert!(why(program, &args).is_some(), "{program} {args:?} runs the code");
        }
        for (program, args) in [
            // a c, an e or an r inside an attached value is no code option
            ("python3", vec!["-Wonce", "s.py", "x"]),
            ("python3", vec!["-Xtracemalloc", "s.py", "x"]),
            ("python3", vec!["-W", "once", "s.py", "-c", "x"]),
            ("python3", vec!["-m", "http.server", "-c", "x"]),
            ("python3", vec!["-um", "module", "-c", "x"]),
            ("ruby", vec!["-rjson", "-Ilib/here", "s.rb", "-e", "x"]),
            ("php", vec!["-dmemory_limit=1G", "s.php", "-r", "x"]),
            ("php", vec!["-f", "s.php", "-r", "x"]),
            ("perl", vec!["-w", "s.pl", "-e", "x"]),
            ("perl", vec!["-Mstrict", "s.pl"]),
            ("node", vec!["--max-old-space-size=4096", "s.js", "-e", "x"]),
            ("node", vec!["--no-warnings", "s.js", "-p", "x"]),
            ("osascript", vec!["-l", "JavaScript", "s.scpt"]),
            // no shell between wsl and the program
            ("wsl", vec!["-e", "notify-send", "x"]),
            ("wsl", vec!["-d", "Ubuntu", "-u", "me", "--exec", "/usr/bin/python3", "s.py", "x"]),
            ("pwsh", vec!["-noprof", "-nonint", "-File", "s.ps1", "-c", "x"]),
            ("pwsh", vec!["-wo", "C:/x", "-NoLogo", "s.ps1", "-c", "x"]),
            ("powershell", vec!["-nop", "-w", "hidden", "-ep", "bypass", "-f", "s.ps1", "x"]),
        ] {
            assert_eq!(why(program, &args), None, "{program} {args:?}");
        }
        // where the script begins cannot be told behind an option that may take a value:
        // refused for nothing rather than let through
        assert!(why("node", &["--title", "notify.js", "-e", "x"]).is_some());
    }

    #[test]
    fn a_command_that_reads_its_arguments_again_gets_no_values_in_them() {
        let said = |program: &str, args: &[&str]| Trigger { actions: vec![Action::command(program, args)], ..Trigger::default() }.check();
        for (program, args) in [
            ("C:\\Scripts\\go.bat", vec!["{{watch.name}}"]),
            ("C:\\Scripts\\GO.CMD", vec!["x", "{{percent}}"]),
            ("cmd.exe", vec!["/c", "echo {{watch.name}}"]),
            ("cmd", vec!["/c", "echo", "{{watch.name}}"]),
            ("powershell", vec!["-NoProfile", "-Command", "Write-Host {{watch.name}}"]),
            ("powershell.exe", vec!["{{watch.name}}"]),
            ("pwsh", vec!["-c", "echo {{watch.name}}"]),
            ("/bin/sh", vec!["-c", "echo {{watch.name}}"]),
            ("bash", vec!["-lc", "echo {{watch.name}}"]),
            ("C:\\Scripts\\go.bat.", vec!["{{watch.name}}"]),
            ("go.CMD . ", vec!["{{watch.name}}"]),
            ("ssh", vec!["host", "notify {{watch.name}}"]),
            ("python3", vec!["-c", "print('{{watch.name}}')"]),
            ("py.exe", vec!["-c", "print('{{watch.name}}')"]),
            ("node", vec!["-e", "console.log('{{watch.name}}')"]),
            ("perl", vec!["-e", "print '{{watch.name}}'"]),
            ("perl", vec!["-lne", "print '{{watch.name}}'"]),
            ("ruby", vec!["-e", "puts '{{watch.name}}'"]),
            ("osascript", vec!["-e", "display notification \"{{watch.name}}\""]),
            ("env", vec!["A=1", "sh", "-c", "echo {{watch.name}}"]),
            ("sudo", vec!["-n", "/bin/bash", "-c", "echo {{watch.name}}"]),
            ("timeout", vec!["5", "cmd", "/c", "echo {{watch.name}}"]),
            // PowerShell takes any beginning of an option's name, pwsh too
            ("powershell", vec!["-NoProfile", "-com", "Write-Host {{watch.name}}"]),
            ("powershell", vec!["-enc", "{{watch.name}}"]),
            ("powershell", vec!["/c", "Write-Host {{watch.name}}"]),
            ("pwsh", vec!["-NoProfile", "-comm", "echo {{watch.name}}"]),
            ("pwsh.exe", vec!["-en", "{{watch.name}}"]),
            ("pwsh", vec!["-ExecutionPolicy", "Bypass", "-e", "{{watch.name}}"]),
            // "-File" behind the commands is not PowerShell's own -File
            ("powershell", vec!["-Command", "Write-Host {{watch.name}}", "-File"]),
            ("powershell", vec!["Write-Host {{watch.name}}", "-File", "x.ps1"]),
            // the code letter among other one-letter options
            ("python3", vec!["-Bc", "print('{{watch.name}}')"]),
            ("python", vec!["-W", "ignore", "-c", "print('{{watch.name}}')"]),
            ("ruby", vec!["-ne", "puts '{{watch.name}}'"]),
            ("node", vec!["--eval=console.log('{{watch.name}}')"]),
            ("node", vec!["--print={{watch.name}}"]),
            ("node", vec!["-r", "./setup.js", "-pe", "'{{watch.name}}'"]),
            ("wsl", vec!["echo", "{{watch.name}}"]),
            ("wsl.exe", vec!["-d", "Ubuntu", "--", "notify", "{{watch.name}}"]),
        ] {
            let why = said(program, &args).expect_err(program);
            assert!(why.contains("cannot go into its arguments") && why.contains("REGION_WATCH_"), "{program}: {why}");
        }
        // the same commands without a value in the arguments, and the safe ways with one
        for (program, args) in [
            ("C:\\Scripts\\go.bat", vec!["fixed"]),
            ("cmd", vec!["/c", "echo fixed"]),
            ("powershell", vec!["-NoProfile", "-Command", "(New-Object Media.SoundPlayer 'x.wav').PlaySync()"]),
            ("powershell", vec!["-NoProfile", "-File", "C:\\s.ps1", "{{watch.name}}"]),
            ("pwsh", vec!["script.ps1", "{{watch.name}}"]),
            ("/bin/sh", vec!["/path/script.sh", "{{watch.name}}"]),
            ("bash", vec!["--norc", "script.sh", "{{watch.name}}"]),
            ("python3", vec!["s.py", "{{watch.name}}", "{{before}}", "{{after}}"]),
            ("python3", vec!["s.py", "-c", "{{watch.name}}"]),
            ("node", vec!["notify.js", "-e", "{{watch.name}}"]),
            ("env", vec!["A=1", "python3", "s.py", "{{watch.name}}"]),
            ("osascript", vec!["notify.scpt", "{{watch.name}}"]),
            ("powershell", vec!["-NoProfile", "-ExecutionPolicy", "Bypass", "-f", "C:\\s.ps1", "-Command", "{{watch.name}}"]),
            ("powershell", vec!["-ex", "Bypass", "-fi", "C:\\s.ps1", "{{watch.name}}"]),
            ("pwsh", vec!["-NoProfile", "-File", "s.ps1", "-e", "{{watch.name}}"]),
            ("pwsh", vec!["-WorkingDirectory", "C:\\x", "s.ps1", "{{watch.name}}"]),
            ("python3", vec!["-B", "-X", "dev", "s.py", "-c", "{{watch.name}}"]),
            ("ruby", vec!["-rjson", "s.rb", "-e", "{{watch.name}}"]),
            ("node", vec!["--require", "./setup.js", "notify.js", "--eval={{watch.name}}"]),
        ] {
            said(program, &args).unwrap_or_else(|e| panic!("{program} {args:?}: {e}"));
        }
        let run = |r: Run| Trigger { actions: vec![Action::Command(r)], ..Trigger::default() }.check().unwrap_err();
        assert!(run(Run { program: "x".into(), args: vec!["{{nope}}".into()], ..Run::default() }).contains("{{nope}}"));
        assert!(run(Run { program: "x".into(), env: vec![pair("A=B", "1", false)], ..Run::default() }).contains("environment value"));
        assert!(run(Run { program: "x".into(), env: vec![pair("region_watch_name", "1", false)], ..Run::default() }).contains("the app's own"));
        // the command itself takes no values: it is started exactly as typed
        let typed = Run { program: "{{watch.name}}".into(), ..Run::default() };
        assert_eq!(command(&typed, &fact()).get_program(), "{{watch.name}}");
        let mut long = Trigger { actions: vec![Action::Command(Run { program: "x".into(), limit_s: 99_999, ..Run::default() })], ..Trigger::default() };
        long.check().unwrap();
        assert_eq!(long.actions[0], Action::Command(Run { program: "x".into(), limit_s: MAX_LIMIT_S, ..Run::default() }));
    }

    /// Not a test of its own: the slow program for the test below.
    #[test]
    #[ignore]
    fn only_waits_a_few_seconds() {
        std::thread::sleep(Duration::from_secs(5));
    }

    #[test]
    fn a_program_that_takes_too_long_is_stopped() {
        let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
        let args = ["--ignored".to_string(), "--exact".into(), "trigger::tests::only_waits_a_few_seconds".into()];
        let started = Instant::now();
        let said = execute(&Run { program: me, args: args.to_vec(), ..Run::default() }, &fact(), Duration::from_secs(1)).0.unwrap_err();
        assert!(said.starts_with("Stopped after 1 seconds"), "{said}");
        assert!(started.elapsed() < Duration::from_secs(4), "it did not wait for the program to end by itself");
    }

    #[test]
    fn the_log_keeps_newest_first_and_forgets_old_lines() {
        let dir = std::env::temp_dir().join(format!("region-watch-trigger-{}", crate::store::now_ms()));
        let done = |time| Done { time, change: time, word: "Web address".into(), label: "https://example.com/…".into(), ok: true, result: "Answered 200".into(), ms: 12, test: false };
        for t in [10, 20, 30] {
            append(&dir, &done(t));
        }
        assert_eq!(read(&dir, 2).iter().map(|d| d.time).collect::<Vec<_>>(), [30, 20]);
        sweep(&dir, 20);
        assert_eq!(read(&dir, 10).iter().map(|d| d.time).collect::<Vec<_>>(), [30, 20]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_watch_saved_before_triggers_has_none() {
        let old = r#"{"id":"w1","name":"Chart","x":1,"y":2,"w":30,"h":40,"intervalMs":2000,"threshold":1.5,"ignoreFaint":true,"quietS":30,"notify":true,"enabled":true}"#;
        assert_eq!(serde_json::from_str::<crate::store::Watch>(old).unwrap().trigger, Trigger::default());
        let saved = r#"{"holdS":5,"colour":{"away":true,"rgb":[1,2,3],"tolerance":9,"share":40.0},"actions":[{"kind":"web","url":"https://example.com/a","pictures":true},{"kind":"command","program":"notify","args":["a b"]}]}"#;
        let t: Trigger = serde_json::from_str(saved).unwrap();
        assert_eq!(t.hold_s, 5);
        assert_eq!(t.actions.len(), 2);
        assert_eq!(serde_json::from_str::<Trigger>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
    }

    #[test]
    fn the_same_hour_twice_is_the_whole_day() {
        let all = Hours { from: 540, to: 540, days: [true, false, true, true, true, true, true] };
        assert!(in_hours(&all, 0, 0) && in_hours(&all, 539, 0) && in_hours(&all, 540, 0) && in_hours(&all, 1439, 0));
        assert!(!in_hours(&all, 600, 1), "but only on the chosen days");
    }

    #[test]
    fn quotes_around_a_program_path_are_not_part_of_it() {
        let mut t = Trigger { actions: vec![Action::command("  \"C:\\Program Files\\Tool\\tool.exe\" ", &["  kept as typed ", ""])], ..Default::default() };
        t.check().unwrap();
        let Action::Command(Run { program, args, .. }) = &t.actions[0] else { panic!() };
        assert_eq!(program, "C:\\Program Files\\Tool\\tool.exe");
        assert_eq!(args, &["  kept as typed ".to_string(), String::new()], "arguments are passed on exactly, spaces and empty ones too");
    }

    #[test]
    fn the_usual_folders_are_added_behind_path_once() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let given = ["/usr/bin", "/opt/homebrew/bin"].join(sep);
        let got = with_usual(Some(given.into()), &usual("macos", None));
        assert_eq!(got.to_string_lossy(), ["/usr/bin", "/opt/homebrew/bin", "/usr/local/bin"].join(sep));
        assert_eq!(with_usual(None, &["/opt/homebrew/bin".into()]).to_string_lossy(), "/opt/homebrew/bin");
    }

    #[test]
    fn the_users_own_bin_folder_is_among_the_usual_ones_on_a_mac_and_on_linux() {
        let home = std::ffi::OsStr::new("/Users/me");
        let own = std::path::Path::new("/Users/me").join(".local").join("bin");
        assert_eq!(usual("macos", Some(home)), ["/opt/homebrew/bin".into(), "/usr/local/bin".into(), own.clone()]);
        assert_eq!(usual("linux", Some(home)), [own.clone()]);
        assert!(usual("linux", None).is_empty() && usual("linux", Some(std::ffi::OsStr::new(""))).is_empty());
        assert!(usual("windows", Some(home)).is_empty());
        // behind what PATH already has, and not twice
        let sep = if cfg!(windows) { ";" } else { ":" };
        let given = ["/usr/bin".to_string(), own.to_string_lossy().into_owned()].join(sep);
        assert_eq!(with_usual(Some(given.clone().into()), &usual("linux", Some(home))).to_string_lossy(), given);
        assert_eq!(with_usual(Some("/usr/bin".into()), &usual("linux", Some(home))).to_string_lossy(), given);
    }

    #[test]
    fn test_is_refused_for_a_command_that_is_handed_a_picture_that_is_not_there() {
        let with = |args: &[&str], folder: &str, env: &str| Action::Command(Run { program: "x".into(), args: args.iter().map(|a| a.to_string()).collect(), folder: folder.into(), env: vec![pair("P", env, false)], ..Run::default() });
        for action in [with(&["-p", "Look at {{after}} now"], "", ""), with(&["{{ before }}"], "", ""), with(&[], "{{after}}", ""), with(&[], "", "{{before}}")] {
            assert!(no_test(&action, false, false).unwrap().starts_with("Save the watch first"), "{action:?}");
            assert!(no_test(&action, true, false).unwrap().starts_with("This watch has no picture yet"));
            assert_eq!(no_test(&action, true, true), None, "with the picture there it runs");
            assert_eq!(no_test(&action, false, true), None);
        }
        let folder = with(&["{{folder}}"], "{{folder}}", "");
        assert_eq!(no_test(&folder, false, false), None, "the folder alone needs no picture");
        assert!(names_the_folder(&folder) && !names_the_folder(&with(&["{{after}}"], "", "")));
        // nothing of the picture asked for: it runs, saved or not
        assert_eq!(no_test(&with(&["{{watch.name}}", "{{percent}}", "after", "{{afterwards"], "", ""), false, false), None);
        assert_eq!(no_test(&Action::web("https://example.com/", true), false, false), None, "a request goes without the files");
    }
}
