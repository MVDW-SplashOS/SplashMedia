use gtk::prelude::*;
use splash_media::{gui, ui, APP_ID};

fn main() -> gtk::glib::ExitCode {
    let app = ui::application(APP_ID, gtk::gio::ApplicationFlags::HANDLES_OPEN);
    app.connect_startup(gui::startup);
    app.connect_activate(|app| {
        gui::activate(app);
    });
    app.connect_open(|app, files, hint| gui::open(app, files, hint.strip_prefix("at=").and_then(|t| t.parse().ok())));
    // splash-media --at=SECONDS FILE: a film at that moment (from a search).
    // An option cannot reach a window that is open already; the hint does.
    let args: Vec<_> = std::env::args_os().collect();
    let at = args.get(1).and_then(|a| a.to_str()?.strip_prefix("--at=")?.parse::<f64>().ok());
    let (Some(at), Some(file)) = (at, args.get(2)) else { return app.run() };
    if let Err(e) = app.register(gtk::gio::Cancellable::NONE) {
        eprintln!("splash-media: {e}");
        return gtk::glib::ExitCode::FAILURE;
    }
    app.open(&[gtk::gio::File::for_commandline_arg(file)], &format!("at={at}"));
    if app.is_remote() {
        let _ = app.dbus_connection().map(|b| b.flush_sync(gtk::gio::Cancellable::NONE));
        return gtk::glib::ExitCode::SUCCESS;
    }
    app.run_with_args(&args[..1].iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>())
}
