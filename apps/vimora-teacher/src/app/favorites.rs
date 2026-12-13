//! Saved, explicitly confirmed classroom shortcuts.
use super::*;
use crate::config::{FavoriteCommand, FavoriteKind};

pub(super) fn editor(ui: &mut egui::Ui, commands: &mut Vec<FavoriteCommand>) {
    ui.label(tr("Buyruqlar avtomatik bajarilmaydi."));
    ui.label(tr("Sevimlilarni sozlash izohi"));
    if ui.button(tr("Buyruq qo'shish").to_uppercase()).clicked() {
        commands.push(FavoriteCommand {
            toolbar: true,
            context_menu: true,
            ..Default::default()
        });
    }
    if commands.is_empty() {
        ui.label(tr("Sevimlilar bo'sh"));
    }
    let delete_id = ui.id().with("favorite-delete");
    let mut pending = ui.ctx().data(|d| d.get_temp::<usize>(delete_id));
    let mut remove = None;
    let mut movement = None;
    let count = commands.len();
    for (index, command) in commands.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.add_space(12.0);
            ui.separator();
            ui.add_space(8.0);
            ui.label(format!("{}. {}", index + 1, display_name(command)));
            ui.label(tr("Buyruq nomi"));
            ui.add(egui::TextEdit::singleline(&mut command.name).desired_width(f32::INFINITY));
            ui.label(tr("Buyruq turi"));
            egui::ComboBox::from_id_salt("kind")
                .selected_text(kind_label(command.kind))
                .show_ui(ui, |ui| {
                    for kind in [
                        FavoriteKind::Website,
                        FavoriteKind::Program,
                        FavoriteKind::PowerShell,
                        FavoriteKind::Cmd,
                        FavoriteKind::Bash,
                    ] {
                        ui.selectable_value(&mut command.kind, kind, kind_label(kind));
                    }
                });
            match command.kind {
                FavoriteKind::Website => {
                    ui.label(tr("Sayt yoki qidiruv so'rovi"));
                    ui.add(
                        egui::TextEdit::singleline(&mut command.value)
                            .desired_width(f32::INFINITY)
                            .hint_text("https://example.com"),
                    );
                    ui.label(tr("Sayt manzili izohi"));
                }
                FavoriteKind::Program => {
                    ui.label(tr("Dastur yo'li"));
                    ui.add(
                        egui::TextEdit::singleline(&mut command.value)
                            .desired_width(f32::INFINITY)
                            .hint_text(r"C:\Windows\System32\notepad.exe"),
                    );
                    ui.label(tr("Argumentlar (ixtiyoriy)"));
                    ui.add(
                        egui::TextEdit::singleline(&mut command.args).desired_width(f32::INFINITY),
                    );
                }
                _ => {
                    ui.label(tr("Buyruq matni"));
                    ui.add(
                        egui::TextEdit::multiline(&mut command.value)
                            .desired_width(f32::INFINITY)
                            .desired_rows(3),
                    );
                    ui.label(if command.kind == FavoriteKind::Bash {
                        tr("Faqat Linux uchun")
                    } else {
                        tr("Faqat Windows uchun")
                    });
                }
            }
            if let Some(reason) = validation_error(command) {
                ui.colored_label(ui_kit::palette(ui.ctx()).warning, reason);
            }
            ui.add_space(6.0);
            ui.label(tr("Qayerda ko'rsatish"));
            ui.checkbox(&mut command.toolbar, tr("Paneldagi sevimlilar menyusida"));
            ui.checkbox(&mut command.context_menu, tr("PKM menyusida ko'rsatish"));
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(index > 0, egui::Button::new("↑"))
                    .tip(tr("Yuqoriga"))
                    .clicked()
                {
                    movement = Some((index, index - 1));
                }
                if ui
                    .add_enabled(index + 1 < count, egui::Button::new("↓"))
                    .tip(tr("Pastga"))
                    .clicked()
                {
                    movement = Some((index, index + 1));
                }
                if pending == Some(index) {
                    if ui
                        .button(tr("O'chirishni tasdiqlash").to_uppercase())
                        .clicked()
                    {
                        remove = Some(index);
                    }
                    if ui.button(tr("Bekor qilish").to_uppercase()).clicked() {
                        pending = None;
                    }
                } else if ui
                    .button(tr("Sevimli buyruqni o'chirish").to_uppercase())
                    .clicked()
                {
                    pending = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        commands.remove(index);
        pending = None;
    } else if let Some((from, to)) = movement {
        commands.swap(from, to);
        pending = None;
    }
    ui.ctx().data_mut(|d| {
        d.remove::<usize>(delete_id);
        if let Some(index) = pending {
            d.insert_temp(delete_id, index);
        }
    });
}

