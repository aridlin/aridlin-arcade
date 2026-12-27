use crate::{
    art::*,
    steam::{self, Action, Library},
};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Prefs {
    stars: BTreeSet<u32>,
    unstarred: BTreeSet<u32>,
    hidden: BTreeSet<u32>,
    restored: BTreeSet<u32>,
    avoid: BTreeSet<u32>,
    skip_day: i32,
    skipped: BTreeSet<u32>,
    list: bool,
    sort: usize,
}
impl Prefs {
    fn favourite(&self, lib: &Library, id: u32) -> bool {
        self.stars.contains(&id) || lib.stars.contains(&id) && !self.unstarred.contains(&id)
    }
    fn hidden(&self, lib: &Library, id: u32) -> bool {
        self.hidden.contains(&id) || lib.hidden.contains(&id) && !self.restored.contains(&id)
    }
    fn toggle_hide(&mut self, lib: &Library, id: u32) {
        if self.hidden(lib, id) {
            self.hidden.remove(&id);
            self.restored.insert(id);
        } else {
            self.hidden.insert(id);
            self.restored.remove(&id);
        }
    }
    fn toggle_star(&mut self, lib: &Library, id: u32) {
        if self.favourite(lib, id) {
            self.stars.remove(&id);
            self.unstarred.insert(id);
        } else {
            self.stars.insert(id);
            self.unstarred.remove(&id);
        }
    }

