mod art;
mod chat;
mod steam;
mod ui;
mod vdf;
use eframe::egui;
fn main() -> eframe::Result<()> {
    let lib = steam::Library::scan(steam::root());
    let mut args = std::env::args_os().skip(1);
    let flag = args.next();
    if flag.as_deref() == Some(std::ffi::OsStr::new("--scan")) {
        lib.summary();
        for g in lib.games.iter().filter(|g| g.tool) {
            println!("Other: {}", g.name)
        }
        return Ok(());
    }
    if flag.as_deref() == Some(std::ffi::OsStr::new("--card-list")) {
        println!("{}", lib.card_jobs(false));
        return Ok(());
    }
    let snapshot = if flag.as_deref() == Some(std::ffi::OsStr::new("--snapshot")) {
        args.next().map(Into::into)
    } else {
        None
    };
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("aridlin-arcade")
            .with_inner_size([1240., 820.])
            .with_min_inner_size([790., 550.]),
        ..Default::default()
    };
    eframe::run_native(
        "Aridlin Arcade",
        opts,
        Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, lib, snapshot)))),
    )
}
