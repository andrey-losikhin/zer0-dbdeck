//! Ctrl+P and Ctrl+Tab over two live connections: PostgreSQL and MySQL.
use super::*;
use grid_app_tests::until;
use gtk::gdk::{Key, ModifierType};

fn named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = named(&widget, name) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

fn widget<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, name: &str) -> T {
    named(root.upcast_ref(), name).unwrap().downcast().unwrap()
}

fn labels(root: &gtk::Widget, out: &mut Vec<String>) {
    if let Some(label) = root.downcast_ref::<gtk::Label>() {
        out.push(label.text().to_string());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        labels(&widget, out);
        child = widget.next_sibling();
    }
}

/// Opens the window with the Russian layout and returns the rows for `query`.
fn search_window(ui: &Rc<Ui>, query: &str) -> (adw::Window, Vec<Vec<String>>) {
    until(|| ui.window.is_active());
    assert!(shortcuts::dispatch(
        ui,
        Key::Cyrillic_ze,
        ModifierType::CONTROL_MASK
    ));
    let window = ui.switcher.window.borrow().as_ref().unwrap().upgrade();
    let window = window.unwrap();
    // GTK's Wayland input method crashes if the entry dies before its focus event.
    until(|| window.is_active());
    widget::<gtk::SearchEntry>(&window, "quick-switcher-search").set_text(query);
    let list: gtk::ListBox = widget(&window, "quick-switcher-list");
    let mut rows = Vec::new();
    while let Some(row) = list.row_at_index(rows.len() as i32) {
        let mut texts = Vec::new();
        labels(row.upcast_ref(), &mut texts);
        rows.push(texts);
    }
    (window, rows)
}

fn press_enter(window: &adw::Window, new_tab: bool) {
    let search: gtk::SearchEntry = widget(window, "quick-switcher-search");
    if !new_tab {
        search.emit_by_name::<()>("activate", &[]);
        return;
    }
    // SearchEntry adds key controllers of its own; ours is the one that answers.
    let controllers = search.observe_controllers();
    let handled = (0..controllers.n_items())
        .filter_map(|at| {
            controllers
                .item(at)?
                .downcast::<gtk::EventControllerKey>()
                .ok()
        })
        .filter(|keys| keys.propagation_phase() == gtk::PropagationPhase::Capture)
        .any(|keys| {
            keys.emit_by_name::<bool>(
                "key-pressed",
                &[&Key::Return, &36_u32, &ModifierType::CONTROL_MASK],
            )
        });
    assert!(handled, "Ctrl+Enter was not handled");
}

fn choose(ui: &Rc<Ui>, query: &str, new_tab: bool) {
    let (window, rows) = search_window(ui, query);
    assert!(!rows.is_empty(), "nothing found for {query}");
    press_enter(&window, new_tab);
}

fn active(ui: &Ui) -> Option<String> {
    tab_strip::tabs(ui).1.map(|tab| tab.key)
}

fn open_tabs(ui: &Ui) -> Vec<String> {
    tab_strip::tabs(ui)
        .0
        .into_iter()
        .map(|tab| tab.key)
        .collect()
}

fn tab(ui: &Rc<Ui>, shift: bool) {
    let mut state = ModifierType::CONTROL_MASK;
    let mut key = Key::Tab;
    if shift {
        shortcuts::dispatch(ui, Key::Shift_L, state);
        state |= ModifierType::SHIFT_MASK;
        key = Key::ISO_Left_Tab;
    }
    assert!(shortcuts::dispatch(ui, key, state));
}

fn release_ctrl(ui: &Rc<Ui>) {
    let controllers = ui.window.observe_controllers();
    for at in 0..controllers.n_items() {
        if let Some(keys) = controllers
            .item(at)
            .and_downcast::<gtk::EventControllerKey>()
        {
            keys.emit_by_name::<()>(
                "key-released",
                &[&Key::Control_L, &37_u32, &ModifierType::CONTROL_MASK],
            );
        }
    }
}

fn connect(ui: &Rc<Ui>, kind: DatabaseKind, port: u16, environment: &str, password_key: &str) {
    let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
        "id":format!("switcher-{port}"), "name":format!("<b>shop</b>& {port}"), "kind":kind,
        "host":"127.0.0.1", "port":port, "database":"dbdeck_test", "username":"dbdeck_test",
        "environment":environment, "color":"#94e2d5", "read_only":true, "tls_mode":"disabled"
    }))
    .unwrap();
    let password = std::env::var(password_key).unwrap();
    ui.store
        .borrow_mut()
        .as_mut()
        .unwrap()
        .save_profile(profile.clone(), &password)
        .unwrap();
    // Not connected yet: Enter in the switcher starts the connection.
    choose(ui, &format!("{port} подключено"), false);
    let session = profile_session_key(&profile);
    until(|| ui.switcher.catalogs.borrow().contains_key(&session));
}

