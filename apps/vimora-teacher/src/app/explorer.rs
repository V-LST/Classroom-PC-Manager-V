//! Explicit recipient selection for files passed from Explorer.
use super::*;

pub(super) struct Request {
    path: std::path::PathBuf,
    chosen: BTreeSet<String>,
}

impl TeacherApp {
    pub(super) fn explorer_file(&mut self, ctx: &egui::Context, all: &[View]) {
        // A shell invocation must never bypass the teacher's application lock.
        if self.applock.locked {
            return;
        }
        if self.explorer.is_none() {
            self.explorer = crate::send_to_students::take().map(|path| Request {
                path,
                chosen: BTreeSet::new(),
            });
        }
        let Some(request) = &mut self.explorer else {
            return;
        };
        let mut open = true;
        let mut send = false;
        egui::Window::new(tr("Send to students"))
            .id(egui::Id::new("explorer-send-file"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.label(
                    request
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy(),
                );
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(280.0)
                    .show(ui, |ui| {
                        for student in all.iter().filter(|v| v.online) {
                            let mut chosen = request.chosen.contains(&student.key);
                            if ui.checkbox(&mut chosen, &student.label).changed() {
                                if chosen {
                                    request.chosen.insert(student.key.clone());
                                } else {
                                    request.chosen.remove(&student.key);
                                }
                            }
                        }
                    });
                let count = all
                    .iter()
                    .filter(|v| v.online && request.chosen.contains(&v.key))
                    .count();
                if !all.iter().any(|v| v.online) {
                    ui.label(tr("No students connected"));
                }
                ui.separator();
                send = ui
                    .add_enabled(
                        count > 0 && self.file_job.is_none(),
                        egui::Button::new(tr("Send to students").to_uppercase()),
                    )
                    .clicked();
            });
        if send {
            let request = self.explorer.take().unwrap();
            let targets: Vec<u64> = all
                .iter()
                .filter(|v| v.online && request.chosen.contains(&v.key))
                .map(|v| v.id)
                .collect();
            let who = recipients_label(all, &targets);
            // Capture recipients before asynchronous disk IO. A later selection or
            // reconnect must not redirect the file to a different session.
            self.file_job = Some(super::overlay::spawn_file_job(move || {
                let path = request.path;
                let file = vimora_core::fsutil::read_chat_file(&path)
                    .map(|(name, data)| (path, name, data))
                    .map_err(|e| e.to_string());
                Some(FileResult::ChatFile { targets, who, file })
            }));
        } else if !open {
            self.explorer = None;
        }
    }
}