    fn path(account: u32) -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| steam::home().join(".config"))
            .join(format!("aridlin-arcade/{account}.json"))
    }
    fn load(account: u32) -> Self {
        let mut prefs: Self = fs::read(Self::path(account))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        prefs.sort %= 4;
        prefs
    }
    fn save(&self, account: u32) -> std::io::Result<()> {
        let path = Self::path(account);
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(tmp, path)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    Storage,
    Proton,
    Friends,
}
#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Details(usize),
    Remove(usize),
    Overlay,
}
pub struct App {
    lib: Library,
    art: Art,
    page: Page,
    panel: Option<Panel>,
    prefs: Prefs,
    selected: Option<u32>,
    query: String,
    filter: usize,
    disk: usize,
    notice: Option<(String, Instant)>,
    reset: bool,
    refresh: Option<mpsc::Receiver<Library>>,
    rendering: Option<mpsc::Receiver<()>>,
    last_refresh: Instant,
    snapshot: Option<PathBuf>,
    capture_at: Instant,
}
fn size(b: u64) -> String {
    if b < 1048576 {
        return format!("{} KiB", b / 1024);
    }
    if b < 1073741824 {
        return format!("{} MiB", b / 1048576);
    }
    format!("{:.1} GiB", b as f64 / 1073741824.)
}
fn played(m: u64) -> String {
    match m {
        0 => "No playtime".into(),
        1..60 => format!("{m} min"),
        _ => format!("{:.1} hrs", m as f64 / 60.),
    }
}
fn day(ts: u64) -> i32 {
    let secs = ts as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r writes into our own tm and returns null on failure.
    unsafe {
        if libc::localtime_r(&secs, tm.as_mut_ptr()).is_null() {
            return 0;
        }
        let t = tm.assume_init();
        let prev = t.tm_year + 1899;
        prev * 365 + prev / 4 - prev / 100 + prev / 400 + t.tm_yday
    }
}
fn today() -> i32 {
    day(SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs())
}
fn last(ts: u64) -> String {
    if ts == 0 {
        return "Never played".into();
    }
    let days = (today() - day(ts)).max(0);
    match days {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        2..30 => format!("{days} days ago"),
        30..60 => "1 month ago".into(),
        60..365 => format!("{} months ago", days / 30),
        _ => format!("{}d ago", days),
    }
}
const SORTS: [&str; 4] = ["Recent", "Name", "Playtime", "Size"];
fn list_indices(
    lib: &Library,
    prefs: &Prefs,
    page: Page,
    filter: usize,
    disk: usize,
    query: &str,
) -> Vec<usize> {
    let query = query.to_lowercase();
    let now = today();
    let mut nums: Vec<_> = lib
        .games
        .iter()
        .enumerate()
        .filter(|(_, g)| match page {
            Page::Library if g.tool => false,
            Page::Library if filter == 5 => prefs.hidden(lib, g.id),
            Page::Library if prefs.hidden(lib, g.id) => false,
            Page::Library => match filter {
                0 => g.installed(),
                1 => prefs.favourite(lib, g.id),
                2 => g.last > 0,
                3 => {
                    g.installed()
                        && !prefs.avoid.contains(&g.id)
                        && !(prefs.skip_day == now && prefs.skipped.contains(&g.id))
                        && day(g.last) != now
                }
                _ => !g.installed(),
            },
            Page::Storage => g.drive == Some(disk),
            Page::Proton => g.installed() && !g.tool,
            Page::Friends => false,
        })
        .map(|(i, _)| i)
        .collect();
    if page == Page::Library && filter == 2 {
        nums.truncate(20)
    }
    if page == Page::Library && filter == 3 {
        // A daily sample from favourites, recent sessions and the rest of the library.
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut pools: [Vec<usize>; 3] = Default::default();
        for (rank, i) in nums.drain(..).enumerate() {
            let g = &lib.games[i];
            let bucket = if prefs.favourite(lib, g.id) {
                0
            } else if rank < 12 && g.last != 0 {
                1
            } else {
                2
            };
            pools[bucket].push(i);
        }
        for pool in &mut pools {
            pool.sort_by_cached_key(|&i| {
                let mut h = DefaultHasher::new();
                (now, lib.games[i].id).hash(&mut h);
                h.finish()
            });
        }
        while nums.len() < 8 {
            let before = nums.len();
            for pool in &mut pools {
                if let Some(i) = pool.pop() {
                    nums.push(i);
                    if nums.len() == 8 {
                        break;
                    }
                }
            }
            if nums.len() == before {
                break;
            }
        }
    }
    if !query.is_empty() {
        nums.retain(|&i| {
            let g = &lib.games[i];
            g.name.to_lowercase().contains(&query) || g.id.to_string() == query
        });
    }
    if page == Page::Library && matches!(filter, 2 | 3) {
        return nums;
    }
    use std::cmp::Reverse;
    match if page == Page::Storage {
        3
    } else if page == Page::Proton {
        1
    } else {
        prefs.sort
    } {
        1 => nums.sort_by_cached_key(|&i| lib.games[i].name.to_lowercase()),
        2 => nums.sort_by_key(|&i| Reverse(lib.games[i].mins)),
        3 => nums.sort_by_key(|&i| Reverse(lib.games[i].bytes)),
        _ => (),
    }
    nums
}
impl App {
    pub fn new(ctx: &Context, lib: Library, snapshot: Option<PathBuf>) -> Self {
        setup(ctx);
        let prefs = Prefs::load(lib.account);
        let mut app = Self {
            lib,
            prefs,
            art: Art::new(ctx),
            page: Page::Library,
            panel: None,
            selected: None,
            query: String::new(),
            filter: 0,
            disk: 0,
            notice: None,
            reset: false,
            refresh: None,
            rendering: None,
            last_refresh: Instant::now(),
            snapshot,
            capture_at: Instant::now() + Duration::from_secs(3),
        };
        if app.snapshot.is_some() {
            match std::env::var("ARCADE_PREVIEW").unwrap_or_default().as_str() {
                "today" => app.filter = 3,
                "favourites" => app.filter = 1,
                "recent" => app.filter = 2,
                "storage" => app.page = Page::Storage,
                "proton" => app.page = Page::Proton,
                "friends" => app.page = Page::Friends,
                "details" => {
                    app.panel = app
                        .lib
                        .games
                        .iter()
                        .position(|g| g.installed() && !g.tool)
                        .map(Panel::Details)
                }
                _ => (),
            }
        }
        if app.snapshot.is_none() {
            app.fill_cards(ctx);
        }
        app
    }
    fn fill_cards(&mut self, ctx: &Context) {
        if self.snapshot.is_some() || self.rendering.is_some() {
            return;
        }
        if let Some(mut child) = self.lib.render_missing() {
            let (done, rx) = mpsc::channel();
            self.rendering = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = done.send(());
                ctx.request_repaint();
            });
        }
    }
    fn scan(&mut self, ctx: &Context) {
        if self.refresh.is_some() {
            return;
        }
        let (sender, rx) = mpsc::channel();
        self.refresh = Some(rx);
        let ctx = ctx.clone();
        let root = self.lib.root.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Library::scan(root));
            ctx.request_repaint();
        });
    }
    fn say(&mut self, s: impl Into<String>) {
        self.notice = Some((s.into(), Instant::now()));
    }
    fn save(&mut self) {
        if self.prefs.save(self.lib.account).is_err() {
            self.say("Could not save your Arcade preferences")
        }
    }
    fn star(&mut self, id: u32) {
        self.prefs.toggle_star(&self.lib, id);
        self.save();
    }
    fn send(&mut self, act: Action) {
        let msg = match act {
            Action::Play(_) => "Launch requested in Steam",
            Action::Folder(_) => "Opening folder",
            Action::Chat(_) => "Opening Steam chat",
            _ => "Request sent to Steam",
        };
        match act.send(&self.lib.root) {
            Ok(()) => self.say(msg),
            Err(e) => self.say(e),
        }
    }
    fn play(&mut self, i: usize) {
        let g = &self.lib.games[i];
        self.send(if g.installed() {
            Action::Play(g.id)
        } else {
            Action::Install(g.id)
        })
    }
    fn top(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        let y = r.center().y;
        p.image(
            self.art.mast.id(),
            boxat(r.right() - 278., r.top(), 288., r.height()),
            UV,
            Color32::from_white_alpha(70),
        );
        logo(&p, pos2(r.left(), y), 0.92);
        text(
            &p,
            pos2(r.left() + 45., y),
            Align2::LEFT_CENTER,
            "ARIDLIN",
            title(20.),
            PAPER,
        );
        let wide = r.width() > 820.;
        if wide {
            text(
                &p,
                pos2(r.left() + 141., y),
                Align2::LEFT_CENTER,
                "ARCADE",
                title(20.),
                LEAF,
            );
        }
        let start = if wide {
            r.left() + 244.
        } else {
            r.left() + 152.
        };
        let mut x = start;
        for (page, label, k) in [
            (Page::Library, "Library", Icon::Library),
            (Page::Storage, "Storage", Icon::Storage),
            (Page::Proton, "Proton", Icon::Proton),
            (Page::Friends, "Friends", Icon::Friends),
        ] {
            let width = if wide { 117. } else { 103. };
            let t = boxat(x, r.top(), width, r.height());
            let response = hit(ui, t, label);
            let active = page == self.page;
            let col = if active || response.hovered() {
                LEAF
            } else {
                MINT
            };
            if active {
                p.rect_filled(boxat(x + 5., r.bottom() - 3., width - 10., 3.), 0., LEAF);
            }
            icon(&p, t.center() - vec2(34., 0.), k, col);
            text(
                &p,
                t.center() + vec2(13., 0.),
                Align2::CENTER_CENTER,
                label,
                mono(15.),
                col,
            );
            if response.clicked() {
                self.page = page;
                self.query.clear();
                self.reset = true;
            }
            x += width;
        }
        let x = r.right();
        if key(
            ui,
            boxat(x - 86., y - 17., 36., 34.),
            "",
            Some(Icon::Overlay),
            false,
        )
        .on_hover_text("In-game overlay")
        .clicked()
        {
            self.panel = Some(Panel::Overlay)
        }
        if key(
            ui,
            boxat(x - 40., y - 17., 36., 34.),
            "",
            Some(Icon::Refresh),
            false,
        )
        .on_hover_text("Refresh library  ·  F5")
        .clicked()
        {
            self.scan(ui.ctx())
        }
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
    }
    fn footer(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        line(p, r.left_top(), r.right_top(), LINE);
        let y = r.center().y;
        p.image(
            self.art.rule.id(),
            boxat(r.right() - 116., r.top() - 3., 116., 6.),
            UV,
            Color32::WHITE,
        );
        let msg = if self.refresh.is_some() {
            "Refreshing Steam library…".to_string()
        } else if let Some((s, t)) = &self.notice
            && t.elapsed().as_secs() < 5
        {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
            s.clone()
        } else if self.lib.errors > 0 {
            format!(
                "{} unreadable Steam entries   /   F5 to retry",
                self.lib.errors
            )
        } else {
            match self.page {
                Page::Library if self.filter==3=>"Skip for today    /    Manage to stop suggestions    /    Hide to remove from library",
                Page::Library => {
                    "Select to preview    /    Double-click to play    /    Right-click to manage"
                }
                Page::Storage => "Steam handles moves and removal    /    F5 to refresh",
                Page::Proton => "Select a game to inspect compatibility and open its settings",
                Page::Friends => "Cached contacts    /    Open Steam for live status and messages",
            }
            .to_string()
        };
        fit(
            p,
            pos2(r.left(), y),
            &msg,
            mono(12.),
            MINT,
            r.width() - 185.,
        );
        let button = boxat(r.right() - 121., y - 14., 120., 28.);
        let response = hit(ui, button, "downloads");
        let c = if response.hovered() { PAPER } else { LEAF };
        icon(p, button.left_center() + vec2(14., 0.), Icon::Download, c);
        text(
            p,
            button.right_center() - vec2(4., 0.),
            Align2::RIGHT_CENTER,
            "Downloads",
            mono(14.),
            c,
        );
        if response.clicked() {
            self.send(Action::Downloads)
        }
    }
    fn search(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        cut(&p, r, DARK, LINE, 7.);
        icon(&p, r.left_center() + vec2(18., 0.), Icon::Search, MINT);
        let area = r.shrink2(vec2(34., 7.));
        let res = ui.put(
            area,
            TextEdit::singleline(&mut self.query)
                .id(Id::new("search"))
                .hint_text(
                    RichText::new(if self.page == Page::Friends {
                        "Find friends"
                    } else {
                        "Find games"
                    })
                    .color(MINT),
                )
                .font(font("reg", 14.))
                .margin(Margin::ZERO)
                .frame(false)
                .desired_width(area.width()),
        );
        if res.changed() {
            self.reset = true
        }
        if res.has_focus() {
            line(&p, r.left_bottom(), r.right_bottom(), LEAF);
        }
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)) && self.panel.is_none() {
            res.request_focus()
        }
        if !self.query.is_empty() {
            let clear = hit(
                ui,
                boxat(r.right() - 30., r.top(), 30., r.height()),
                "clear",
            );
            icon(&p, clear.rect.center(), Icon::Close, LEAF);
            if clear.clicked() {
                self.query.clear();
                self.reset = true
            }
        }
    }
    fn hero(&mut self, ui: &Ui, r: Rect, i: usize) {
        let p = ui.painter().clone();
        let g = &self.lib.games[i];
        let id = g.id;
        let art = boxat(
            r.left() + r.width() * 0.13,
            r.top(),
            r.width() * 0.87,
            r.height(),
        );
        p.rect_filled(r, 0., INK);
        if !self.art.image(
            &p,
            art,
            g.hero.as_ref().or(g.header.as_ref()).or(g.cover.as_ref()),
            Kind::Hero,
        ) {
            p.image(
                self.art.fold.id(),
                boxat(r.right() - 330., r.top(), 330., r.height()),
                UV,
                Color32::WHITE,
            );
        }
        let x = r.left() + 8.;
        let y = r.center().y;
        let state = if self.filter == 3 {
            "PLAY TODAY"
        } else if self.filter == 5 {
            "HIDDEN"
        } else if g.installed() {
            "INSTALLED"
        } else {
            "HISTORY"
        };
        p.rect_filled(boxat(x, y - 78., 8., 8.), 0., LEAF);
        text(
            &p,
            pos2(x + 18., y - 74.),
            Align2::LEFT_CENTER,
            format!("{state}    /    {}", last(g.last).to_uppercase()),
            mono(12.),
            LEAF,
        );
        let w = r.width() * 0.46;
        let mut n = (r.height() * 0.225).clamp(34., 52.);
        while n > 24. && p.layout_no_wrap(g.name.clone(), title(n), PAPER).size().x > w {
            n -= 1.
        }
        let mut job = text::LayoutJob::simple(g.name.clone(), title(n), PAPER, w);
        job.wrap.max_rows = 2;
        job.sections[0].format.extra_letter_spacing = -0.04 * n;
        let galley = p.layout_job(job);
        let corner = pos2(x - 2., y - 31. - galley.size().y / 2.);
        p.galley(corner + vec2(1., 2.), galley.clone(), INK);
        p.galley(corner, galley, PAPER);
        let stats = if g.installed() {
            format!(
                "{}  /  {}  /  {}",
                played(g.mins),
                size(g.bytes),
                g.engine()
            )
        } else {
            format!("{}   /   Previously played", played(g.mins))
        };
        fit(&p, pos2(x, y + 11.), &stats, mono(13.), MINT, w + 15.);
        let y = y + 37.;
        let label = if !g.installed() {
            "INSTALL"
        } else if g.update {
            "UPDATE & PLAY"
        } else {
            "PLAY"
        };
        let play = key(
            ui,
            boxat(x, y, 170., 44.),
            label,
            Some(if g.installed() {
                Icon::Play
            } else {
                Icon::Download
            }),
            true,
        );
        for j in 0..5 {
            let end = x + 169. - j as f32 * 4.;
            line(&p, pos2(end - 8., y + 43.), pos2(end, y + 35.), LINE);
        }
        if play.clicked() {
            self.play(i)
        }
        let star = self.prefs.favourite(&self.lib, id);
        if key(ui, boxat(x + 182., y, 46., 44.), "", Some(Icon::Star), star)
            .on_hover_text(if star {
                "Remove from favourites"
            } else {
                "Add to favourites"
            })
            .clicked()
        {
            self.star(id)
        }
        if key(
            ui,
            boxat(x + 240., y, 120., 44.),
            "Manage",
            Some(Icon::Adjust),
            false,
        )
        .clicked()
        {
            self.panel = Some(Panel::Details(i))
        }
        let hidden = self.prefs.hidden(&self.lib, id);
        if key(
            ui,
            boxat(x + 372., y, if hidden { 92. } else { 68. }, 44.),
            if hidden { "Restore" } else { "Hide" },
            None,
            false,
        )
        .on_hover_text(if hidden {
            "Return to the library"
        } else {
            "Hide from your library and all suggestions. Restore in Hidden."
        })
        .clicked()
        {
            self.prefs.toggle_hide(&self.lib, id);
            self.save();
            self.selected = None;
            self.say(if hidden {
                "Restored to library"
            } else {
                "Hidden from library and suggestions. Restore in Hidden."
            });
        }
        if self.filter == 3
            && key(ui, boxat(x + 452., y, 76., 44.), "Skip", None, false)
                .on_hover_text("Replace this suggestion for today")
                .clicked()
        {
            let date = today();
            if self.prefs.skip_day != date {
                self.prefs.skipped.clear();
                self.prefs.skip_day = date;
            }
            self.prefs.skipped.insert(id);
            self.save();
            self.selected = None;
        }
        line(&p, r.left_bottom(), r.right_bottom(), LINE);
    }
    fn controls(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        let y = r.center().y;
        let mut x = r.left();
        let wide = r.width() > 1060.;
        let n = if wide { 15. } else { 14. };
        let end = r.right();
        let tabs = [
            "Installed",
            "Favourites",
            if wide { "Recently played" } else { "Recent" },
            "Play today",
            "History",
            "Hidden",
        ];
        let tips = [
            "Installed games",
            "Your Steam and Arcade favourites",
            "Your 20 most recently played games",
            "Eight daily picks. Skip for today or hide permanently.",
            "Other cached games, including previously played titles",
            "Restore games hidden in Steam or Arcade",
        ];
        for (i, label) in tabs.iter().enumerate() {
            let active = self.filter == i;
            let w = label.len() as f32 * n * 0.6;
            let width = w + if wide { 26. } else { 17. } + if active { 32. } else { 0. };
            let t = boxat(x, y - 18., width - 6., 36.);
            let res = hit(ui, t, ("filter", i));
            let res = if i == 0 {
                res
            } else {
                res.on_hover_text(tips[i])
            };
            text(
                &p,
                t.left_center(),
                Align2::LEFT_CENTER,
                label,
                mono(n),
                if active {
                    PAPER
                } else if res.hovered() {
                    LEAF
                } else {
                    MINT
                },
            );
            if active {
                let count =
                    list_indices(&self.lib, &self.prefs, Page::Library, i, self.disk, "").len();
                text(
                    &p,
                    pos2(x + w + 7., y),
                    Align2::LEFT_CENTER,
                    count,
                    mono(12.),
                    LEAF,
                );
                p.rect_filled(boxat(x, y + 16., w, 2.), 0., LEAF);
            }
            if res.clicked() {
                self.filter = i;
                self.reset = true;
                self.selected = None;
                self.query.clear();
            }
            x += width;
        }
        let fixed = matches!(self.filter, 2 | 3);
        let sort_width = if wide { 126. } else { 40. };
        let search_end = end - 52. - if fixed { 0. } else { sort_width + 12. };
        let sw = (search_end - x).clamp(110., 260.);
        self.search(ui, boxat(search_end - sw, y - 18., sw, 36.));
        if !fixed {
            let sort = key(
                ui,
                boxat(end - 52. - sort_width, y - 18., sort_width, 36.),
                if wide { SORTS[self.prefs.sort] } else { "" },
                Some(Icon::Sort),
                false,
            )
            .on_hover_text(format!("Sort by {}", SORTS[self.prefs.sort]));
            Popup::menu(&sort).show(|ui| {
                ui.set_min_width(115.);
                for (i, label) in SORTS.iter().enumerate() {
                    if ui
                        .add_sized(
                            [115., 32.],
                            Button::new(*label).selected(i == self.prefs.sort),
                        )
                        .clicked()
                    {
                        self.prefs.sort = i;
                        self.reset = true;
                        self.save();
                        ui.close();
                    }
                }
            });
        }
        if key(
            ui,
            boxat(end - 40., y - 18., 40., 36.),
            "",
            Some(if self.prefs.list {
                Icon::Grid
            } else {
                Icon::List
            }),
            false,
        )
        .on_hover_text("Toggle grid or list")
        .clicked()
        {
            self.prefs.list = !self.prefs.list;
            self.reset = true;
            self.save();
        }
    }
    fn card(&mut self, ui: &Ui, r: Rect, i: usize) {
        let g = &self.lib.games[i];
        let p = ui.painter();
        let tile = hit(ui, r, ("card", g.id)).on_hover_text(&g.name);
        let poster = boxat(r.left(), r.top(), r.width(), r.height() - 30.);
        let active = Some(g.id) == self.selected;
        p.rect_filled(poster, 0., DARK);
        if !self.art.image(p, poster, g.cover.as_ref(), Kind::Poster) {
            p.image(
                self.art.fold.id(),
                boxat(r.left(), r.top(), r.width(), r.width() * 0.72),
                UV,
                Color32::from_white_alpha(160),
            );
            let small = boxat(
                r.left(),
                poster.center().y - r.width() * 0.2,
                r.width(),
                r.width() * 0.45,
            );
            if g.cover.is_none() {
                self.art.image(
                    p,
                    small,
                    g.header.as_ref().or(g.hero.as_ref()),
                    Kind::Header,
                );
            }
            fit(
                p,
                poster.left_bottom() + vec2(9., -21.),
                &g.name,
                mono(14.),
                PAPER,
                r.width() - 18.,
            );
        }
        let hot = tile.hovered() || tile.has_focus();
        if active || hot {
            p.rect_stroke(
                poster.expand(2.),
                0.,
                Stroke::new(2., if hot { PAPER } else { LEAF }),
                StrokeKind::Inside,
            );
        }
        if self.prefs.favourite(&self.lib, g.id) {
            let t = boxat(r.left(), r.top(), 29., 29.);
            p.rect_filled(t, 0., LEAF);
            icon(p, t.center(), Icon::Star, INK);
        }
        if self.filter == 2 {
            let label = last(g.last);
            let strip = boxat(poster.left(), poster.bottom() - 24., poster.width(), 24.);
            p.rect_filled(strip, 0., INK.gamma_multiply(0.94));
            text(
                p,
                strip.left_center() + vec2(7., 0.),
                Align2::LEFT_CENTER,
                label,
                mono(12.),
                LEAF,
            );
        }
        if hot {
            let t = boxat(poster.right() - 44., poster.bottom() - 44., 36., 36.);
            cut(p, t, LEAF, LEAF, 6.);
            icon(
                p,
                t.center(),
                if g.installed() {
                    Icon::Play
                } else {
                    Icon::Download
                },
                INK,
            );
        }
        fit(
            p,
            r.left_bottom() - vec2(0., 13.),
            &g.name,
            mono(13.),
            if active { LEAF } else { PAPER },
            r.width(),
        );
        if tile.clicked() {
            self.selected = Some(g.id)
        }
        if tile.secondary_clicked() {
            self.panel = Some(Panel::Details(i))
        }
        if tile.double_clicked()
            || tile.clicked()
                && tile.interact_pointer_pos().is_some_and(|pt| {
                    boxat(poster.right() - 44., poster.bottom() - 44., 36., 36.).contains(pt)
                })
        {
            self.play(i)
        }
    }
    fn row(&mut self, ui: &Ui, r: Rect, i: usize, maximum: u64) {
        let g = &self.lib.games[i];
        let p = ui.painter();
        let y = r.center().y;
        let res = hit(ui, r, ("game", g.id));
        if res.hovered() || self.page == Page::Library && self.selected == Some(g.id) {
            p.rect_filled(r, 0., DARK);
        }
        let thumb = boxat(r.left() + 6., y - 23., 100., 46.);
        p.rect_filled(thumb, 0., DARK);
        self.art.image(
            p,
            thumb,
            g.header.as_ref().or(g.hero.as_ref()).or(g.cover.as_ref()),
            Kind::Header,
        );
        let x = r.left() + 122.;
        let right = r.right();
        fit(
            p,
            pos2(x, y - 10.),
            &g.name,
            mono(15.),
            PAPER,
            r.width() * 0.49 - 125.,
        );
        let small = match self.page {
            Page::Storage => if g.tool {
                "Tool / extra"
            } else if g.update {
                "Update available"
            } else {
                "Installed"
            }
            .to_owned(),
            Page::Proton => if g.prefix.is_some() {
                "Prefix found"
            } else {
                "No local prefix"
            }
            .to_owned(),
            _ => last(g.last),
        };
        text(
            p,
            pos2(x, y + 11.),
            Align2::LEFT_CENTER,
            small,
            mono(12.),
            MINT,
        );
        if self.page == Page::Storage {
            let bar = boxat(r.center().x, y - 4., r.width() * 0.25, 8.);
            p.rect_filled(bar, 0., LINE);
            p.rect_filled(
                boxat(
                    bar.left(),
                    bar.top(),
                    (bar.width() * g.bytes as f32 / maximum.max(1) as f32).max(1.),
                    8.,
                ),
                0.,
                LEAF,
            );
        } else {
            fit(
                p,
                pos2(r.center().x, y),
                &g.engine(),
                mono(14.),
                MINT,
                r.width() * 0.29,
            );
        }
        let value = match self.page {
            Page::Proton => if g.mapping.is_empty() {
                "Auto"
            } else {
                "Override"
            }
            .into(),
            Page::Storage => size(g.bytes),
            _ => played(g.mins),
        };
        text(
            p,
            pos2(right - 58., y),
            Align2::RIGHT_CENTER,
            value,
            mono(14.),
            PAPER,
        );
        icon(p, pos2(right - 24., y), Icon::Adjust, LEAF);
        line(p, r.left_bottom(), r.right_bottom(), LINE);
        if res.secondary_clicked()
            || res.clicked()
                && (self.page != Page::Library
                    || res
                        .interact_pointer_pos()
                        .is_some_and(|at| at.x > right - 48.))
        {
            self.panel = Some(Panel::Details(i))
        } else if res.double_clicked() {
            self.play(i)
        } else if res.clicked() {
            self.selected = Some(g.id)
        }
    }
    fn friend(&mut self, ui: &Ui, r: Rect, i: usize) {
        let f = &self.lib.friends[i];
        let p = ui.painter();
        let response = hit(ui, r, ("friend", i));
        let y = r.center().y;
        if response.hovered() {
            p.rect_filled(r, 0., DARK);
        }
        let avatar = boxat(r.left() + 8., y - 21., 42., 42.);
        if !self.art.image(p, avatar, f.avatar.as_ref(), Kind::Avatar) {
            p.rect_filled(avatar, 0., LINE);
            text(
                p,
                avatar.center(),
                Align2::CENTER_CENTER,
                f.name.chars().next().unwrap_or('?'),
                title(18.),
                PAPER,
            );
        }
        fit(
            p,
            pos2(r.left() + 66., y),
            &f.name,
            mono(15.),
            PAPER,
            r.width() - 170.,
        );
        icon(p, pos2(r.right() - 70., y), Icon::Chat, LEAF);
        text(
            p,
            pos2(r.right() - 14., y),
            Align2::RIGHT_CENTER,
            "Chat",
            mono(14.),
            LEAF,
        );
        line(p, r.left_bottom(), r.right_bottom(), LINE);
        if response.clicked() {
            self.send(Action::Chat(f.id))
        }
    }
    fn scroll(&mut self, ui: &mut Ui, r: Rect, items: &[usize]) {
        let grid = self.page == Page::Library && !self.prefs.list;
        let friends = self.page == Page::Friends;
        let gap = 17.;
        let width = r.width() - 10.;
        let cols = if grid {
            ((width + gap) / 178.).round().max(3.) as usize
        } else if friends {
            (width / 380.).floor().max(1.) as usize
        } else {
            1
        };
        let w = ((width + gap) / cols as f32 - gap).floor();
        let h = if grid { (w * 1.5).round() + 46. } else { 66. };
        let max = items
            .first()
            .filter(|_| !friends)
            .map_or(1, |&i| self.lib.games[i].bytes);
        let mut area = ScrollArea::vertical()
            .id_salt("shelf")
            .auto_shrink([false, false]);
        if std::mem::take(&mut self.reset) {
            area = area.vertical_scroll_offset(0.)
        }
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
            ui.set_clip_rect(r.expand(2.));
            area.show_rows(ui, h, items.len().div_ceil(cols), |ui, range| {
                for row in range {
                    let (bounds, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
                    for col in 0..cols {
                        let Some(&i) = items.get(row * cols + col) else {
                            break;
                        };
                        let cell = boxat(
                            bounds.left() + col as f32 * (w + gap),
                            bounds.top(),
                            w,
                            if grid { h - 16. } else { h },
                        );
                        if friends {
                            self.friend(ui, cell, i)
                        } else if grid {
                            self.card(ui, cell, i)
                        } else {
                            self.row(ui, cell, i, max)
                        }
                    }
                }
            });
        });
    }
    fn empty(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let c = r.center();
        let (heading, sub) = if !self.query.is_empty() {
            ("No matches", "Try a different search or clear the field.")
        } else if self.lib.drives.is_empty() {
            (
                "Steam library unavailable",
                "Open Steam to set up a library, then refresh with F5.",
            )
        } else if self.page == Page::Friends {
            (
                "No cached friends",
                "Open Steam Friends to see your contacts.",
            )
        } else if self.filter == 1 {
            (
                "No favourites yet",
                "Use the star beside Play to keep games here.",
            )
        } else if self.filter == 5 {
            (
                "Nothing hidden",
                "Use Hide beside Manage to take a game out of rotation.",
            )
        } else if self.filter == 3 {
            (
                "No more picks today",
                "Check Installed or come back tomorrow for a fresh selection.",
            )
        } else if self.filter == 2 || self.filter == 4 {
            (
                "No history found",
                "Previously played games appear here when Steam caches their details.",
            )
        } else {
            (
                "No installed games",
                "Check your Steam storage settings or refresh with F5.",
            )
        };
        text(
            p,
            c - vec2(0., 46.),
            Align2::CENTER_CENTER,
            heading,
            title(31.),
            PAPER,
        );
        text(
            p,
            c - vec2(0., 4.),
            Align2::CENTER_CENTER,
            sub,
            mono(14.),
            MINT,
        );
        if key(
            ui,
            Rect::from_center_size(c + vec2(0., 50.), vec2(180., 40.)),
            if self.query.is_empty() {
                "Refresh"
            } else {
                "Clear search"
            },
            None,
            true,
        )
        .clicked()
        {
            if self.query.is_empty() {
                self.scan(ui.ctx())
            } else {
                self.query.clear()
            }
        }
    }
    fn library(&mut self, ui: &mut Ui, r: Rect) {
        let h = (r.height() * 0.34).clamp(190., 264.);
        let items = list_indices(
            &self.lib,
            &self.prefs,
            self.page,
            self.filter,
            self.disk,
            &self.query,
        );
        let selected = items
            .iter()
            .copied()
            .find(|&i| Some(self.lib.games[i].id) == self.selected)
            .or(items.first().copied());
        if let Some(i) = selected {
            self.selected = Some(self.lib.games[i].id);
            self.hero(ui, boxat(r.left(), r.top(), r.width(), h), i);
        }
        let y = if selected.is_some() {
            r.top() + h
        } else {
            r.top()
        };
        self.controls(ui, boxat(r.left(), y, r.width(), 78.));
        let body = Rect::from_min_max(pos2(r.left(), y + 78.), r.max);
        if items.is_empty() {
            self.empty(ui, body)
        } else {
            self.scroll(ui, body, &items)
        }
    }
    fn other(&mut self, ui: &mut Ui, r: Rect) {
        let p = ui.painter().clone();
        let x = r.left();
        let y = r.top();
        let end = r.right();
        let (name, button, action, k) = match self.page {
            Page::Storage => ("Storage", "Manage drives", Action::Storage, Icon::Storage),
            Page::Proton => ("Proton", "Steam settings", Action::Settings, Icon::Adjust),
            _ => ("Friends", "Friends & chat", Action::Friends, Icon::Chat),
        };
        text(
            &p,
            pos2(x, y + 46.),
            Align2::LEFT_CENTER,
            name,
            title(43.),
            PAPER,
        );
        self.search(ui, boxat(end - 424., y + 26., 226., 40.));
        if key(
            ui,
            boxat(end - 184., y + 26., 184., 40.),
            button,
            Some(k),
            true,
        )
        .clicked()
        {
            self.send(action)
        }
        let mut bottom = y + 102.;
        match self.page {
            Page::Storage => {
                if let Some(d) = self.lib.drives.get(self.disk) {
                    let path = d.path.clone();
                    let b = boxat(x, y + 84., r.width(), 105.);
                    cut(&p, b, DARK, LINE, 14.);
                    let folder = key(
                        ui,
                        boxat(x + 16., y + 97., 38., 32.),
                        "",
                        Some(Icon::Folder),
                        false,
                    )
                    .on_hover_text("Open library folder");
                    fit(
                        &p,
                        pos2(x + 68., y + 113.),
                        &d.path.display().to_string(),
                        mono(15.),
                        PAPER,
                        r.width() - 310.,
                    );
                    let next = if self.lib.drives.len() > 1 {
                        key(
                            ui,
                            boxat(end - 172., y + 96., 154., 34.),
                            &format!("Drive {} / {}", self.disk + 1, self.lib.drives.len()),
                            Some(Icon::Down),
                            false,
                        )
                        .clicked()
                    } else {
                        false
                    };
                    let bar = boxat(x + 18., y + 138., r.width() - 36., 12.);
                    p.rect_filled(bar, 0., INK);
                    let frac =
                        |v: u64| bar.width() * (v as f64 / d.total.max(1) as f64).min(1.) as f32;
                    p.rect_filled(
                        boxat(
                            bar.left(),
                            bar.top(),
                            frac(d.total.saturating_sub(d.free)),
                            12.,
                        ),
                        0.,
                        LINE,
                    );
                    p.rect_filled(boxat(bar.left(), bar.top(), frac(d.used), 12.), 0., LEAF);
                    text(
                        &p,
                        pos2(x + 18., y + 169.),
                        Align2::LEFT_CENTER,
                        format!("Steam  {}", size(d.used)),
                        mono(13.),
                        LEAF,
                    );
                    text(
                        &p,
                        pos2(x + 224., y + 169.),
                        Align2::LEFT_CENTER,
                        format!(
                            "Other / reserved  {}",
                            size(d.total.saturating_sub(d.free.saturating_add(d.used)))
                        ),
                        mono(13.),
                        MINT,
                    );
                    text(
                        &p,
                        pos2(end - 18., y + 169.),
                        Align2::RIGHT_CENTER,
                        format!("{} free of {}", size(d.free), size(d.total)),
                        mono(13.),
                        PAPER,
                    );
                    if folder.clicked() {
                        self.send(Action::Folder(path))
                    }
                    if next {
                        self.disk = (self.disk + 1) % self.lib.drives.len();
                        self.reset = true
                    }
                    bottom = y + 207.;
                }
            }
            Page::Proton => {
                let mut left = x;
                let mut top = y + 84.;
                let mut open = None;
                for (s, path) in &self.lib.tools {
                    let w = (s.chars().count() as f32 * 8.4 + 56.).min(r.width());
                    if left + w > end {
                        top += 44.;
                        left = x
                    }
                    if top > y + 172. {
                        break;
                    }
                    if key(ui, boxat(left, top, w, 35.), s, Some(Icon::Folder), false)
                        .on_hover_text(path.display().to_string())
                        .clicked()
                    {
                        open = Some(path.clone())
                    }
                    left += w + 9.;
                }
                if let Some(f) = open {
                    self.send(Action::Folder(f))
                }
                if self.lib.tools.is_empty() {
                    text(
                        &p,
                        pos2(x, top + 18.),
                        Align2::LEFT_CENTER,
                        "No installed Proton builds detected",
                        mono(14.),
                        MINT,
                    );
                }
                bottom = top + 62.;
                text(
                    &p,
                    pos2(x, bottom),
                    Align2::LEFT_CENTER,
                    "Configured override or last local runtime. Select a game to change compatibility in Steam.",
                    mono(13.),
                    MINT,
                );
                bottom += 24.;
            }
            _ => {
                text(
                    &p,
                    pos2(x, y + 96.),
                    Align2::LEFT_CENTER,
                    "Cached Steam contacts. Chat opens a conversation in Steam.",
                    mono(14.),
                    MINT,
                );
                bottom = y + 124.;
            }
        }
        line(&p, pos2(x, bottom), pos2(end, bottom), LINE);
        let items = if self.page == Page::Friends {
            let query = self.query.to_lowercase();
            self.lib
                .friends
                .iter()
                .enumerate()
                .filter(|(_, f)| f.name.to_lowercase().contains(&query))
                .map(|(i, _)| i)
                .collect()
        } else {
            list_indices(
                &self.lib,
                &self.prefs,
                self.page,
                self.filter,
                self.disk,
                &self.query,
            )
        };
        let body = Rect::from_min_max(pos2(x, bottom + 1.), r.max);
        if items.is_empty() {
            self.empty(ui, body)
        } else {
            self.scroll(ui, body, &items)
        }
    }
    fn dialog(&mut self, ctx: &Context, panel: Panel) {
        let mut next = Some(panel);
        let mut action = None;
        let edge = if matches!(panel, Panel::Remove(_)) {
            RED
        } else {
            LINE
        };
        let modal = Modal::new(Id::new("manage"))
            .frame(
                Frame::new()
                    .fill(INK)
                    .stroke(Stroke::new(1., edge))
                    .inner_margin(24),
            )
            .show(ctx, |ui| {
                let h = match panel {
                    Panel::Details(_) => 438.,
                    Panel::Remove(_) => 208.,
                    Panel::Overlay => 234.,
                };
                let (r, _) = ui.allocate_exact_size(vec2(570., h), Sense::hover());
                let p = ui.painter().clone();
                let x = r.left();
                let y = r.top();
                p.image(
                    self.art.mast.id(),
                    boxat(r.right() - 226., y - 24., 250., 65.),
                    UV,
                    Color32::from_white_alpha(120),
                );
                let heading = match panel {
                    Panel::Details(_) => "MANAGE GAME",
                    Panel::Remove(_) => "UNINSTALL",
                    Panel::Overlay => "IN-GAME OVERLAY",
                };
                text(
                    &p,
                    pos2(x, y + 15.),
                    Align2::LEFT_CENTER,
                    heading,
                    mono(14.),
                    if edge == RED { RED } else { LEAF },
                );
                if key(
                    ui,
                    boxat(r.right() - 34., y, 34., 32.),
                    "",
                    Some(Icon::Close),
                    false,
                )
                .clicked()
                {
                    next = None
                }
                match panel {
                    Panel::Details(i) => {
                        let g = &self.lib.games[i];
                        let id = g.id;
                        fit(&p, pos2(x, y + 65.), &g.name, title(26.), PAPER, 570.);
                        let folder = g.folder.clone();
                        let prefix = g.prefix.clone();
                        let stats = format!(
                            "APP {id}    /    {}    /    {}",
                            played(g.mins),
                            if g.installed() {
                                size(g.bytes)
                            } else {
                                "Not installed".into()
                            }
                        );
                        text(
                            &p,
                            pos2(x, y + 102.),
                            Align2::LEFT_CENTER,
                            stats,
                            mono(14.),
                            MINT,
                        );
                        line(&p, pos2(x, y + 127.), pos2(r.right(), y + 127.), LINE);
                        for (n, (label, value)) in [
                            ("Compatibility", steam::pretty_tool(&g.mapping)),
                            (
                                "Last runtime",
                                if g.runtime.is_empty() {
                                    "No Proton record".into()
                                } else {
                                    g.runtime.clone()
                                },
                            ),
                            (
                                "Folder",
                                folder
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_else(|| "Unavailable".into()),
                            ),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let at = pos2(x, y + 151. + n as f32 * 29.);
                            text(&p, at, Align2::LEFT_CENTER, label, mono(13.), MINT);
                            fit(&p, at + vec2(144., 0.), &value, mono(14.), PAPER, 425.);
                        }
                        text(
                            &p,
                            pos2(x, y + 248.),
                            Align2::LEFT_CENTER,
                            "Choose Compatibility in Steam Properties to change Proton.",
                            mono(13.),
                            LEAF,
                        );
                        if key(
                            ui,
                            boxat(x, y + 276., 183., 40.),
                            "Properties",
                            Some(Icon::Adjust),
                            true,
                        )
                        .clicked()
                        {
                            action = Some(Action::Properties(id))
                        }
                        if let Some(dir) = folder
                            && key(
                                ui,
                                boxat(x + 194., y + 276., 183., 40.),
                                "Game files",
                                Some(Icon::Folder),
                                false,
                            )
                            .clicked()
                        {
                            action = Some(Action::Folder(dir))
                        }
                        if let Some(dir) = prefix
                            && key(
                                ui,
                                boxat(x + 388., y + 276., 182., 40.),
                                "Prefix",
                                Some(Icon::Folder),
                                false,
                            )
                            .clicked()
                        {
                            action = Some(Action::Folder(dir))
                        }
                        if g.installed() {
                            if key(
                                ui,
                                boxat(x, y + 337., 183., 40.),
                                "Verify files",
                                None,
                                false,
                            )
                            .clicked()
                            {
                                action = Some(Action::Verify(id))
                            }
                            if key(
                                ui,
                                boxat(x + 194., y + 337., 183., 40.),
                                "Move in Steam",
                                None,
                                false,
                            )
                            .on_hover_text("Select the game in Steam Storage, then choose Move")
                            .clicked()
                            {
                                action = Some(Action::Storage)
                            }
                            if key(
                                ui,
                                boxat(x + 388., y + 337., 182., 40.),
                                "Uninstall…",
                                None,
                                false,
                            )
                            .clicked()
                            {
                                next = Some(Panel::Remove(i))
                            }
                        } else if key(
                            ui,
                            boxat(x, y + 337., 183., 40.),
                            "Install",
                            Some(Icon::Download),
                            false,
                        )
                        .clicked()
                        {
                            action = Some(Action::Install(id))
                        }
                        if !g.tool {
                            if key(
                                ui,
                                boxat(x, y + 392., 183., 40.),
                                if self.prefs.favourite(&self.lib, id) {
                                    "Unfavourite"
                                } else {
                                    "Favourite"
                                },
                                Some(Icon::Star),
                                false,
                            )
                            .clicked()
                            {
                                self.star(id)
                            }
                            if key(
                                ui,
                                boxat(x + 194., y + 392., 183., 40.),
                                if self.prefs.hidden(&self.lib, id) {
                                    "Restore"
                                } else {
                                    "Hide game"
                                },
                                None,
                                false,
                            )
                            .clicked()
                            {
                                self.prefs.toggle_hide(&self.lib, id);
                                self.save();
                                next = None;
                            }
                            if key(
                                ui,
                                boxat(x + 388., y + 392., 182., 40.),
                                if self.prefs.avoid.contains(&id) {
                                    "Allow suggestions"
                                } else {
                                    "Never suggest"
                                },
                                None,
                                false,
                            )
                            .on_hover_text(
                                "Only affects Play today. Keeps this game in your library.",
                            )
                            .clicked()
                            {
                                if !self.prefs.avoid.remove(&id) {
                                    self.prefs.avoid.insert(id);
                                }
                                self.save();
                            }
                        }
                    }
                    Panel::Remove(i) => {
                        let g = &self.lib.games[i];
                        fit(&p, pos2(x, y + 61.), &g.name, title(26.), PAPER, 565.);
                        text(
                            &p,
                            pos2(x, y + 104.),
                            Align2::LEFT_CENTER,
                            "This asks Steam to remove the local installation.",
                            mono(14.),
                            PAPER,
                        );
                        text(
                            &p,
                            pos2(x, y + 128.),
                            Align2::LEFT_CENTER,
                            "Back up local saves and mods you want to keep first.",
                            mono(14.),
                            MINT,
                        );
                        if key(ui, boxat(x, y + 165., 175., 42.), "Cancel", None, true).clicked() {
                            next = None
                        }
                        if key(
                            ui,
                            boxat(x + 324., y + 165., 246., 42.),
                            "Uninstall in Steam",
                            None,
                            false,
                        )
                        .clicked()
                        {
                            action = Some(Action::Uninstall(g.id))
                        }
                    }
                    Panel::Overlay => {
                        text(
                            &p,
                            pos2(x, y + 73.),
                            Align2::LEFT_CENTER,
                            "Shift + Tab",
                            title(38.),
                            PAPER,
                        );
                        for (n, s) in [
                            "Steam opens its overlay with this shortcut by default.",
                            "Enable it in In Game settings and in the game's Properties.",
                            "Launch with Play to keep Steam chat and the overlay available.",
                        ]
                        .iter()
                        .enumerate()
                        {
                            text(
                                &p,
                                pos2(x, y + 115. + n as f32 * 24.),
                                Align2::LEFT_CENTER,
                                s,
                                mono(14.),
                                MINT,
                            );
                        }
                        if key(
                            ui,
                            boxat(x, y + 194., 245., 40.),
                            "Overlay settings",
                            Some(Icon::Overlay),
                            true,
                        )
                        .clicked()
                        {
                            action = Some(Action::Overlay)
                        }
                        if key(
                            ui,
                            boxat(x + 262., y + 194., 212., 40.),
                            "Friends & chat",
                            Some(Icon::Chat),
                            false,
                        )
                        .clicked()
                        {
                            action = Some(Action::Friends)
                        }
                    }
                }
            });
        if modal.should_close() {
            next = None
        }
        if let Some(a) = action {
            next = None;
            self.send(a)
        }
        self.panel = next;
    }
}
impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        // Tiling compositors can ignore a window's requested minimum size.
        let physical = ctx.content_rect().size() * ctx.zoom_factor();
        let zoom = (physical.x / 878.).min(physical.y / 580.).clamp(0.35, 1.);
        if (ctx.zoom_factor() - zoom).abs() > 0.005 {
            ctx.set_zoom_factor(zoom);
        }
        self.art.tick(ctx);
        if self.panel.is_none() {
            if self
                .rendering
                .as_ref()
                .is_some_and(|rx| rx.try_recv().is_ok())
            {
                self.rendering = None;
                self.scan(ctx);
            }
            if ctx.input(|i| i.key_pressed(Key::F5))
                || self.last_refresh.elapsed() > Duration::from_secs(90)
            {
                self.scan(ctx)
            }
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.query.clear();
                self.reset = true
            }
            if let Some(rx) = &self.refresh
                && let Ok(lib) = rx.try_recv()
            {
                if self.lib.account != lib.account {
                    self.prefs = Prefs::load(lib.account)
                }
                let new_titles = lib
                    .games
                    .iter()
                    .any(|g| !self.lib.games.iter().any(|old| old.id == g.id));
                self.lib = lib;
                if new_titles {
                    self.fill_cards(ctx)
                }
                self.disk = self.disk.min(self.lib.drives.len().saturating_sub(1));
                self.refresh = None;
                self.last_refresh = Instant::now();
                self.say("Library refreshed");
            }
        }
        ctx.request_repaint_after(Duration::from_secs(90));
        CentralPanel::default()
            .frame(Frame::new().fill(INK))
            .show(ctx, |ui| {
                let frame = ui.max_rect();
                let p = ui.painter().clone();
                for x in [frame.left(), frame.right() - 7.] {
                    let mut y = frame.top();
                    while y < frame.bottom() {
                        p.image(
                            self.art.rule.id(),
                            boxat(x, y, 7., 7.),
                            UV,
                            Color32::from_white_alpha(130),
                        );
                        y += 7.;
                    }
                }
                let r = frame.shrink2(vec2(if frame.width() > 1000. { 32. } else { 22. }, 0.));
                self.top(ui, boxat(r.left(), r.top(), r.width(), 62.));
                self.footer(ui, boxat(r.left(), r.bottom() - 42., r.width(), 42.));
                let body = boxat(r.left(), r.top() + 63., r.width(), r.height() - 106.);
                if self.page == Page::Library {
                    self.library(ui, body)
                } else {
                    self.other(ui, body)
                }
            });
        if let Some(panel) = self.panel {
            self.dialog(ctx, panel)
        }
        if let Some(file) = self.snapshot.clone() {
            ctx.request_repaint_after(Duration::from_millis(100));
            if Instant::now() >= self.capture_at
                && (self.art.pending == 0 || self.capture_at.elapsed() > Duration::from_secs(30))
            {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()))
            }
            let capture = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = capture {
                let bytes: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                if let Err(e) = image::save_buffer(
                    &file,
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                ) {
                    eprintln!("{e}")
                }
                self.snapshot = None;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::Game;
    fn fixture() -> Library {
        let mut lib = Library::default();
        for id in 1..=35 {
            lib.games.push(Game {
                id,
                name: format!("Game {id}"),
                drive: (id != 32).then_some(0),
                last: 100000 - id as u64,
                tool: id == 35,
                ..Default::default()
            })
        }
        lib.stars.insert(4);
        lib.hidden.insert(5);
        lib
    }
    fn ids(lib: &Library, p: &Prefs, filter: usize) -> Vec<u32> {
        list_indices(lib, p, Page::Library, filter, 0, "")
            .iter()
            .map(|&i| lib.games[i].id)
            .collect()
    }
    #[test]
    fn steam_favourites_and_local_changes() {
        let lib = fixture();
        let mut p = Prefs::default();
        assert_eq!(ids(&lib, &p, 1), [4]);
        p.toggle_star(&lib, 4);
        p.toggle_star(&lib, 12);
        assert_eq!(ids(&lib, &p, 1), [12]);
        p.toggle_hide(&lib, 12);
        assert_eq!(ids(&lib, &p, 5), [5, 12]);
        for shelf in 0..5 {
            assert!(!ids(&lib, &p, shelf).contains(&12))
        }
        p.toggle_hide(&lib, 5);
        p.toggle_hide(&lib, 12);
        assert!(ids(&lib, &p, 5).is_empty());
        assert_eq!(ids(&lib, &p, 1), [12]);
        let restored: Prefs = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(ids(&lib, &restored, 1), [12]);
        assert!(lib.stars.contains(&4));
    }
    #[test]
    fn daily_rotation_and_permanent_opt_out() {
        let lib = fixture();
        let mut p = Prefs::default();
        let a = ids(&lib, &p, 3);
        assert_eq!(a.len(), 8);
        assert_eq!(a, ids(&lib, &p, 3));
        assert!(a.contains(&4));
        assert!(!a.iter().any(|id| [5, 32, 35].contains(id)));
        p.avoid.insert(4);
        p.skipped.insert(a[1]);
        p.skip_day = today();
        let b = ids(&lib, &p, 3);
        assert_eq!(b.len(), 8);
        assert!(!b.contains(&4) && !b.contains(&a[1]));
        assert!(ids(&lib, &p, 0).contains(&4));
        p.skip_day -= 1;
        assert!(ids(&lib, &p, 3).contains(&a[1]));
    }
    #[test]
    fn recent_excludes_hidden_and_history_is_separate() {
        let lib = fixture();
        let p = Prefs::default();
        let recent = ids(&lib, &p, 2);
        assert_eq!(recent.len(), 20);
        assert_eq!(recent[0], 1);
        assert!(!recent.contains(&5));
        assert_eq!(ids(&lib, &p, 4), [32]);
        assert_eq!(list_indices(&lib, &p, Page::Library, 0, 0, "gAmE 31"), [30]);
        assert!(list_indices(&lib, &p, Page::Storage, 0, 0, "").contains(&4));
    }
}
