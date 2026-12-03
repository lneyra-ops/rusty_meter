#![warn(clippy::all, rust_2018_idioms)]
#![allow(clippy::collapsible_if)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // hide console window on Windows in release

use std::time::Duration;
use tokio::runtime::Runtime;

// When compiling natively:
#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result<()> {
    env_logger::init(); // Log to stderr (if you run with `RUST_LOG=debug`).

    // One RailMeter at a time: a second start brings the open window forward.
    if let rusty_meter::profile::Instance::Running(pid) = rusty_meter::profile::claim_instance() {
        rusty_meter::winpos::focus_process(pid);
        return Ok(());
    }

    // tokio threading to not block ui on long threads, see:
    // https://github.com/emilk/egui/discussions/521#discussioncomment-3462382
    // https://github.com/parasyte/egui-tokio-example/blob/main/src/main.rs
    let rt = Runtime::new().expect("Unable to create Runtime");

    // Enter the runtime so that `tokio::spawn` is available immediately.
    let _enter = rt.enter();

    // Execute the runtime in its own thread.
    // The future doesn't have to do anything. In this example, it just sleeps forever.
    std::thread::spawn(move || {
        rt.block_on(async {
            loop {
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        })
    });

    let launch = rusty_meter::profile::resolve_launch();
    // Open where the window was last (fitted to the monitors connected now).
    // The app checks the place again on its first frame, in exact pixels.
    rusty_meter::winpos::dpi_aware();
    rusty_meter::winpos::init(&launch.app_id);
    let saved = rusty_meter::winpos::load();
    let mons = rusty_meter::winpos::monitors();
    let mut viewport = egui::ViewportBuilder::default()
        .with_min_inner_size([180.0, 160.0])
        // the saved place is already fitted to its own monitor; eframe would
        // cut the size to the main monitor's
        .with_clamp_size_to_monitor_size(false)
        .with_title(launch.title)
        .with_icon(load_icon());
    match saved
        .get(&saved.last)
        .filter(rusty_meter::winpos::sane)
        .map(|g| rusty_meter::winpos::fit(&g, &mons))
    {
        Some(g) => {
            // winit takes the size at the target monitor's scale and the
            // position at the scale of the monitor a new window starts on
            let start = mons
                .iter()
                .find(|m| m.primary)
                .map(|m| m.scale)
                .unwrap_or(g.scale);
            // eframe multiplies both by the interface zoom it restores
            let zoom = if saved.zoom.is_finite() {
                saved.zoom.clamp(0.5, 4.0)
            } else {
                1.0
            };
            viewport = viewport
                .with_inner_size([g.w as f32 / g.scale / zoom, g.h as f32 / g.scale / zoom])
                .with_position([g.x as f32 / start / zoom, g.y as f32 / start / zoom]);
        }
        None => viewport = viewport.with_inner_size([1440.0, 940.0]),
    }
    let native_options = eframe::NativeOptions {
        viewport,
        // the app keeps its own window places (per window kind, per monitor)
        persist_window: false,
        ..Default::default()
    };
    eframe::run_native(
        &launch.app_id,
        native_options,
        Box::new(|cc| {
            // This gives us image support:
            egui_extras::install_image_loaders(&cc.egui_ctx);

            Ok(Box::new(rusty_meter::MyApp::new(cc)))
        }),
    )
}

// When compiling to web using trunk:
#[cfg(target_arch = "wasm32")]
fn main() {
    // Redirect `log` message to `console.log` and friends:
    eframe::WebLogger::init(log::LevelFilter::Debug).ok();

    let web_options = eframe::WebOptions::default();

    wasm_bindgen_futures::spawn_local(async {
        eframe::WebRunner::new()
            .start(
                "the_canvas_id", // hardcode it
                web_options,
                Box::new(|cc| Box::new(rusty_meter::MyApp::new(cc))),
            )
            .await
            .expect("failed to start eframe");
    });
}

// The RailMeter icon (the .exe itself gets railmeter.ico from build.rs).
fn load_icon() -> egui::viewport::IconData {
    rusty_meter::app_icon()
}
