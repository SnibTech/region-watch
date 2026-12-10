//! Linux on Wayland: seeing the screen through the desktop's own screen sharing.
//!
//! A Wayland desktop does not let a program read the screen by itself. The way in is the
//! ScreenCast portal: the desktop asks the user once which screen to share, remembers the
//! answer under a token this app keeps, and then sends the screen's pictures over PipeWire.
//! One such share serves every watch. While it is open the desktop shows its own "screen is
//! being shared" sign, which also has a stop button: after that nothing is asked again
//! until the user says so in the app, and the watches say plainly that sharing stopped.
//!
//! Places and sizes of regions are in the desktop's own units (like points on macOS): with
//! a scaled screen the picture of a region has more pixels than the region's numbers say.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::PersistMode;
use image::RgbaImage;
use pipewire::{
    context::ContextRc,
    keys::{MEDIA_CATEGORY, MEDIA_ROLE, MEDIA_TYPE},
    main_loop::MainLoopRc,
    properties,
    spa::{
        param::{
            format::{FormatProperties, MediaSubtype, MediaType},
            format_utils,
            video::{VideoFormat, VideoInfoRaw},
            ParamType,
        },
        pod::{self, serialize::PodSerializer, Pod},
        utils::{Direction, Fraction, Rectangle, SpaTypes},
    },
    stream::{StreamFlags, StreamRc, StreamState},
};

use crate::compare::Rect;

pub const ASKING: &str = "Waiting for you to share the screen: the desktop is asking which screen Region Watch may see.";
pub const STARTING: &str = "Waiting for the first picture of the shared screen.";
pub const STOPPED: &str = "Screen sharing was stopped, so nothing is being watched. Press \"Share the screen again\" at the top of Region Watch to go on.";
pub const REFUSED: &str = "The screen was not shared, so nothing is being watched. Press \"Share the screen again\" at the top of Region Watch and choose a screen.";
pub const NOT_SHARED: &str = "This part of the screen is not on the screen you shared. Stop sharing in the desktop's top bar, then share again and choose that screen too.";
pub const WINDOWS: &str = "Watching one window is not possible in a Wayland session: the desktop does not let a program list or picture other windows. Watch a part of the screen instead, or sign in with the X11 (Xorg) session.";

/// How long the share stays open with no watch needing it, so that saving a watch or a
/// short pause does not close and reopen it.
const LINGER: Duration = Duration::from_secs(20);

/// True in a Wayland session, where the screen is reached through the portal.
pub fn active() -> bool {
    match std::env::var("XDG_SESSION_TYPE") {
        Ok(kind) if !kind.is_empty() => kind == "wayland",
        _ => std::env::var_os("WAYLAND_DISPLAY").is_some(),
    }
}

/// The last picture of one shared screen, as PipeWire handed it over.
struct Frame {
    w: usize,
    h: usize,
    stride: usize,
    /// Bytes per pixel, and whether blue comes first.
    bpp: usize,
    bgr: bool,
    data: Vec<u8>,
}

/// One shared screen and where it sits on the desktop, in the desktop's units.
struct Screen {
    x: i32,
    y: i32,
    /// Zero when the desktop did not say: then the picture's own size counts.
    w: u32,
    h: u32,
    frame: Mutex<Option<Frame>>,
}

enum State {
    Off,
    Asking,
    On { screens: Arc<Vec<Screen>>, stop: pipewire::channel::Sender<bool> },
    Stopped(Ended),
}

/// Why a share is not running. The user saying no, the user stopping it, and the desktop's
/// own parts failing are three things, and only the first two are the user's doing.
#[derive(Debug, Clone, PartialEq)]
enum Ended {
    /// The user closed the desktop's question, or chose no screen.
    Refused,
    /// The desktop ended the share. With what its picture stream reported, when it did.
    Stopped(Option<String>),
    /// A part did not work: which one, and its own error.
    Failed(&'static str, String),
}

const PORTAL: &str = "asking the desktop's screen sharing service (xdg-desktop-portal)";
const PIPEWIRE: &str = "receiving the pictures (PipeWire)";

impl Ended {
    /// The sentence for the watch's row.
    fn why(&self) -> String {
        match self {
            Ended::Refused => REFUSED.into(),
            Ended::Stopped(None) => STOPPED.into(),
            Ended::Stopped(Some(e)) => format!("Screen sharing ended, so nothing is being watched. The desktop's picture stream reported: {e}. Press \"Share the screen again\" at the top of Region Watch to go on."),
            Ended::Failed(what, e) => format!("The screen could not be shared, so nothing is being watched: {what} failed ({e}). Press \"Share the screen again\" at the top of Region Watch to try again."),
        }
    }