/// Picks the database row: tabs and tables of that database match as well.
fn choose_database(ui: &Rc<Ui>, database: &str, port: u16) {
    let (window, rows) = search_window(ui, &format!("{database} {port}"));
    let at = rows
        .iter()
        .position(|row| row[0] == database && row[2] == "База")
        .unwrap_or_else(|| panic!("no database {database} on {port}"));
    let list: gtk::ListBox = widget(&window, "quick-switcher-list");
    list.select_row(list.row_at_index(at as i32).as_ref());
    press_enter(&window, false);
}

fn shown_database(ui: &Ui) -> Option<(String, String)> {
    let profile = ui.current_profile.borrow();
    profile.as_ref().map(|p| (p.id.clone(), p.database.clone()))
}

/// Ctrl+Tab picked in the command palette: no Ctrl release will follow.
fn palette_next_tab(ui: &Rc<Ui>) {
    until(|| ui.window.is_active());
    shortcuts::palette(ui);
    let palette = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|window| window.downcast::<adw::Window>().ok())
        .find(|window| window.title().as_deref() == Some("Палитра команд") && window.is_visible())
        .unwrap();
    until(|| palette.is_active());
    let search: gtk::SearchEntry = widget(&palette, "command-search");
    search.set_text("следующая вкладка по давности");
    search.emit_by_name::<()>("activate", &[]);
    assert!(!palette.is_visible());
}

