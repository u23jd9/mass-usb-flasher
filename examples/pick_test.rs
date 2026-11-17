//! Verify the fixed async picker (spawn_pick_file/spawn_pick_folder) in eframe.
//! MUF_PICK_TEST=file|folder auto-spawns a dialog 1s after start; polls result.
use eframe::egui;
use std::sync::mpsc::Receiver;
use std::time::Instant;

struct App {
    last: String,
    started: Instant,
    auto_done: bool,
    rx: Option<Receiver<Option<std::path::PathBuf>>>,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(rx) = &self.rx {
            if let Ok(p) = rx.try_recv() {
                self.last = format!("RESULT -> {:?}", p);
                eprintln!("RESULT: {}", self.last);
                self.rx = None;
            }
        }
        if !self.auto_done && self.started.elapsed() > std::time::Duration::from_secs(1) {
            self.auto_done = true;
            let mode = std::env::var("MUF_PICK_TEST").unwrap_or_default();
            match mode.as_str() {
                "file" => {
                    self.rx = Some(mass_usb_flasher::picker::spawn_pick_file());
                    self.last = "spawn_pick_file: dialog opening (non-blocking)...".into();
                    eprintln!("SPAWNED file picker");
                }
                "folder" => {
                    self.rx = Some(mass_usb_flasher::picker::spawn_pick_folder());
                    self.last = "spawn_pick_folder: dialog opening (non-blocking)...".into();
                    eprintln!("SPAWNED folder picker");
                }
                _ => {}
            }
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Fixed async picker test");
            ui.label(format!("uid: {}", unsafe { libc::geteuid() }));
            if ui.button("Pick image file").clicked() {
                self.rx = Some(mass_usb_flasher::picker::spawn_pick_file());
            }
            if ui.button("Pick folder").clicked() {
                self.rx = Some(mass_usb_flasher::picker::spawn_pick_folder());
            }
            ui.separator();
            ui.label(&self.last);
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("async picker test")
            .with_inner_size([520.0, 260.0]),
        ..Default::default()
    };
    eframe::run_native(
        "async-pick-test",
        options,
        Box::new(|_cc| {
            Ok(Box::new(App {
                last: "idle".into(),
                started: Instant::now(),
                auto_done: false,
                rx: None,
            }))
        }),
    )
}