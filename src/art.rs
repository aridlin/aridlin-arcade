use eframe::egui::*;
use std::{collections::HashMap, path::PathBuf, sync::mpsc, thread};
pub const INK: Color32 = Color32::from_rgb(3, 28, 16);
pub const DARK: Color32 = Color32::from_rgb(9, 44, 26);
pub const LINE: Color32 = Color32::from_rgb(33, 108, 65);
pub const MINT: Color32 = Color32::from_rgb(171, 203, 171);
pub const LEAF: Color32 = Color32::from_rgb(134, 238, 118);
pub const PAPER: Color32 = Color32::from_rgb(244, 241, 217);
pub const RED: Color32 = Color32::from_rgb(255, 132, 110);
pub const UV: Rect = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
pub enum Kind {
    Poster,
    Hero,
    Avatar,
    Header,
}
type Job = (Kind, PathBuf);
pub struct Art {
    sender: mpsc::Sender<Job>,
    receiver: mpsc::Receiver<(Job, Option<ColorImage>)>,
    cache: HashMap<Job, (Option<TextureHandle>, u64)>,
    frame: u64,
    pub pending: usize,
    pub mast: TextureHandle,
    pub fold: TextureHandle,
    pub rule: TextureHandle,
}
fn decode((kind, path): &Job) -> Option<ColorImage> {
    let mut loader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    loader.limits(limits);
    let src = loader.decode().ok()?;
    let (w, h) = match kind {
        Kind::Poster => (340, 510),
        Kind::Hero => (1500, 480),
        Kind::Avatar => (80, 80),
        Kind::Header => (400, 200),
    };
    let mut img = src.thumbnail(w, h).to_rgba8();
    if *kind == Kind::Hero {
        // Ordered dots bridge the ink field and full-color game artwork.
        let width = img.width() as f32;
        let bayer = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        for (x, y, p) in img.enumerate_pixels_mut() {
            let t = x as f32 / width;
            if t > 0.66 {
                continue;
            }
            let blend = ((t - 0.32) / 0.34).clamp(0., 1.);
            let dot = (bayer[(y as usize / 2) % 4][(x as usize / 2) % 4] as f32 + 0.5) / 16.;
            let amount = blend * 0.68 + if dot < blend { 0.32 } else { 0. };
            for (dst, bg) in p.0.iter_mut().zip([3., 28., 16.]) {
                *dst = (bg + (*dst as f32 - bg) * amount) as u8
            }
        }
    }
    Some(ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        &img,
    ))
}
impl Art {
    pub fn new(ctx: &Context) -> Self {
        let (sender, jobs) = mpsc::channel::<Job>();
        let (tx, receiver) = mpsc::channel();
        let wake = ctx.clone();
        thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                let result = decode(&job);
                if tx.send((job, result)).is_err() {
                    break;
                }
                wake.request_repaint();
            }
        });
        let tex = |data: &[u8]| {
            let img = image::load_from_memory(data).unwrap().to_rgba8();
            ctx.load_texture(
                "press",
                ColorImage::from_rgba_unmultiplied(
                    [img.width() as usize, img.height() as usize],
                    &img,
                ),
                TextureOptions::NEAREST,
            )
        };
        Self {
            sender,
            receiver,
            cache: Default::default(),
            frame: 0,
            pending: 0,
            mast: tex(include_bytes!("../art/press_mast.png")),
            fold: tex(include_bytes!("../art/press_fold.png")),
            rule: tex(include_bytes!("../art/press_rule.png")),
        }
    }
    pub fn tick(&mut self, ctx: &Context) {
        self.frame += 1;
        for (job, pixels) in self.receiver.try_iter() {
            self.pending -= 1;
            if let Some((tex, _)) = self.cache.get_mut(&job) {
                *tex = pixels.map(|img| ctx.load_texture("steam", img, TextureOptions::LINEAR))
            }
        }
        if self.cache.len() > 100 {
            self.cache.retain(|(kind, _), (_, seen)| {
                self.frame - *seen < if *kind == Kind::Hero { 2 } else { 12 }
            })
        }
        if self.cache.keys().filter(|(k, _)| *k == Kind::Hero).count() > 5 {
            self.cache
                .retain(|(k, _), (_, seen)| *k != Kind::Hero || self.frame - *seen <= 1)
        }
    }
    pub fn image(&mut self, p: &Painter, r: Rect, path: Option<&PathBuf>, kind: Kind) -> bool {
        let Some(file) = path else { return false };
        let key = (kind, file.clone());
        let (tex, seen) = self.cache.entry(key.clone()).or_insert_with(|| {
            if self.sender.send(key).is_ok() {
                self.pending += 1;
            }
            (None, self.frame)
        });
        *seen = self.frame;
        let Some(t) = tex else { return false };
        let ratio = r.aspect_ratio() / t.aspect_ratio();
        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(ratio.min(1.), (1. / ratio).min(1.)));
        p.image(t.id(), r, uv, Color32::WHITE);
        true
    }
}
pub fn setup(ctx: &Context) {
    let mut defs = FontDefinitions::default();
    for (name, data) in [
        (
            "archivo",
            include_bytes!("../art/archivo_black.ttf").as_slice(),
        ),
        ("plex", include_bytes!("../art/plex_bold.ttf").as_slice()),
        ("reg", include_bytes!("../art/plex_mono.ttf").as_slice()),
    ] {
        defs.font_data
            .insert(name.into(), FontData::from_static(data).into());
        let mut fallback = defs.families[&FontFamily::Proportional].clone();
        fallback.insert(0, name.to_owned());
        defs.families
            .insert(FontFamily::Name(name.into()), fallback);
    }
    ctx.set_fonts(defs);
    ctx.style_mut(|s| {
        s.visuals = Visuals::dark();
        s.visuals.panel_fill = INK;
        s.visuals.window_fill = DARK;
        s.visuals.selection.bg_fill = LINE;
        s.visuals.override_text_color = Some(PAPER);
        s.visuals.widgets.active.bg_fill = LEAF;
        s.visuals.widgets.hovered.bg_fill = LINE;
        s.visuals.widgets.inactive.bg_fill = LINE;
        s.visuals.extreme_bg_color = INK;
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1., LINE);
        s.spacing.scroll.bar_width = 6.;
        s.spacing.item_spacing = vec2(0., 0.);
        s.override_font_id = Some(mono(14.));
    });
}
pub fn font(f: &str, n: f32) -> FontId {
    FontId::new(n, FontFamily::Name(f.into()))
}
pub fn mono(n: f32) -> FontId {
    font("plex", n)
}
pub fn title(n: f32) -> FontId {
    font("archivo", n)
}
pub fn boxat(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn line(p: &Painter, a: Pos2, b: Pos2, c: Color32) {
    p.line_segment([a, b], Stroke::new(1., c));
}
pub fn text(p: &Painter, at: Pos2, align: Align2, s: impl ToString, f: FontId, color: Color32) {
    let mut job = text::LayoutJob::simple_singleline(s.to_string(), f.clone(), color);
    if f.family == FontFamily::Name("archivo".into()) {
        job.sections[0].format.extra_letter_spacing = -0.04 * f.size;
    }
    let galley = p.layout_job(job);
    let origin = align.anchor_size(at, galley.size()).min;
    p.galley(origin, galley, color);
}
pub fn fit(p: &Painter, at: Pos2, s: &str, f: FontId, c: Color32, w: f32) {
    let mut job = text::LayoutJob::simple_singleline(s.to_owned(), f, c);
    job.wrap = text::TextWrapping::truncate_at_width(w.max(1.));
    let g = p.layout_job(job);
    let start = at - vec2(0., g.size().y * 0.5);
    p.galley(start, g, c);
}
pub fn cut(p: &Painter, r: Rect, bg: Color32, edge: Color32, n: f32) {
    p.add(Shape::convex_polygon(
        vec![
            r.left_top(),
            r.right_top() - vec2(n, 0.),
            r.right_top() + vec2(0., n),
            r.right_bottom(),
            r.left_bottom(),
        ],
        bg,
        Stroke::new(1., edge),
    ));
}
pub fn logo(p: &Painter, at: Pos2, scale: f32) {
    for i in 0..3 {
        let o = at + vec2(i as f32 * 10. * scale, 0.);
        p.add(Shape::convex_polygon(
            [(0., 12.), (10., -12.), (17., -12.), (7., 12.)]
                .map(|(x, y)| o + vec2(x, y) * scale)
                .to_vec(),
            LEAF,
            Stroke::NONE,
        ));
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Library,
    Storage,
    Proton,
    Friends,
    Refresh,
    Star,
    Play,
    Adjust,
    Search,
    Close,
    Overlay,
    Folder,
    Chat,
    Down,
    Sort,
    Download,
    Grid,
    List,
}
pub fn icon(p: &Painter, c: Pos2, k: Icon, col: Color32) {
    let st = Stroke::new(1.7, col);
    let at = |x: f32, y: f32| c + vec2(x, y);
    let path = |pts: &[(f32, f32)]| {
        p.add(Shape::line(
            pts.iter().map(|&(x, y)| at(x, y)).collect(),
            st,
        ));
    };
    let circle = |x, y, r| {
        p.circle_stroke(at(x, y), r, st);
    };
    let rect = |x, y, w, h| {
        p.rect_stroke(
            Rect::from_min_size(at(x, y), vec2(w, h)),
            1.,
            st,
            StrokeKind::Middle,
        );
    };
    use Icon::*;
    match k {
        Library => {
            for i in [-8., -4., 0.] {
                path(&[(i, -7.), (i, 7.)]);
            }
            path(&[(4., -7.), (8., 7.)]);
        }
        Storage => {
            rect(-8., -7., 16., 6.);
            rect(-8., 2., 16., 6.);
            for y in [-4., 5.] {
                path(&[(3., y), (5., y)])
            }
        }
        Proton => {
            path(&[(-4., -8.), (4., -8.)]);
            path(&[
                (-2., -8.),
                (-2., -2.),
                (-8., 7.),
                (8., 7.),
                (2., -2.),
                (2., -8.),
            ]);
            path(&[(-4., 2.), (4., 2.)])
        }
        Friends => {
            circle(-3., -4., 3.2);
            path(&[
                (-9., 7.),
                (-9., 5.),
                (-6., 2.),
                (0., 2.),
                (3., 5.),
                (3., 7.),
            ]);
            path(&[(3., -7.), (6., -5.), (6., -2.), (4., 0.)]);
            path(&[(5., 2.), (9., 5.), (9., 7.)]);
        }
        Refresh => {
            p.add(Shape::line(
                (0..30)
                    .map(|i| c + Vec2::angled(0.2 + i as f32 * 0.18) * 7.)
                    .collect(),
                st,
            ));
            path(&[(6., -8.), (6., -3.), (1., -3.)]);
        }
        Star => {
            p.add(Shape::closed_line(
                (0..10)
                    .map(|i| {
                        c + Vec2::angled(
                            -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.,
                        ) * if i % 2 == 0 { 9. } else { 4.5 }
                    })
                    .collect(),
                st,
            ));
        }
        Play => {
            p.add(Shape::convex_polygon(
                vec![at(-5., -8.), at(8., 0.), at(-5., 8.)],
                col,
                Stroke::NONE,
            ));
        }
        Adjust => {
            for (x, y) in [(-3., -5.), (3., 1.), (-2., 7.)] {
                path(&[(-8., y), (x - 2., y)]);
                circle(x, y, 2.);
                path(&[(x + 2., y), (8., y)]);
            }
        }
        Search => {
            circle(-2., -2., 5.7);
            path(&[(2., 2.), (8., 8.)]);
        }
        Close => {
            path(&[(-6., -6.), (6., 6.)]);
            path(&[(-6., 6.), (6., -6.)]);
        }
        Overlay => {
            rect(-8., -7., 16., 13.);
            rect(-2., -1., 10., 7.);
        }
        Folder => path(&[
            (-8., 7.),
            (-8., -6.),
            (-2., -6.),
            (0., -3.),
            (8., -3.),
            (8., 7.),
            (-8., 7.),
        ]),
        Chat => path(&[
            (-8., -7.),
            (8., -7.),
            (8., 4.),
            (-1., 4.),
            (-6., 8.),
            (-6., 4.),
            (-8., 4.),
            (-8., -7.),
        ]),
        Down => path(&[(-5., -2.), (0., 3.), (5., -2.)]),
        Sort => {
            path(&[(-7., -5.), (2., -5.)]);
            path(&[(-7., 0.), (-1., 0.)]);
            path(&[(-7., 5.), (-4., 5.)]);
            path(&[(5., -7.), (5., 7.), (1., 3.)]);
            path(&[(5., 7.), (9., 3.)]);
        }
        Download => {
            path(&[(-8., 4.), (-8., 8.), (8., 8.), (8., 4.)]);
            path(&[(0., -8.), (0., 3.), (-4., -1.)]);
            path(&[(0., 3.), (4., -1.)]);
        }
        Grid => {
            for x in [-7., 2.] {
                for y in [-7., 2.] {
                    rect(x, y, 5., 5.);
                }
            }
        }
        List => {
            for y in [-6., 0., 6.] {
                path(&[(-8., y), (-5., y)]);
                path(&[(-2., y), (8., y)]);
            }
        }
    }
}
pub fn hit(ui: &Ui, r: Rect, id: impl std::hash::Hash) -> Response {
    ui.interact(r, ui.id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
}
pub fn key(ui: &Ui, r: Rect, label: &str, k: Option<Icon>, primary: bool) -> Response {
    let res = hit(ui, r, (label, r.min.x as i32, r.min.y as i32));
    let hot = res.hovered() || res.has_focus();
    let bg = match (primary, hot) {
        (true, true) => PAPER,
        (true, false) => LEAF,
        (false, true) => LINE,
        _ => DARK,
    };
    let fg = if primary { INK } else { PAPER };
    let p = ui.painter();
    cut(p, r, bg, if primary || hot { LEAF } else { LINE }, 8.);
    let x = if label.is_empty() {
        0.
    } else {
        -(label.chars().count() as f32 * 4.2 + 6.)
    };
    if let Some(i) = k {
        icon(
            p,
            r.center() + vec2(x, 0.),
            i,
            if primary { INK } else { LEAF },
        );
    }
    if !label.is_empty() {
        text(
            p,
            r.center() + vec2(if k.is_some() { 12. } else { 0. }, 0.),
            Align2::CENTER_CENTER,
            label,
            mono(14.),
            fg,
        );
    }
    res
}
