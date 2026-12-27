use crate::{
    art::*,
    steam::{self, Library},
};
use eframe::egui::*;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
};

#[derive(Deserialize, Clone, Default)]
struct Person {
    id: String,
    name: String,
    state: i32,
    game: u32,
    playing: String,
}
impl Person {
    fn rank(&self) -> u8 {
        match self.state {
            0 | 7 => 3,
            -1 => 4,
            _ if self.game != 0 || !self.playing.is_empty() => 0,
            3 | 4 => 2,
            _ => 1,
        }
    }
    fn status(&self, lib: &Library) -> String {
        match self.rank() {
            0 => {
                let name = if self.playing.is_empty() {
                    lib.games
                        .iter()
                        .find(|g| g.id == self.game)
                        .map(|g| g.name.as_str())
                        .unwrap_or("")
                } else {
                    &self.playing
                };
                if name.is_empty() {
                    "In game".into()
                } else {
                    format!("Playing {name}")
                }
            }
            1 => match self.state {
                2 => "Busy",
                6 => "Looking to play",
                _ => "Online",
            }
            .into(),
            2 => "Away".into(),
            3 => "Offline".into(),
            _ => "Status unavailable".into(),
        }
    }
    fn color(&self) -> Color32 {
        match self.rank() {
            0 => LEAF,
            1 => Color32::from_rgb(124, 211, 240),
            2 => Color32::from_rgb(244, 194, 96),
            _ => MINT,
        }
    }
}
#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Message {
    text: String,
    time: u64,
    ordinal: u32,
    mine: bool,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Event {
    Qr { size: usize, pixels: String },
    Connecting,
    Connected,
    Roster { people: Vec<Person> },
    History { id: String, items: Vec<Message> },
    Incoming { id: String, item: Message },
    Sent { id: String, item: Message },
    Failed { id: String, op: String },
    Error { reason: String },
}
#[derive(Default)]
struct Conversation {
    draft: String,
    items: Vec<Message>,
    pending: bool,
    loaded: bool,
    loading: bool,
    unread: usize,
    error: String,
}
impl Conversation {
    fn merge(&mut self, mut new: Vec<Message>) {
        self.items.append(&mut new);
        self.items.sort_by_key(|m| (m.time, m.ordinal, m.mine));
        self.items.dedup_by_key(|m| (m.time, m.ordinal, m.mine));
        if self.items.len() > 300 {
            self.items.drain(..self.items.len() - 300);
        }
    }
}
struct Bridge {
    child: Child,
    rx: mpsc::Receiver<Event>,
}
impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Bridge {
    fn open(ctx: &Context, account: u32) -> std::io::Result<Self> {
        let path = steam::data_root().join("chat/bridge.js");
        let path = if cfg!(debug_assertions) && std::path::Path::new("chat/bridge.js").is_file() {
            std::path::PathBuf::from("chat/bridge.js")
        } else {
            path
        };
        let mut child = Command::new("node")
            .arg(path)
            .arg(account.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str::<Event>(&line) {
                    if tx.send(event).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
            drop(tx);
            ctx.request_repaint();
        });
        Ok(Self { child, rx })
    }
    fn send(&mut self, v: serde_json::Value) -> bool {
        self.child
            .stdin
            .as_mut()
            .is_some_and(|s| writeln!(s, "{v}").is_ok())
    }
}
#[derive(Default)]
pub struct Chat {
    bridge: Option<Bridge>,
    online: bool,
    qr: Option<TextureHandle>,
    info: String,
    people: Vec<Person>,
    active: String,
    threads: HashMap<String, Conversation>,
    preview: bool,
}
impl Chat {
    pub fn preview() -> Self {
        let mut chat = Self {
            preview: true,
            online: true,
            ..Default::default()
        };
        for (i, (name, state, game)) in [
            ("Moss", 1, "Celeste"),
            ("Finch", 1, "Terraria"),
            ("Juniper", 1, ""),
            ("Orion", 1, ""),
            ("Vega", 3, ""),
            ("Aster", 0, ""),
            ("Comet", 0, ""),
        ]
        .iter()
        .enumerate()
        {
            chat.people.push(Person {
                id: i.to_string(),
                name: name.to_string(),
                state: *state,
                playing: game.to_string(),
                game: 0,
            });
        }
        chat.active = "1".into();
        let thread = chat.threads.entry("1".into()).or_default();
        thread.loaded = true;
        for (n, (mine, text)) in [
            (false, "Still up for a little co-op?"),
            (true, "Yep! Did you finish the base?"),
            (false, "Nearly. I saved the last room for you."),
            (true, "Perfect. I'll bring the lanterns."),
        ]
        .into_iter()
        .enumerate()
        {
            thread.items.push(Message {
                time: 1798020600 + 60 * n as u64,
                ordinal: 0,
                mine,
                text: text.into(),
            })
        }
        chat
    }
    fn end(&mut self, msg: String) {
        *self = Self {
            info: msg,
            ..Default::default()
        }
    }
    fn request(&mut self, data: serde_json::Value) -> bool {
        self.bridge.as_mut().is_some_and(|b| b.send(data))
    }
    fn apply(&mut self, ctx: &Context, lib: &Library, event: Event) {
        match event {
            Event::Qr { size, pixels }
                if (21..=177).contains(&size) && pixels.len() == size * size =>
            {
                let mut img = ColorImage::filled([size + 8, size + 8], Color32::WHITE);
                for (i, b) in pixels.bytes().enumerate() {
                    if b == b'1' {
                        img[(4 + i % size, 4 + i / size)] = Color32::BLACK;
                    }
                }
                self.qr = Some(ctx.load_texture("Sign in", img, TextureOptions::NEAREST));
                self.info = "Scan in Steam Guard and approve Aridlin Arcade.".into()
            }
            Event::Qr { .. } => self.end("Unable to display code.".into()),
            Event::Connecting => {
                self.qr = None;
                self.info = "Connecting to Steam…".into()
            }
            Event::Connected => {
                self.online = true;
                self.qr = None;
                self.info.clear();
            }
            Event::Error { reason } => self.end(reason),
            Event::Roster { mut people } => {
                for person in &mut people {
                    if person.name.is_empty() {
                        let sid = person.id.parse::<u64>().unwrap_or_default();
                        person.name = lib
                            .friends
                            .iter()
                            .find(|f| f.id == sid)
                            .map(|f| f.name.clone())
                            .unwrap_or_else(|| person.id.clone());
                    }
                }
                people.sort_by_cached_key(|f| (f.rank(), f.name.to_lowercase()));
                if !people.iter().any(|f| f.id == self.active) {
                    self.active.clear()
                }
                self.people = people;
            }
            Event::History { id, items } => {
                let t = self.threads.entry(id).or_default();
                t.loading = false;
                t.loaded = true;
                t.merge(items)
            }
            Event::Incoming { id, item } => {
                let t = self.threads.entry(id).or_default();
                if !item.mine {
                    t.unread += 1;
                }
                t.merge(vec![item]);
            }
            Event::Sent { id, item } => {
                let t = self.threads.entry(id).or_default();
                t.pending = false;
                t.draft.clear();
                t.merge(vec![item]);
            }
            Event::Failed { id, op } => {
                let t = self.threads.entry(id).or_default();
                if op == "send" {
                    t.pending = false;
                    t.error = "Send unconfirmed. Check the conversation before retrying.".into()
                } else {
                    t.loading = false;
                    t.error = "History unavailable. Select the friend again to retry.".into()
                }
            }
        }
    }
    pub fn tick(&mut self, ctx: &Context, lib: &Library) {
        while let Some(b) = &self.bridge {
            match b.rx.try_recv() {
                Ok(event) => self.apply(ctx, lib, event),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.end(
                        "Could not connect. Check Node.js and the installed chat files.".into(),
                    );
                    break;
                }
            }
        }
    }
    pub fn unread(&self) -> usize {
        self.threads.values().map(|t| t.unread).sum()
    }
    pub fn show(&mut self, ui: &mut Ui, r: Rect, lib: &Library, art: &mut Art, query: &str) {
        let p = ui.painter().clone();
        let x = r.left();
        let top = r.top();
        let y = top + 39.;
        text(
            &p,
            pos2(x, y),
            Align2::LEFT_CENTER,
            "Friends",
            title(35.),
            PAPER,
        );
        let label = if self.online {
            "Disconnect"
        } else if self.bridge.is_some() {
            "Cancel"
        } else {
            "Connect"
        };
        if key(
            ui,
            boxat(r.right() - 151., y - 19., 151., 38.),
            label,
            Some(Icon::Chat),
            !self.online,
        )
        .clicked()
            && !self.preview
        {
            if self.bridge.is_some() {
                self.end("Disconnected".into())
            } else {
                match Bridge::open(ui.ctx(), lib.account) {
                    Ok(b) => {
                        self.bridge = Some(b);
                        self.info = "Requesting a Steam Guard code…".into()
                    }
                    Err(_) => self.info = "Install Node.js 22 or newer to connect.".into(),
                }
            }
        }
        let body = boxat(x, top + 79., r.width(), r.height() - 79.);
        let width = (body.width() * 0.30).clamp(265., 370.);
        let left = boxat(x, body.top(), width, body.height());
        let right = Rect::from_min_max(pos2(left.right() + 22., left.top()), body.max);
        line(&p, body.left_top(), body.right_top(), LINE);
        line(&p, left.right_top(), left.right_bottom(), LINE);
        let mut clicked = None;
        let cached: Vec<_> = if self.online {
            vec![]
        } else {
            lib.friends
                .iter()
                .map(|f| Person {
                    id: f.id.to_string(),
                    name: f.name.clone(),
                    state: -1,
                    ..Default::default()
                })
                .collect()
        };
        let roster = if self.online { &self.people } else { &cached };
        let query = query.to_lowercase();
        let visible: Vec<_> = roster
            .iter()
            .filter(|f| f.name.to_lowercase().contains(&query))
            .collect();
        let caption = if self.online {
            format!(
                "{} ONLINE   /   {} FRIENDS",
                roster.iter().filter(|f| f.rank() < 3).count(),
                roster.len()
            )
        } else {
            format!("{} CACHED CONTACTS", roster.len())
        };
        text(
            &p,
            pos2(x, left.top() + 20.),
            Align2::LEFT_CENTER,
            caption,
            mono(12.),
            LEAF,
        );
        let list = Rect::from_min_max(left.min + vec2(0., 40.), left.max - vec2(6., 0.));
        if visible.is_empty() {
            text(
                &p,
                list.left_top() + vec2(0., 22.),
                Align2::LEFT_CENTER,
                if !query.is_empty() {
                    "No matches"
                } else {
                    "No contacts available"
                },
                mono(14.),
                MINT,
            );
        }
        ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            ui.set_clip_rect(list);
            ScrollArea::vertical()
                .id_salt(("friends", self.online, &query))
                .show_rows(ui, 60., visible.len(), |ui, range| {
                    for n in range {
                        let f = visible[n];
                        let (row, _) =
                            ui.allocate_exact_size(vec2(list.width() - 6., 60.), Sense::hover());
                        let res = hit(ui, row, ("contact", &f.id));
                        let p = ui.painter();
                        let selected = self.active == f.id;
                        if selected || res.hovered() {
                            p.rect_filled(row, 0., DARK);
                        }
                        if selected {
                            p.rect_filled(boxat(x, row.top(), 3., 60.), 0., LEAF);
                        }
                        let cy = row.center().y;
                        let a = boxat(x + 11., cy - 19., 38., 38.);
                        let id = f.id.parse::<u64>().unwrap_or_default();
                        let avatar = lib
                            .friends
                            .iter()
                            .find(|v| v.id == id)
                            .and_then(|v| v.avatar.as_ref());
                        if !art.image(p, a, avatar, Kind::Avatar) {
                            cut(p, a, DARK, LINE, 6.);
                            text(
                                p,
                                a.center(),
                                Align2::CENTER_CENTER,
                                f.name.chars().next().unwrap_or('?'),
                                title(18.),
                                PAPER,
                            );
                        }
                        p.circle_filled(a.right_bottom() - vec2(2., 2.), 6., INK);
                        p.circle_filled(a.right_bottom() - vec2(2., 2.), 4., f.color());
                        fit(
                            p,
                            pos2(x + 62., cy - 10.),
                            &f.name,
                            mono(15.),
                            PAPER,
                            row.width() - 102.,
                        );
                        fit(
                            p,
                            pos2(x + 62., cy + 11.),
                            &f.status(lib),
                            mono(12.),
                            f.color(),
                            row.width() - 76.,
                        );
                        if let Some(t) = self.threads.get(&f.id)
                            && t.unread > 0
                        {
                            text(
                                p,
                                row.right_center() - vec2(6., 10.),
                                Align2::RIGHT_CENTER,
                                t.unread,
                                mono(13.),
                                LEAF,
                            );
                        }
                        if res.clicked() {
                            clicked = Some(f.id.clone())
                        }
                    }
                });
        });
        if let Some(id) = clicked {
            self.active = id.clone();
            if self.online && !self.preview {
                let t = self.threads.entry(id.clone()).or_default();
                if !t.loaded && !t.loading {
                    t.loading = true;
                    t.error.clear();
                    self.request(json!({"type":"history","id":id}));
                }
            }
        }
        if !self.online {
            let c = right.center();
            if let Some(qr) = &self.qr {
                let side = (right.height() - 85.).min(256.);
                p.image(
                    qr.id(),
                    Rect::from_center_size(c - vec2(0., 25.), Vec2::splat(side)),
                    UV,
                    Color32::WHITE,
                );
                text(
                    &p,
                    c + vec2(0., side / 2. + 8.),
                    Align2::CENTER_CENTER,
                    &self.info,
                    mono(14.),
                    PAPER,
                );
                text(
                    &p,
                    c + vec2(0., side / 2. + 33.),
                    Align2::CENTER_CENTER,
                    "This signs you in as online for this session.",
                    mono(13.),
                    MINT,
                );
            } else {
                logo(&p, c - vec2(23., 95.), 1.3);
                text(
                    &p,
                    c - vec2(0., 39.),
                    Align2::CENTER_CENTER,
                    "Steam chat",
                    title(34.),
                    PAPER,
                );
                for (i, s) in [
                    "Connect with Steam Guard to chat here and see who’s playing.",
                    "You’ll appear online until you disconnect or quit Arcade.",
                    "Your chat session stays in memory.",
                ]
                .into_iter()
                .enumerate()
                {
                    text(
                        &p,
                        c + vec2(0., 12. + 24. * i as f32),
                        Align2::CENTER_CENTER,
                        s,
                        mono(13.),
                        MINT,
                    );
                }
                if !self.info.is_empty() {
                    text(
                        &p,
                        c + vec2(0., 106.),
                        Align2::CENTER_CENTER,
                        &self.info,
                        mono(13.),
                        LEAF,
                    );
                }
            }
            return;
        }
        let Some(f) = self.people.iter().find(|f| f.id == self.active) else {
            text(
                &p,
                right.center(),
                Align2::CENTER_CENTER,
                "Select a friend to chat",
                title(24.),
                PAPER,
            );
            return;
        };
        let id = f.id.clone();
        let t = self.threads.entry(id.clone()).or_default();
        t.unread = 0;
        fit(
            &p,
            right.min + vec2(0., 24.),
            &f.name,
            title(22.),
            PAPER,
            right.width() - 8.,
        );
        fit(
            &p,
            right.min + vec2(0., 49.),
            &f.status(lib),
            mono(13.),
            f.color(),
            right.width() - 8.,
        );
        line(
            &p,
            right.left_top() + vec2(0., 66.),
            right.right_top() + vec2(0., 66.),
            LINE,
        );
        let history = Rect::from_min_max(right.min + vec2(0., 78.), right.max - vec2(0., 87.));
        if t.items.is_empty() {
            text(
                &p,
                history.center(),
                Align2::CENTER_CENTER,
                if t.loading {
                    "Loading conversation…"
                } else {
                    "No recent messages"
                },
                mono(14.),
                MINT,
            );
        }
        ui.scope_builder(UiBuilder::new().max_rect(history), |ui| {
            ui.set_clip_rect(history);
            ScrollArea::vertical()
                .stick_to_bottom(true)
                .id_salt(("conversation", &id))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(history.width() - 12.);
                    for m in &t.items {
                        let name = if m.mine { "You" } else { &f.name };
                        ui.label(
                            RichText::new(format!("{name}    {}", clock(m.time)))
                                .font(mono(12.))
                                .color(if m.mine { LEAF } else { MINT }),
                        );
                        ui.add_space(3.);
                        ui.add(
                            Label::new(RichText::new(&m.text).font(font("reg", 16.)).color(PAPER))
                                .wrap()
                                .selectable(true),
                        );
                        ui.add_space(17.);
                    }
                });
        });
        let field = boxat(
            right.left(),
            right.bottom() - 57.,
            right.width() - 120.,
            44.,
        );
        cut(&p, field, DARK, LINE, 8.);
        let field_id = ui.id().with(("message", &id));
        let res = ui.put(
            field.shrink2(vec2(12., 10.)),
            TextEdit::singleline(&mut t.draft)
                .id(field_id)
                .interactive(!t.pending)
                .frame(false)
                .font(font("reg", 15.))
                .desired_width(field.width() - 24.)
                .hint_text("Write a message…"),
        );
        let ready = !t.pending && !t.draft.trim().is_empty() && t.draft.len() <= 2000;
        let button = key(
            ui,
            boxat(right.right() - 108., field.top(), 108., 44.),
            if t.pending { "Sending" } else { "Send" },
            None,
            ready,
        );
        let error = if t.draft.len() > 2000 {
            "Message exceeds 2,000 bytes"
        } else {
            &t.error
        };
        fit(
            &p,
            field.left_top() - vec2(0., 15.),
            error,
            mono(12.),
            RED,
            right.width(),
        );
        if ready
            && !self.preview
            && (button.clicked() || res.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
        {
            let data = json!({"type":"send","id":id,"text":t.draft});
            t.error.clear();
            t.pending = true;
            res.request_focus();
            if !self.request(data) {
                self.end("Disconnected. Message not sent.".into())
            }
        }
    }
}
fn clock(time: u64) -> String {
    let seconds = time as libc::time_t;
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r initializes our buffer on success.
    unsafe {
        if libc::localtime_r(&seconds, tm.as_mut_ptr()).is_null() {
            return String::new();
        }
        let v = tm.assume_init();
        format!(
            "{:02}:{:02}  {:02}/{:02}",
            v.tm_hour,
            v.tm_min,
            v.tm_mday,
            v.tm_mon + 1
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roster_tracks_presence() {
        let ctx = Context::default();
        let lib = Library::default();
        let mut chat = Chat::default();
        let roster = |state| Event::Roster {
            people: vec![
                Person {
                    id: "a".into(),
                    state: 0,
                    ..Default::default()
                },
                Person {
                    id: "b".into(),
                    state: 1,
                    ..Default::default()
                },
                Person {
                    id: "c".into(),
                    state,
                    game: 220,
                    name: "Zephyr".into(),
                    ..Default::default()
                },
                Person {
                    id: "d".into(),
                    state: 3,
                    ..Default::default()
                },
            ],
        };
        chat.apply(&ctx, &lib, roster(1));
        assert_eq!(
            chat.people
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["c", "b", "d", "a"]
        );
        chat.active = "c".into();
        chat.apply(&ctx, &lib, roster(0));
        assert_eq!(chat.people[0].id, "b");
        assert_eq!(chat.active, "c");
    }
    #[test]
    fn chat_orders_history_and_deduplicates_echo() {
        let mut t = Conversation::default();
        let msg = |time| Message {
            text: "hi".into(),
            time,
            ordinal: 0,
            mine: true,
        };
        t.merge(vec![msg(2)]);
        t.merge(vec![msg(2), msg(1)]);
        assert_eq!(t.items.len(), 2);
        assert_eq!(t.items[0].time, 1);
    }
}
