use super::*;

pub(super) fn install(ui: &Rc<Ui>, import_button: &gtk::Button, forget_old_key: &gtk::Button) {
    update(ui);
    let weak = Rc::downgrade(ui);
    ui.unlock_provider.connect_changed(move |selector| {
        let Some(ui) = weak.upgrade() else { return };
        let provider = secret_store::UnlockProvider::from_id(selector.active_id().as_deref());
        if provider == secret_store::unlock_provider() {
            return;
        }
        if !secret_store::remember_enabled() {
            if let Err(error) = secret_store::set_unlock_provider(provider) {
                show_error_dialog(&ui, "Менеджер ключа не изменён", &error);
            }
            // The choice can make the old copy the current one again.
            update(&ui);
            return;
        }
        // The choice is shown only after the key is written and read back.
        let owner = Rc::downgrade(&ui);
        gtk::glib::idle_add_local_once(move || {
            if let Some(ui) = owner.upgrade() {
                update(&ui);
                let after = ui.clone();
                ensure_vault_unlocked(&ui, move || move_key(&after, provider));
            }
        });
    });
    let weak = Rc::downgrade(ui);
    forget_old_key.connect_clicked(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        let id = ui
            .store
            .borrow()
            .as_ref()
            .and_then(|s| s.keyring_id().ok())
            .and_then(|id| secret_store::scoped_key_id(&id, false).ok());
        let (Some(provider), Some(id)) = (secret_store::previous_provider(), id) else {
            return;
        };
        if ui.keyring_busy.replace(true) {
            return;
        }
        update(&ui);
        let sender = ui.sender.clone();
        ui.runtime.spawn_blocking(move || {
            let result = secret_store::Cli::default().forget_key(&id, provider);
            let _ = sender.send(Event::OldKeyForgotten(result));
        });
    });
    let weak = Rc::downgrade(ui);
    ui.remember_unlock_button.connect_clicked(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.keyring_busy.get() {
            return;
        }
        if secret_store::remember_enabled() {
            // Disable lookup first even if a locked system wallet refuses deletion.
            if let Err(error) = secret_store::set_remember_enabled(false) {
                show_error_dialog(&ui, "Настройка не сохранена", &error);
                return;
            }
            let id = ui
                .store
                .borrow()
                .as_ref()
                .and_then(|s| s.keyring_id().ok())
                .and_then(|id| secret_store::scoped_key_id(&id, false).ok());
            update(&ui);
            if let Some(id) = id {
                ui.keyring_busy.set(true);
                ui.remember_unlock_button.set_sensitive(false);
                let sender = ui.sender.clone();
                ui.unlock_provider.set_sensitive(false);
                let provider = secret_store::unlock_provider();
                ui.runtime.spawn_blocking(move || {
                    let result = secret_store::Cli::default().forget_key(&id, provider);
                    let _ = sender.send(Event::KeyringChanged(false, result));
                });
            }
        } else {
            let after = ui.clone();
            ensure_vault_unlocked(&ui, move || remember(&after));
        }
    });
    let weak = Rc::downgrade(ui);
    import_button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            let after = ui.clone();
            ensure_vault_unlocked(&ui, move || import_dialog(&after));
        }
    });
    // Do not show an empty connection list while a portable file is still locked.
    let exists = ui
        .store
        .borrow()
        .as_ref()
        .is_some_and(|s| s.vault_exists() && !s.vault_is_unlocked());
    if exists {
        let weak = Rc::downgrade(ui);
        gtk::glib::idle_add_local_once(move || {
            if let Some(ui) = weak.upgrade() {
                ensure_vault_unlocked(&ui, || {});
            }
        });
    }
}
fn update(ui: &Ui) {
    ui.remember_unlock_button
        .set_label(if secret_store::remember_enabled() {
            "Отключить и забыть ключ"
        } else {
            "Включить на этом компьютере…"
        });
    ui.remember_unlock_button
        .set_sensitive(!ui.keyring_busy.get() && !ui.unlock_busy.get());
    ui.unlock_provider
        .set_active_id(Some(secret_store::unlock_provider().id()));
    let idle = !ui.unlock_busy.get() && !ui.keyring_busy.get();
    ui.unlock_provider.set_sensitive(idle);
    ui.old_key_row.set_sensitive(idle);
    ui.old_key_row
        .set_visible(secret_store::previous_provider().is_some());
    if let Some(store) = ui.store.borrow().as_ref() {
        let path = store.storage_path().display().to_string();
        ui.storage_path_label.set_text(&path);
        ui.storage_path_label.set_tooltip_text(Some(&path));
        ui.storage_path_label.set_max_width_chars(26);
        ui.storage_path_label
            .set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    }
}
pub(super) fn unlocked(ui: &Rc<Ui>) {
    if matches!(
        app_instance::AppInstance::current(),
        app_instance::AppInstance::Dev
    ) {
        seed_dev_profiles(ui);
    }
    *ui.sql_queries_directory.borrow_mut() = ui
        .store
        .borrow()
        .as_ref()
        .and_then(|s| s.sql_queries_directory());
    sync_system_schemas(ui);
    refresh_profiles(ui);
    update(ui);
}

