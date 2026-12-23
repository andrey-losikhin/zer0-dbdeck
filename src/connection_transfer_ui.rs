//! Dialogs for moving selected connections to another computer.
use super::*;
use connection_transfer::{Choice, Transfer};
use zeroize::Zeroizing;

/// The file leaves this computer, so the password is longer than the local minimum.
const MIN_PASSWORD_CHARS: usize = 8;

/// Window, box for the contents and an error label under them.
fn dialog(ui: &Ui, name: &str, title: &str) -> (adw::Window, gtk::Box, gtk::Label) {
    let dialog = adw::Window::builder()
        .transient_for(&settings_dialog_parent(ui))
        .modal(true)
        .title(title)
        .default_width(520)
        .build();
    dialog.set_widget_name(name);
    dialog.add_css_class("dbdeck-settings");
    add_escape_to_window(&dialog);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(20);
    content.set_margin_end(20);
    dialog.set_content(Some(&content));
    let heading = text(title);
    heading.add_css_class("heading");
    content.append(&heading);
    let error = text("");
    error.add_css_class("status-error");
    error.set_visible(false);
    (dialog, content, error)
}

fn text(value: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(value));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label
}

fn password_entry(name: &str, placeholder: &str) -> gtk::PasswordEntry {
    let entry = gtk::PasswordEntry::builder()
        .placeholder_text(placeholder)
        .hexpand(true)
        .build();
    entry.set_widget_name(name);
    entry
}

fn fail(label: &gtk::Label, message: &str) {
    label.set_text(message);
    label.set_visible(true);
}

fn buttons(dialog: &adw::Window, content: &gtk::Box, name: &str, title: &str) -> gtk::Button {
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Отмена");
    let accept = gtk::Button::with_label(title);
    accept.set_widget_name(name);
    accept.add_css_class("suggested-action");
    actions.append(&cancel);
    actions.append(&accept);
    content.append(&actions);
    shortcuts::default_button(dialog, &accept);
    let close = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = close.upgrade() {
            dialog.close();
        }
    });
    accept
}

fn rows(content: &gtk::Box) -> gtk::Box {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .child(&list)
        .build();
    content.append(&scroll);
    list
}

fn server(profile: &ConnectionProfile) -> String {
    format!(
        "{} · {} · {}:{}",
        profile.environment.label(),
        profile.kind.label(),
        profile.host,
        profile.port
    )
}

fn details(profile: &ConnectionProfile, note: &str) -> gtk::Box {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.set_hexpand(true);
    for (value, dim) in [
        (profile.name.as_str(), false),
        (&server(profile), true),
        (note, true),
    ] {
        if value.is_empty() {
            continue;
        }
        let label = gtk::Label::new(Some(value));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if dim {
            label.add_css_class("dim-label");
        }
        column.append(&label);
    }
    column
}

/// The storage must be unlocked.
pub(super) fn choose_export(ui: &Rc<Ui>) {
    let profiles = ui
        .store
        .borrow()
        .as_ref()
        .map(|store| store.profiles.clone())
        .unwrap_or_default();
    if profiles.is_empty() {
        ui.status.set_text("Нет подключений для экспорта");
        return;
    }
    let (dialog, content, error) = dialog(ui, "transfer-export", "Экспорт подключений");
    let all = gtk::CheckButton::with_label("Все подключения");
    all.set_widget_name("transfer-all");
    all.set_active(true);
    content.append(&all);
    let list = rows(&content);
    let mut checks = Vec::new();
    for profile in &profiles {
        let check = gtk::CheckButton::new();
        check.set_widget_name(&format!("transfer:{}", profile.id));
        check.set_active(true);
        let note = if profile.gopass_entry.is_some() {
            "Пароль в gopass"
        } else {
            ""
        };
        let label = details(profile, note);
        let click = gtk::GestureClick::new();
        let target = check.downgrade();
        click.connect_released(move |_, _, _, _| {
            if let Some(check) = target.upgrade() {
                check.set_active(!check.is_active());
            }
        });
        label.add_controller(click);
        check.update_property(&[gtk::accessible::Property::Label(&profile.name)]);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&check);
        row.append(&label);
        list.append(&row);
        checks.push((check, profile.clone()));
    }
    let toggled = checks.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>();
    all.connect_toggled(move |all| {
        for check in &toggled {
            check.set_active(all.is_active());
        }
    });
    let gopass = gtk::CheckButton::with_label("Включить пароли из gopass");
    gopass.set_widget_name("transfer-gopass");
    gopass.set_tooltip_text(Some("Без этого в файл попадёт только путь к записи gopass"));
    gopass.set_visible(profiles.iter().any(|p| p.gopass_entry.is_some()));
    content.append(&gopass);
    let password = password_entry(
        "transfer-password",
        &format!("Пароль файла (минимум {MIN_PASSWORD_CHARS} символов)"),
    );
    let repeat = password_entry("transfer-repeat", "Повторите пароль файла");
    content.append(&password);
    content.append(&repeat);
    let note = text(
        "Файл содержит настройки и пароли подключений и зашифрован этим паролем. Не переносятся история SQL, сохранённые виды таблиц, а также ключи SSH и сертификаты: их файлы нужно скопировать отдельно и выбрать заново.",
    );
    note.add_css_class("dim-label");
    content.append(&note);
    content.append(&error);
    let accept = buttons(&dialog, &content, "transfer-accept", "Сохранить…");
    let weak = Rc::downgrade(ui);
    let close = dialog.downgrade();
    accept.connect_clicked(move |_| {
        let (Some(ui), Some(dialog)) = (weak.upgrade(), close.upgrade()) else {
            return;
        };
        let chosen: Vec<_> = checks
            .iter()
            .filter(|(check, _)| check.is_active())
            .map(|(_, profile)| profile.clone())
            .collect();
        let secret = Zeroizing::new(password.text().to_string());
        if chosen.is_empty() {
            return fail(&error, "Выберите хотя бы одно подключение");
        }
        if secret.chars().count() < MIN_PASSWORD_CHARS {
            return fail(
                &error,
                &format!("Пароль файла должен содержать не менее {MIN_PASSWORD_CHARS} символов"),
            );
        }
        if secret.as_str() != repeat.text().as_str() {
            return fail(&error, "Пароли не совпадают");
        }
        dialog.close();
        choose_file(&ui, chosen, secret, gopass.is_active());
    });
    dialogs::install(&dialog);
    dialog.present();
}

