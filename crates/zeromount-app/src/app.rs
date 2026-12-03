// SPDX-License-Identifier: MIT
//! Application state: the screen stack, the keys, the root actions and the periodic refresh. The screens are
//! built as `View`s and painted by zeromount-ui.

use std::time::{Duration, Instant};
use zeroize::Zeroize;
use crate::music::{self, Music, Track};
use zeromount_core::catalog::{self, Catalog, Entry, EntryMode};
use zeromount_core::config::{self, DriveFormat, Settings, AUTO_UNMOUNT_CHOICES, DRIVE_SIZE_CHOICES};
use zeromount_core::download::{self, Downloads, State as DlState};
use zeromount_core::drive::{self, DriveInfo};
use zeromount_core::gadget::{self, Mounted, Status};
use zeromount_core::images::{self, human_size, Image, Mode};
use zeromount_core::input::Key;
use zeromount_core::paths::{Sys, UserDirs};
use zeromount_core::root::{self, Outcome, RootJob};
use zeromount_ui::i18n::{tr, Lang, Str};
use zeromount_core::activity::{self, Meter};
use zeromount_ui::demo::activity::ActivityView;
use zeromount_ui::demo::live::{LiveState, LiveView};
use zeromount_ui::demo::{self, DemoText, DemoView};
use zeromount_ui::screens::{Body, HomeBanner, Para, Row, StatusBody, View};
use zeromount_ui::style::*;
use zeromount_ui::Rgb;

pub const BANNER: Duration = Duration::from_secs(3);
const REFRESH: Duration = Duration::from_secs(1);
const IMAGES_REFRESH: Duration = Duration::from_secs(5);
const BLINK: Duration = Duration::from_millis(400);
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The device password, kept in memory while the app is open and wiped when it goes.
struct Secret(String);

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Action {
    Mount { image: Option<String>, mode: Option<Mode>, rw: bool },
    Unmount,
    Keep,
    DriveCreate,
    Sync,
}

#[derive(Clone, Debug, PartialEq)]
enum Confirm {
    Unmount,
    Delete(String),
    Erase,
}

/// What the "USB drive" page shows while an image is presented: the live 3D scene, the disk-activity oscilloscope or the
/// plain text. T goes from one to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusView {
    Live,
    Scope,
    Text,
}

impl StatusView {
    fn next(self) -> Self {
        match self {
            StatusView::Live => StatusView::Scope,
            StatusView::Scope => StatusView::Text,
            StatusView::Text => StatusView::Live,
        }
    }
}

/// Samples kept for the disk-activity trace: four a second, about 37 seconds.
const METER_SAMPLES: usize = 150;
const METER_EVERY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelpKind {
    Connect,
    Setting(usize),
}

#[derive(Clone, Debug, PartialEq)]
enum Screen {
    Home(usize),
    Images(usize),
    ImageOptions { name: String, sel: usize },
    Categories(usize),
    CatalogList { cat: String, sel: usize },
    CatalogDetail(String),
    Downloads(usize),
    Settings(usize),
    Status,
    /// The "How to connect" demo.
    Demo,
    /// A message too long for the footer: a title and the whole text.
    Message { title: String, text: String },
    Help(HelpKind),
    About,
    Confirm(Confirm),
    Password { typed: String, error: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeItem {
    Unmount,
    Status,
    Images,
    Catalog,
    FilesOnly,
    Downloads,
    Settings,
    Help,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingItem {
    AutoUnmount,
    Writable,
    DefaultImage,
    FilesDrive,
    Format,
    Size,
    Erase,
    Music,
    Language,
    About,
}

const SETTING_ITEMS: [SettingItem; 10] = [
    SettingItem::AutoUnmount,
    SettingItem::Writable,
    SettingItem::DefaultImage,
    SettingItem::FilesDrive,
    SettingItem::Format,
    SettingItem::Size,
    SettingItem::Erase,
    SettingItem::Music,
    SettingItem::Language,
    SettingItem::About,
];

pub struct App {
    pub lang: Lang,
    dirs: UserDirs,
    sys: Sys,
    settings: Settings,
    catalog: Catalog,
    downloads: Downloads,
    stack: Vec<Screen>,
    status: Status,
    images: Vec<Image>,
    drive: Option<DriveInfo>,
    free: Option<u64>,
    verified: Vec<String>,
    password: Option<Secret>,
    pending: Option<Action>,
    job: Option<(RootJob, Action, bool)>,
    banner: Option<(String, bool, Instant)>,
    last_refresh: Option<Instant>,
    last_images: Option<Instant>,
    last_blink: Instant,
    last_anim: Instant,
    /// Which view the USB drive page shows.
    status_view: StatusView,
    /// Read speed of the presented image (its file, and the meter on its device).
    meter: Option<(String, Meter)>,
    last_meter: Instant,
    started: Instant,
    music: Option<(Track, Music)>,
    music_wanted: Option<Track>,
    /// Another app is in front: no music.
    behind: bool,
    /// The command used to get root ("sudo").
    sudo: String,
    /// The app is in a sandbox where sudo cannot give root.
    sandboxed: bool,
    /// Demo clock: `demo_base` seconds at `demo_started`.
    demo_base: f32,
    demo_started: Instant,
    blink_on: bool,
    launch_checked: bool,
    demo: bool,
    /// With `--demo` the animation clock is frozen at `demo_base`, so a screenshot is the same every time.
    frozen: bool,
    dirty: bool,
    pub want_quit: bool,
}

/// The keys that stand for the arrows: Z left, C right, F up, X down (a capital works too).
use zeromount_core::download::write_demo_jobs as activity_demo_jobs;

fn nav_alias(key: Key) -> Key {
    match key {
        Key::Char('z' | 'Z') => Key::Left,
        Key::Char('c' | 'C') => Key::Right,
        Key::Char('f' | 'F') => Key::Up,
        Key::Char('x' | 'X') => Key::Down,
        other => other,
    }
}

fn blank_status() -> Status {
    Status { udc: None, udc_state: "none".into(), mounted: None, mounted_secs: None, auto_minutes: 0, timer_off: false }
}

fn minutes_label(m: u32, lang: Lang) -> String {
    match m {
        0 => tr(lang, Str::Off).to_string(),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{m} min"),
    }
}

fn time_left(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}h{:02}", secs / 3600, secs % 3600 / 60)
    } else if secs >= 60 {
        format!("{} min", secs.div_ceil(60))
    } else {
        format!("{secs} s")
    }
}

fn mb_label(mb: u64) -> String {
    if mb >= 1024 { format!("{} GB", mb / 1024) } else { format!("{mb} MB") }
}

fn base_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string())
}

fn mounted_name(m: &Mounted, lang: Lang) -> String {
    if m.path.is_empty() { tr(lang, Str::SFilesDrive).to_string() } else { base_name(&m.path) }
}