    /// For the banner at the top: only when something failed, in place of its usual words.
    fn trouble(&self) -> Option<String> {
        match self {
            Ended::Refused | Ended::Stopped(None) => None,
            Ended::Stopped(Some(e)) => Some(format!("Screen sharing ended, so nothing is being watched. The desktop's picture stream reported: {e}.")),
            Ended::Failed(what, e) => Some(format!("The screen could not be shared, so nothing is being watched: {what} failed ({e}).")),
        }
    }
}

/// What the desktop's answer to the question means: only its "cancelled" is a refusal.
fn asked(e: ashpd::Error) -> Ended {
    match e {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => Ended::Refused,
        other => Ended::Failed(PORTAL, other.to_string()),
    }
}

/// What failed, when the share is not running because something failed. None when the
/// user refused or stopped it, and while it runs.
pub fn trouble() -> Option<String> {
    match &share().state {
        State::Stopped(ended) => ended.trouble(),
        _ => None,
    }
}

struct Share {
    state: State,
    /// Counts the shares started, so a thread that was given up on changes nothing.
    run: u64,
    token_file: Option<PathBuf>,
    unwanted: Option<Instant>,
}

static SHARE: Mutex<Share> = Mutex::new(Share { state: State::Off, run: 0, token_file: None, unwanted: None });

fn share() -> std::sync::MutexGuard<'static, Share> {
    SHARE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where the desktop's token for "the user already said yes" is kept between starts.
pub fn init(dir: &std::path::Path) {
    share().token_file = Some(dir.join("screen-share-token"));
}

/// For the window: "off", "asking", "on" or "stopped".
pub fn status() -> &'static str {
    match share().state {
        State::Off => "off",
        State::Asking => "asking",
        State::On { .. } => "on",
        State::Stopped(_) => "stopped",
    }
}

/// The user asked to share again after stopping or refusing. The next look asks the desktop.
pub fn ask_again() {
    let mut s = share();
    if matches!(s.state, State::Stopped(_)) {
        s.state = State::Off;
    }
}

/// Told by the engine on every round whether any watch needs the screen. With none for a
/// while the share is closed, and the desktop's sharing sign goes away with it.
pub fn wanted(yes: bool) {
    let mut s = share();
    if yes {
        s.unwanted = None;
        return;
    }
    if !matches!(s.state, State::On { .. } | State::Asking) {
        return;
    }
    match s.unwanted {
        None => s.unwanted = Some(Instant::now()),
        Some(since) if since.elapsed() >= LINGER => {
            s.unwanted = None;
            close(&mut s);
        }
        Some(_) => {}
    }
}

fn close(s: &mut Share) {
    if let State::On { stop, .. } = &s.state {
        let _ = stop.send(true);
    }
    s.run += 1;
    s.state = State::Off;
}