/// Shows the stored "system schemas" choice without saving it again.
pub(super) fn sync_system_schemas(ui: &Ui) {
    let show = ui
        .store
        .borrow()
        .as_ref()
        .is_some_and(SettingsStore::show_system_schemas);
    ui.system_schemas_syncing.set(true);
    ui.system_schemas_toggle.set_active(show);
    ui.system_schemas_syncing.set(false);
}
pub(super) fn auto_unlock<F: FnOnce() + 'static>(ui: &Rc<Ui>, after: F) {
    if ui.unlock_busy.get() {
        ui.status.set_text("Хранилище уже разблокируется…");
        return;
    }
    let id = ui
        .store
        .borrow()
        .as_ref()
        .and_then(|s| s.keyring_id().ok())
        .and_then(|id| secret_store::scoped_key_id(&id, false).ok());
    let Some(id) = id else {
        let exists = ui.store.borrow().as_ref().is_some_and(|s| s.vault_exists());
        show_vault_dialog(ui, exists, after);
        return;
    };
    ui.unlock_busy.set(true);
    *ui.after_auto_unlock.borrow_mut() = Some(Box::new(after));
    if secret_store::unlock_provider() != secret_store::UnlockProvider::File {
        ui.status
            .set_text("Разблокирую через выбранный менеджер ключей…");
    }
    let sender = ui.sender.clone();
    ui.unlock_provider.set_sensitive(false);
    let provider = secret_store::unlock_provider();
    ui.runtime.spawn_blocking(move || {
        let result = secret_store::Cli::default().lookup_key(&id, provider);
        let _ = sender.send(Event::VaultAutoUnlock(result));
    });
}
pub(super) fn auto_unlock_finished(ui: &Rc<Ui>, result: Result<secret_store::Secret, String>) {
    ui.unlock_busy.set(false);
    let opened = match result {
        Ok(key) => ui
            .store
            .borrow_mut()
            .as_mut()
            .ok_or("Хранилище недоступно".to_owned())
            .and_then(|s| s.unlock_with_key(&key.0)),
        Err(error) => Err(error),
    };
    let after = ui.after_auto_unlock.borrow_mut().take();
    if let Err(error) = &opened {
        ui.status.set_text(&format!(
            "Автоматическая разблокировка недоступна: {error}. Введите мастер-пароль"
        ));
    }
    if opened.is_ok() {
        unlocked(ui);
        ui.status.set_text("Хранилище разблокировано");
        if let Some(after) = after {
            after();
        }
    } else {
        update(ui);
        let exists = ui.store.borrow().as_ref().is_some_and(|s| s.vault_exists());
        show_vault_dialog(ui, exists, move || {
            if let Some(after) = after {
                after();
            }
        });
    }
}
fn key_material(ui: &Ui) -> Result<(String, zeroize::Zeroizing<Vec<u8>>), String> {
    ui.store
        .borrow()
        .as_ref()
        .ok_or("Хранилище недоступно".to_owned())
        .and_then(|s| {
            Ok((
                secret_store::scoped_key_id(&s.keyring_id()?, true)?,
                s.unlock_key()?,
            ))
        })
}

/// Switches the provider: writes the key, reads it back, then changes the setting.
fn move_key(ui: &Rc<Ui>, provider: secret_store::UnlockProvider) {
    if ui.keyring_busy.get() {
        return;
    }
    let (id, key) = match key_material(ui) {
        Ok(material) => material,
        Err(error) => {
            show_error_dialog(ui, "Менеджер ключа не изменён", &error);
            return;
        }
    };
    ui.keyring_busy.set(true);
    update(ui);
    let sender = ui.sender.clone();
    ui.runtime.spawn_blocking(move || {
        let result = secret_store::Cli::default().copy_key(&id, &key, provider);
        let _ = sender.send(Event::KeyMoved(provider, result));
    });
}