impl App {
    pub fn new(dirs: UserDirs, sys: Sys, lang_override: Option<Lang>, sudo: Option<&str>) -> Self {
        let _ = dirs.ensure();
        let settings = Settings::load(&dirs);
        let lang = lang_override.unwrap_or_else(|| match settings.language.as_str() {
            "" => Lang::from_code(&std::env::var("LANG").unwrap_or_default()),
            code => Lang::from_code(code),
        });
        let mut app = Self {
            lang,
            catalog: catalog::bundled(),
            downloads: Downloads::new(dirs.clone()),
            dirs,
            sys,
            settings,
            stack: vec![Screen::Home(0)],
            status: blank_status(),
            images: Vec::new(),
            drive: None,
            free: None,
            verified: Vec::new(),
            password: None,
            pending: None,
            job: None,
            banner: None,
            last_refresh: None,
            last_images: None,
            last_blink: Instant::now(),
            last_anim: Instant::now(),
            status_view: StatusView::Live,
            meter: None,
            last_meter: Instant::now(),
            started: Instant::now(),
            music: None,
            music_wanted: None,
            behind: false,
            sudo: root::sudo_command(sudo),
            sandboxed: root::no_new_privs(),
            demo_base: 0.0,
            demo_started: Instant::now(),
            blink_on: true,
            launch_checked: false,
            demo: false,
            frozen: false,
            dirty: true,
            want_quit: false,
        };
        app.refresh(Instant::now());
        music::prewarm();
        app
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn top(&self) -> &Screen {
        self.stack.last().expect("the stack is never empty")
    }

    fn say(&mut self, msg: &str, error: bool) {
        self.banner = Some((msg.to_owned(), error, Instant::now()));
        self.dirty = true;
    }

    fn t(&self, s: Str) -> String {
        tr(self.lang, s).to_string()
    }

    // ---- data -----------------------------------------------------------------------------------------

    pub fn refresh(&mut self, now: Instant) {
        self.last_refresh = Some(now);
        if self.demo {
            return;
        }
        let status = gadget::status(&self.sys);
        if status != self.status {
            self.status = status;
            self.dirty = true;
        }
        if self.last_images.is_none_or(|t| now.duration_since(t) >= IMAGES_REFRESH) {
            self.last_images = Some(now);
            let list = images::list(&self.dirs.images());
            let drive = drive::info(&self.dirs.files_drive());
            let free = download::free_bytes(&self.dirs.images());
            let expected: Vec<(String, String)> = self.catalog.entries.iter().map(|e| (e.final_filename(), e.sha256.clone())).collect();
            let verified = download::verified_files(&self.dirs, &expected);
            if (&list, &drive, free, &verified) != (&self.images, &self.drive, self.free, &self.verified) {
                self.images = list;
                self.drive = drive;
                self.free = free;
                self.verified = verified;
                self.dirty = true;
            }
        }
        if !self.launch_checked {
            self.launch_checked = true;
            self.mount_default();
        }
    }

    fn mount_default(&mut self) {
        let name = self.settings.default_image.clone();
        if name.is_empty() || self.status.mounted.is_some() || !self.images.iter().any(|i| i.name == name) {
            return;
        }
        self.request(Action::Mount { image: Some(name), mode: None, rw: self.settings.default_writable });
    }

    pub fn tick(&mut self, now: Instant) {
        if self.last_refresh.is_none_or(|t| now.duration_since(t) >= REFRESH) {
            self.refresh(now);
        }
        if let Some((job, action, _)) = &mut self.job {
            if job.poll() {
                let outcome = job.result.clone().unwrap_or(Outcome::Failed("no result".into()));
                let action = action.clone();
                self.job = None;
                self.finish(action, outcome);
            }
        }
        // Music follows the screen: the Downloads loop on the Downloads page, the demo track in the demo.
        let want = if self.demo || self.behind || !self.settings.music {
            None
        } else {
            match self.top() {
                Screen::Downloads(_) => Some(Track::Downloads),
                Screen::Demo => Some(Track::Demo),
                _ => None,
            }
        };
        if want != self.music_wanted {
            self.music_wanted = want;
            self.music = None; // dropping the old one stops its player
            if let Some(track) = want {
                let offset = if track == Track::Demo { self.demo_time(now) } else { 0.0 };
                self.music = Music::start(track, offset).map(|m| (track, m));
            }
        }
        self.sample_meter(now);
        let live = matches!(self.top(), Screen::Status) && self.status.mounted.is_some() && self.status_view != StatusView::Text;
        let animated = matches!(self.top(), Screen::Downloads(_) | Screen::Demo) || live;
        let running = !animated && self.downloads.any_active();
        // The live page is on screen for a long time while mounted: 12 frames a second is enough and kinder to the battery.
        let every = if live { Duration::from_millis(80) } else if animated { Duration::from_millis(40) } else { Duration::from_millis(1000) };
        if (animated || running) && now.duration_since(self.last_anim) >= every {
            self.last_anim = now;
            self.dirty = true; // the raster band and the progress move
        }
        if now.duration_since(self.last_blink) >= BLINK {
            self.last_blink = now;
            self.blink_on = !self.blink_on;
            if matches!(self.top(), Screen::Status) {
                self.dirty = true;
            }
        }
        if let Some((_, _, t)) = &self.banner {
            if now.duration_since(*t) >= BANNER {
                self.banner = None;
                self.dirty = true;
            }
        }
    }

    pub fn set_behind(&mut self, behind: bool) {
        self.behind = behind;
    }

    /// The screen must stay on: the demo is showing, or a root action is running.
    pub fn keeps_awake(&self) -> bool {
        matches!(self.top(), Screen::Demo) || self.job.is_some()
    }

    /// Called before the app exits. The downloads are not stopped: a worker of their own carries on without the app.
    pub fn shutdown(&mut self) {
        self.music = None;
    }

    // ---- root actions ---------------------------------------------------------------------------------

    fn args_for(&self, action: &Action) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        let s = &self.settings;
        let mut add = |x: &str| a.push(x.to_owned());
        match action {
            Action::Mount { image, mode, rw } => {
                add("mount");
                if let Some(name) = image {
                    add("--image");
                    add(name);
                    if let Some(m) = mode {
                        add("--mode");
                        add(m.as_str());
                    }
                    if *rw {
                        add("--rw");
                    }
                }
                if image.is_none() || s.files_drive {
                    add("--files");
                }
                add("--minutes");
                add(&s.auto_unmount_minutes.to_string());
            }
            Action::Unmount => add("unmount"),
            Action::Keep => add("keep"),
            Action::DriveCreate => {
                add("drive-create");
                add("--format");
                add(s.files_drive_format.as_str());
                add("--size-mb");
                add(&s.files_drive_size_mb.to_string());
            }
            Action::Sync => add("sync"),
        }
        if s.files_drive && !matches!(action, Action::Keep) {
            a.push("--attach-shared".into());
        }
        a
    }

    /// Runs an action as root: with the remembered password, or after asking for it.
    fn request(&mut self, action: Action) {
        if self.job.is_some() {
            return;
        }
        if self.demo {
            self.say("demo", false);
            return;
        }
        if self.sandboxed {
            self.show_sandbox();
            return;
        }
        match &self.password {
            Some(secret) => {
                let mut pw = secret.0.clone();
                self.start_job(&mut pw, action, false);
            }
            None => {
                self.pending = Some(action);
                self.stack.push(Screen::Password { typed: String::new(), error: false });
                self.dirty = true;
            }
        }
    }

    fn start_job(&mut self, password: &mut String, action: Action, typed: bool) {
        let args = self.args_for(&action);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let timeout = if action == Action::DriveCreate { Duration::from_secs(180) } else { Duration::from_secs(60) };
        self.job = Some((root::spawn(&self.sudo, password, &refs, timeout), action, typed));
        self.dirty = true;
    }

    fn finish(&mut self, action: Action, outcome: Outcome) {
        self.dirty = true;
        let typed = matches!(self.top(), Screen::Password { .. });
        match outcome {
            Outcome::PasswordRefused => {
                self.password = None;
                self.pending = Some(action);
                if !typed {
                    self.stack.push(Screen::Password { typed: String::new(), error: true });
                } else if let Some(Screen::Password { typed, error }) = self.stack.last_mut() {
                    typed.clear();
                    *error = true;
                }
            }
            Outcome::Sandboxed => {
                if typed {
                    self.stack.pop();
                }
                self.sandboxed = true;
                self.show_sandbox();
            }
            Outcome::Failed(e) => {
                if typed {
                    self.stack.pop();
                }
                self.report(&e);
            }
            Outcome::Ok(v) => {
                if typed {
                    self.stack.pop();
                }
                if let Some(w) = v["warning"].as_str() {
                    self.say(w, true);
                }
                self.refresh(Instant::now());
                self.last_images = None;
                match action {
                    Action::Mount { .. } => {
                        if v["warning"].is_null() {
                            self.say(&self.t(Str::ToastMounted), false);
                        }
                        while self.stack.len() > 1 {
                            self.stack.pop();
                        }
                        self.stack.push(Screen::Status);
                    }
                    Action::Unmount => {
                        self.say(&self.t(Str::ToastUnmounted), false);
                        if matches!(self.top(), Screen::Status) {
                            self.stack.pop();
                        }
                    }
                    Action::Keep => self.say(&self.t(Str::ToastTimerOff), false),
                    Action::DriveCreate => self.say(&self.t(Str::ToastDriveErased), false),
                    Action::Sync => {}
                }
            }
        }
    }

    // ---- keys -----------------------------------------------------------------------------------------

