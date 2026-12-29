#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(dead_code)]

// Backend dipakai langsung dari app Tauri (satu sumber kode).
#[path = "../../src-tauri/src/ai_setup.rs"]
mod ai_setup;
#[path = "../../src-tauri/src/audio.rs"]
mod audio;
#[path = "../../src-tauri/src/config.rs"]
mod config;
#[path = "../../src-tauri/src/fx.rs"]
mod fx;
#[path = "../../src-tauri/src/tts.rs"]
mod tts;
#[path = "../../src-tauri/src/tts_util.rs"]
mod tts_util;
#[path = "../../src-tauri/src/voice_ai.rs"]
mod voice_ai;

use audio::{AudioCmd, AudioSettings, Devices, Levels};
use config::Config;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

struct App {
    cfg: Config,
    tx: Sender<AudioCmd>,
    errors: Receiver<String>,
    devices: Devices,
    search: String,
    status: String,
    paused: bool,
}

impl App {
    fn new(ctx: egui::Context) -> Self {
        // config sama dengan app lama; di sini hanya dibaca, tidak disimpan
        let path = PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
            .join("com.rustboard.app")
            .join("config.json");
        let cfg = if path.exists() { config::load(&path) } else { Config::default() };

        let (err_tx, errors) = channel();
        let tx = audio::spawn(Arc::new(Levels::default()), move |msg| {
            let _ = err_tx.send(msg);
            ctx.request_repaint();
        });
        let (dev_tx, dev_rx) = channel();
        let _ = tx.send(AudioCmd::Configure(AudioSettings::from_config(&cfg)));
        let _ = tx.send(AudioCmd::Devices(dev_tx));
        let devices = dev_rx.recv().unwrap_or(Devices { outputs: vec![], inputs: vec![], cable: None });

        App { cfg, tx, errors, devices, search: String::new(), status: String::new(), paused: false }
    }

    fn apply(&self) {
        let _ = self.tx.send(AudioCmd::Configure(AudioSettings::from_config(&self.cfg)));
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Ok(e) = self.errors.try_recv() {
            self.status = e;
        }

        egui::TopBottomPanel::top("bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("Rustboard");
                ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Cari suara..."));
                if ui.button("Stop").clicked() {
                    let _ = self.tx.send(AudioCmd::Stop);
                    self.paused = false;
                }
                if ui.button(if self.paused { "Lanjut" } else { "Jeda" }).clicked() {
                    self.paused = !self.paused;
                    let _ = self.tx.send(if self.paused { AudioCmd::Pause } else { AudioCmd::Resume });
                }
            });
            ui.horizontal(|ui| {
                let mut changed = ui
                    .add(egui::Slider::new(&mut self.cfg.volume, 0..=100).text("Volume"))
                    .changed();
                egui::ComboBox::from_label("Output")
                    .selected_text(self.cfg.primary_output.clone())
                    .show_ui(ui, |ui| {
                        for d in &self.devices.outputs {
                            changed |= ui
                                .selectable_value(&mut self.cfg.primary_output, d.clone(), d)
                                .changed();
                        }
                    });
                egui::ComboBox::from_label("Preset")
                    .selected_text(
                        self.cfg.presets.get(self.cfg.selected_preset).map(|p| p.name.clone()).unwrap_or_default(),
                    )
                    .show_ui(ui, |ui| {
                        for (i, p) in self.cfg.presets.iter().enumerate() {
                            ui.selectable_value(&mut self.cfg.selected_preset, i, &p.name);
                        }
                    });
                changed |= ui.checkbox(&mut self.cfg.overlap, "Tumpuk").changed();
                if changed {
                    self.apply();
                }
            });
            ui.add_space(6.0);
        });

        if !self.status.is_empty() {
            egui::TopBottomPanel::bottom("status").show(ctx, |ui| ui.label(&self.status));
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            let sounds = self.cfg.presets.get(self.cfg.selected_preset).map(|p| p.sounds.as_slice()).unwrap_or_default();
            if sounds.is_empty() {
                ui.label("Belum ada suara. Tambah dulu lewat app lama.");
                return;
            }
            let q = self.search.to_lowercase();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for s in sounds.iter().filter(|s| s.name.to_lowercase().contains(&q)) {
                        let tile = egui::Button::new(&s.name).wrap();
                        if ui.add_sized([150.0, 80.0], tile).clicked() {
                            // ponytail: file pertama saja; acak multi-file menyusul bersama hotkey
                            if let Some(file) = s.files.first() {
                                let _ = self.tx.send(AudioCmd::Play {
                                    file: file.clone(),
                                    volume: s.volume as f32 / 100.0,
                                    looped: s.looped,
                                    fx: fx::active_index(true, &s.fx),
                                });
                                self.paused = false;
                                self.status.clear();
                            }
                        }
                    }
                });
            });
        });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Rustboard",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc.egui_ctx.clone())))),
    )
}