pub(super) fn display_name(command: &FavoriteCommand) -> &str {
    if command.name.trim().is_empty() {
        tr("Nomsiz buyruq")
    } else {
        command.name.trim()
    }
}

pub(super) fn validation_error(command: &FavoriteCommand) -> Option<&'static str> {
    if command.name.trim().is_empty() {
        return Some(tr("Buyruq nomini kiriting"));
    }
    if command.value.trim().is_empty() {
        return Some(tr("Buyruq qiymatini kiriting"));
    }
    None
}

pub(super) fn unavailable_reason(
    command: &FavoriteCommand,
    online: bool,
    os: &str,
) -> Option<&'static str> {
    if let Some(reason) = validation_error(command) {
        return Some(reason);
    }
    if !online {
        return Some(tr("Kompyuter ulanmagan"));
    }
    let os = os.to_ascii_lowercase();
    match command.kind {
        FavoriteKind::Cmd | FavoriteKind::PowerShell if !os.contains("windows") => {
            Some(tr("Faqat Windows uchun"))
        }
        FavoriteKind::Bash if !os.contains("linux") => Some(tr("Faqat Linux uchun")),
        _ => None,
    }
}

fn kind_label(kind: FavoriteKind) -> &'static str {
    match kind {
        FavoriteKind::Website => tr("Sayt"),
        FavoriteKind::Program => tr("Dastur"),
        FavoriteKind::PowerShell => "PowerShell",
        FavoriteKind::Cmd => "CMD",
        FavoriteKind::Bash => "Bash",
    }
}

fn eligible(command: &FavoriteCommand, v: &View) -> bool {
    unavailable_reason(command, v.online, &v.os).is_none()
}

impl TeacherApp {
    pub(super) fn confirm_favorite(&mut self, command: FavoriteCommand, scope: &[&View]) {
        let ids: Vec<_> = scope
            .iter()
            .filter(|v| eligible(&command, v))
            .map(|v| v.id)
            .collect();
        if ids.is_empty() || command.name.trim().is_empty() || command.value.trim().is_empty() {
            return;
        }
        let text = tf!(
            "{name}\n{command}\nOluvchilar: {n}. Mavjud emas: {offline}.",
            name = command.name.clone(),
            command = format!(
                "{}: {} {}",
                kind_label(command.kind),
                command.value,
                command.args
            ),
            n = ids.len(),
            offline = scope.len() - ids.len()
        );
        self.ask(
            tr("Buyruq bajarilsinmi?"),
            text,
            tr("Ishga tushirish"),
            ConfirmAction::Favorite { command, ids },
        );
    }

    pub(super) fn execute_favorite(&mut self, command: FavoriteCommand, ids: &[u64]) {
        match command.kind {
            FavoriteKind::Website | FavoriteKind::Program => self.run_dialog(
                Dialog::Launch {
                    web: command.kind == FavoriteKind::Website,
                    terminal: false,
                    shell: 0,
                    code: String::new(),
                    run: false,
                    url: command.value.clone(),
                    program: command.value,
                    args: command.args,
                    bookmarks: vec![],
                    recent: vec![],
                },
                ids,
                false,
            ),
            FavoriteKind::PowerShell | FavoriteKind::Cmd | FavoriteKind::Bash => {
                let shell = match command.kind {
                    FavoriteKind::Cmd => 1,
                    FavoriteKind::Bash => 2,
                    _ => 0,
                };
                self.send_terminal(ids, shell, command.value.trim());
            }
        }
    }