/// Real Ctrl+Tab and Ctrl+P while a WebKit grid has the focus. The helper holds
/// Ctrl, taps an evdev key code N times and releases Ctrl.
fn real_keys(ui: &Rc<Ui>, helper: &str, table: &str) {
    let send = |code: &str, times: &str| {
        let mut process = std::process::Command::new(helper)
            .args([code, times])
            .spawn()
            .unwrap();
        until(|| process.try_wait().unwrap().is_some());
        assert!(process.wait().unwrap().success());
    };
    let focus_table = || {
        choose(ui, table.rsplit_once('.').unwrap().1, false);
        until(|| active(ui).as_deref() == Some(table) && ui.window.is_active());
        let webview = ui.tabulator_grids.borrow()[table].webview.clone();
        until(|| webview.is_mapped());
        webview.grab_focus();
        until(|| webview.has_focus());
    };
    focus_table();
    let order: Vec<_> = ui.switcher.order.borrow().items().to_vec();
    assert_eq!(order[0].key, table);
    send("15", "1");
    until(|| !ui.switcher.order.borrow().is_cycling());
    assert_eq!(active(ui).as_ref(), Some(&order[1].key));
    focus_table();
    let order: Vec<_> = ui.switcher.order.borrow().items().to_vec();
    send("15", "2");
    until(|| !ui.switcher.order.borrow().is_cycling());
    assert_eq!(active(ui).as_ref(), Some(&order[2].key));
    focus_table();
    send("25", "1");
    let window = ui.switcher.window.borrow().as_ref().unwrap().upgrade();
    let window = window.expect("Ctrl+P did not open the switcher");
    assert!(window.is_visible());
    window.close();
    until(|| ui.window.is_active());
    println!("Real Ctrl+Tab and Ctrl+P with WebKit focus: passed");
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL and MySQL; read-only"]
fn quick_switcher_and_recent_tabs() {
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
        .application_id("io.github.dbdeck.quick-switcher-test")
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let ui = build_window(&app, runtime);
    ui.store
        .borrow_mut()
        .as_mut()
        .unwrap()
        .unlock_or_create_vault("synthetic switcher test key")
        .unwrap();
    tab(&ui, false); // Nothing to switch yet.
    release_ctrl(&ui);

    connect(
        &ui,
        DatabaseKind::PostgreSql,
        55432,
        "prod",
        "DBDECK_PG_PASSWORD",
    );
    let pg = ui.current_profile.borrow().clone().unwrap();
    let pg_session = profile_session_key(&pg);
    let key = |name: &str| format!("{pg_session}:{name}");

    // Tables: replace a clean one, keep it with Ctrl+Enter.
    choose(&ui, "public.sample_records 55432", false);
    until(|| active(&ui) == Some(key("public.sample_records")));
    choose(&ui, "public.project_events 55432", false);
    until(|| active(&ui) == Some(key("public.project_events")));
    assert_eq!(open_tabs(&ui), [key("public.project_events")]);
    choose(&ui, "public.sample_records 55432", true);
    until(|| open_tabs(&ui).len() == 2);
    assert_eq!(active(&ui), Some(key("public.sample_records")));

    // Unsaved work in the target group is never replaced.
    let edits = ui.table_edit_states.borrow()[&key("public.sample_records")].clone();
    edits
        .pending
        .borrow_mut()
        .insert((0, 0), Some("keep me".into()));
    choose(&ui, "public.typed_values 55432", false);
    until(|| active(&ui) == Some(key("public.typed_values")));
    assert_eq!(open_tabs(&ui).len(), 3);
    assert_eq!(edits.pending.borrow().len(), 1);
    edits.pending.borrow_mut().clear();
    create_sql_tab(&ui, &pg_session);
    let sql = active(&ui).unwrap();
    assert!(sql.starts_with("sql::"));
    close_table_tab(&ui, &key("public.project_events"));
    choose(&ui, "audit.events 55432", false);
    until(|| active(&ui) == Some(key("audit.events")));
    assert_eq!(
        ui.session_tabs.n_pages(),
        2,
        "another schema, another group"
    );
    tab_strip::activate(&ui, &pg_session, Some(&sql));
    until(|| !ui.switcher.order.borrow().items().is_empty() && active(&ui).as_ref() == Some(&sql));
    choose(&ui, "public.project_events 55432", false);
    until(|| active(&ui) == Some(key("public.project_events")));
    assert!(open_tabs(&ui).contains(&sql), "the SQL tab was replaced");

    connect(
        &ui,
        DatabaseKind::MySql,
        53307,
        "local",
        "DBDECK_MYSQL_PASSWORD",
    );
    let my_session = profile_session_key(ui.current_profile.borrow().as_ref().unwrap());

    // Names are shown literally and equal tables are told apart.
    let (window, rows) = search_window(&ui, "sample_records");
    assert!(rows.iter().any(|row| {
        row[0] == "sample_records" && row[1].contains("<b>shop</b>& 53307 · LOCAL")
    }));
    assert!(rows.iter().any(|row| {
        row[0] == "public.sample_records" && row[1].contains("<b>shop</b>& 55432 · PROD")
    }));
    grid_app_tests::layout_snapshot(&window, "target/quick-switcher.png");
    window.close();

    // A table of the same connection, then no duplicates from two sessions.
    choose(&ui, "sample_records 53307 dbdeck_test", false);
    until(|| active(&ui) == Some(format!("{my_session}:dbdeck_test.sample_records")));
    let mysql_table = active(&ui).unwrap();
    let mut copy = ui.current_profile.borrow().clone().unwrap();
    copy.database = "dbdeck_analytics".into();
    let catalog = {
        let catalogs = ui.switcher.catalogs.borrow();
        let known = &catalogs[&my_session];
        TableCatalog {
            schemas: known.schemas.clone(),
            objects: known.objects.clone(),
            truncated: false,
        }
    };
    let total = entries(&ui).len();
    catalog_loaded(&ui, &copy, &catalog);
    assert_eq!(entries(&ui).len(), total, "duplicate objects");

    // A database without a session of its own.
    let mut other = catalog;
    other.objects = vec![DbObject {
        schema: "dbdeck_analytics".into(),
        name: "reports".into(),
        kind: database::DbObjectKind::Table,
    }];
    catalog_loaded(&ui, &copy, &other);
    choose(&ui, "reports 53307", false);
    until(|| active(&ui).is_some_and(|key| key.ends_with("dbdeck_analytics.reports")));
    let reports = active(&ui).unwrap();
    assert!(open_tabs(&ui).contains(&mysql_table));

    // Ctrl+Tab: press and release returns to the previous tab and back.
    until(|| ui.activity.active() == 0);
    sync(&ui);
    tab(&ui, false);
    assert_eq!(active(&ui).as_ref(), Some(&mysql_table));
    release_ctrl(&ui);
    tab(&ui, false);
    release_ctrl(&ui);
    assert_eq!(active(&ui).as_ref(), Some(&reports));

    // A held Ctrl visits every tab of both connections once and comes back.
    // The catalog is not reloaded on the way, only once at the end.
    until(|| ui.activity.active() == 0);
    let count = open_tabs(&ui).len();
    let mut visited = HashSet::new();
    for _ in 0..count {
        tab(&ui, false);
        until(|| !gtk::glib::MainContext::default().pending());
        visited.insert(active(&ui).unwrap());
        assert!(ui.switcher.deferring.get());
    }
    assert_eq!(visited.len(), count);
    assert_eq!(active(&ui).as_ref(), Some(&reports));
    tab(&ui, false);
    tab(&ui, true);
    assert_eq!(active(&ui).as_ref(), Some(&reports), "Shift reverses");
    tab(&ui, true);
    let reached = active(&ui).unwrap();
    assert_ne!(reached, reports);
    assert!(ui.switcher.catalog_wanted.get() || reached == mysql_table);
    release_ctrl(&ui);
    assert!(!ui.switcher.deferring.get() && !ui.switcher.catalog_wanted.get());
    assert_eq!(ui.switcher.order.borrow().items()[0].key, reached);
    assert_eq!(ui.switcher.order.borrow().items()[1].key, reports);

    // From the palette the cycle ends at once, so a repeat comes back.
    until(|| ui.activity.active() == 0);
    palette_next_tab(&ui);
    assert_eq!(active(&ui).as_ref(), Some(&reports));
    assert!(!ui.switcher.order.borrow().is_cycling() && !ui.switcher.deferring.get());
    until(|| ui.activity.active() == 0);
    palette_next_tab(&ui);
    assert_eq!(active(&ui).as_ref(), Some(&reached));

    if let Ok(helper) = std::env::var("DBDECK_KEYBOARD_HELPER") {
        real_keys(&ui, &helper, &reports);
    }

    // Databases. At the session limit nothing is opened and the reason is shown.
    until(|| ui.activity.active() == 0);
    databases_loaded(&ui, &pg, &["dbdeck_test".into(), "postgres".into()]);
    let before = shown_database(&ui);
    let sessions = ui.sessions.borrow().len();
    ui.pending_database_opens
        .borrow_mut()
        .extend((sessions..16).map(|at| format!("limit-{at}")));
    choose_database(&ui, "postgres", 55432);
    assert!(ui.status.text().contains("лимит 16"));
    assert!(ui.connect_requests.borrow().is_empty());
    assert_eq!(ui.sessions.borrow().len(), sessions);
    assert_eq!(shown_database(&ui), before);
    ui.pending_database_opens.borrow_mut().clear();

    // PostgreSQL shows the tree and adds no group until a schema is chosen.
    let groups = ui.session_tabs.n_pages();
    let tabs_before = open_tabs(&ui);
    show_sidebar(&ui, "connections");
    choose_database(&ui, "postgres", 55432);
    until(|| shown_database(&ui) == Some((pg.id.clone(), "postgres".into())));
    until(|| ui.sidebar_stack.visible_child_name().as_deref() == Some("tables"));
    assert_eq!(ui.sessions.borrow().len(), sessions + 1);
    assert_eq!(ui.session_tabs.n_pages(), groups);

    // MySQL opens the workspace group of the database.
    until(|| ui.activity.active() == 0);
    choose_database(&ui, "dbdeck_test", 53307);
    until(|| shown_database(&ui) == Some(("switcher-53307".into(), "dbdeck_test".into())));
    until(|| workspace_ui::is_active(&ui, &my_session));
    assert_eq!(open_tabs(&ui), tabs_before, "opening a database keeps tabs");

    // A tab of a lost connection opens with the banner and no error dialog.
    let lost = ui.sessions.borrow()[&pg_session].1.clone();
    choose(&ui, "reports 53307", false);
    until(|| active(&ui).as_ref() == Some(&reports) && ui.activity.active() == 0);
    mark_connection_lost(&ui, &pg_session, &lost);
    ui.connection_banner.set_revealed(false);
    choose(&ui, "public.project_events 55432", false);
    assert_eq!(active(&ui), Some(key("public.project_events")));
    assert!(ui.connection_banner.is_revealed());
    assert!(ui.activity.active() == 0, "a lost pool must not be queried");
    choose(&ui, "crm.comparison_index_options 55432", false);
    assert!(!open_tabs(&ui).contains(&key("crm.comparison_index_options")));
    ui.broken_sessions.borrow_mut().clear();

    // Enter in the sidebar search acts on the first row.
    ui.profile_search.set_text("");
    ui.profile_search.emit_by_name::<()>("activate", &[]);
    until(|| ui.activity.active() == 0);
    close_profile_sessions(&ui, "switcher-53307");
    until(|| !is_profile_connected(&ui, "switcher-53307"));
    assert!(
        ui.switcher
            .catalogs
            .borrow()
            .values()
            .all(|catalog| catalog.profile_id != "switcher-53307")
    );
    ui.profile_search.set_text("53307");
    ui.profile_search.emit_by_name::<()>("activate", &[]);
    until(|| is_profile_connected(&ui, "switcher-53307"));
    ui.window.close();
}
