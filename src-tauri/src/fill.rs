//! Values from the change, written into the text of a request or a command.
//!
//! A place for a value is typed as `{{watch.name}}`. Every value is the watch's name or
//! something the app measured or made (numbers, times, the paths of its own picture
//! files). The name is what the owner typed or left as offered: for a new window watch
//! the app offers the name the system gives for that window's app, shown in the name box
//! before anything is saved. Nothing is read from the screen's content or the network. How a value is
//! written depends on where it lands, so a name full of quotes cannot break out of a JSON
//! text, an address or a header.

use crate::trigger::Fact;

/// The values every action can use.
pub const NAMES: &[&str] = &["watch.name", "watch.id", "time", "timeMs", "time.local", "percent", "picture.width", "picture.height", "test"];
/// And what a command gets besides: where the two picture files are, and the folder they
/// are in, which is the watch's own.
pub const FILES: &[&str] = &["before", "after", "folder"];

/// Where a value lands, which decides how it is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum As {
    /// As it is: an argument of a command, a line of plain text, a form field before it is encoded.
    Plain,
    /// Inside a JSON text: quotes, backslashes and line ends escaped. Numbers stay as they are.
    Json,
    /// Inside a web address: everything but letters, digits and `-._~` percent-encoded.
    Url,
    /// A header's value: line ends and other control characters taken out.
    Header,
}

/// The values of one change, by name.
pub struct Values(Vec<(&'static str, String)>);

impl Values {
    /// `files`: with the paths of the two pictures, for a command.
    pub fn of(fact: &Fact, files: bool) -> Values {
        let at = chrono::DateTime::from_timestamp_millis(fact.time);
        let mut all = vec![
            ("watch.name", fact.watch_name.clone()),
            ("watch.id", fact.watch_id.clone()),
            ("time", at.map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).unwrap_or_default()),
            ("timeMs", fact.time.to_string()),
            ("time.local", at.map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()),
            ("percent", format!("{:.1}", fact.percent)),
            ("picture.width", fact.w.to_string()),
            ("picture.height", fact.h.to_string()),
            ("test", fact.test.to_string()),
        ];
        if files {
            all.push(("before", fact.before.to_string_lossy().into_owned()));
            all.push(("after", fact.after.to_string_lossy().into_owned()));
            all.push(("folder", fact.folder().to_string_lossy().into_owned()));
        }
        Values(all)
    }

    /// Made-up values to try a text with when it is saved. The name is a hard one on purpose.
    pub fn sample(files: bool) -> Values {
        let fact = Fact { watch_id: "w1".into(), watch_name: "A \"name\" with\\ {braces}\nand a second line".into(), time: 1_750_000_000_000, percent: 12.5, w: 640, h: 360, before: "before.png".into(), after: "after.png".into(), test: true };
        Values::of(&fact, files)
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str())
    }
}

/// A text cut into what is typed and the places for values. A `{{` that is never closed is
/// plain text.
fn parts(text: &str) -> Vec<Result<&str, &str>> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        let Some(close) = rest[open + 2..].find("}}") else { break };
        if open > 0 {
            out.push(Ok(&rest[..open]));
        }
        out.push(Err(&rest[open..open + 2 + close + 2]));
        rest = &rest[open + 2 + close + 2..];
    }
    if !rest.is_empty() {
        out.push(Ok(rest));
    }
    out
}

/// The name inside `{{ name }}`.
fn name(place: &str) -> &str {
    place[2..place.len() - 2].trim()
}

/// Does the text have a place for this value?
pub fn names(text: &str, value: &str) -> bool {
    parts(text).into_iter().filter_map(|p| p.err()).any(|place| name(place) == value)
}

/// Does the text have a place for a value at all?
pub fn has_places(text: &str) -> bool {
    parts(text).iter().any(|p| p.is_err())
}

/// Says what is wrong when the text asks for a value that does not exist.
pub fn check(text: &str, values: &Values) -> Result<(), String> {
    for place in parts(text).into_iter().filter_map(|p| p.err()) {
        if values.get(name(place)).is_none() {
            return Err(format!("There is no value called {place}. Pick one from \"Insert a value\"."));
        }
    }
    Ok(())
}

/// The text with every value written in. A place whose name is unknown stays as typed:
/// saving refuses those, so only a file from elsewhere can hold one.
pub fn fill(text: &str, values: &Values, how: As) -> String {
    let mut out = String::with_capacity(text.len());
    for part in parts(text) {
        match part {
            Ok(typed) => out.push_str(typed),
            Err(place) => match values.get(name(place)) {
                Some(value) => out.push_str(&written(value, how)),
                None => out.push_str(place),
            },
        }
    }
    out
}

