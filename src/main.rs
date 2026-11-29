mod alerts;
mod app;
mod config;
mod engine;
mod icmp;

use config::Config;

fn main() -> eframe::Result {
    let cfg = Config::load();
    let mut args = app::StartArgs {
        hosts: Vec::new(),
        interval: None,
        timeout: None,
        minimized: false,
    };
    let mut minimized = cfg.start_minimized;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-i" | "/i" => args.interval = it.next().and_then(|v| v.parse().ok()),
            "-w" | "/w" => args.timeout = it.next().and_then(|v| v.parse().ok()),
            "-minimized" | "/minimized" | "--minimized" => minimized = true,
            "-h" | "--help" => {
                println!("Usage: pingwall [-i interval_s] [-w timeout_s] [-minimized] [host...] [file...]");
                return Ok(());
            }
            _ => {
                let p = std::path::Path::new(&a);
                if p.is_file() {
                    if let Ok(s) = std::fs::read_to_string(p) {
                        args.hosts.extend(s.lines().filter(|l| !l.trim().is_empty()).map(String::from));
                    }
                } else {
                    args.hosts.push(a);
                }
            }
        }
    }

    let mut vp = egui::ViewportBuilder::default()
        .with_title("PingWall")
        .with_app_id("pingwall")
        .with_inner_size([cfg.width.max(350.0), cfg.height.max(200.0)])
        .with_min_inner_size([350.0, 200.0]);
    if cfg.always_on_top {
        vp = vp.with_always_on_top();
    }
    args.minimized = minimized;
    let options = eframe::NativeOptions {
        viewport: vp,
        ..Default::default()
    };
    eframe::run_native(
        "PingWall",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, cfg, args)))),
    )
}