pub(super) fn key_moved(
    ui: &Rc<Ui>,
    provider: secret_store::UnlockProvider,
    result: Result<(), String>,
) {
    ui.keyring_busy.set(false);
    let result = result.and_then(|()| secret_store::finish_provider_switch(provider));
    update(ui);
    match result {
        Ok(()) => ui.status.set_text(&format!(
            "Ключ хранится в {}. Старую копию можно удалить в настройках",
            provider.label()
        )),
        Err(error) => show_error_dialog(
            ui,
            "Менеджер ключа не изменён",
            &format!("{error}. Прежний способ разблокировки продолжает работать."),
        ),
    }
}

pub(super) fn old_key_forgotten(ui: &Rc<Ui>, result: Result<(), String>) {
    ui.keyring_busy.set(false);
    let result = result.and_then(|()| secret_store::clear_previous_provider());
    update(ui);
    match result {
        Ok(()) => ui.status.set_text("Старая копия ключа удалена"),
        Err(error) => show_error_dialog(ui, "Старая копия ключа не удалена", &error),
    }
}

/// Reads the password from gopass once and keeps it in the encrypted storage.
pub(super) fn detach_gopass(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    let Some(entry) = profile.gopass_entry.clone() else {
        return;
    };
    let id = profile.id.clone();
    ui.status.set_text("Читаю пароль из gopass…");
    let sender = ui.sender.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn_blocking(move || {
        let _guard = guard;
        let result = secret_store::Cli::default().password(&entry);
        let _ = sender.send(Event::GopassDetached(id, result));
    });
}

pub(super) fn gopass_detached(ui: &Rc<Ui>, id: &str, result: Result<secret_store::Secret, String>) {
    let result = result.and_then(|secret| {
        ui.store
            .borrow_mut()
            .as_mut()
            .ok_or("Хранилище недоступно".to_owned())?
            .detach_gopass(id, secret.text()?)
    });
    match result {
        Ok(()) => {
            // Open sessions reconnect with the stored password as well.
            for (profile, _) in ui.sessions.borrow_mut().values_mut() {
                if profile.id == id {
                    profile.gopass_entry = None;
                    profile.password_saved = true;
                }
            }
            if let Some(profile) = ui.current_profile.borrow_mut().as_mut()
                && profile.id == id
            {
                profile.gopass_entry = None;
                profile.password_saved = true;
            }
            refresh_profiles(ui);
            ui.status
                .set_text("Пароль сохранён в DBDeck. Запись в gopass не изменена");
        }
        Err(error) => show_error_dialog(ui, "Пароль не сохранён в DBDeck", &error),
    }
}