/// One value, written for the place it lands in.
pub fn written(value: &str, how: As) -> String {
    match how {
        As::Plain => value.to_string(),
        As::Json => {
            let quoted = serde_json::Value::String(value.to_string()).to_string();
            quoted[1..quoted.len() - 1].to_string()
        }
        As::Url => encoded(value),
        As::Header => value.chars().filter(|c| !c.is_control()).collect(),
    }
}

/// Percent-encoded for a web address or a form: only letters, digits and `-._~` stay.
pub fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hard() -> Values {
        let fact = Fact { watch_id: "w7".into(), watch_name: "Say \"hi\" {{time}} \\ & ? #\r\nline two; $(rm) `x` | %PATH%".into(), time: 1_750_000_000_123, percent: 4.26, w: 30, h: 20, before: "C:/p/1_before.png".into(), after: "C:/p/1_after.png".into(), test: false };
        Values::of(&fact, true)
    }

    #[test]
    fn a_value_is_written_for_the_place_it_lands_in() {
        let v = hard();
        // JSON: whatever the name holds, the text stays one valid JSON text with the name whole
        let json = fill(r#"{"content":"{{watch.name}} changed {{ percent }}%","n":{{percent}},"t":{{test}},"at":{{timeMs}}}"#, &v, As::Json);
        let read: serde_json::Value = serde_json::from_str(&json).expect(&json);
        assert_eq!(read["content"], "Say \"hi\" {{time}} \\ & ? #\r\nline two; $(rm) `x` | %PATH% changed 4.3%");
        assert_eq!((read["n"].as_f64(), read["t"].as_bool(), read["at"].as_i64()), (Some(4.3), Some(false), Some(1_750_000_000_123)));
        // an address: nothing of the name can end the path or start a parameter
        let url = fill("https://example.com/hook/{{watch.id}}?name={{watch.name}}", &v, As::Url);
        assert!(url.starts_with("https://example.com/hook/w7?name=Say%20%22hi%22%20%7B%7Btime%7D%7D%20%5C%20%26%20%3F%20%23%0D%0Aline%20two"), "{url}");
        assert_eq!(url.matches(['?', '&', '#']).count(), 1, "{url}");
        // a header: no line end, so no second header
        let header = fill("Changed: {{watch.name}}", &v, As::Header);
        assert!(!header.contains(['\r', '\n']) && header.contains("#line two"), "{header}");
        // plain: exactly as it is
        assert_eq!(fill("{{watch.name}}", &v, As::Plain), "Say \"hi\" {{time}} \\ & ? #\r\nline two; $(rm) `x` | %PATH%");
        assert_eq!(fill("{{before}} -> {{after}}", &v, As::Plain), "C:/p/1_before.png -> C:/p/1_after.png");
        assert_eq!(fill("{{folder}}", &v, As::Plain), "C:/p", "the folder the pictures are in");
        assert!(check("{{folder}}", &Values::sample(true)).is_ok() && check("{{folder}}", &Values::sample(false)).is_err(), "a command's alone");
    }

    #[test]
    fn a_value_is_never_read_again_for_more_places() {
        // the name holds "{{time}}": it stays those characters
        let out = fill("{{watch.name}}", &hard(), As::Plain);
        assert!(out.contains("{{time}}") && !out.contains("2025"), "{out}");
    }

    #[test]
    fn times_and_numbers_read_as_expected() {
        let v = hard();
        assert_eq!(fill("{{time}}|{{timeMs}}|{{percent}}|{{picture.width}}x{{picture.height}}|{{test}}|{{watch.id}}", &v, As::Plain), "2025-06-15T15:06:40Z|1750000000123|4.3|30x20|false|w7");
        let local = fill("{{time.local}}", &v, As::Plain);
        assert_eq!((local.len(), &local[4..5], &local[10..11]), (19, "-", " "), "{local}");
    }

    #[test]
    fn an_unknown_value_is_refused_when_saving_and_left_alone_when_running() {
        let v = Values::sample(false);
        assert!(check("fine {{watch.name}} and {{ percent }}", &v).is_ok());
        assert!(check("no places: a lone }} and then a lone {{", &v).is_ok());
        let said = check("{{watch.nmae}}", &v).unwrap_err();
        assert!(said.contains("{{watch.nmae}}"), "{said}");
        assert!(check("{{before}}", &v).is_err(), "the picture paths are for commands only");
        assert!(check("{{before}}", &Values::sample(true)).is_ok());
        assert_eq!(fill("a {{nope}} b {{", &v, As::Json), "a {{nope}} b {{");
        assert!(has_places("x {{a}}") && !has_places("x {{a"));
    }
}
