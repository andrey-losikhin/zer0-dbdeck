//! Start without prompts: the storage key kept in a private file.
use super::*;
use grid_app_tests::until;
use secret_store::UnlockProvider;

fn vault_dialogs() -> usize {
    gtk::Window::list_toplevels()
        .iter()
        .filter_map(|w| w.downcast_ref::<gtk::Window>())
        .filter(|w| w.is_visible() && w.transient_for().is_some())
        .count()
}

fn unlocked(ui: &Ui) -> bool {
    ui.store
        .borrow()
        .as_ref()
        .is_some_and(|s| s.vault_is_unlocked())
}

#[test]
#[ignore = "requires headless GTK and the isolated XDG directories of tests/run-headless.sh"]
fn file_key_starts_without_prompts_and_falls_back_to_the_master_password() {
    // Writes the machine preferences: never run it against a real profile.
    assert!(std::env::var_os("DBDECK_GUI_TEST_ROOT").is_some());
    gtk::init().unwrap();
    adw::init().unwrap();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap(),
    );
    let app = adw::Application::builder()
        .application_id("io.github.dbdeck.storage-test")
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
        "id":"file-key", "name":"server", "kind":"postgre_sql", "host":"127.0.0.1", "port":1,
        "database":"db", "username":"user", "environment":"local", "color":"#94e2d5",
        "read_only":true, "tls_mode":"disabled", "gopass_entry":"db/synthetic"
    }))
    .unwrap();

    let ui = build_window(&app, runtime.clone());
    {
        let mut store = ui.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store.unlock_or_create_vault("synthetic file key").unwrap();
        store.save_profile(profile.clone(), "").unwrap();
    }
    ui.unlock_provider.set_active_id(Some("file"));
    assert!(secret_store::unlock_provider() == UnlockProvider::File);
    assert!(
        !secret_store::remember_enabled(),
        "only the button enables it"
    );
    ui.remember_unlock_button.emit_clicked();
    until(|| !ui.keyring_busy.get());
    assert!(secret_store::remember_enabled());
    assert!(!ui.old_key_row.is_visible());

    // A gopass password moves into the encrypted storage.
    storage_ui::gopass_detached(
        &ui,
        &profile.id,
        Ok(secret_store::Secret(zeroize::Zeroizing::new(
            b"synthetic password".to_vec(),
        ))),
    );
    {
        let store = ui.store.borrow();
        let store = store.as_ref().unwrap();
        assert!(store.profiles[0].gopass_entry.is_none());
        assert_eq!(store.password(&profile.id).unwrap(), "synthetic password");
    }
    ui.window.close();

    let restarted = build_window(&app, runtime.clone());
    assert!(!unlocked(&restarted));
    until(|| unlocked(&restarted));
    assert_eq!(vault_dialogs(), 0, "no prompt on start");
    assert_eq!(restarted.store.borrow().as_ref().unwrap().profiles.len(), 1);
    restarted.window.close();

    let id = {
        let store = restarted.store.borrow();
        secret_store::scoped_key_id(&store.as_ref().unwrap().keyring_id().unwrap(), false).unwrap()
    };
    secret_store::Cli::default()
        .forget_key(&id, UnlockProvider::File)
        .unwrap();
    let without_key = build_window(&app, runtime);
    without_key.window.present();
    until(|| vault_dialogs() == 1);
    assert!(!unlocked(&without_key));
    assert!(without_key.status.text().contains("Файл ключа не найден"));
    let mut store = without_key.store.borrow_mut();
    let store = store.as_mut().unwrap();
    store.unlock_or_create_vault("synthetic file key").unwrap();
    assert_eq!(store.password(&profile.id).unwrap(), "synthetic password");
}