pub(super) fn remember(ui: &Rc<Ui>) {
    if ui.keyring_busy.get() {
        return;
    }
    let material = key_material(ui);
    let (id, key) = match material {
        Ok(m) => m,
        Err(error) => {
            show_error_dialog(ui, "Не удалось запомнить ключ", &error);
            return;
        }
    };
    ui.keyring_busy.set(true);
    ui.remember_unlock_button.set_sensitive(false);
    let sender = ui.sender.clone();
    ui.unlock_provider.set_sensitive(false);
    let provider = secret_store::unlock_provider();
    ui.runtime.spawn_blocking(move || {
        let result = secret_store::Cli::default().remember_key(&id, &key, provider);
        let _ = sender.send(Event::KeyringChanged(true, result));
    });
}
pub(super) fn keyring_finished(ui: &Rc<Ui>, enabled: bool, result: Result<(), String>) {
    ui.keyring_busy.set(false);
    let result = result.and_then(|()| secret_store::set_remember_enabled(enabled));
    update(ui);
    match result {
        Ok(()) => ui.status.set_text(if enabled {
            "Автоматическая разблокировка включена на этом компьютере"
        } else {
            "Автоматическая разблокировка отключена"
        }),
        Err(error) => show_error_dialog(
            ui,
            "Не удалось изменить менеджер ключей",
            &format!("{error}. Зашифрованный файл остаётся доступен по мастер-паролю."),
        ),
    }
}
fn import_dialog(ui: &Rc<Ui>) {
    let dialog = adw::Window::builder()
        .title("Подключение из gopass")
        .transient_for(&settings_dialog_parent(ui))
        .modal(true)
        .default_width(500)
        .build();
    dialog.add_css_class("dbdeck-settings");
    add_escape_to_window(&dialog);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let description = gtk::Label::new(Some(
        "Путь к записи с полями Engine, Host, Port, Database, Username и Password из zer0-gopass-tui. Параметры будут импортированы, пароль останется в gopass. Для подключения нужен gopass, GPG-ключ и разблокированный GPG-agent.",
    ));
    description.set_wrap(true);
    description.set_xalign(0.0);
    content.append(&description);
    let entry = gtk::Entry::builder()
        .placeholder_text("databases/production")
        .hexpand(true)
        .build();
    content.append(&entry);
    let import = gtk::Button::with_label("Импортировать параметры");
    import.add_css_class("suggested-action");
    content.append(&import);
    dialog.set_content(Some(&content));
    shortcuts::default_button(&dialog, &import);
    let weak = Rc::downgrade(ui);
    let close = dialog.downgrade();
    import.connect_clicked(move |button| {
        let Some(ui) = weak.upgrade() else { return };
        let path = entry.text().trim().to_owned();
        if let Err(error) = secret_store::validate_entry(&path) {
            show_error_dialog(&ui, "Проверьте путь", &error);
            return;
        }
        button.set_sensitive(false);
        ui.status.set_text("Читаю параметры подключения из gopass…");
        let sender = ui.sender.clone();
        let guard = ui.activity.start();
        ui.runtime.spawn_blocking(move || {
            let _guard = guard;
            let result = secret_store::Cli::default().import_connection(&path);
            let _ = sender.send(Event::GopassImported(result));
        });
        if let Some(dialog) = close.upgrade() {
            dialog.close();
        }
    });
    dialog.present();
}
pub(super) fn import_finished(ui: &Rc<Ui>, result: Result<ConnectionProfile, String>) {
    let result = result.and_then(|profile| {
        let reference = profile.gopass_entry.clone();
        if ui
            .store
            .borrow()
            .as_ref()
            .is_some_and(|s| s.profiles.iter().any(|p| p.gopass_entry == reference))
        {
            return Err("Эта запись gopass уже привязана к подключению".to_owned());
        }
        ui.store
            .borrow_mut()
            .as_mut()
            .ok_or("Хранилище недоступно".to_owned())?
            .save_profile(profile, "")
            .map_err(|e| match e {
                ProfileSaveError::Secret(e) | ProfileSaveError::Settings(e) => e,
            })
    });
    match result {
        Ok(()) => {
            refresh_profiles(ui);
            ui.status.set_text(
                "Подключение импортировано. Проверьте параметры перед первым подключением",
            );
        }
        Err(error) => show_error_dialog(ui, "Импорт из gopass не выполнен", &error),
    }
}

/// Dev instance only: an empty list gets the local Compose databases from compose.yaml.
fn seed_dev_profiles(ui: &Rc<Ui>) {
    let mut store = ui.store.borrow_mut();
    let Some(store) = store.as_mut() else { return };
    if !store.profiles.is_empty() {
        return;
    }
    let dotenv = std::fs::read_to_string(".env").unwrap_or_default();
    let secret = |name: &str| {
        std::env::var(name).ok().or_else(|| {
            dotenv.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                (key.trim() == name).then(|| value.trim().trim_matches('"').to_owned())
            })
        })
    };
    let seeds = [
        (
            "dev-postgres",
            "local-postgres",
            "postgre_sql",
            55432,
            "#42b8b0",
            "DBDECK_PG_PASSWORD",
        ),
        (
            "dev-mariadb",
            "local-mariadb",
            "maria_db",
            53306,
            "#55b879",
            "DBDECK_MARIADB_PASSWORD",
        ),
        (
            "dev-mysql",
            "local-mysql",
            "my_sql",
            53307,
            "#4f8fe8",
            "DBDECK_MYSQL_PASSWORD",
        ),
    ];
    let mut missing = Vec::new();
    for (id, name, kind, port, color, variable) in seeds {
        let Some(password) = secret(variable).filter(|p| !p.is_empty()) else {
            missing.push(variable);
            continue;
        };
        let profile: Result<ConnectionProfile, _> = serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "kind": kind, "host": "127.0.0.1", "port": port,
            "database": "dbdeck_test", "username": "dbdeck_test", "environment": "local",
            "color": color, "read_only": false, "tls_mode": "disabled"
        }));
        if let Ok(profile) = profile
            && let Err(ProfileSaveError::Secret(error) | ProfileSaveError::Settings(error)) =
                store.save_profile(profile, &password)
        {
            ui.status
                .set_text(&format!("Тестовое подключение {name}: {error}"));
            return;
        }
    }
    if !missing.is_empty() {
        ui.status.set_text(&format!(
            "Нет паролей тестовых БД: {}. Запускайте из корня репозитория с .env",
            missing.join(", ")
        ));
    }
}