fn choose_file(
    ui: &Rc<Ui>,
    profiles: Vec<ConnectionProfile>,
    password: Zeroizing<String>,
    with_gopass: bool,
) {
    let chooser = dialogs::file_chooser(
        Some("Экспорт подключений"),
        Some(&settings_dialog_parent(ui)),
        gtk::FileChooserAction::Save,
        Some("Сохранить"),
        Some("Отмена"),
    );
    chooser.set_current_name("dbdeck-connections.json");
    let weak = Rc::downgrade(ui);
    let job = RefCell::new(Some((profiles, password)));
    chooser.connect_response(move |dialog, response| {
        let path = dialog.file().and_then(|file| file.path());
        if response == gtk::ResponseType::Accept
            && let (Some(ui), Some(path)) = (weak.upgrade(), path)
            && let Some((profiles, password)) = job.borrow_mut().take()
        {
            export(&ui, path, profiles, password, with_gopass);
        }
        dialog.destroy();
    });
    chooser.show();
}

/// gopass may ask for a key, so the work runs in the background.
pub(super) fn export(
    ui: &Rc<Ui>,
    path: PathBuf,
    profiles: Vec<ConnectionProfile>,
    password: Zeroizing<String>,
    with_gopass: bool,
) {
    let mut items = Vec::new();
    for profile in profiles {
        let secret = if profile.gopass_entry.is_some() {
            Ok(String::new())
        } else {
            ui.store.borrow().as_ref().map_or(
                Err("Хранилище недоступно".to_owned()),
                |store| store.password(&profile.id),
            )
        };
        match secret {
            Ok(secret) => items.push((profile, Zeroizing::new(secret))),
            Err(error) => return exported(ui, Err(error)),
        }
    }
    ui.status.set_text("Сохраняю подключения…");
    let sender = ui.sender.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn_blocking(move || {
        let _guard = guard;
        let result = items
            .into_iter()
            .map(|(profile, secret)| {
                let entry = profile.gopass_entry.clone().filter(|_| with_gopass);
                let Some(entry) = entry else {
                    return Ok(Transfer::new(profile, Some(secret.as_str())));
                };
                let secret = secret_store::Cli::default()
                    .password(&entry)
                    .map_err(|error| format!("{}: {error}", profile.name))?;
                let secret = secret.text()?;
                if secret.is_empty() {
                    return Err(format!("{}: в gopass пустой пароль", profile.name));
                }
                Ok(Transfer::new(profile, Some(secret)))
            })
            .collect::<Result<Vec<_>, String>>()
            .and_then(|items| {
                let count = items.len();
                connection_transfer::write(&path, items, &password).map(|()| count)
            });
        let _ = sender.send(Event::ConnectionsExported(result));
    });
}

pub(super) fn exported(ui: &Rc<Ui>, result: Result<usize, String>) {
    match result {
        Ok(count) => ui
            .status
            .set_text(&format!("Экспортировано подключений: {count}")),
        Err(error) => {
            ui.status.set_text("Подключения не экспортированы");
            show_error_dialog(ui, "Подключения не экспортированы", &error);
        }
    }
}

pub(super) fn choose_import(ui: &Rc<Ui>) {
    let chooser = dialogs::file_chooser(
        Some("Импорт подключений"),
        Some(&settings_dialog_parent(ui)),
        gtk::FileChooserAction::Open,
        Some("Открыть"),
        Some("Отмена"),
    );
    let weak = Rc::downgrade(ui);
    chooser.connect_response(move |dialog, response| {
        let path = dialog.file().and_then(|file| file.path());
        if response == gtk::ResponseType::Accept
            && let (Some(ui), Some(path)) = (weak.upgrade(), path)
        {
            ask_password(&ui, path);
        }
        dialog.destroy();
    });
    chooser.show();
}