fn named<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, name: &str) -> Option<T> {
    let root = root.as_ref();
    if root.widget_name() == name
        && let Ok(found) = root.clone().downcast::<T>()
    {
        return Some(found);
    }
    let mut child = root.first_child();
    while let Some(current) = child {
        if let Some(found) = named(&current, name) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn window(name: &str) -> Option<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .find(|w| w.is_visible() && w.widget_name() == name)
}

fn errors(window: &gtk::Window) -> Vec<String> {
    fn collect(widget: &gtk::Widget, found: &mut Vec<String>) {
        if let Some(label) = widget.downcast_ref::<gtk::Label>()
            && label.has_css_class("status-error")
            && label.is_visible()
        {
            found.push(label.text().into());
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            collect(&current, found);
            child = current.next_sibling();
        }
    }
    let mut found = Vec::new();
    collect(window.upcast_ref(), &mut found);
    found
}

#[test]
#[ignore = "requires headless GTK and the isolated XDG directories of tests/run-headless.sh"]
fn connections_move_through_the_transfer_dialogs() {
    assert!(std::env::var_os("DBDECK_GUI_TEST_ROOT").is_some());
    gtk::init().unwrap();
    adw::init().unwrap();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap(),
    );
    let app = adw::Application::builder()
        .application_id("io.github.dbdeck.transfer-test")
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let ui = build_window(&app, runtime);
    let profile = |id: &str| -> ConnectionProfile {
        serde_json::from_value(serde_json::json!({
            "id":id, "name":format!("Server {id}"), "kind":"postgre_sql", "host":"127.0.0.1",
            "port":1, "database":"db", "username":"user", "environment":"local",
            "color":"#94e2d5", "read_only":true, "tls_mode":"disabled"
        }))
        .unwrap()
    };
    {
        let mut store = ui.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store
            .unlock_or_create_vault("synthetic transfer storage")
            .unwrap();
        for id in ["first", "second", "third"] {
            store
                .save_profile(profile(id), &format!("password-{id}"))
                .unwrap();
        }
    }
    refresh_profiles(&ui);
    ui.window.present();

    // Export: the choice and the password are checked before a file is asked for.
    named::<gtk::Button>(&ui.sidebar, "tree-export-connections")
        .unwrap()
        .emit_clicked();
    let export = window("transfer-export").unwrap();
    let entry = |window: &gtk::Window, name: &str, value: &str| {
        named::<gtk::PasswordEntry>(window, name)
            .unwrap()
            .set_text(value);
    };
    let accept = |window: &gtk::Window| {
        named::<gtk::Button>(window, "transfer-accept")
            .unwrap()
            .emit_clicked();
    };
    let all = named::<gtk::CheckButton>(&export, "transfer-all").unwrap();
    assert!(
        !named::<gtk::CheckButton>(&export, "transfer-gopass")
            .unwrap()
            .is_visible()
    );
    all.set_active(false);
    accept(&export);
    assert!(errors(&export)[0].contains("хотя бы одно"));
    for id in ["first", "second"] {
        named::<gtk::CheckButton>(&export, &format!("transfer:{id}"))
            .unwrap()
            .set_active(true);
    }
    entry(&export, "transfer-password", "short");
    accept(&export);
    assert!(errors(&export)[0].contains("не менее"));
    entry(&export, "transfer-password", "synthetic file password");
    entry(&export, "transfer-repeat", "synthetic file passwort");
    accept(&export);
    assert!(errors(&export)[0].contains("не совпадают"));
    grid_app_tests::layout_snapshot(&export, "target/connection-export.png");
    export.close();
    let path =
        PathBuf::from(std::env::var_os("DBDECK_GUI_TEST_ROOT").unwrap()).join("connections.json");
    connection_transfer_ui::export(
        &ui,
        path.clone(),
        vec![profile("first"), profile("second")],
        zeroize::Zeroizing::new("synthetic file password".into()),
        false,
    );
    until(|| ui.status.text() == "Экспортировано подключений: 2");
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("password-first")
    );

    // One connection was deleted since, the other one was changed.
    {
        let mut store = ui.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store.delete_profile("second").unwrap();
        let mut changed = profile("first");
        changed.name = "Changed".into();
        store.update_profile(changed, Some("new-password")).unwrap();
    }
    let open = |password: &str| {
        connection_transfer_ui::ask_password(&ui, path.clone());
        let unlock = window("transfer-unlock").unwrap();
        entry(&unlock, "transfer-password", password);
        accept(&unlock);
        unlock
    };
    let unlock = open("wrong password");
    assert!(errors(&unlock)[0].contains("Неверный пароль"));
    assert!(window("transfer-import").is_none());
    unlock.close();

    open("synthetic file password");
    let import = window("transfer-import").unwrap();
    let choice = |window: &gtk::Window, id: &str| {
        named::<gtk::DropDown>(window, &format!("transfer:{id}")).unwrap()
    };
    grid_app_tests::layout_snapshot(&import, "target/connection-import.png");
    let names = || {
        let store = ui.store.borrow();
        let store = store.as_ref().unwrap();
        store
            .profiles
            .iter()
            .map(|p| p.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(),
        ["Changed", "Server third"],
        "nothing is written yet"
    );
    // Defaults: the known connection is skipped, the missing one is added.
    accept(&import);
    assert_eq!(ui.status.text(), "Добавлено: 1, заменено: 0, пропущено: 1");
    assert_eq!(names(), ["Changed", "Server third", "Server second"]);
    let password = |id: &str| ui.store.borrow().as_ref().unwrap().password(id).unwrap();
    assert_eq!(password("first"), "new-password");
    assert_eq!(password("second"), "password-second");

    // An open connection is not replaced; a closed one is, the other is copied.
    open("synthetic file password");
    let import = window("transfer-import").unwrap();
    choice(&import, "first").set_selected(1);
    choice(&import, "second").set_selected(2);
    ui.profile_status
        .borrow_mut()
        .insert("first".into(), ProfileStatus::Connecting);
    accept(&import);
    assert!(errors(&import)[0].contains("Отключите"));
    ui.profile_status.borrow_mut().remove("first");
    accept(&import);
    assert_eq!(
        names(),
        [
            "Server first",
            "Server third",
            "Server second",
            "Server second (копия)"
        ]
    );
    assert_eq!(password("first"), "password-first");
    until(|| {
        named::<gtk::Button>(&ui.objects, &catalog_tree::profile_key(&profile("second"))).is_some()
    });
    ui.window.close();
}