    pub(super) fn favorites_toolbar(&mut self, ui: &mut egui::Ui, all: &[View]) {
        let commands = self.cfg.read().unwrap().favorite_commands.clone();
        let scope: Vec<_> = all.iter().filter(|v| self.in_tab(v)).collect();
        let mut chosen = None;
        let mut edit = false;
        ui.menu_button(tr("Sevimlilar").to_uppercase(), |ui| {
            ui.set_min_width(240.0);
            ui.label(tr("Joriy varaqdagi barcha kompyuterlar"));
            ui.separator();
            if !commands.iter().any(|c| c.toolbar) {
                ui.label(tr("Sevimlilar bo'sh"));
            }
            egui::ScrollArea::vertical()
                .id_salt("toolbar-favorites")
                .max_height(300.0)
                .show(ui, |ui| {
                    for command in commands.iter().filter(|c| c.toolbar) {
                        let available = scope.iter().filter(|v| eligible(command, v)).count();
                        let hint = validation_error(command)
                            .map(String::from)
                            .unwrap_or_else(|| tf!("Mavjud oluvchilar: {n}", n = available));
                        if ui
                            .add_enabled(
                                available > 0,
                                egui::Button::new(display_name(command).to_uppercase()),
                            )
                            .tip(&hint)
                            .clicked()
                        {
                            chosen = Some(command.clone());
                            ui.close_menu();
                        }
                    }
                });
            ui.separator();
            if ui
                .button(tr("Buyruqlarni sozlash").to_uppercase())
                .clicked()
            {
                edit = true;
                ui.close_menu();
            }
        });
        if let Some(command) = chosen {
            self.confirm_favorite(command, &scope);
        }
        if edit {
            self.open_dialog(Dialog::Settings(SettingsTab::Favorites));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{display_name, unavailable_reason, validation_error};
    use crate::config::{FavoriteCommand, FavoriteKind, TeacherConfig};

    #[test]
    fn availability_checks_fields_connection_and_os() {
        let mut command = FavoriteCommand {
            name: "Lesson".into(),
            kind: FavoriteKind::Cmd,
            value: "ver".into(),
            ..Default::default()
        };
        assert!(unavailable_reason(&command, true, "Windows 11").is_none());
        assert!(unavailable_reason(&command, false, "Windows 11").is_some());
        assert!(unavailable_reason(&command, true, "Linux").is_some());
        command.kind = FavoriteKind::PowerShell;
        assert!(unavailable_reason(&command, true, "Linux").is_some());
        command.kind = FavoriteKind::Bash;
        assert!(unavailable_reason(&command, true, "Linux Ubuntu").is_none());
        assert!(unavailable_reason(&command, true, "Windows 11").is_some());
        assert!(unavailable_reason(&command, true, "").is_some());
        command.kind = FavoriteKind::Website;
        assert!(unavailable_reason(&command, true, "Linux").is_none());
        assert!(unavailable_reason(&command, true, "Windows").is_none());
        command.name = "  ".into();
        assert!(validation_error(&command).is_some());
        assert!(!display_name(&command).trim().is_empty());
        command.name = "Lesson".into();
        command.value = "\n ".into();
        assert!(validation_error(&command).is_some());
    }

    #[test]
    fn visibility_flags_are_independent_and_order_survives_save() {
        let mut c = TeacherConfig::default();
        for (name, toolbar, context_menu) in
            [("A", true, false), ("B", false, true), ("C", true, true)]
        {
            c.favorite_commands.push(FavoriteCommand {
                name: name.into(),
                value: "example.com".into(),
                toolbar,
                context_menu,
                ..Default::default()
            });
        }
        c.favorite_commands.swap(0, 2);
        let copy: TeacherConfig = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(copy.favorite_commands, c.favorite_commands);
        let toolbar: Vec<_> = copy
            .favorite_commands
            .iter()
            .filter(|c| c.toolbar)
            .map(|c| c.name.as_str())
            .collect();
        let context: Vec<_> = copy
            .favorite_commands
            .iter()
            .filter(|c| c.context_menu)
            .map(|c| c.name.as_str())
            .collect();
        assert_eq!(toolbar, ["C", "A"]);
        assert_eq!(context, ["C", "B"]);
    }
    #[test]
    fn old_settings_have_no_automatic_commands() {
        let c: TeacherConfig = serde_json::from_slice(b"{}").unwrap();
        assert!(c.favorite_commands.is_empty());
    }
    #[test]
    fn shortcuts_survive_backup_roundtrip() {
        let c = TeacherConfig {
            favorite_commands: vec![FavoriteCommand {
                name: "Lesson".into(),
                kind: FavoriteKind::Cmd,
                value: "echo lesson".into(),
                args: String::new(),
                toolbar: true,
                context_menu: false,
            }],
            ..Default::default()
        };
        let copy: TeacherConfig = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(copy.favorite_commands, c.favorite_commands);
    }
}