pub(super) fn ask_password(ui: &Rc<Ui>, path: PathBuf) {
    let (dialog, content, error) = dialog(ui, "transfer-unlock", "Импорт подключений");
    content.append(&text("Введите пароль, заданный при экспорте этого файла."));
    let password = password_entry("transfer-password", "Пароль файла");
    content.append(&password);
    content.append(&error);
    let accept = buttons(&dialog, &content, "transfer-accept", "Далее");
    let weak = Rc::downgrade(ui);
    let close = dialog.downgrade();
    accept.connect_clicked(move |_| {
        let (Some(ui), Some(dialog)) = (weak.upgrade(), close.upgrade()) else {
            return;
        };
        let secret = Zeroizing::new(password.text().to_string());
        match connection_transfer::read(&path, &secret) {
            Ok(items) if items.is_empty() => fail(&error, "В файле нет подключений"),
            Ok(items) => {
                password.set_text("");
                dialog.close();
                choose_items(&ui, items);
            }
            Err(message) => fail(&error, &message),
        }
    });
    dialogs::install(&dialog);
    dialog.present();
}

/// Nothing is written until the user confirms this list.
fn choose_items(ui: &Rc<Ui>, items: Vec<Transfer>) {
    let (dialog, content, error) = dialog(ui, "transfer-import", "Импорт подключений");
    let list = rows(&content);
    let mut choices = Vec::new();
    for item in items {
        let local = ui.store.borrow().as_ref().and_then(|store| {
            store
                .profiles
                .iter()
                .find(|p| p.id == item.profile.id)
                .map(|p| p.name.clone())
        });
        let mut notes = vec![match &local {
            Some(name) => format!("Совпадает с «{name}»"),
            None => "Новое".to_owned(),
        }];
        if item.profile.gopass_entry.is_some() {
            notes.push("пароль в gopass".into());
        } else if !item.has_password() {
            notes.push("без пароля".into());
        }
        if item.needs_files {
            notes.push("нужны файлы SSH или TLS".into());
        }
        let options: &[(&str, Choice)] = if local.is_some() {
            &[
                ("Пропустить", Choice::Skip),
                ("Заменить", Choice::Import),
                ("Добавить копией", Choice::Copy),
            ]
        } else {
            &[("Добавить", Choice::Import), ("Пропустить", Choice::Skip)]
        };
        let labels: Vec<_> = options.iter().map(|(label, _)| *label).collect();
        let selector = gtk::DropDown::from_strings(&labels);
        selector.set_widget_name(&format!("transfer:{}", item.profile.id));
        selector.set_valign(gtk::Align::Center);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.append(&details(&item.profile, &notes.join(" · ")));
        row.append(&selector);
        list.append(&row);
        let options: Vec<_> = options.iter().map(|(_, choice)| *choice).collect();
        choices.push((item, selector, options));
    }
    content.append(&error);
    let accept = buttons(&dialog, &content, "transfer-accept", "Импортировать");
    let weak = Rc::downgrade(ui);
    let close = dialog.downgrade();
    accept.connect_clicked(move |_| {
        let (Some(ui), Some(dialog)) = (weak.upgrade(), close.upgrade()) else {
            return;
        };
        let chosen: Vec<_> = choices
            .iter()
            .map(|(item, selector, options)| {
                let choice = options.get(selector.selected() as usize);
                (item.clone(), choice.copied().unwrap_or(Choice::Skip))
            })
            .collect();
        // Replacing changes the address and access mode under a live session.
        let busy = chosen.iter().find(|(item, choice)| {
            let id = &item.profile.id;
            *choice == Choice::Import
                && (is_profile_connected(&ui, id)
                    || matches!(
                        ui.profile_status.borrow().get(id),
                        Some(ProfileStatus::Connecting)
                    ))
        });
        if let Some((item, _)) = busy {
            return fail(
                &error,
                &format!("Отключите «{}», чтобы заменить его", item.profile.name),
            );
        }
        let replaced: Vec<_> = chosen
            .iter()
            .filter(|(_, choice)| *choice == Choice::Import)
            .map(|(item, _)| item.profile.id.clone())
            .collect();
        let result = match ui.store.borrow_mut().as_mut() {
            Some(store) => connection_transfer::import(store, chosen),
            None => Err("Хранилище недоступно".into()),
        };
        match result {
            Ok(summary) => {
                for id in &replaced {
                    ui.profile_status.borrow_mut().remove(id);
                }
                refresh_profiles(&ui);
                let mut message = format!(
                    "Добавлено: {}, заменено: {}, пропущено: {}",
                    summary.added, summary.replaced, summary.skipped
                );
                if !summary.needs_files.is_empty() {
                    message.push_str(&format!(
                        ". Выберите файлы SSH или TLS: {}",
                        summary.needs_files.join(", ")
                    ));
                }
                ui.status.set_text(&message);
                dialog.close();
            }
            Err(message) => fail(&error, &message),
        }
    });
    dialogs::install(&dialog);
    dialog.present();
}