/// The picture of a region of the shared screen. Starts the share when there is none,
/// which is when the desktop asks the user; until that is answered this says so.
pub fn capture(r: Rect) -> Result<RgbaImage, String> {
    let screens = {
        let mut s = share();
        s.unwanted = None;
        match &s.state {
            State::Off => {
                s.run += 1;
                s.state = State::Asking;
                let (run, token_file) = (s.run, s.token_file.clone());
                std::thread::spawn(move || session(run, token_file));
                return Err(ASKING.into());
            }
            State::Asking => return Err(ASKING.into()),
            State::Stopped(ended) => return Err(ended.why()),
            State::On { screens, .. } => screens.clone(),
        }
    };
    let (cx, cy) = (r.x + r.w as i32 / 2, r.y + r.h as i32 / 2);
    let mut starting = false;
    for screen in screens.iter() {
        let held = screen.frame.lock().unwrap_or_else(|e| e.into_inner());
        let Some(frame) = held.as_ref() else {
            starting = true;
            continue;
        };
        // the screen's size in the desktop's units; its picture may have more pixels
        let (sw, sh) = if screen.w == 0 || screen.h == 0 { (frame.w as f64, frame.h as f64) } else { (screen.w as f64, screen.h as f64) };
        let (lx, ly) = ((cx - screen.x) as f64, (cy - screen.y) as f64);
        if lx < 0.0 || ly < 0.0 || lx >= sw || ly >= sh {
            continue;
        }
        let (kx, ky) = (frame.w as f64 / sw, frame.h as f64 / sh);
        let left = (((r.x - screen.x) as f64) * kx).round().clamp(0.0, frame.w as f64) as usize;
        let top = (((r.y - screen.y) as f64) * ky).round().clamp(0.0, frame.h as f64) as usize;
        let right = (((r.x - screen.x) as f64 + r.w as f64) * kx).round().clamp(0.0, frame.w as f64) as usize;
        let bottom = (((r.y - screen.y) as f64 + r.h as f64) * ky).round().clamp(0.0, frame.h as f64) as usize;
        if right <= left || bottom <= top {
            return Err(NOT_SHARED.into());
        }
        let (w, h) = (right - left, bottom - top);
        let mut out = vec![255u8; w * h * 4];
        for y in 0..h {
            let row = &frame.data[(top + y) * frame.stride + left * frame.bpp..][..w * frame.bpp];
            let to = &mut out[y * w * 4..][..w * 4];
            for x in 0..w {
                let p = &row[x * frame.bpp..];
                let (red, blue) = if frame.bgr { (p[2], p[0]) } else { (p[0], p[2]) };
                to[x * 4] = red;
                to[x * 4 + 1] = p[1];
                to[x * 4 + 2] = blue;
            }
        }
        return RgbaImage::from_raw(w as u32, h as u32, out).ok_or_else(|| "The picture of the screen could not be read.".to_string());
    }
    Err(if starting { STARTING } else { NOT_SHARED }.into())
}

/// The shared screens that have a picture, each as its place on the desktop.
pub fn screens() -> Vec<Rect> {
    let State::On { screens, .. } = &share().state else { return Vec::new() };
    screens
        .iter()
        .filter_map(|s| {
            let held = s.frame.lock().unwrap_or_else(|e| e.into_inner());
            let frame = held.as_ref()?;
            let (w, h) = if s.w == 0 || s.h == 0 { (frame.w as u32, frame.h as u32) } else { (s.w, s.h) };
            Some(Rect { x: s.x, y: s.y, w, h })
        })
        .collect()
}

/// What the desktop answered: each shared screen's PipeWire node, place and size.
type Shared = Vec<(u32, (i32, i32), (u32, u32))>;

/// Asks the desktop for the share. With a token it still accepts, nothing is shown.
fn ask(token: Option<&str>) -> Result<(Shared, Option<String>, ashpd::desktop::Session<Screencast>), Ended> {
    pollster::block_on(async {
        let e = asked;
        let proxy = Screencast::new().await.map_err(e)?;
        let session = proxy.create_session(Default::default()).await.map_err(e)?;
        let mut pick = SelectSourcesOptions::default().set_sources(SourceType::MONITOR).set_multiple(true).set_cursor_mode(CursorMode::HIDDEN).set_persist_mode(PersistMode::ExplicitlyRevoked);
        if let Some(token) = token {
            pick = pick.set_restore_token(token);
        }
        proxy.select_sources(&session, pick).await.map_err(e)?;
        let answer = proxy.start(&session, None, Default::default()).await.map_err(e)?.response().map_err(e)?;
        let screens: Shared = answer
            .streams()
            .iter()
            .map(|s| {
                let size = s.size().map(|(w, h)| (w.max(0) as u32, h.max(0) as u32)).unwrap_or((0, 0));
                (s.pipe_wire_node_id(), s.position().unwrap_or((0, 0)), size)
            })
            .collect();
        if screens.is_empty() {
            return Err(Ended::Refused);
        }
        Ok((screens, answer.restore_token().map(|t| t.to_string()), session))
    })
}