    pub fn on_key(&mut self, key: Key, now: Instant) {
        self.dirty = true;
        // Z C F X move left, right, up and down without Fn (the arrows are on those keys behind Fn). Not while a
        // password is typed: they are letters there.
        let key = if matches!(self.top(), Screen::Password { .. }) { key } else { nav_alias(key) };
        if self.job.is_some() && !matches!(self.top(), Screen::Password { .. }) {
            return; // an action is running
        }
        if self.job.is_some() {
            return;
        }
        let screen = self.top().clone();
        match screen {
            Screen::Home(sel) => self.key_home(key, sel),
            Screen::Images(sel) => self.key_images(key, sel),
            Screen::ImageOptions { name, sel } => self.key_image_options(key, name, sel),
            Screen::Categories(sel) => self.key_categories(key, sel),
            Screen::CatalogList { cat, sel } => self.key_catalog_list(key, cat, sel),
            Screen::CatalogDetail(id) => self.key_detail(key, id),
            Screen::Downloads(sel) => self.key_downloads(key, sel),
            Screen::Settings(sel) => self.key_settings(key, sel, now),
            Screen::Status => self.key_status(key),
            Screen::Demo => self.key_demo(key, now),
            Screen::Message { .. } => {
                if matches!(key, Key::Esc | Key::Left | Key::Enter) {
                    self.stack.pop();
                }
            }
            Screen::Help(_) | Screen::About => {
                if matches!(key, Key::Esc | Key::Left | Key::Enter | Key::Char('h') | Key::Char('H')) {
                    self.stack.pop();
                }
            }
            Screen::Confirm(c) => self.key_confirm(key, c),
            Screen::Password { typed, .. } => self.key_password(key, typed),
        }
    }

    /// Moves a cursor on Up/Down (and ; and . on the keyboard), wrapping around.
    fn nav(key: Key, sel: usize, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        match key {
            Key::Up | Key::Char(';') => Some((sel + len - 1) % len),
            Key::Down | Key::Char('.') => Some((sel + 1) % len),
            Key::PageUp => Some(sel.saturating_sub(5)),
            Key::PageDown => Some((sel + 5).min(len - 1)),
            _ => None,
        }
    }

    fn set_sel(&mut self, sel: usize) {
        match self.stack.last_mut() {
            Some(Screen::Home(s) | Screen::Images(s) | Screen::Categories(s) | Screen::Downloads(s) | Screen::Settings(s)) => *s = sel,
            Some(Screen::ImageOptions { sel: s, .. } | Screen::CatalogList { sel: s, .. }) => *s = sel,
            _ => {}
        }
    }

