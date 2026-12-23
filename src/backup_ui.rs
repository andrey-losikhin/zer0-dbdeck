use super::*;
use native_backup::DumpMode;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Edit,
    OpenDatabase,
    Schema,
    Full,
    Import,
    Csv,
    Duplicate,
    DetachGopass,
    Disconnect,
    Delete,
}

/// Action, menu text, icon and the key that works on a focused row.
const ACTIONS: [(Action, &str, &str, Option<&str>); 10] = [
    (
        Action::Edit,
        "Изменить подключение…",
        "document-edit-symbolic",
        Some("<Alt>e"),
    ),
    (
        Action::OpenDatabase,
        "Открыть базу данных…",
        "drive-harddisk-symbolic",
        Some("<Alt>d"),
    ),
    (
        Action::Schema,
        "Структура БД без данных…",
        "view-list-symbolic",
        Some("<Alt>b"),
    ),
    (
        Action::Full,
        "Полная резервная копия БД…",
        "document-save-symbolic",
        Some("<Alt><Shift>b"),
    ),
    (
        Action::Import,
        "Импорт SQL / восстановление БД…",
        "document-open-symbolic",
        Some("<Alt>i"),
    ),
    (
        Action::Csv,
        "Импорт CSV в таблицу…",
        "x-office-spreadsheet-symbolic",
        Some("<Alt><Shift>i"),
    ),
    (
        Action::Duplicate,
        "Дублировать подключение",
        "edit-copy-symbolic",
        None,
    ),
    (
        Action::DetachGopass,
        "Сохранить пароль в DBDeck",
        "dialog-password-symbolic",
        None,
    ),
    (
        Action::Disconnect,
        "Отключить",
        "network-offline-symbolic",
        None,
    ),
    (
        Action::Delete,
        "Удалить подключение…",
        "user-trash-symbolic",
        Some("<Alt>Delete"),
    ),
];

fn available(ui: &Ui, profile: &ConnectionProfile, action: Action) -> bool {
    match action {
        Action::DetachGopass => profile.gopass_entry.is_some(),
        Action::Disconnect => is_profile_connected(ui, &profile.id),
        _ => true,
    }
}

fn run(ui: &Rc<Ui>, profile: &ConnectionProfile, action: Action) {
    let owner = ui.clone();
    let target = profile.clone();
    match action {
        Action::Edit => ensure_vault_unlocked(ui, move || {
            show_connection_form(&owner, Some(target));
        }),
        Action::OpenDatabase => select_connection_database(ui, profile),
        Action::Schema => choose(ui, profile, DumpMode::Schema),
        Action::Full => choose(ui, profile, DumpMode::Full),
        Action::Import => choose_import(ui, profile),
        Action::Csv => csv_import_ui::choose(ui, profile, None),
        Action::Duplicate => {
            ensure_vault_unlocked(ui, move || duplicate_profile(&owner, &target));
        }
        Action::DetachGopass => {
            ensure_vault_unlocked(ui, move || storage_ui::detach_gopass(&owner, &target));
        }
        Action::Disconnect => close_profile_sessions(ui, &profile.id),
        Action::Delete => ensure_vault_unlocked(ui, move || {
            show_delete_profile_dialog(&owner, &target.id, &target.name);
        }),
    }
}

fn popup(ui: &Rc<Ui>, row: &gtk::Box, profile: &ConnectionProfile, x: f64, y: f64) {
    let popover = gtk::Popover::new();
    popover.set_widget_name("connection-menu");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for (action, text, icon, accelerator) in ACTIONS {
        if !available(ui, profile, action) {
            continue;
        }
        if matches!(action, Action::Duplicate | Action::Delete) {
            content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        let button = sql_menu_action(&content, &popover, text, icon);
        if let Some((key, state)) = accelerator.and_then(gtk::accelerator_parse) {
            button.set_tooltip_text(Some(&format!(
                "{text} ({})",
                gtk::accelerator_get_label(key, state)
            )));
        } else if action == Action::DetachGopass {
            button.set_tooltip_text(Some(
                "Пароль будет храниться в зашифрованном файле DBDeck, gopass и GPG больше не понадобятся",
            ));
        }
        let weak = Rc::downgrade(ui);
        let profile = profile.clone();
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                run(&ui, &profile, action);
            }
        });
    }
    popover.set_child(Some(&content));
    attach_tree_popover(ui, &popover, row, x, y);
    popover.popup();
}

