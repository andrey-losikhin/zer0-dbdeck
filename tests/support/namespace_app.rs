use super::*;
use grid_app_tests::until;

fn choices(ui: &Ui) -> Vec<String> {
    let Some(model) = ui.namespace_selector.model() else {
        return Vec::new();
    };
    (0..model.n_items())
        .map(|i| {
            model
                .item(i)
                .unwrap()
                .downcast::<gtk::StringObject>()
                .unwrap()
                .string()
                .to_string()
        })
        .collect()
}

fn selected(ui: &Ui) -> Option<String> {
    ui.namespace_selector
        .selected_item()
        .and_downcast::<gtk::StringObject>()
        .map(|s| s.string().to_string())
}

fn choose(ui: &Ui, value: &str) {
    until(|| ui.namespace_selector.is_sensitive() && choices(ui).iter().any(|v| v == value));
    let index = choices(ui).iter().position(|v| v == value).unwrap() as u32;
    ui.namespace_selector.set_selected(index);
}

fn find_schema_button(widget: &gtk::Widget, tooltip: &str) -> Option<gtk::Button> {
    if widget.has_css_class("schema-tree-row") && widget.tooltip_text().as_deref() == Some(tooltip)
    {
        return widget.clone().downcast::<gtk::Button>().ok();
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_schema_button(&current, tooltip) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn find_label(widget: &gtk::Widget, name: &str) -> Option<String> {
    if widget.widget_name() == name {
        return widget
            .downcast_ref::<gtk::Label>()
            .map(|label| label.text().into());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_label(&current, name) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn find_named(widget: &gtk::Widget, name: &str) -> Option<gtk::Button> {
    if widget.widget_name() == name {
        return widget.clone().downcast::<gtk::Button>().ok();
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        if let Some(found) = find_named(&current, name) {
            return Some(found);
        }
        child = current.next_sibling();
    }
    None
}

fn label_texts(widget: &gtk::Widget) -> Vec<String> {
    let mut found: Vec<String> = widget
        .downcast_ref::<gtk::Label>()
        .map(|label| label.text().into())
        .into_iter()
        .collect();
    let mut child = widget.first_child();
    while let Some(current) = child {
        found.extend(label_texts(&current));
        child = current.next_sibling();
    }
    found
}

fn widgets_with_class(widget: &gtk::Widget, class: &str) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    if widget.has_css_class(class) {
        found.push(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        found.extend(widgets_with_class(&current, class));
        child = current.next_sibling();
    }
    found
}

/// The container that holds a database row together with its contents.
fn database_branch(row: &gtk::Button) -> gtk::Widget {
    let mut parent = row.parent();
    while let Some(current) = parent {
        if current.has_css_class("database-branch") {
            return current;
        }
        parent = current.parent();
    }
    panic!("the database row is outside of a database-branch container");
}

/// Whether the PostgreSQL tree of the `dbdeck_test` database lists `schema`.
fn schema_listed(ui: &Ui, schema: &str) -> bool {
    find_schema_button(ui.objects.upcast_ref(), &format!("dbdeck_test: {schema}")).is_some()
}

fn setup(kind: DatabaseKind, port: u16, password_key: &str) -> (Rc<Ui>, ConnectionProfile, DbPool) {
    gtk::init().unwrap();
    adw::init().unwrap();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap(),
    );
    let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
        "id":format!("namespace-{port}"), "name":"Namespace test", "kind":kind, "host":"127.0.0.1", "port":port,
        "database":"dbdeck_test", "username":"dbdeck_test", "environment":"local", "color":"#94e2d5",
        "read_only":true, "tls_mode":"disabled"
    })).unwrap();
    let password = std::env::var(password_key).unwrap();
    let pool = runtime
        .block_on(DbPool::connect(&profile, &password))
        .unwrap();
    let app = adw::Application::builder()
        .application_id(format!("io.github.dbdeck.namespace{port}"))
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let ui = build_window(&app, runtime);
    {
        let mut store = ui.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store
            .unlock_or_create_vault("synthetic namespace test key")
            .unwrap();
        store.save_profile(profile.clone(), &password).unwrap();
    }
    let key = profile_session_key(&profile);
    ui.connect_requests
        .borrow_mut()
        .insert(key, "namespace".into());
    handle_event(
        &ui,
        Event::Connected("namespace".into(), profile.clone(), Ok(pool.clone())),
    );
    if matches!(kind, DatabaseKind::PostgreSql) {
        // PostgreSQL schemas are chosen in the catalog tree, not in the dropdown.
        until(|| catalog_tree::has_object(&ui, "public", ""));
        assert!(!ui.namespace_row.is_visible());
    } else {
        until(|| ui.namespace_selector.is_sensitive());
        assert!(ui.namespace_row.is_visible());
        assert!(ui.namespace_selector.enables_search());
    }
    (ui, profile, pool)
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL"]
fn postgres_schema_dropdown() {
    let (ui, profile, _pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    let session = profile_session_key(&profile);
    assert!(ui.workspace_groups.borrow().is_empty());
    // The tree replaces the old schema dropdown: both schemas must be offered there.
    until(|| schema_listed(&ui, "audit") && schema_listed(&ui, "public"));
    find_schema_button(ui.objects.upcast_ref(), "dbdeck_test: audit")
        .unwrap()
        .emit_clicked();
    assert!(ui.workspace_groups.borrow().is_empty());
    open_schema_in_tree(&ui, &profile, "audit");
    let audit = workspace_ui::key(&profile, Some("audit"));
    assert_eq!(workspace_ui::active(&ui, &session), audit);
    assert!(ui.catalog_tree.borrow().schema_expanded[&(session.clone(), "audit".into())]);
    create_sql_tab(&ui, &session);
    let audit_id = ui.active_table_by_session.borrow()[&audit]
        .strip_prefix("sql::")
        .unwrap()
        .to_owned();
    ui.sql_tabs.borrow()[&audit_id]
        .buffer
        .set_text("SELECT current_schema(), description FROM events ORDER BY id");
    run_sql_tab(&ui, &audit_id);
    until(|| ui.sql_tabs.borrow()[&audit_id].run_button.is_sensitive());
    let data = ui.sql_tabs.borrow()[&audit_id].result.clone().unwrap();
    assert_eq!(data.rows[0][0], CellValue::Text("audit".into()));
    assert!(matches!(&data.rows[0][1], CellValue::Text(s) if s.starts_with("AUDIT:")));
    open_schema_group(&ui, &profile, "public");
    create_sql_tab(&ui, &session);
    let public = workspace_ui::key(&profile, Some("public"));
    let public_id = ui.active_table_by_session.borrow()[&public]
        .strip_prefix("sql::")
        .unwrap()
        .to_owned();
    ui.sql_tabs.borrow()[&public_id]
        .buffer
        .set_text("SELECT 'public draft'");
    ui.session_tabs
        .set_current_page(session_page_index(&ui, &audit));
    assert_eq!(workspace_ui::active(&ui, &session), audit);
    assert_eq!(ui.session_tabs.n_pages(), 2);
    assert_eq!(ui.sql_tabs.borrow()[&audit_id].group_key, audit);
    assert!(ui.sql_tabs.borrow().contains_key(&public_id));
    grid_app_tests::layout_snapshot(&ui.window, "target/postgres-schema-dropdown.png");
    close_session(&ui, &session);
    assert!(!ui.namespace_row.is_visible());
    ui.window.close();
    println!(
        "PostgreSQL schemas from the tree: group/SQL context, top-tab synchronization, drafts and hidden dropdown passed"
    );
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL; read-only"]
fn postgres_tree_is_dropped_after_last_session_closes() {
    let (ui, profile, _pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    until(|| schema_listed(&ui, "public"));
    close_session(&ui, &profile_session_key(&profile));
    until(|| !ui.tab_strip.add_button.is_sensitive());
    assert!(ui.sessions.borrow().is_empty());
    assert!(!schema_listed(&ui, "public"));
    assert!(!catalog_tree::has_object(&ui, "public", ""));
    assert!(ui.table_list_items.borrow().is_empty());
    assert!(ui.selected_table_button.borrow().is_none());
    assert!(
        find_named(
            ui.objects.upcast_ref(),
            &catalog_tree::profile_key(&profile)
        )
        .is_some(),
        "the closed connection stays in the tree"
    );
    ui.window.close();
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL; read-only"]
fn postgres_new_sql_button_is_enabled_before_any_table_is_open() {
    let (ui, _profile, _pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    until(|| ui.tab_strip.add_button.is_sensitive());
    assert_eq!(ui.session_tabs.n_pages(), 0, "no tab is open yet");
    assert!(ui.table_data.borrow().is_empty());
    assert!(ui.sql_tabs.borrow().is_empty());
    ui.window.close();
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL; read-only"]
fn postgres_system_schemas_toggle_shows_and_hides_system_schemas() {
    let (ui, _profile, _pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    until(|| schema_listed(&ui, "public"));
    assert!(!ui.system_schemas_toggle.is_active(), "hidden by default");
    assert!(!schema_listed(&ui, "pg_catalog"));
    assert!(!schema_listed(&ui, "information_schema"));

    ui.system_schemas_toggle.set_active(true);
    assert!(ui.store.borrow().as_ref().unwrap().show_system_schemas());
    until(|| schema_listed(&ui, "pg_catalog") && schema_listed(&ui, "information_schema"));
    assert!(schema_listed(&ui, "public"));

    ui.system_schemas_toggle.set_active(false);
    assert!(!ui.store.borrow().as_ref().unwrap().show_system_schemas());
    until(|| !schema_listed(&ui, "pg_catalog") && !schema_listed(&ui, "information_schema"));
    assert!(schema_listed(&ui, "public"));

    // The checkbox mirrors the stored value, e.g. after the vault is unlocked.
    ui.store
        .borrow_mut()
        .as_mut()
        .unwrap()
        .set_show_system_schemas(true)
        .unwrap();
    storage_ui::sync_system_schemas(&ui);
    assert!(ui.system_schemas_toggle.is_active());
    ui.store
        .borrow_mut()
        .as_mut()
        .unwrap()
        .set_show_system_schemas(false)
        .unwrap();
    storage_ui::sync_system_schemas(&ui);
    assert!(!ui.system_schemas_toggle.is_active());
    ui.window.close();
}

#[test]
#[ignore = "requires headless GTK and local Compose MariaDB"]
fn mariadb_database_dropdown() {
    database_dropdown(DatabaseKind::MariaDb, 53306, "DBDECK_MARIADB_PASSWORD");
}

#[test]
#[ignore = "requires headless GTK and local Compose MySQL"]
fn mysql_database_dropdown() {
    database_dropdown(DatabaseKind::MySql, 53307, "DBDECK_MYSQL_PASSWORD");
}

fn database_dropdown(kind: DatabaseKind, port: u16, password_key: &str) {
    let (ui, profile, _pool) = setup(kind, port, password_key);
    assert_eq!(ui.namespace_label.text(), "База данных");
    assert_eq!(selected(&ui).as_deref(), Some("dbdeck_test"));
    assert!(choices(&ui).iter().any(|v| v == "dbdeck_analytics"));
    let first = profile_session_key(&profile);
    create_sql_tab(&ui, &first);
    let first_id = ui.active_table_by_session.borrow()[&first]
        .strip_prefix("sql::")
        .unwrap()
        .to_owned();
    ui.sql_tabs.borrow()[&first_id]
        .buffer
        .set_text("SELECT 'first database draft'");
    choose(&ui, "dbdeck_analytics");
    until(|| {
        ui.current_profile
            .borrow()
            .as_ref()
            .is_some_and(|p| p.database == "dbdeck_analytics")
            && ui.namespace_selector.is_sensitive()
    });
    assert_eq!(selected(&ui).as_deref(), Some("dbdeck_analytics"));
    assert!(
        choices(&ui).iter().any(|v| v == "dbdeck_test"),
        "other DBs disappeared after switching"
    );
    let second = profile_session_key(ui.current_profile.borrow().as_ref().unwrap());
    create_sql_tab(&ui, &second);
    let second_id = ui.active_table_by_session.borrow()[&second]
        .strip_prefix("sql::")
        .unwrap()
        .to_owned();
    ui.sql_tabs.borrow()[&second_id]
        .buffer
        .set_text("SELECT DATABASE() AS selected_database");
    run_sql_tab(&ui, &second_id);
    until(|| ui.sql_tabs.borrow()[&second_id].run_button.is_sensitive());
    assert_eq!(
        ui.sql_tabs.borrow()[&second_id]
            .result
            .as_ref()
            .unwrap()
            .rows[0][0],
        CellValue::Text("dbdeck_analytics".into())
    );
    choose(&ui, "dbdeck_test");
    until(|| {
        ui.current_profile
            .borrow()
            .as_ref()
            .is_some_and(|p| p.database == "dbdeck_test")
    });
    assert!(query_text(&ui.sql_tabs.borrow()[&first_id]).contains("first database draft"));
    assert_eq!(ui.session_tabs.n_pages(), 2);
    ui.session_tabs
        .set_current_page(session_page_index(&ui, &second));
    assert_eq!(selected(&ui).as_deref(), Some("dbdeck_analytics"));
    let before = choices(&ui);
    let revision = ui.namespace_state.borrow().revision;
    let mut root = profile.clone();
    root.database.clear();
    handle_event(
        &ui,
        Event::NamespaceChoices(
            profile_session_key(&root),
            revision.wrapping_sub(1),
            Ok(vec!["stale result".into()]),
        ),
    );
    handle_event(
        &ui,
        Event::NamespaceChoices(
            "another server".into(),
            revision,
            Ok(vec!["wrong server".into()]),
        ),
    );
    assert_eq!(choices(&ui), before);
    assert_eq!(selected(&ui).as_deref(), Some("dbdeck_analytics"));
    for i in 0..16 {
        ui.pending_database_opens
            .borrow_mut()
            .insert(format!("namespace-limit-{i}"));
    }
    // Both real databases are open; system ones are hidden, so offer a fresh name.
    let mut probe = before.clone();
    probe.push("dbdeck_limit_probe".into());
    handle_event(
        &ui,
        Event::NamespaceChoices(profile_session_key(&root), revision, Ok(probe)),
    );
    choose(&ui, "dbdeck_limit_probe");
    assert!(ui.status.text().contains("лимит 16"));
    assert_eq!(
        selected(&ui).as_deref(),
        Some("dbdeck_analytics"),
        "rejected selection must show the active DB"
    );
    assert_eq!(
        ui.current_profile.borrow().as_ref().unwrap().database,
        "dbdeck_analytics"
    );
    ui.pending_database_opens
        .borrow_mut()
        .retain(|key| !key.starts_with("namespace-limit-"));
    // The tree keeps listing the saved profile scope; the dropdown shows the active DB.
    until(|| catalog_tree::has_object(&ui, "dbdeck_test", ""));
    until(|| ui.namespace_selector.is_mapped());
    grid_app_tests::layout_snapshot(&ui.window, &format!("target/database-dropdown-{port}.png"));
    ui.window.close();
    println!(
        "{kind:?} dropdown: both DBs remain available, real DB context, existing groups/drafts, top-tab sync and stale results passed"
    );
}

#[test]
#[ignore = "requires headless GTK; synthetic catalogs, no database servers"]
fn object_search_reveals_paths_and_restores_expansion() {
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
        .application_id("io.github.dbdeck.object-search-test")
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let ui = build_window(&app, runtime);
    let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
        "id":"object-search", "name":"Synthetic", "kind":"postgre_sql",
        "host":"127.0.0.1", "port":5432, "database":"sales", "username":"test",
        "environment":"local", "color":"#94e2d5", "read_only":true
    }))
    .unwrap();
    *ui.current_profile.borrow_mut() = Some(profile.clone());
    {
        let _guard = ui.runtime.enter();
        let pool = sqlx::postgres::PgPoolOptions::new().connect_lazy_with(
            sqlx::postgres::PgConnectOptions::new()
                .host("127.0.0.1")
                .port(9),
        );
        ui.sessions.borrow_mut().insert(
            profile_session_key(&profile),
            (profile.clone(), DbPool::PostgreSql(pool)),
        );
    }
    let catalog = |schema: &str, names: &[&str]| TableCatalog {
        schemas: vec![schema.into()],
        objects: names
            .iter()
            .map(|name| DbObject {
                schema: schema.into(),
                name: (*name).into(),
                kind: database::DbObjectKind::Table,
            })
            .collect(),
        truncated: false,
    };
    catalog_tree::prepare(&ui, &profile);
    catalog_tree::loaded(&ui, &profile, catalog("public", &["orders", "customers"]));
    let mut other = profile.clone();
    other.database = "archive".into();
    catalog_tree::loaded(&ui, &other, catalog("Аудит", &["События", "orders_old"]));
    catalog_tree::databases_loaded(
        &ui,
        &profile,
        vec!["sales".into(), "archive".into(), "unloaded".into()],
    );
    ui.catalog_tree
        .borrow_mut()
        .schema_expanded
        .insert((profile_session_key(&other), "Аудит".into()), false);
    catalog_tree::render(&ui);

    // Row name -> disclosure arrow, for the rows on screen.
    fn collect(widget: &gtk::Widget, found: &mut Vec<(String, String)>) {
        if widget.has_css_class("schema-tree-row") {
            let content = widget.first_child().unwrap();
            let arrow = content.first_child().and_downcast::<gtk::Label>().unwrap();
            let name = arrow
                .next_sibling()
                .and_then(|icon| icon.next_sibling())
                .and_downcast::<gtk::Label>()
                .unwrap();
            found.push((name.text().into(), arrow.text().into()));
        }
        let mut child = widget.first_child();
        while let Some(current) = child {
            collect(&current, found);
            child = current.next_sibling();
        }
    }
    let branch = |name: &str| {
        let mut rows = Vec::new();
        collect(ui.objects.upcast_ref(), &mut rows);
        rows.into_iter()
            .find(|(row, _)| row == name)
            .map(|(_, arrow)| arrow)
    };
    let (open, closed) = (Some("▾".to_owned()), Some("▸".to_owned()));
    let tables = || {
        ui.table_list_items
            .borrow()
            .iter()
            .map(|(_, object)| object.name.clone())
            .collect::<Vec<_>>()
    };
    let search = |query: &str| {
        ui.table_filter.set_text(query);
        // Exercise the real search signal without waiting for SearchEntry's debounce.
        ui.table_filter.emit_by_name::<()>("search-changed", &[]);
    };
    let note = || find_label(ui.objects.upcast_ref(), "tree-note");
    assert_eq!(branch("archive"), closed);
    assert_eq!(branch("Аудит"), None, "closed nodes have no widgets");
    assert_eq!(tables(), ["orders", "customers"]);
    search("  СОБЫТИЯ  ");
    assert_eq!(tables(), ["События"]);
    assert_eq!(branch("sales"), None);
    assert_eq!(branch("archive"), open);
    assert_eq!(branch("Аудит"), open);
    assert_eq!(ui.sessions.borrow().len(), 1, "search must not connect");
    assert!(
        ui.workspace_groups.borrow().is_empty(),
        "search must not open tabs"
    );
    search("аудит");
    assert_eq!(tables(), ["События", "orders_old"]);
    search("orders");
    assert_eq!(tables(), ["orders", "orders_old"]);
    // Drawing again keeps the active query and the user's expansion state.
    catalog_tree::render(&ui);
    assert_eq!(tables(), ["orders", "orders_old"]);
    search("missing");
    assert!(tables().is_empty());
    assert_eq!(branch("sales"), None);
    assert!(note().unwrap().contains("Нет совпадений"));
    search("unloaded");
    assert_eq!(branch("unloaded"), open);
    assert!(tables().is_empty());
    // The connection found by its own name keeps its usual contents.
    search("SYNTHETIC");
    assert_eq!(branch("Synthetic"), open);
    assert_eq!(branch("archive"), closed);
    assert_eq!(tables(), ["orders", "customers"]);
    search("   ");
    assert_eq!(branch("archive"), closed);
    assert_eq!(tables(), ["orders", "customers"]);
    assert_eq!(note(), None);
    // Explicit expansion while searching survives clearing the query.
    search("archive");
    find_schema_button(ui.objects.upcast_ref(), "Открыть базу archive")
        .unwrap()
        .emit_clicked();
    search("");
    assert_eq!(branch("archive"), open);
    catalog_tree::collapse_all(&ui);
    assert_eq!(branch("Synthetic"), closed);
    assert_eq!(branch("sales"), None);

    // Every match is counted, but a huge catalog does not flood the tree.
    let names: Vec<_> = (0..700).map(|n| format!("big_{n}")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    catalog_tree::loaded(&ui, &profile, catalog("public", &names));
    search("big_");
    assert_eq!(tables().len(), 500);
    assert!(note().unwrap().contains("скрыто 200"));
    search("");

    // MySQL/MariaDB use schema rows directly as database rows.
    let mut mysql = profile.clone();
    mysql.id = "object-search-mysql".into();
    mysql.name = "Server".into();
    mysql.kind = DatabaseKind::MySql;
    {
        let _guard = ui.runtime.enter();
        let pool = sqlx::mysql::MySqlPoolOptions::new().connect_lazy_with(
            sqlx::mysql::MySqlConnectOptions::new()
                .host("127.0.0.1")
                .port(9),
        );
        ui.sessions.borrow_mut().insert(
            profile_session_key(&mysql),
            (mysql.clone(), DbPool::MySql(pool)),
        );
    }
    let mut both = catalog("audit_db", &["events"]);
    both.schemas.insert(0, "sales".into());
    catalog_tree::loaded(&ui, &mysql, both);
    catalog_tree::set_expanded(&ui, &catalog_tree::profile_key(&mysql), true);
    catalog_tree::render(&ui);
    assert_eq!(branch("audit_db"), closed);
    search("events");
    assert_eq!(branch("audit_db"), open);
    assert_eq!(branch("sales"), None);
    assert_eq!(tables(), ["events"]);
    search("");
    assert_eq!(branch("audit_db"), closed);
    ui.window.close();
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL and MySQL; read-only"]
fn tree_shows_several_connections_with_their_states() {
    let (ui, profile, pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    let password = std::env::var("DBDECK_MYSQL_PASSWORD").unwrap();
    let mut mysql = profile.clone();
    mysql.id = "tree-mysql".into();
    mysql.name = "Production".into();
    mysql.kind = DatabaseKind::MySql;
    mysql.port = 53307;
    mysql.environment = EnvironmentTag::Prod;
    mysql.color = "#df626b".into();
    let mut idle = profile.clone();
    idle.id = "tree-idle".into();
    idle.name = "Idle".into();
    idle.environment = EnvironmentTag::Stage;
    {
        let mut store = ui.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store.save_profile(mysql.clone(), &password).unwrap();
        store.save_profile(idle.clone(), "synthetic").unwrap();
    }
    refresh_profiles(&ui);
    let row = |profile: &ConnectionProfile| {
        find_named(ui.objects.upcast_ref(), &catalog_tree::profile_key(profile))
    };
    fn has_class(widget: &gtk::Widget, class: &str) -> bool {
        let mut child = widget.first_child();
        while let Some(current) = child {
            if current.has_css_class(class) || has_class(&current, class) {
                return true;
            }
            child = current.next_sibling();
        }
        false
    }
    let state = |profile: &ConnectionProfile, class: &str| {
        row(profile).is_some_and(|row| has_class(row.upcast_ref(), class))
    };
    until(|| row(&mysql).is_some() && row(&idle).is_some());
    assert!(state(&profile, "status-dot-connected"));
    assert!(state(&mysql, "status-dot-off"));
    assert!(
        state(&mysql, "status-badge-prod"),
        "prod is marked in the row"
    );
    assert_eq!(ui.connected_filter.label().as_deref(), Some("1/3"));
    // Expanding a closed connection connects it in the background.
    let active = profile_session_key(&profile);
    create_sql_tab(&ui, &active);
    let pages = ui.session_tabs.n_pages();
    let page = ui.session_tabs.current_page();
    let current_session = || {
        ui.current_profile
            .borrow()
            .as_ref()
            .map(profile_session_key)
    };
    let windows = || {
        gtk::Window::list_toplevels()
            .iter()
            .filter(|window| window.is_visible())
            .count()
    };
    let windows_before = windows();
    // The idle connection has a wrong password: the error stays inside its branch.
    row(&idle).unwrap().emit_clicked();
    until(|| state(&idle, "status-dot-failed") && ui.activity.active() == 0);
    assert_eq!(current_session(), Some(active.clone()));
    assert_eq!(ui.session_tabs.n_pages(), pages);
    assert_eq!(windows(), windows_before, "no error dialog is shown");
    assert!(
        label_texts(ui.objects.upcast_ref())
            .iter()
            .any(|text| text.starts_with("Ошибка:"))
    );
    assert_eq!(ui.connected_filter.label().as_deref(), Some("1/3"));
    ui.connected_filter.set_active(true);
    assert!(
        row(&idle).is_none(),
        "a failed connection is not a connected one"
    );
    ui.connected_filter.set_active(false);

    row(&mysql).unwrap().emit_clicked();
    until(|| state(&mysql, "status-dot-connected"));
    until(|| catalog_tree::has_object(&ui, "dbdeck_test", "") && ui.activity.active() == 0);
    assert_eq!(ui.connected_filter.label().as_deref(), Some("2/3"));
    assert_eq!(current_session(), Some(active.clone()));
    assert_eq!(ui.session_tabs.n_pages(), pages);
    assert_eq!(ui.session_tabs.current_page(), page);

    // Keyboard focus stays on the same button when the tree is drawn again.
    ui.window.present();
    let sql_name = format!("sql:{}", catalog_tree::profile_key(&mysql));
    let sql_button = || find_named(ui.objects.upcast_ref(), &sql_name);
    until(|| sql_button().is_some_and(|button| button.is_mapped()));
    assert!(sql_button().unwrap().grab_focus());
    catalog_tree::render(&ui);
    assert_eq!(
        gtk::prelude::RootExt::focus(&ui.window).map(|widget| widget.widget_name().to_string()),
        Some(sql_name.clone())
    );
    // The PostgreSQL server lists its other databases as well.
    until(|| {
        find_schema_button(ui.objects.upcast_ref(), "Открыть базу postgres").is_some()
            && ui.activity.active() == 0
    });
    let tables_of = |port: u16| {
        ui.table_list_items
            .borrow()
            .iter()
            .filter(|(button, _)| button.widget_name().contains(&format!(",{port},")))
            .count()
    };
    assert!(tables_of(55432) > 0, "the first server stays expanded");
    assert!(
        tables_of(53307) > 0,
        "the second one is expanded next to it"
    );
    grid_app_tests::layout_snapshot(&ui.window, "target/connection-tree.png");

    ui.connected_filter.set_active(true);
    assert!(row(&idle).is_none() && row(&mysql).is_some());
    ui.connected_filter.set_active(false);
    assert!(row(&idle).is_some());

    // A table of the server that is not selected opens in its own session.
    let table = ui
        .table_list_items
        .borrow()
        .iter()
        .find(|(button, _)| button.widget_name().contains(",55432,"))
        .map(|(button, _)| button.clone())
        .unwrap();
    table.emit_clicked();
    until(|| {
        ui.current_profile.borrow().as_ref().unwrap().id == profile.id
            && ui.selected_table_button.borrow().is_some()
            && ui.activity.active() == 0
    });
    assert!(
        tables_of(53307) > 0,
        "switching keeps the other server open"
    );
    catalog_tree::collapse_all(&ui);
    assert!(ui.selected_table_button.borrow().is_none());
    tree_view::reveal_active(&ui);
    assert!(ui.selected_table_button.borrow().is_some());

    mark_connection_lost(&ui, &profile_session_key(&profile), &pool);
    assert!(state(&profile, "status-dot-lost"));
    assert!(state(&mysql, "status-dot-connected"));

    // Hiding the panel is the user's choice; background updates must not undo it.
    ui.sidebar_toggle.set_active(false);
    catalog_tree::reload(&ui);
    until(|| ui.activity.active() == 0);
    assert!(!ui.sidebar.is_visible());
    ui.sidebar_toggle.set_active(true);

    close_profile_sessions(&ui, &mysql.id);
    until(|| state(&mysql, "status-dot-off"));
    assert!(!catalog_tree::has_object(&ui, "dbdeck_test", ""));
    ui.window.close();
}

/// Objects of one temporary schema, dropped even when an assertion fails.
struct TemporaryObjects<'a> {
    runtime: &'a tokio::runtime::Runtime,
    pool: sqlx::PgPool,
    schema: String,
}

impl Drop for TemporaryObjects<'_> {
    fn drop(&mut self) {
        let sql = format!(
            "DROP SCHEMA IF EXISTS {0} CASCADE; DROP FOREIGN DATA WRAPPER IF EXISTS {0}_fdw CASCADE;",
            self.schema
        );
        let _ = self
            .runtime
            .block_on(sqlx::raw_sql(&sql).execute(&self.pool));
    }
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL; creates and drops a temporary schema"]
fn tree_groups_objects_and_shows_columns() {
    let (ui, profile, pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    let DbPool::PostgreSql(raw) = &pool else {
        panic!("expected PostgreSQL pool")
    };
    let schema = format!("dbdeck_tree_{}", std::process::id());
    let runtime = ui.runtime.clone();
    let _cleanup = TemporaryObjects {
        runtime: &runtime,
        pool: raw.clone(),
        schema: schema.clone(),
    };
    // A schema with a function and no tables.
    let routines = format!("{schema}_fn");
    let _routines_cleanup = TemporaryObjects {
        runtime: &runtime,
        pool: raw.clone(),
        schema: routines.clone(),
    };
    runtime
        .block_on(
            sqlx::raw_sql(&format!(
                "CREATE SCHEMA {routines};
                 CREATE FUNCTION {routines}.answer() RETURNS int LANGUAGE sql AS 'SELECT 42';"
            ))
            .execute(raw),
        )
        .unwrap();
    runtime
        .block_on(
            sqlx::raw_sql(&format!(
                "CREATE SCHEMA {schema};
                 CREATE FOREIGN DATA WRAPPER {schema}_fdw;
                 CREATE SERVER {schema}_server FOREIGN DATA WRAPPER {schema}_fdw;
                 CREATE TABLE {schema}.orders (id int PRIMARY KEY, title varchar(50));
                 CREATE FOREIGN TABLE {schema}.remote (id int) SERVER {schema}_server;
                 CREATE VIEW {schema}.recent AS SELECT 1 AS one;
                 CREATE MATERIALIZED VIEW {schema}.totals AS SELECT 7 AS total;
                 CREATE FUNCTION {schema}.discount(value int) RETURNS int LANGUAGE sql AS 'SELECT $1';
                 CREATE TYPE {schema}.mood AS ENUM ('ok');"
            ))
            .execute(raw),
        )
        .unwrap();
    catalog_tree::reload(&ui);
    until(|| catalog_tree::has_object(&ui, &schema, "totals") && ui.activity.active() == 0);
    catalog_tree::set_schema_expanded(&ui, &profile, &schema, true);
    catalog_tree::set_schema_expanded(&ui, &profile, "public", false);
    catalog_tree::render(&ui);
    let owner = catalog_tree::catalog_key(&profile);
    let group = |kind: icons::ObjectIcon| {
        find_named(
            ui.objects.upcast_ref(),
            &format!("{owner}/{schema}/{}", kind.class()),
        )
    };
    let shown = |name: &str| {
        label_texts(ui.objects.upcast_ref())
            .iter()
            .any(|text| text == name)
    };
    use icons::ObjectIcon::{
        ForeignTable, Function, MaterializedView, Procedure, Sequence, Table, Type, View,
    };
    // Routines and types are read as soon as the expanded schema is shown.
    until(|| {
        group(Function).is_some_and(|row| label_texts(row.upcast_ref()) == ["▸", "Функции", "1"])
            && ui.activity.active() == 0
    });
    assert!(group(Type).is_some());
    assert!(group(Sequence).is_none() && group(Procedure).is_none());
    // Every group is counted at once.
    for (kind, title, count) in [
        (Table, "Таблицы", "1"),
        (View, "Представления", "1"),
        (MaterializedView, "Мат. представления", "1"),
        (ForeignTable, "Внешние таблицы", "1"),
    ] {
        let row = label_texts(group(kind).unwrap().upcast_ref());
        assert_eq!(&row[1..], [title, count]);
    }
    assert!(shown("orders") && !shown("totals"));
    group(MaterializedView).unwrap().emit_clicked();
    group(ForeignTable).unwrap().emit_clicked();
    assert!(shown("totals") && shown("remote"));

    group(Function).unwrap().emit_clicked();
    group(Type).unwrap().emit_clicked();
    assert!(shown("discount(value integer)") && shown("mood"));
    assert!(group(Function).is_some() && group(Type).is_some());

    catalog_tree::set_schema_expanded(&ui, &profile, &routines, true);
    catalog_tree::render(&ui);
    let routine_group = format!("{owner}/{routines}/{}", Function.class());
    until(|| {
        find_named(ui.objects.upcast_ref(), &routine_group).is_some() && ui.activity.active() == 0
    });
    assert!(!shown("Нет таблиц и представлений"));

    let arrow = |table: &str| {
        find_named(
            ui.objects.upcast_ref(),
            &format!("columns:{}:{schema}.{table}", profile_session_key(&profile)),
        )
        .unwrap()
    };
    arrow("orders").emit_clicked();
    until(|| shown("character varying(50)"));
    assert!(shown("title") && ui.workspace_groups.borrow().is_empty());
    arrow("totals").emit_clicked();
    until(|| shown("total"));
    grid_app_tests::layout_snapshot(&ui.window, "target/connection-tree-groups.png");

    // Refresh reads the open columns again and keeps them on screen meanwhile.
    runtime
        .block_on(
            sqlx::raw_sql(&format!(
                "ALTER TABLE {schema}.orders ADD COLUMN extra date"
            ))
            .execute(raw),
        )
        .unwrap();
    catalog_tree::reload(&ui);
    assert!(shown("character varying(50)"));
    assert!(
        shown("discount(value integer)"),
        "old routines stay on screen"
    );
    until(|| shown("extra"));

    // A loaded function is found by the search as well.
    ui.table_filter.set_text("discou");
    catalog_tree::render(&ui);
    assert!(shown("discount(value integer)") && !shown("mood") && !shown("orders"));
    ui.table_filter.set_text("");
    catalog_tree::render(&ui);

    // A materialized view opens as a read-only grid.
    let row = ui
        .table_list_items
        .borrow()
        .iter()
        .find(|(_, object)| object.name == "totals")
        .map(|(button, _)| button.clone())
        .unwrap();
    row.emit_clicked();
    until(|| {
        ui.table_data
            .borrow()
            .values()
            .any(|data| data.columns == ["total"] && data.rows.len() == 1)
    });
    arrow("orders").emit_clicked();
    assert!(!shown("character varying(50)"));
    ui.window.close();
}

#[test]
#[ignore = "requires headless GTK and local Compose MySQL; read-only"]
fn active_database_is_marked_and_databases_are_separated() {
    gtk::init().unwrap();
    adw::init().unwrap();
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap(),
    );
    // No saved database: the tree lists every database of the server.
    let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
        "id":"tree-active-database", "name":"server", "kind":DatabaseKind::MySql,
        "host":"127.0.0.1", "port":53307, "database":"", "username":"dbdeck_test",
        "environment":"local", "color":"#94e2d5", "read_only":true, "tls_mode":"disabled"
    }))
    .unwrap();
    let password = std::env::var("DBDECK_MYSQL_PASSWORD").unwrap();
    let pool = runtime
        .block_on(DbPool::connect(&profile, &password))
        .unwrap();
    let app = adw::Application::builder()
        .application_id("io.github.dbdeck.active-database-test")
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let ui = build_window(&app, runtime);
    {
        let mut store = ui.store.borrow_mut();
        let store = store.as_mut().unwrap();
        store
            .unlock_or_create_vault("synthetic namespace test key")
            .unwrap();
        store.save_profile(profile.clone(), &password).unwrap();
    }
    ui.connect_requests
        .borrow_mut()
        .insert(profile_session_key(&profile), "root".into());
    handle_event(
        &ui,
        Event::Connected("root".into(), profile.clone(), Ok(pool.clone())),
    );
    until(|| ui.activity.active() == 0);
    catalog_tree::set_expanded(&ui, &catalog_tree::profile_key(&profile), true);
    catalog_tree::render(&ui);

    let open = |database: &str| {
        open_database_session(&ui, profile.clone(), pool.clone(), database);
        until(|| {
            ui.current_profile
                .borrow()
                .as_ref()
                .is_some_and(|current| current.database == database)
                && ui.activity.active() == 0
        });
        let key = profile_session_key(ui.current_profile.borrow().as_ref().unwrap());
        create_sql_tab(&ui, &key);
        key
    };
    let first = open("dbdeck_test");
    let second = open("dbdeck_analytics");
    let row = |database: &str| {
        find_schema_button(ui.objects.upcast_ref(), &format!("Открыть базу {database}"))
    };
    let marked = || {
        widgets_with_class(ui.objects.upcast_ref(), "database-tree-row-active")
            .iter()
            .filter_map(|widget| widget.tooltip_text().map(String::from))
            .collect::<Vec<_>>()
    };
    let switch = |key: &str| {
        ui.session_tabs
            .set_current_page(session_page_index(&ui, key));
    };

    switch(&first);
    until(|| marked() == ["Открыть базу dbdeck_test"] && ui.activity.active() == 0);
    switch(&second);
    until(|| marked() == ["Открыть базу dbdeck_analytics"] && ui.activity.active() == 0);
    assert!(widgets_with_class(ui.objects.upcast_ref(), "schema-tree-row-active").is_empty());

    catalog_tree::set_schema_expanded(&ui, &profile, "dbdeck_test", true);
    catalog_tree::set_schema_expanded(&ui, &profile, "dbdeck_analytics", false);
    catalog_tree::render(&ui);
    let expanded = database_branch(&row("dbdeck_test").unwrap());
    let collapsed = database_branch(&row("dbdeck_analytics").unwrap());
    assert!(
        expanded != collapsed,
        "every database has its own container"
    );
    assert!(expanded.has_css_class("database-branch-open"));
    assert!(!collapsed.has_css_class("database-branch-open"));
    assert!(!widgets_with_class(&expanded, "database-branch-children").is_empty());

    grid_app_tests::layout_snapshot(&ui.window, "target/connection-tree-active.png");

    // The default mark follows the stored profile, not the session on screen.
    switch(&first);
    until(|| marked() == ["Открыть базу dbdeck_test"] && ui.activity.active() == 0);
    let mut saved = profile.clone();
    saved.database = "dbdeck_analytics".into();
    ui.store
        .borrow_mut()
        .as_mut()
        .unwrap()
        .update_profile(saved, None)
        .unwrap();
    catalog_tree::render(&ui);
    let is_default = |database: &str| {
        label_texts(row(database).unwrap().upcast_ref())
            .iter()
            .any(|text| text == "По умолчанию")
    };
    assert!(is_default("dbdeck_analytics"));
    assert!(!is_default("dbdeck_test"));
    ui.window.close();
}

#[test]
#[ignore = "requires GTK display; no database connection"]
fn header_tabs_start_at_the_sidebar_edge() {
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
        .application_id("io.github.dbdeck.header-test")
        .build();
    app.register(None::<&gtk::gio::Cancellable>).unwrap();
    let ui = build_window(&app, runtime);
    ui.sidebar_toggle.set_active(true);
    ui.window.present();
    until(|| ui.sidebar.width() > 0 && ui.tab_strip.root.width() > 0);
    let bounds = |widget: &gtk::Widget| widget.compute_bounds(&ui.window).unwrap();
    let tabs_left = || bounds(ui.tab_strip.root.upcast_ref()).x();
    let sidebar_right = || {
        let sidebar = bounds(ui.sidebar.upcast_ref());
        sidebar.x() + sidebar.width()
    };
    let aligned = || (0.0..=12.0).contains(&(tabs_left() - sidebar_right()));
    until(aligned);
    let brand = ui
        .sidebar_toggle
        .next_sibling()
        .filter(|widget| widget.widget_name() == "header-brand")
        .unwrap();
    assert!(brand.is_visible());
    assert!(bounds(&brand).x() + bounds(&brand).width() <= sidebar_right());
    grid_app_tests::layout_snapshot(&ui.window, "target/header-logo.png");

    let paned = ui
        .sidebar
        .ancestor(gtk::Paned::static_type())
        .and_downcast::<gtk::Paned>()
        .unwrap();
    let edge = sidebar_right();
    let position = paned.position() + 80;
    paned.set_position(position);
    until(|| paned.position() == position && sidebar_right() >= edge + 79.0 && aligned());

    let open_left = tabs_left();
    ui.sidebar_toggle.set_active(false);
    until(|| {
        let toggle = bounds(ui.sidebar_toggle.upcast_ref());
        let gap = tabs_left() - (toggle.x() + toggle.width());
        !ui.sidebar.is_visible()
            && !brand.is_visible()
            && tabs_left() < open_left
            && (0.0..=16.0).contains(&gap)
    });
    ui.sidebar_toggle.set_active(true);
    ui.window.close();
}

#[test]
#[ignore = "requires headless GTK and local Compose PostgreSQL; read-only"]
fn closing_a_connection_cancels_background_databases() {
    let (ui, profile, _pool) = setup(DatabaseKind::PostgreSql, 55432, "DBDECK_PG_PASSWORD");
    let row = |database: &str| {
        find_schema_button(ui.objects.upcast_ref(), &format!("Открыть базу {database}"))
    };
    until(|| row("postgres").is_some() && ui.activity.active() == 0);
    // Close before the answer of the second database is handled.
    row("postgres").unwrap().emit_clicked();
    close_profile_sessions(&ui, &profile.id);
    assert!(ui.sessions.borrow().is_empty());
    assert!(ui.pending_database_opens.borrow().is_empty());

    connect_profile(&ui, profile.clone());
    until(|| {
        row("postgres").is_some() && schema_listed(&ui, "public") && ui.activity.active() == 0
    });
    let mut second = profile.clone();
    second.database = "postgres".into();
    catalog_tree::set_expanded(&ui, &profile_session_key(&second), false);
    catalog_tree::render(&ui);
    row("postgres").unwrap().emit_clicked();
    until(|| {
        find_schema_button(ui.objects.upcast_ref(), "postgres: public").is_some()
            && ui.activity.active() == 0
    });
    let branch = database_branch(&row("postgres").unwrap());
    assert!(branch != database_branch(&row("dbdeck_test").unwrap()));
    assert!(branch.has_css_class("database-branch-open"));
    assert!(!widgets_with_class(&branch, "database-branch-children").is_empty());
    ui.window.close();
}