/// One share from the question to its end, on a thread of its own.
fn session(run: u64, token_file: Option<PathBuf>) {
    let token = token_file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let (found, new_token, portal) = match ask(token.as_deref()) {
        Ok(v) => v,
        Err(ended) => {
            let mut s = share();
            if s.run == run {
                s.state = State::Stopped(ended);
            }
            return;
        }
    };
    if let (Some(file), Some(token)) = (&token_file, &new_token) {
        keep_token(file, token);
    }
    let screens: Arc<Vec<Screen>> = Arc::new(found.iter().map(|&(_, (x, y), (w, h))| Screen { x, y, w, h, frame: Mutex::new(None) }).collect());
    let portal = Arc::new(portal);
    let ended_by_us = stream_all(run, &found, &screens, &portal);
    let _ = pollster::block_on(portal.close());
    let mut s = share();
    if s.run == run {
        s.state = match ended_by_us {
            Ok(None) => State::Off,
            Ok(Some(ended)) => State::Stopped(ended),
            Err(e) => State::Stopped(Ended::Failed(PIPEWIRE, e)),
        };
    }
}

fn keep_token(file: &std::path::Path, token: &str) {
    use std::io::Write as _;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    // on the very first start the folder is not there yet: the token would be lost and the
    // desktop would ask once more at the next start
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // made for the owner alone from the start; an older file may still be open to others
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(file) {
        let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
        let _ = f.write_all(token.as_bytes());
    }
}