/// Context menu of a connection row and its keys.
pub(super) fn install(ui: &Rc<Ui>, row: &gtk::Box, profile: &ConnectionProfile) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(3);
    gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(ui);
    let target = profile.clone();
    gesture.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        if let (Some(ui), Some(row)) = (weak.upgrade(), gesture.widget().and_downcast::<gtk::Box>())
        {
            popup(&ui, &row, &target, x, y);
        }
    });
    row.add_controller(gesture);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = Rc::downgrade(ui);
    let target = profile.clone();
    keys.connect_key_pressed(move |keys, key, _, state| {
        let (Some(ui), Some(row)) = (weak.upgrade(), keys.widget().and_downcast::<gtk::Box>())
        else {
            return gtk::glib::Propagation::Proceed;
        };
        if key == gtk::gdk::Key::Menu
            || (key == gtk::gdk::Key::F10 && state == gtk::gdk::ModifierType::SHIFT_MASK)
        {
            popup(&ui, &row, &target, 24.0, f64::from(row.height()));
            return gtk::glib::Propagation::Stop;
        }
        let action = ACTIONS.iter().find(|(action, _, _, accelerator)| {
            available(&ui, &target, *action)
                && accelerator
                    .is_some_and(|accelerator| shortcuts::matches(accelerator, key, state))
        });
        match action {
            Some((action, ..)) => {
                run(&ui, &target, *action);
                gtk::glib::Propagation::Stop
            }
            None => gtk::glib::Propagation::Proceed,
        }
    });
    row.add_controller(keys);
}

pub(super) fn choose(ui: &Rc<Ui>, profile: &ConnectionProfile, mode: DumpMode) {
    database_target_ui::choose(ui, profile, move |ui, profile| {
        choose_unlocked(ui, &profile, mode)
    });
}

fn choose_unlocked(ui: &Rc<Ui>, profile: &ConnectionProfile, mode: DumpMode) {
    let chooser = dialogs::file_chooser(
        Some(mode.title()),
        Some(&ui.window),
        gtk::FileChooserAction::Save,
        Some("Сохранить"),
        Some("Отмена"),
    );
    let base = if profile.database.is_empty() {
        &profile.name
    } else {
        &profile.database
    };
    let suffix = if matches!(mode, DumpMode::Schema) {
        "schema"
    } else {
        "backup"
    };
    chooser.set_current_name(&format!(
        "{}-{suffix}.{}",
        safe_query_file_component(base),
        mode.extension(profile.kind)
    ));
    let weak = Rc::downgrade(ui);
    let profile = profile.clone();
    chooser.connect_response(move |dialog, response| {
        if response != gtk::ResponseType::Accept {
            dialog.destroy();
            return;
        }
        let Some(ui) = weak.upgrade() else {
            dialog.destroy();
            return;
        };
        let Some(path) = dialog.file().and_then(|f| f.path()) else {
            dialog.destroy();
            return;
        };
        dialog.destroy();
        let password = if profile.gopass_entry.is_some() {
            Ok(String::new())
        } else {
            ui.store
                .borrow()
                .as_ref()
                .ok_or("Хранилище недоступно".into())
                .and_then(|s| s.password(&profile.id))
        };
        let password = match password {
            Ok(value) => value,
            Err(e) => {
                show_error_dialog(&ui, "Бэкап не запущен", &e);
                return;
            }
        };
        let Some(cancel) = start_transfer(&ui, mode.title(), &path) else {
            return;
        };
        ui.status
            .set_text(&format!("{}: {}…", mode.title(), profile.name));
        let profile = profile.clone();
        let sender = ui.sender.clone();
        let runtime = ui.runtime.clone();
        let task_runtime = runtime.clone();
        let guard = ui.activity.start();
        runtime.spawn_blocking(move || {
            let _guard = guard;
            let result = task_runtime.block_on(async {
                let secret = resolve_profile_password(&profile, password).await?;
                if cancel.is_cancelled() {
                    return Err("Экспорт отменён".into());
                }
                let maria = if matches!(profile.kind, DatabaseKind::MySql | DatabaseKind::MariaDb) {
                    let pool = DbPool::connect(&profile, &secret).await?;
                    let DbPool::MySql(pool) = pool else {
                        unreachable!()
                    };
                    let version: String = sqlx::query_scalar("SELECT VERSION()")
                        .fetch_one(&pool)
                        .await
                        .map_err(|e| e.to_string())?;
                    pool.close().await;
                    version.to_ascii_lowercase().contains("mariadb")
                } else {
                    false
                };
                let progress = sender.clone();
                native_backup::dump(
                    &profile,
                    &secret,
                    mode,
                    maria,
                    &path,
                    &cancel,
                    move |bytes| {
                        let _ = progress.send(Event::DumpProgress(bytes));
                    },
                )
            });
            let _ = sender.send(Event::DumpFinished(path, profile.kind, result));
        });
    });
    chooser.show();
}