    fn back(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        } else {
            self.want_quit = true;
        }
    }

    fn key_home(&mut self, key: Key, sel: usize) {
        let items = self.home_items();
        if let Some(n) = Self::nav(key, sel, items.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc => self.want_quit = true,
            Key::Char('u') | Key::Char('U') if self.status.mounted.is_some() => self.stack.push(Screen::Confirm(Confirm::Unmount)),
            Key::Char('h') | Key::Char('H') => self.open_demo(),
            Key::Enter => {
                let Some((item, _)) = items.get(sel) else { return };
                match item {
                    HomeItem::Unmount => self.stack.push(Screen::Confirm(Confirm::Unmount)),
                    HomeItem::Status => self.stack.push(Screen::Status),
                    HomeItem::Images => self.stack.push(Screen::Images(0)),
                    HomeItem::Catalog => self.stack.push(Screen::Categories(0)),
                    HomeItem::FilesOnly => self.request(Action::Mount { image: None, mode: None, rw: true }),
                    HomeItem::Downloads => self.stack.push(Screen::Downloads(0)),
                    HomeItem::Settings => self.stack.push(Screen::Settings(0)),
                    HomeItem::Help => self.open_demo(),
                }
            }
            _ => {}
        }
    }

    fn key_images(&mut self, key: Key, sel: usize) {
        if let Some(n) = Self::nav(key, sel, self.images.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Enter => {
                if let Some(i) = self.images.get(sel) {
                    self.stack.push(Screen::ImageOptions { name: i.name.clone(), sel: 0 });
                }
            }
            Key::Char('d') | Key::Char('D') | Key::Delete => {
                if let Some(i) = self.images.get(sel) {
                    self.stack.push(Screen::Confirm(Confirm::Delete(i.name.clone())));
                }
            }
            _ => {}
        }
    }

    /// The choices for one image: (label, action). Writable only makes sense for a disk; the other mode is offered
    /// when the file could be presented either way.
    fn image_options(&self, name: &str) -> Vec<(String, ImageOption)> {
        let Some(img) = self.images.iter().find(|i| i.name == name) else { return Vec::new() };
        let mut v = Vec::new();
        let other = if img.mode == Mode::Disk { Mode::Cdrom } else { Mode::Disk };
        v.push((self.t(Str::OptMountRo), ImageOption::Mount(img.mode, false)));
        if img.mode == Mode::Disk {
            v.push((self.t(Str::OptMountRw), ImageOption::Mount(Mode::Disk, true)));
        }
        let label = if other == Mode::Cdrom { Str::OptAsCdrom } else { Str::OptAsDisk };
        v.push((self.t(label), ImageOption::Mount(other, false)));
        if self.settings.default_image == name {
            v.push((self.t(Str::OptClearDefault), ImageOption::ClearDefault));
        } else {
            v.push((self.t(Str::OptSetDefault), ImageOption::SetDefault));
        }
        v.push((self.t(Str::OptDelete), ImageOption::Delete));
        v
    }

    fn key_image_options(&mut self, key: Key, name: String, sel: usize) {
        let opts = self.image_options(&name);
        if let Some(n) = Self::nav(key, sel, opts.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Enter => match opts.get(sel).map(|o| o.1) {
                Some(ImageOption::Mount(mode, rw)) => self.request(Action::Mount { image: Some(name), mode: Some(mode), rw }),
                Some(ImageOption::SetDefault) => {
                    self.settings.default_image = name;
                    self.save_settings();
                    self.say(&self.t(Str::ToastDefaultSet), false);
                }
                Some(ImageOption::ClearDefault) => {
                    self.settings.default_image.clear();
                    self.save_settings();
                    self.say(&self.t(Str::ToastDefaultOff), false);
                }
                Some(ImageOption::Delete) => self.stack.push(Screen::Confirm(Confirm::Delete(name))),
                None => {}
            },
            _ => {}
        }
    }

    fn key_categories(&mut self, key: Key, sel: usize) {
        if let Some(n) = Self::nav(key, sel, self.catalog.categories.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Enter => {
                if let Some(c) = self.catalog.categories.get(sel) {
                    self.stack.push(Screen::CatalogList { cat: c.id.clone(), sel: 0 });
                }
            }
            _ => {}
        }
    }

    fn catalog_entries<'a>(&'a self, cat: &'a str) -> Vec<&'a Entry> {
        self.catalog.in_category(cat).collect()
    }

    fn key_catalog_list(&mut self, key: Key, cat: String, sel: usize) {
        let ids: Vec<String> = self.catalog_entries(&cat).iter().map(|e| e.id.clone()).collect();
        if let Some(n) = Self::nav(key, sel, ids.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Enter => {
                if let Some(id) = ids.get(sel) {
                    self.stack.push(Screen::CatalogDetail(id.clone()));
                }
            }
            _ => {}
        }
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.catalog.entries.iter().find(|e| e.id == id)
    }

    fn key_detail(&mut self, key: Key, id: String) {
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Enter | Key::Char('a') | Key::Char('A') => {
                let Some(entry) = self.entry(&id).cloned() else { return };
                let to_list = !matches!(key, Key::Enter);
                let r = if to_list { self.downloads.add_to_list(&entry) } else { self.downloads.start(&entry) };
                match r {
                    Ok(()) => {
                        self.say(&self.t(if to_list { Str::ToastAddedToList } else { Str::ToastDownloadStarted }), false);
                        self.stack.pop(); // back to the catalog: the download goes on in the background
                    }
                    Err(e) => {
                        let msg = if e.contains("space") { self.t(Str::NoSpace) } else { e };
                        self.say(&msg, true);
                    }
                }
            }
            _ => {}
        }
    }

    fn key_downloads(&mut self, key: Key, sel: usize) {
        let list = self.downloads.list();
        if let Some(n) = Self::nav(key, sel, list.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Char('m') | Key::Char('M') => {
                self.settings.music = !self.settings.music;
                self.save_settings();
            }
            Key::Char('s') | Key::Char('S') => {
                let n = self.downloads.start_list();
                let busy = self.downloads.any_active();
                let (text, warn) = match (n, busy) {
                    (0, true) => (Str::ToastAlreadyRunning, false),
                    (0, false) => (Str::ToastListEmpty, true),
                    _ => (Str::ToastListStarted, false),
                };
                self.say(&self.t(text), warn);
            }
            // Enter: stop what runs or waits, go on with what failed or was interrupted, clear what is done.
            Key::Enter => {
                if let Some(d) = list.get(sel) {
                    match d.state {
                        DlState::Error | DlState::Interrupted => self.downloads.resume(&d.id),
                        DlState::Done => self.downloads.dismiss(&d.id),
                        _ => self.downloads.cancel(&d.id),
                    }
                    self.last_images = None;
                }
            }
            // H: the whole error of a failed download (the row only has room for a word).
            Key::Char('h') | Key::Char('H') => {
                if let Some(d) = list.get(sel).filter(|d| d.state == DlState::Error) {
                    let text = if d.error.is_empty() { self.t(Str::DlError) } else { d.error.clone() };
                    self.stack.push(Screen::Message { title: d.name.clone(), text });
                }
            }
            // D: drop a failed or interrupted download and its partial file.
            Key::Char('d') | Key::Char('D') | Key::Delete => {
                if let Some(d) = list.get(sel) {
                    match d.state {
                        DlState::Done => self.downloads.dismiss(&d.id),
                        _ => self.downloads.cancel(&d.id),
                    }
                    self.last_images = None;
                }
            }
            _ => {}
        }
    }

    fn key_status(&mut self, key: Key) {
        let mounted = self.status.mounted.is_some();
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Char('u') | Key::Char('U') | Key::Enter if mounted => self.stack.push(Screen::Confirm(Confirm::Unmount)),
            Key::Char('k') | Key::Char('K') if mounted && gadget::auto_unmount_in(&self.status).is_some() => self.request(Action::Keep),
            Key::Char('t') | Key::Char('T') => self.status_view = self.status_view.next(),
            Key::Char('h') | Key::Char('H') => self.open_demo(),
            _ => {}
        }
    }

    /// A short message goes in the footer; a long one gets its own screen, since the footer cannot scroll.
    fn report(&mut self, msg: &str) {
        if msg.chars().count() <= 34 {
            self.say(msg, true);
        } else {
            self.stack.push(Screen::Message { title: self.t(Str::ErrorTitle), text: msg.to_owned() });
            self.dirty = true;
        }
    }

    fn show_sandbox(&mut self) {
        self.stack.push(Screen::Message { title: self.t(Str::SandboxTitle), text: self.t(Str::SandboxBody) });
        self.dirty = true;
    }

    fn open_demo(&mut self) {
        self.demo_base = 0.0;
        self.demo_started = Instant::now();
        self.stack.push(Screen::Demo);
    }

    /// Seconds into the demo loop.
    fn demo_time(&self, now: Instant) -> f32 {
        (self.demo_base + self.elapsed(now, self.demo_started)).rem_euclid(demo::LENGTH)
    }

    /// Seconds since `since`, or 0 while the clock is frozen.
    fn elapsed(&self, now: Instant, since: Instant) -> f32 {
        if self.frozen { 0.0 } else { now.duration_since(since).as_secs_f32() }
    }

    fn key_demo(&mut self, key: Key, now: Instant) {
        match key {
            Key::Esc => self.back(),
            Key::Left | Key::Right => {
                // Jump to another scene; the music is started again at the same point so they stay together.
                let target = demo::jump(self.demo_time(now), if key == Key::Right { 1 } else { -1 });
                self.demo_base = target;
                self.demo_started = now;
                self.music_wanted = None;
            }
            Key::Char('m') | Key::Char('M') => {
                self.settings.music = !self.settings.music;
                self.save_settings();
            }
            Key::Char('t') | Key::Char('T') => self.stack.push(Screen::Help(HelpKind::Connect)),
            _ => {}
        }
    }

    fn demo_text(&self) -> DemoText {
        let t = |s| self.t(s);
        DemoText {
            big: "ZEROMOUNT".into(),
            sub: t(Str::DemoSub),
            tagline: t(Str::DemoTagline),
            steps: [(t(Str::DemoS1T), t(Str::DemoS1B)), (t(Str::DemoS2T), t(Str::DemoS2B)), (t(Str::DemoS3T), t(Str::DemoS3B))],
            scroller: t(Str::DemoScroller),
            summary: t(Str::DemoSummary),
            hints: t(Str::DemoHints),
            host: "HOST".into(),
            slave: "SLAVE".into(),
            reminder: t(Str::DemoReminder),
            boot_menu: [t(Str::DemoBoot1), t(Str::DemoBoot2), t(Str::DemoBoot3)],
        }
    }

    /// Jumps the demo clock (for screenshots and benchmarks).
    pub fn set_demo_time(&mut self, secs: f32) {
        self.demo_base = secs;
        self.demo_started = Instant::now();
    }

    fn key_confirm(&mut self, key: Key, c: Confirm) {
        match key {
            Key::Esc | Key::Left | Key::Char('n') | Key::Char('N') => {
                self.stack.pop();
            }
            Key::Enter | Key::Char('y') | Key::Char('Y') | Key::Char('o') | Key::Char('O') => {
                self.stack.pop();
                match c {
                    Confirm::Unmount => self.request(Action::Unmount),
                    Confirm::Erase => self.request(Action::DriveCreate),
                    Confirm::Delete(name) => {
                        match images::resolve(&self.dirs.images(), &name).and_then(|p| std::fs::remove_file(p).map_err(|e| e.to_string())) {
                            Ok(()) => {
                                if self.settings.default_image == name {
                                    self.settings.default_image.clear();
                                    self.save_settings();
                                }
                                self.last_images = None;
                                self.refresh(Instant::now());
                                if matches!(self.top(), Screen::ImageOptions { .. }) {
                                    self.stack.pop();
                                }
                                self.say(&self.t(Str::ToastDeleted), false);
                            }
                            Err(e) => self.say(&e, true),
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn key_password(&mut self, key: Key, mut typed: String) {
        match key {
            Key::Esc => {
                typed.zeroize();
                self.pending = None;
                self.stack.pop();
            }
            Key::Backspace => {
                typed.pop();
                self.set_typed(typed, false);
            }
            Key::Char(c) => {
                typed.push(c);
                self.set_typed(typed, false);
            }
            Key::Enter => {
                let Some(action) = self.pending.take() else { return self.back() };
                let mut pw = typed.clone();
                // The password is remembered only once the helper accepted it.
                self.password = Some(Secret(typed));
                self.set_typed(String::new(), false);
                self.start_job(&mut pw, action, true);
            }
            _ => {}
        }
    }

    fn set_typed(&mut self, t: String, err: bool) {
        if let Some(Screen::Password { typed, error }) = self.stack.last_mut() {
            *typed = t;
            *error = err;
        }
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(&self.dirs) {
            self.say(&e.to_string(), true);
        }
    }

    fn key_settings(&mut self, key: Key, sel: usize, _now: Instant) {
        if let Some(n) = Self::nav(key, sel, SETTING_ITEMS.len()) {
            return self.set_sel(n);
        }
        match key {
            Key::Esc | Key::Left => self.back(),
            Key::Char('h') | Key::Char('H') => self.stack.push(Screen::Help(HelpKind::Setting(sel))),
            Key::Enter | Key::Right => self.change_setting(SETTING_ITEMS[sel]),
            _ => {}
        }
    }

    fn change_setting(&mut self, item: SettingItem) {
        let s = &mut self.settings;
        match item {
            SettingItem::AutoUnmount => s.auto_unmount_minutes = config::cycle(&AUTO_UNMOUNT_CHOICES, s.auto_unmount_minutes),
            SettingItem::Writable => s.default_writable = !s.default_writable,
            SettingItem::DefaultImage => {
                if s.default_image.is_empty() {
                    self.say(&self.t(Str::ToastPickDefault), false);
                } else {
                    s.default_image.clear();
                    self.say(&self.t(Str::ToastDefaultOff), false);
                }
            }
            SettingItem::FilesDrive => {
                s.files_drive = !s.files_drive;
                let create = s.files_drive && self.drive.is_none();
                self.save_settings();
                self.request(if create { Action::DriveCreate } else { Action::Sync });
                return;
            }
            SettingItem::Format => s.files_drive_format = s.files_drive_format.next(),
            SettingItem::Size => s.files_drive_size_mb = config::cycle(&DRIVE_SIZE_CHOICES, s.files_drive_size_mb),
            SettingItem::Erase => return self.stack.push(Screen::Confirm(Confirm::Erase)),
            SettingItem::Music => s.music = !s.music,
            SettingItem::Language => {
                self.lang = self.lang.next();
                s.language = self.lang.code().into();
            }
            SettingItem::About => return self.stack.push(Screen::About),
        }
        self.save_settings();
    }

    // ---- views ----------------------------------------------------------------------------------------

    fn connection_summary(&self) -> (String, Rgb) {
        let st = &self.status;
        let l = self.lang;
        if st.mounted.as_ref().is_some_and(|m| m.ejected) {
            return (tr(l, Str::SumEjected).into(), OK);
        }
        match st.udc_state.as_str() {
            "configured" => (tr(l, Str::SumConnected).into(), OK),
            "suspended" => (tr(l, Str::SumIdle).into(), OK),
            _ => (tr(l, Str::SumNotPlugged).into(), WARN),
        }
    }

    fn home_items(&self) -> Vec<(HomeItem, Row)> {
        let t = |s| self.t(s);
        let mut v = Vec::new();
        if self.status.mounted.is_some() {
            v.push((HomeItem::Unmount, Row::new(t(Str::Unmount), "")));
            v.push((HomeItem::Status, Row::new(t(Str::ConnectionStatus), "")));
        }
        v.push((HomeItem::Images, Row::new(t(Str::MyImages), self.images.len().to_string())));
        v.push((HomeItem::Catalog, Row::new(t(Str::DownloadImages), "")));
        if self.status.mounted.is_none() && self.settings.files_drive {
            v.push((HomeItem::FilesOnly, Row::new(t(Str::FilesOnly), "")));
        }
        let dl = self.downloads.list();
        if !dl.is_empty() {
            let active: Vec<_> = dl.iter().filter(|d| d.state.active()).collect();
            let listed = dl.iter().filter(|d| d.state == DlState::Listed).count();
            let interrupted = dl.iter().filter(|d| d.state == DlState::Interrupted).count();
            let row = match active.first() {
                Some(d) if d.note.is_empty() => Row::new(t(Str::Downloads), self.download_label(d.received, d.total, d.speed, d.state)).colored(ACCENT),
                Some(_) => Row::new(t(Str::Downloads), t(Str::DlWaitingNetwork)).colored(WARN),
                None if interrupted > 0 => Row::new(t(Str::Downloads), format!("{interrupted} {}", t(Str::DlInterrupted))).colored(WARN),
                None if listed > 0 => Row::new(t(Str::Downloads), format!("{listed} {}", t(Str::InList))).colored(PRIMARY),
                None => Row::new(t(Str::Downloads), format!("{} {}", dl.len(), t(Str::Finished))),
            };
            v.push((HomeItem::Downloads, row));
        }
        v.push((HomeItem::Settings, Row::new(t(Str::Settings), "")));
        v.push((HomeItem::Help, Row::new(t(Str::HowToConnect), "")));
        v
    }

    fn download_label(&self, received: u64, total: u64, speed: u64, state: DlState) -> String {
        match state {
            // One decimal under 10 %: a 6 GB image takes minutes to move a whole percent. The speed shows it is moving.
            DlState::Downloading => {
                let pct = received as f64 * 100.0 / total.max(1) as f64;
                let pct = if pct < 10.0 { format!("{pct:.1}%") } else { format!("{pct:.0}%") };
                if speed > 0 { format!("{pct}  {}/s", zeromount_core::images::human_size(speed)) } else { pct }
            }
            DlState::Listed => self.t(Str::DlListed),
            DlState::Queued => self.t(Str::DlQueued),
            DlState::Verifying => self.t(Str::DlVerifying),
            DlState::Unpacking => self.t(Str::DlUnpacking),
            DlState::Done => self.t(Str::DlDone),
            DlState::Error => self.t(Str::DlError),
            DlState::Interrupted => self.t(Str::DlInterrupted),
        }
    }

    fn hint(&self, key: &str, label: Str) -> (String, String) {
        (key.to_string(), self.t(label))
    }

    fn nav_hints(&self, select: Str) -> Vec<(String, String)> {
        vec![self.hint("F/X", Str::LMove), self.hint("Enter", select), self.hint("Esc", Str::LBack)]
    }

    fn status_body(&self) -> StatusBody {
        let l = self.lang;
        let st = &self.status;
        let Some(m) = &st.mounted else {
            return StatusBody { name: self.t(Str::NothingIsMounted), sub: String::new(), headline: String::new(), headline_color: DIM, text: String::new(), arrow_left: None, note: None };
        };
        let kind = if m.mode == Mode::Cdrom { Str::KindCdrom } else { Str::KindDisk };
        let mut access = tr(l, if m.writable || m.path.is_empty() { Str::Writable } else { Str::ReadOnly }).to_string();
        if m.files_drive && !m.path.is_empty() {
            access = format!("{access} · {}", tr(l, Str::WithFilesDrive));
        }
        let (headline, color, text, arrow) = if m.ejected {
            (Str::EjectedTitle, OK, Str::EjectedBody, None)
        } else if st.udc_state == "configured" {
            (Str::ConnectedTitle, OK, Str::ConnectedBody, None)
        } else if st.udc_state == "suspended" {
            (Str::IdleTitle, OK, Str::IdleBody, None)
        } else {
            (Str::PlugTitle, ACCENT, Str::PlugBody, Some(false))
        };
        let note = match gadget::auto_unmount_in(st) {
            Some(s) => Some((format!("{} {}", tr(l, Str::UnmountsIn), time_left(s)), ACCENT)),
            None if st.timer_off => Some((self.t(Str::TimerOff), DIM)),
            None => None,
        };
        StatusBody {
            name: mounted_name(m, l),
            sub: format!("{} · {access}", tr(l, kind)),
            headline: tr(l, headline).into(),
            headline_color: color,
            text: tr(l, text).into(),
            arrow_left: arrow.filter(|_| self.blink_on),
            note,
        }
    }

    /// The live "USB drive" page: what the USB controller reports, acted out.
    fn live_view(&self, now: Instant) -> LiveView {
        let (st, l) = (&self.status, self.lang);
        let Some(m) = &st.mounted else { return LiveView::default() };
        let state = if m.ejected {
            LiveState::Ejected
        } else {
            match st.udc_state.as_str() {
                "configured" => LiveState::Connected,
                "suspended" => LiveState::Idle,
                _ => LiveState::NotPlugged,
            }
        };
        let body = self.status_body();
        let (screen_title, screen_sub) = match state {
            LiveState::Connected => (mounted_name(m, l), body.sub.split(" · ").next().unwrap_or("").to_string()),
            LiveState::NotPlugged => (tr(l, Str::LiveNoSignal).to_string(), tr(l, Str::LiveNoSignalSub).to_string()),
            LiveState::Idle => (tr(l, Str::LiveIdle).to_string(), tr(l, Str::LiveIdleSub).to_string()),
            LiveState::Ejected => (tr(l, Str::LiveEjected).to_string(), tr(l, Str::LiveEjectedSub).to_string()),
        };
        let timer = gadget::auto_unmount_in(st).map(|secs| {
            let total = (st.auto_minutes.max(1) as f32) * 60.0;
            (format!("{} {}", tr(l, Str::UnmountsIn), time_left(secs)), secs as f32 / total)
        });
        let keys = format!(
            "U {}   {}T {}   H {}   Esc {}",
            tr(l, Str::LUnmount),
            if timer.is_some() { format!("K {}   ", tr(l, Str::LStopTimer)) } else { String::new() },
            tr(l, Str::LActivity),
            tr(l, Str::LHelp),
            tr(l, Str::LBack)
        );
        LiveView {
            t: self.demo_base + self.elapsed(now, self.started),
            state,
            title: tr(l, Str::UsbDrive).to_uppercase(),
            name: mounted_name(m, l),
            detail: body.sub,
            state_label: self.connection_summary().0,
            screen_title,
            screen_sub,
            timer,
            keys,
        }
    }

    /// Takes a sample of the image's read speed a few times a second while something is mounted.
    fn sample_meter(&mut self, now: Instant) {
        if self.demo {
            return;
        }
        let Some(m) = &self.status.mounted else {
            self.meter = None;
            return;
        };
        let path = if m.path.is_empty() { self.dirs.files_drive().display().to_string() } else { m.path.clone() };
        if self.meter.as_ref().is_none_or(|(p, _)| *p != path) {
            self.meter = Some((path.clone(), Meter::new(std::path::Path::new(&path), METER_SAMPLES)));
        }
        if now.duration_since(self.last_meter) >= METER_EVERY {
            self.last_meter = now;
            let secs = now.duration_since(self.started).as_secs_f64();
            if let Some((_, meter)) = &mut self.meter {
                meter.sample(secs);
            }
            if matches!(self.top(), Screen::Status) && self.status_view == StatusView::Scope {
                self.dirty = true;
            }
        }
    }

    /// The disk-activity page: the read speed of the presented image, as an oscilloscope.
    fn activity_view(&self) -> ActivityView {
        let (st, l) = (&self.status, self.lang);
        let Some(m) = &st.mounted else { return ActivityView::default() };
        let (state_label, state_color) = self.connection_summary();
        let timer = self.unmount_timer();
        let (history, max, rate, available) = match &self.meter {
            Some((_, meter)) if meter.available() => {
                let max = activity::nice_max(meter.peak());
                let latest = meter.latest();
                (meter.history(), max, if latest < 0.05 { "0 MB/s".to_string() } else { format!("{latest:.1} MB/s") }, true)
            }
            _ => (Vec::new(), 1.0, String::new(), false),
        };
        let keys = format!(
            "U {}   {}T {}   H {}   Esc {}",
            tr(l, Str::LUnmount),
            if timer.is_some() { format!("K {}   ", tr(l, Str::LStopTimer)) } else { String::new() },
            tr(l, Str::LTextVersion),
            tr(l, Str::LHelp),
            tr(l, Str::LBack)
        );
        ActivityView {
            title: tr(l, Str::UsbDrive).to_uppercase(),
            name: mounted_name(m, l),
            detail: self.status_body().sub,
            state_label,
            state_color,
            heading: tr(l, Str::ActHeading).to_string(),
            history,
            max,
            rate_label: rate,
            max_label: format!("max {max} MB/s"),
            note: tr(l, Str::ActNone).to_string(),
            keys,
            available,
            timer,
        }
    }

    /// The auto-unmount countdown: its label and the fraction of the time that is left.
    fn unmount_timer(&self) -> Option<(String, f32)> {
        let (st, l) = (&self.status, self.lang);
        gadget::auto_unmount_in(st).map(|secs| {
            let total = (st.auto_minutes.max(1) as f32) * 60.0;
            (format!("{} {}", tr(l, Str::UnmountsIn), time_left(secs)), secs as f32 / total)
        })
    }

    fn setting_row(&self, item: SettingItem) -> Row {
        let (s, l) = (&self.settings, self.lang);
        let t = |x| tr(l, x).to_string();
        match item {
            SettingItem::AutoUnmount => Row::new(t(Str::SAutoUnmount), minutes_label(s.auto_unmount_minutes, l)),
            SettingItem::Writable => Row::new(t(Str::SWritable), t(if s.default_writable { Str::Writable } else { Str::ReadOnly })),
            SettingItem::DefaultImage => Row::new(t(Str::SDefaultImage), if s.default_image.is_empty() { t(Str::None_) } else { s.default_image.clone() }),
            SettingItem::FilesDrive => Row::new(t(Str::SFilesDrive), t(if s.files_drive { Str::On } else { Str::Off })),
            SettingItem::Format => Row::new(t(Str::SFormat), s.files_drive_format.label()),
            SettingItem::Size => Row::new(t(Str::SSize), mb_label(s.files_drive_size_mb as u64)),
            SettingItem::Erase => match &self.drive {
                None => Row::new(t(Str::SErase), t(Str::NotCreated)),
                Some(d) => {
                    let actual = format!("{} {}", d.format.label(), mb_label(d.size_mb));
                    if (d.format, d.size_mb) == (s.files_drive_format, s.files_drive_size_mb as u64) {
                        Row::new(t(Str::SErase), actual)
                    } else {
                        Row::new(t(Str::SErase), actual).colored(WARN)
                    }
                }
            },
            SettingItem::Music => Row::new(t(Str::SMusic), t(if s.music { Str::On } else { Str::Off })),
            SettingItem::Language => Row::new(t(Str::SLanguage), match l { Lang::Fr => "Français", Lang::En => "English" }),
            SettingItem::About => Row::new(t(Str::SAbout), VERSION),
        }
    }

    fn setting_help(&self, i: usize) -> (String, String) {
        let row = self.setting_row(SETTING_ITEMS[i]);
        let h = match SETTING_ITEMS[i] {
            SettingItem::AutoUnmount => Str::HAutoUnmount,
            SettingItem::Writable => Str::HWritable,
            SettingItem::DefaultImage => Str::HDefaultImage,
            SettingItem::FilesDrive => Str::HFilesDrive,
            SettingItem::Format => Str::HFormat,
            SettingItem::Size => Str::HSize,
            SettingItem::Erase => Str::HErase,
            SettingItem::Music => Str::HMusic,
            SettingItem::Language => Str::HLanguage,
            SettingItem::About => Str::AboutProject,
        };
        (row.label, self.t(h))
    }

    pub fn view(&self, now: Instant) -> View {
        let l = self.lang;
        let t = |s| tr(l, s).to_string();
        let banner = self.banner.as_ref().filter(|b| now.duration_since(b.2) < BANNER).map(|b| (b.0.clone(), b.1));
        let running = self.job.is_some();
        let banner = if running { Some((t(Str::Working), false)) } else { banner };
        let mut v = View {
            title: "ZeroMount".into(),
            right: String::new(),
            right_color: DIM,
            dot: if self.status.mounted.is_some() { OK } else { DIM },
            hints: Vec::new(),
            banner,
            body: Body::Text(Vec::new()),
            raster: None,
            activity: None,
        };
        if !matches!(self.top(), Screen::Downloads(_)) {
            if let Some(d) = self.downloads.list().into_iter().find(|d| d.state.active()) {
                let fraction = if d.state == DlState::Downloading { d.received as f32 / d.total.max(1) as f32 } else { 1.0 };
                v.activity = Some((format!("{}%", (fraction * 100.0) as u32), fraction));
            }
        }
        match self.top() {
            Screen::Home(sel) => {
                let items = self.home_items();
                v.right = self.free.map(|f| format!("{} {}", human_size(f), t(Str::Free))).unwrap_or_default();
                let banner = match &self.status.mounted {
                    Some(m) => {
                        let mut tag = t(Str::MountedTag);
                        if m.files_drive && !m.path.is_empty() {
                            tag += &t(Str::PlusFiles);
                        }
                        if let Some(s) = gadget::auto_unmount_in(&self.status) {
                            tag += &format!(" · {} {}", time_left(s), t(Str::Left));
                        }
                        let (right, right_color) = self.connection_summary();
                        HomeBanner { mounted: true, tag, right, right_color, name: mounted_name(m, l), warning: None }
                    }
                    None => HomeBanner {
                        mounted: false,
                        tag: t(Str::NothingMounted),
                        right: String::new(),
                        right_color: DIM,
                        name: t(Str::ChooseImage),
                        warning: self.sandboxed.then(|| t(Str::SandboxWarning)),
                    },
                };
                v.hints = if self.status.mounted.is_some() {
                    vec![self.hint("F/X", Str::LMove), self.hint("Enter", Str::LSelect), self.hint("U", Str::LUnmount), self.hint("Esc", Str::LExit)]
                } else {
                    vec![self.hint("F/X", Str::LMove), self.hint("Enter", Str::LSelect), self.hint("H", Str::LHelp), self.hint("Esc", Str::LExit)]
                };
                v.body = Body::Home { banner, rows: items.into_iter().map(|x| x.1).collect(), selected: *sel };
            }
            Screen::Images(sel) => {
                v.title = t(Str::MyImages);
                v.right = self.images.len().to_string();
                v.hints = vec![self.hint("F/X", Str::LMove), self.hint("Enter", Str::LOptions), self.hint("D", Str::LDelete), self.hint("Esc", Str::LBack)];
                let rows = self.images.iter().map(|i| {
                    let tag = if i.mode == Mode::Cdrom { "CD" } else { "USB" };
                    Row::new(i.name.clone(), format!("{tag} · {}", human_size(i.size)))
                });
                v.body = Body::List { rows: rows.collect(), selected: *sel, empty: t(Str::NoImages) };
            }
            Screen::ImageOptions { name, sel } => {
                v.title = base_name(name);
                v.hints = self.nav_hints(Str::LSelect);
                let rows = self.image_options(name).into_iter().map(|(label, _)| Row::new(label, "")).collect();
                v.body = Body::List { rows, selected: *sel, empty: String::new() };
            }
            Screen::Categories(sel) => {
                v.title = t(Str::Categories);
                v.hints = self.nav_hints(Str::LSelect);
                let rows = self.catalog.categories.iter().map(|c| Row::new(c.name.clone(), self.catalog.in_category(&c.id).count().to_string())).collect();
                v.body = Body::List { rows, selected: *sel, empty: String::new() };
            }
            Screen::CatalogList { cat, sel } => {
                v.title = self.catalog.categories.iter().find(|c| &c.id == cat).map(|c| c.name.clone()).unwrap_or_default();
                v.hints = self.nav_hints(Str::LSelect);
                let rows = self
                    .catalog_entries(cat)
                    .into_iter()
                    .map(|e| {
                        let label = if e.version.is_empty() { e.name.clone() } else { format!("{} {}", e.name, e.version) };
                        let file = e.final_filename();
                        if self.verified.contains(&file) {
                            Row::new(label, t(Str::Verified)).colored(OK)
                        } else if self.images.iter().any(|i| i.name == file) || self.dirs.images().join(&file).exists() {
                            Row::new(label, t(Str::Installed)).colored(OK)
                        } else {
                            Row::new(label, human_size(e.size))
                        }
                    })
                    .collect();
                v.body = Body::List { rows, selected: *sel, empty: String::new() };
            }
            Screen::CatalogDetail(id) => {
                let Some(e) = self.entry(id) else { return v };
                v.title = e.name.clone();
                v.right = e.version.clone();
                v.hints = vec![self.hint("Enter", Str::DoDownload), self.hint("A", Str::LAddList), self.hint("Esc", Str::LBack)];
                let who = if e.description.is_empty() { e.publisher.clone() } else { e.description.clone() };
                let mut paras = vec![Para::new(who, 10, TEXT).lines(3)];
                paras.push(Para::new(format!("{}: {} · {}", t(Str::CatalogSize), human_size(e.size), e.arch), 10, DIM));
                paras.push(Para::new(format!("{}: {}…", t(Str::CatalogSha), &e.sha256[..24]), 9, DIM));
                if e.mode == EntryMode::File {
                    paras.push(Para::new(t(Str::ForTransfer), 9, WARN).lines(2));
                }
                v.body = Body::Text(paras);
            }
            Screen::Downloads(sel) => {
                v.title = t(Str::Downloads);
                v.raster = Some(self.demo_base + self.elapsed(now, self.started));
                let list = self.downloads.list();
                // What Enter does depends on the selected entry.
                let enter = match list.get(*sel).map(|d| d.state) {
                    Some(DlState::Error | DlState::Interrupted) => Str::LResume,
                    Some(DlState::Done) => Str::LDismiss,
                    _ => Str::LCancel,
                };
                v.hints = vec![self.hint("S", Str::LStartList), self.hint("Enter", enter), self.hint("M", Str::LMusic), self.hint("Esc", Str::LBack)];
                let rows = list
                    .into_iter()
                    .map(|d| {
                        let waiting = d.state.active() && !d.note.is_empty();
                        let value = match d.state {
                            DlState::Error => format!("{} (H)", self.t(Str::DlError)),
                            _ if waiting => self.t(Str::DlWaitingNetwork),
                            _ => self.download_label(d.received, d.total, d.speed, d.state),
                        };
                        let mut r = Row::new(d.name.clone(), value);
                        if d.state == DlState::Error {
                            r = r.colored(ERROR);
                        } else if d.state == DlState::Interrupted || waiting {
                            r = r.colored(WARN);
                        } else if d.state == DlState::Done {
                            r = r.colored(OK);
                        }
                        if matches!(d.state, DlState::Downloading | DlState::Verifying | DlState::Unpacking) && !waiting {
                            r.progress = Some(d.received as f32 / d.total.max(1) as f32);
                        }
                        r
                    })
                    .collect();
                v.body = Body::List { rows, selected: *sel, empty: t(Str::NoDownloads) };
            }
            Screen::Settings(sel) => {
                v.title = t(Str::Settings);
                v.hints = vec![self.hint("F/X", Str::LMove), self.hint("Enter", Str::LChange), self.hint("H", Str::LHelp), self.hint("Esc", Str::LBack)];
                let rows = SETTING_ITEMS.iter().map(|i| self.setting_row(*i)).collect();
                v.body = Body::List { rows, selected: *sel, empty: String::new() };
            }
            Screen::Status => {
                v.title = t(Str::UsbDrive);
                let (right, c) = self.connection_summary();
                if self.status.mounted.is_some() {
                    v.right = right;
                    v.right_color = c;
                }
                v.hints = match (&self.status.mounted, gadget::auto_unmount_in(&self.status)) {
                    (None, _) => vec![self.hint("Esc", Str::LBack)],
                    (Some(_), Some(_)) => vec![self.hint("U", Str::LUnmount), self.hint("K", Str::LStopTimer), self.hint("T", Str::LLiveVersion), self.hint("Esc", Str::LBack)],
                    (Some(_), None) => vec![self.hint("U", Str::LUnmount), self.hint("T", Str::LLiveVersion), self.hint("H", Str::LHelp), self.hint("Esc", Str::LBack)],
                };
                v.body = match (self.status.mounted.is_some(), self.status_view) {
                    (true, StatusView::Live) => Body::Live(Box::new(self.live_view(now))),
                    (true, StatusView::Scope) => Body::Activity(Box::new(self.activity_view())),
                    _ => Body::Status(self.status_body()),
                };
            }
            Screen::Demo => {
                v.body = Body::Demo(Box::new(DemoView { t: self.demo_time(now), text: self.demo_text() }));
            }
            Screen::Message { title, text } => {
                v.title = title.clone();
                v.hints = vec![self.hint("Esc", Str::LBack)];
                v.body = Body::Text(vec![Para::new(text.clone(), 10, TEXT).lines(9)]);
            }
            Screen::Help(kind) => {
                v.hints = vec![self.hint("Esc", Str::LBack)];
                match kind {
                    HelpKind::Connect => {
                        v.title = t(Str::HelpTitle);
                        let paras = vec![Para::new(t(Str::HelpSwitch), 9, TEXT).lines(4), Para::new(t(Str::HelpPort), 9, TEXT).lines(2), Para::new(t(Str::HelpBoot), 9, DIM).lines(2)];
                        v.body = Body::Text(paras);
                    }
                    HelpKind::Setting(i) => {
                        let (title, text) = self.setting_help(*i);
                        v.title = title;
                        v.body = Body::Text(vec![Para::new(text, 10, TEXT).lines(8)]);
                    }
                }
            }
            Screen::About => {
                v.title = t(Str::SAbout);
                v.hints = vec![self.hint("Esc", Str::LBack)];
                v.body = Body::Text(vec![
                    Para::new(format!("ZeroMount {VERSION}"), 12, TEXT).bold(),
                    Para::new(format!("{}: {}", t(Str::AboutImages), self.dirs.images().display()), 10, DIM).lines(2),
                    Para::new(format!("{}: {} · {} images", t(Str::AboutCatalog), self.catalog.updated, self.catalog.entries.len()), 10, DIM),
                    Para::new("github.com/sukoshi1507/zeromount", 10, DIM),
                    Para::new("Inspired by Mountable (s0liton). MIT.", 9, DIM),
                ]);
            }
            Screen::Confirm(c) => {
                v.hints = vec![self.hint("Enter", Str::LConfirm), self.hint("Esc", Str::LCancel)];
                let (title, message) = match c {
                    Confirm::Unmount => (t(Str::AskUnmount), t(Str::AskUnmountBody)),
                    Confirm::Erase => (t(Str::AskErase), t(Str::AskEraseBody)),
                    Confirm::Delete(n) => (t(Str::AskDelete), n.clone()),
                };
                v.body = Body::Dialog { title, message, input: None, status: None };
            }
            Screen::Password { typed, error } => {
                v.hints = vec![self.hint("Enter", Str::LConfirm), self.hint("Esc", Str::LCancel)];
                let status = if *error { Some((t(Str::WrongPassword), ERROR)) } else { running.then(|| (t(Str::Working), PRIMARY)) };
                v.body = Body::Dialog { title: t(Str::PasswordTitle), message: t(Str::PasswordBody), input: Some(typed.chars().count()), status };
                v.banner = None;
            }
        }
        v
    }

    // ---- demo -----------------------------------------------------------------------------------------

    /// Fills the app with sample data and opens `scene`, to render the screens on a machine without a device.
    pub fn demo(&mut self, scene: &str) {
        self.demo = true;
        self.frozen = true;
        let img = |n: &str, size: u64, mode| Image { name: n.into(), path: n.into(), size, mode };
        self.images = vec![img("omarchy-4.5.0-x86.iso", 6_540_910_592, Mode::Disk), img("debian-13-netinst.iso", 700_000_000, Mode::Cdrom), img("rescue/gparted.iso", 480_000_000, Mode::Disk)];
        self.free = Some(14_200_000_000);
        self.drive = Some(DriveInfo { format: DriveFormat::Fat32, size_mb: 1024 });
        self.settings.default_image = "omarchy-4.5.0-x86.iso".into();
        let mounted = |files| Mounted { path: "/home/user/zeromount/images/omarchy-4.5.0-x86.iso".into(), mode: Mode::Disk, writable: false, files_drive: files, ejected: false };
        let st = |mounted: Option<Mounted>, state: &str| Status { udc: Some("fe980000.usb".into()), udc_state: state.into(), mounted_secs: mounted.as_ref().map(|_| 600.0), mounted, auto_minutes: 60, timer_off: false };
        self.status = st(None, "not attached");
        let (screens, status): (Vec<Screen>, Status) = match scene {
            "mounted" => (vec![], st(Some(mounted(true)), "configured")),
            "ejected" => (vec![Screen::Status], st(Some(Mounted { ejected: true, ..mounted(false) }), "configured")),
            "status-text" => {
                self.status_view = StatusView::Text;
                (vec![Screen::Status], st(Some(mounted(false)), "configured"))
            }
            "scope" => {
                // A made-up boot: quiet, a burst of reads as the firmware loads the image, then a steady stream.
                let history: Vec<f32> = (0..METER_SAMPLES)
                    .map(|i| match i {
                        0..=29 => 0.0,
                        30..=44 => 4.0 + 6.0 * ((i as f32) * 1.3).sin().abs(),
                        45..=59 => 0.5,
                        _ => 9.0 + 6.0 * ((i as f32) * 0.45).sin() + 3.0 * ((i as f32) * 1.7).cos(),
                    })
                    .collect();
                self.meter = Some((String::new(), Meter::with_history(history)));
                self.status_view = StatusView::Scope;
                (vec![Screen::Status], st(Some(mounted(false)), "configured"))
            }
            "downloads2" => {
                // A list with every kind of entry: cut off, waiting its turn, in the list, failed, finished.
                let cat = catalog::bundled();
                let pick = |id: &str| cat.entries.iter().find(|e| e.id == id).cloned().expect("a bundled entry");
                activity_demo_jobs(&self.dirs, &[
                    (pick("omarchy-x86"), "downloading", 49_725_440, ""),
                    (pick("omarchy-arm"), "queued", 0, ""),
                    (pick("omarchy-mac"), "listed", 0, ""),
                    (pick("tails"), "error", 40_000_000, "download failed: Could not resolve host"),
                    (pick("super-grub2-disk"), "done", 24_905_728, ""),
                ]);
                (vec![Screen::Downloads(0)], self.status.clone())
            }
            "scope-none" => {
                // A device with no statistics: the scope stays empty and says so.
                self.meter = None;
                self.status_view = StatusView::Scope;
                (vec![Screen::Status], st(Some(mounted(false)), "configured"))
            }
            "plug" => (vec![Screen::Status], st(Some(mounted(false)), "not attached")),
            "idle" => (vec![Screen::Status], st(Some(mounted(false)), "suspended")),
            "connected" => (vec![Screen::Status], st(Some(mounted(true)), "configured")),
            "sandbox-home" => (vec![], self.status.clone()),
            "images" => (vec![Screen::Images(0)], self.status.clone()),
            "options" => (vec![Screen::Images(0), Screen::ImageOptions { name: "omarchy-4.5.0-x86.iso".into(), sel: 0 }], self.status.clone()),
            "categories" => (vec![Screen::Categories(0)], self.status.clone()),
            "catalog" => (vec![Screen::Categories(0), Screen::CatalogList { cat: "omarchy".into(), sel: 0 }], self.status.clone()),
            "detail" => (vec![Screen::CatalogDetail("omarchy-mac".into())], self.status.clone()),
            "settings" => (vec![Screen::Settings(0)], self.status.clone()),
            "downloads" => (vec![Screen::Downloads(0)], self.status.clone()),
            "sandbox" => (vec![Screen::Message { title: tr(self.lang, Str::SandboxTitle).into(), text: tr(self.lang, Str::SandboxBody).into() }], self.status.clone()),
            "error" => (vec![Screen::Message { title: tr(self.lang, Str::ErrorTitle).into(), text: "could not mount: the kernel has no USB gadget support, or dwc2 is not enabled in config.txt (dtoverlay=dwc2)".into() }], self.status.clone()),
            "howto" => (vec![Screen::Demo], st(None, "none")),
            "help" => (vec![Screen::Help(HelpKind::Connect)], st(None, "none")),
            "password" => (vec![Screen::Password { typed: "abcd".into(), error: false }], self.status.clone()),
            "confirm" => (vec![Screen::Confirm(Confirm::Unmount)], st(Some(mounted(false)), "configured")),
            _ => (vec![], self.status.clone()),
        };
        self.status = status;
        self.stack = std::iter::once(Screen::Home(0)).chain(screens).collect();
        self.dirty = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageOption {
    Mount(Mode, bool),
    SetDefault,
    ClearDefault,
    Delete,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t_goes_round_the_three_views() {
        let mut v = StatusView::Live;
        let seen: Vec<StatusView> = (0..4).map(|_| { let cur = v; v = v.next(); cur }).collect();
        assert_eq!(seen, [StatusView::Live, StatusView::Scope, StatusView::Text, StatusView::Live]);
    }

    #[test]
    fn zcfx_stand_for_the_arrows_without_fn() {
        for (k, want) in [('z', Key::Left), ('Z', Key::Left), ('c', Key::Right), ('C', Key::Right), ('f', Key::Up), ('F', Key::Up), ('x', Key::Down), ('X', Key::Down)] {
            assert_eq!(nav_alias(Key::Char(k)), want, "{k}");
        }
        assert_eq!(nav_alias(Key::Char('u')), Key::Char('u'), "other letters are left alone");
        assert_eq!(nav_alias(Key::Enter), Key::Enter);
    }

    #[test]
    fn they_move_the_cursor_but_are_plain_letters_in_the_password_prompt() {
        let t = tempfile::tempdir().unwrap();
        let mut app = App::new(UserDirs::new(t.path()), Sys::default(), Some(Lang::En), None);
        let now = Instant::now();
        assert_eq!(app.stack, [Screen::Home(0)]);
        app.on_key(Key::Char('x'), now); // down
        assert_eq!(app.stack, [Screen::Home(1)], "X moves down");
        app.on_key(Key::Char('f'), now); // up
        assert_eq!(app.stack, [Screen::Home(0)], "F moves up");
        app.stack.push(Screen::Password { typed: String::new(), error: false });
        for c in ['z', 'c', 'F', 'x'] {
            app.on_key(Key::Char(c), now);
        }
        assert_eq!(app.stack.last(), Some(&Screen::Password { typed: "zcFx".into(), error: false }), "typed as letters");
    }

    #[test]
    fn the_trace_keeps_about_thirty_seven_seconds() {
        assert_eq!(METER_SAMPLES as u128 * METER_EVERY.as_millis(), 37_500);
    }
}