/// Receives the shared screens' pictures until the share ends. Ok(None) when this app
/// ended it, Ok(Some(..)) when the desktop did (the user pressed stop, or signed out), with
/// the stream's own error when it gave one. Err when the pictures could not be received at all.
fn stream_all(run: u64, found: &Shared, screens: &Arc<Vec<Screen>>, portal: &Arc<ashpd::desktop::Session<Screencast>>) -> Result<Option<Ended>, String> {
    let e = |e: pipewire::Error| e.to_string();
    pipewire::init();
    let main_loop = MainLoopRc::new(None).map_err(e)?;
    let context = ContextRc::new(&main_loop, None).map_err(e)?;
    let core = context.connect_rc(None).map_err(e)?;
    let by_us = std::rc::Rc::new(std::cell::Cell::new(false));
    let broke: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();

    let wish = pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        pod::property!(FormatProperties::VideoFormat, Choice, Enum, Id, VideoFormat::BGRx, VideoFormat::RGBx, VideoFormat::BGRA, VideoFormat::RGBA, VideoFormat::RGB),
        pod::property!(FormatProperties::VideoSize, Choice, Range, Rectangle, Rectangle { width: 1920, height: 1080 }, Rectangle { width: 1, height: 1 }, Rectangle { width: 16384, height: 16384 }),
        // A few pictures a second are plenty: the quickest watch looks four times a second.
        pod::property!(FormatProperties::VideoFramerate, Choice, Range, Fraction, Fraction { num: 4, denom: 1 }, Fraction { num: 0, denom: 1 }, Fraction { num: 4, denom: 1 }),
    );
    let bytes = PodSerializer::serialize(Cursor::new(Vec::new()), &pod::Value::Object(wish)).map_err(|e| format!("{e:?}"))?.0.into_inner();

    let mut alive = Vec::new();
    for (i, &(node, _, _)) in found.iter().enumerate() {
        let stream = StreamRc::new(core.clone(), "Region Watch", properties::properties! { *MEDIA_TYPE => "Video", *MEDIA_CATEGORY => "Capture", *MEDIA_ROLE => "Screen" }).map_err(e)?;
        let (screens, quit, broke) = (screens.clone(), main_loop.clone(), broke.clone());
        let listener = stream
            .add_local_listener_with_user_data(VideoInfoRaw::default())
            .state_changed(move |_, _, old, new| {
                // The desktop took the screen away: the user pressed stop in its sharing sign.
                let gone = matches!(new, StreamState::Error(_)) || (matches!(old, StreamState::Streaming | StreamState::Paused) && matches!(new, StreamState::Unconnected));
                if let StreamState::Error(said) = &new {
                    broke.borrow_mut().get_or_insert_with(|| said.to_string());
                }
                if gone {
                    quit.quit();
                }
            })
            .param_changed(|_, format, id, param| {
                let Some(param) = param else { return };
                if id != ParamType::Format.as_raw() {
                    return;
                }
                if let Ok((MediaType::Video, MediaSubtype::Raw)) = format_utils::parse_format(param) {
                    let _ = format.parse(param);
                }
            })
            .process(move |stream, format| {
                let Some(mut buffer) = stream.dequeue_buffer() else { return };
                let datas = buffer.datas_mut();
                if datas.is_empty() {
                    return;
                }
                let (w, h) = (format.size().width as usize, format.size().height as usize);
                let (bpp, bgr) = match format.format() {
                    VideoFormat::BGRx | VideoFormat::BGRA => (4, true),
                    VideoFormat::RGBx | VideoFormat::RGBA => (4, false),
                    VideoFormat::RGB => (3, false),
                    _ => return,
                };
                let stride = match datas[0].chunk().stride() {
                    s if s > 0 => s as usize,
                    _ => w * bpp,
                };
                let Some(data) = datas[0].data() else { return };
                if w == 0 || h == 0 || stride < w * bpp || data.len() < stride * (h - 1) + w * bpp {
                    return;
                }
                let mut held = screens[i].frame.lock().unwrap_or_else(|e| e.into_inner());
                // the same memory is used again for every picture
                let mut bytes = held.take().map(|f| f.data).unwrap_or_default();
                bytes.clear();
                bytes.extend_from_slice(&data[..stride * (h - 1) + w * bpp]);
                *held = Some(Frame { w, h, stride, bpp, bgr, data: bytes });
            })
            .register()
            .map_err(e)?;
        let mut params = [Pod::from_bytes(&bytes).ok_or("the wish for a picture format could not be written")?];
        stream.connect(Direction::Input, Some(node), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut params).map_err(e)?;
        alive.push((stream, listener));
    }

    // Two ways for the share to end: this app closes it (true), or the desktop does, when the
    // user presses stop in its sharing sign (false). The desktop then just sends no more
    // pictures, so its word that the share is closed is the only sign of it.
    let (stop, stopped) = pipewire::channel::channel::<bool>();
    let (quit, ours) = (main_loop.clone(), by_us.clone());
    let _attached = stopped.attach(main_loop.loop_(), move |by_this_app| {
        ours.set(by_this_app);
        quit.quit();
    });
    // The thread that waits for the desktop's word must end with this share too: when this
    // app closes the share itself the desktop sends no such word, and the thread would wait
    // for ever, holding the session. `over` is dropped on every way out of this function,
    // which wakes it.
    let (over, is_over) = futures_channel::oneshot::channel::<()>();
    let (closed, watched) = (stop.clone(), portal.clone());
    std::thread::spawn(move || {
        use futures_util::future::{select, Either};
        use futures_util::StreamExt;
        let heard = pollster::block_on(async {
            let said = watched.receive_closed().await.ok()?;
            let mut said = std::pin::pin!(said);
            match select(said.next(), is_over).await {
                Either::Left((Some(_), _)) => Some(()),
                _ => None,
            }
        });
        if heard.is_some() {
            let _ = closed.send(false);
        }
    });
    {
        let mut s = share();
        if s.run != run {
            return Ok(None); // given up on while the desktop was still asking
        }
        s.state = State::On { screens: screens.clone(), stop };
    }
    main_loop.run();
    drop(over);
    drop(alive);
    let said = broke.borrow_mut().take();
    Ok(if by_us.get() { None } else { Some(Ended::Stopped(said)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_not_called_a_refusal_or_a_stop() {
        // the user's own doing keeps its words
        assert_eq!(asked(ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)), Ended::Refused);
        assert_eq!(Ended::Refused.why(), REFUSED);
        assert_eq!(Ended::Stopped(None).why(), STOPPED);
        assert_eq!((Ended::Refused.trouble(), Ended::Stopped(None).trouble()), (None, None));
        // the desktop's service answering with an error is a failure, said with the error
        let failed = asked(ashpd::Error::Response(ashpd::desktop::ResponseError::Other));
        let Ended::Failed(what, error) = &failed else { panic!("{failed:?}") };
        assert_eq!(*what, PORTAL);
        let why = failed.why();
        assert!(why.contains("xdg-desktop-portal") && why.contains(error.as_str()) && why.contains("try again"), "{why}");
        assert!(why != REFUSED && why != STOPPED && !why.contains("was not shared") && !why.contains("was stopped"));
        assert!(failed.trouble().unwrap().contains(error.as_str()));
        // PipeWire not answering, and a stream that broke
        let pipe = Ended::Failed(PIPEWIRE, "Creation failed".into());
        assert!(pipe.why().contains("PipeWire") && pipe.why().contains("Creation failed"));
        let broke = Ended::Stopped(Some("no more input formats".into()));
        assert!(broke.why().contains("no more input formats") && broke.why() != STOPPED);
        assert!(broke.trouble().unwrap().contains("no more input formats"));
    }
}