pub(super) fn choose_import(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    if profile.read_only {
        show_error_dialog(
            ui,
            "Импорт запрещён",
            "Подключение доступно только для чтения.",
        );
        return;
    }
    database_target_ui::choose(ui, profile, |ui, profile| {
        let chooser = dialogs::file_chooser(
            Some(&format!("Импорт в {}", profile.database)),
            Some(&ui.window),
            gtk::FileChooserAction::Open,
            Some("Открыть"),
            Some("Отмена"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("SQL / PostgreSQL custom dump"));
        filter.add_pattern("*.sql");
        filter.add_pattern("*.SQL");
        filter.add_pattern("*.dump");
        filter.add_pattern("*.backup");
        chooser.add_filter(&filter);
        let owner = Rc::downgrade(ui);
        chooser.connect_response(move |dialog, response| {
            let path = dialog.file().and_then(|file| file.path());
            dialog.destroy();
            if response == gtk::ResponseType::Accept {
                if let (Some(ui), Some(path)) = (owner.upgrade(), path) {
                    confirm_import(&ui, profile.clone(), path);
                }
            }
        });
        chooser.show();
    });
}

fn confirm_import(ui: &Rc<Ui>, profile: ConnectionProfile, path: PathBuf) {
    if matches!(profile.environment, EnvironmentTag::Prod) {
        let owner = Rc::downgrade(ui);
        let target = profile.clone();
        let details = format!(
            "Файл: {}\nИмпорт выполняет SQL/DDL и команды штатного клиента из файла. Они могут заменить/удалить данные и явно обратиться к другой БД; выбранная БД — только начальная. Используйте только проверенные файлы. В MySQL DDL и нетранзакционные объекты могут не откатываться. Используйте проверенную резервную копию.",
            path.display()
        );
        production_ui::confirm(
            ui,
            &profile,
            "Импорт/восстановление PROD",
            &details,
            move || {
                if let Some(ui) = owner.upgrade() {
                    start_import(&ui, target.clone(), path.clone());
                }
            },
        );
        return;
    }
    let dialog = gtk::MessageDialog::builder().transient_for(&ui.window)
        .message_type(gtk::MessageType::Warning).buttons(gtk::ButtonsType::None)
        .text(format!("Импорт в БД «{}»", profile.database))
        .secondary_text(format!("{} · {}:{} · пользователь {}\nФайл: {}\n\nБудут выполнены команды из файла. Используйте только доверенные файлы: SQL может содержать удаление данных и явные ссылки на другие БД. Выбранная БД используется как начальная. Автоматическое удаление существующих объектов не добавляется.\n\nMySQL/MariaDB: ошибка или отмена может оставить частично импортированные данные. PostgreSQL: одна транзакция, если SQL-файл сам не управляет транзакциями.", profile.name, profile.host, profile.port, profile.username, path.display()))
        .build();
    dialog.add_button("Отмена", gtk::ResponseType::Cancel);
    dialog.add_button("Импортировать", gtk::ResponseType::Accept);
    dialog.set_default_response(gtk::ResponseType::Cancel);
    dialogs::install(&dialog);
    let owner = Rc::downgrade(ui);
    dialog.connect_response(move |dialog, response| {
        dialog.close();
        if response != gtk::ResponseType::Accept {
            return;
        }
        let Some(ui) = owner.upgrade() else {
            return;
        };
        start_import(&ui, profile.clone(), path.clone());
    });
    dialog.present();
}

fn start_import(ui: &Rc<Ui>, profile: ConnectionProfile, path: PathBuf) {
    let password = match database_target_ui::password(&ui, &profile) {
        Ok(secret) => secret,
        Err(error) => {
            show_error_dialog(&ui, "Импорт не запущен", &error);
            return;
        }
    };
    let Some(cancel) = start_transfer(ui, "Восстановление БД", &path) else {
        return;
    };
    ui.status.set_text(&format!(
        "Импорт: {} · {}…",
        profile.database,
        path.display()
    ));
    let profile = profile.clone();
    let path = path.clone();
    let sender = ui.sender.clone();
    let runtime = ui.runtime.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn_blocking(move || {
        let _guard = guard;
        let result = runtime.block_on(async {
            let password = resolve_profile_password(&profile, password).await?;
            native_backup::restore(&profile, &password, &path, &cancel)
        });
        let _ = sender.send(Event::RestoreFinished(profile, result));
    });
}
