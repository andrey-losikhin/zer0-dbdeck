//! Ctrl+P: search open tabs, connections and the catalogs loaded since start.
//! Ctrl+Tab: walk the tabs of every group in most-recently-used order.
use super::*;

/// Rows built per keystroke; the footer tells how many matched in total.
const MAX_ROWS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TabId {
    pub group: String,
    pub key: String,
}

struct Catalog {
    profile_id: String,
    /// PostgreSQL database; MySQL/MariaDB objects carry theirs in `schema`.
    database: Option<String>,
    schemas: Vec<String>,
    objects: Vec<DbObject>,
    truncated: bool,
}

#[derive(Default)]
pub(super) struct State {
    order: RefCell<mru::Order<TabId>>,
    /// Tabs are being switched: the catalog is loaded once, at the end.
    deferring: Cell<bool>,
    catalog_wanted: Cell<bool>,
    databases: RefCell<HashMap<String, Vec<String>>>,
    catalogs: RefCell<HashMap<String, Catalog>>,
    window: RefCell<Option<gtk::glib::WeakRef<adw::Window>>>,
}

// Catalog index -------------------------------------------------------------

pub(super) fn databases_loaded(ui: &Ui, profile: &ConnectionProfile, databases: &[String]) {
    ui.switcher
        .databases
        .borrow_mut()
        .insert(profile.id.clone(), databases.to_vec());
}

pub(super) fn catalog_loaded(ui: &Ui, profile: &ConnectionProfile, catalog: &TableCatalog) {
    let postgres = matches!(profile.kind, DatabaseKind::PostgreSql);
    ui.switcher.catalogs.borrow_mut().insert(
        profile_session_key(profile),
        Catalog {
            profile_id: profile.id.clone(),
            database: postgres.then(|| profile.database.clone()),
            schemas: catalog.schemas.clone(),
            objects: catalog.objects.clone(),
            truncated: catalog.truncated,
        },
    );
}

/// The session is already removed from `ui.sessions`.
pub(super) fn session_closed(ui: &Ui, session_key: &str) {
    ui.switcher.catalogs.borrow_mut().remove(session_key);
    ui.switcher
        .databases
        .borrow_mut()
        .retain(|profile_id, _| is_profile_connected(ui, profile_id));
}

// Ctrl+Tab ------------------------------------------------------------------

/// Keeps the order in step with the open tabs.
pub(super) fn sync(ui: &Rc<Ui>) {
    let (tabs, active) = tab_strip::tabs(ui);
    let ended = {
        let mut order = ui.switcher.order.borrow_mut();
        let cycling = order.is_cycling();
        order.sync(&tabs, active.as_ref());
        cycling && !order.is_cycling()
    };
    if ended {
        load_deferred_catalog(ui);
    }
}

pub(super) fn cycle(ui: &Rc<Ui>, backwards: bool) {
    if ui.tab_switching.get() {
        return;
    }
    sync(ui);
    let (_, active) = tab_strip::tabs(ui);
    let target = ui
        .switcher
        .order
        .borrow_mut()
        .step(active.as_ref(), backwards);
    if let Some(target) = target {
        ui.switcher.deferring.set(true);
        tab_strip::activate(ui, &target.group, Some(&target.key));
    }
}

/// Ctrl was released, or something else took over: the reached tab becomes the
/// most recent one.
pub(super) fn finish_cycle(ui: &Rc<Ui>) {
    if !ui.switcher.order.borrow().is_cycling() {
        return;
    }
    let (_, active) = tab_strip::tabs(ui);
    ui.switcher.order.borrow_mut().commit(active.as_ref());
    load_deferred_catalog(ui);
}

pub(super) fn has_other_tabs(ui: &Ui) -> bool {
    let (tabs, active) = tab_strip::tabs(ui);
    tabs.iter().any(|tab| Some(tab) != active.as_ref())
}

/// Called by `select_session` when another connection comes on screen.
/// Returns true if the catalog will be loaded later.
pub(super) fn defer_catalog(ui: &Ui) -> bool {
    if !ui.switcher.deferring.get() {
        return false;
    }
    ui.switcher.catalog_wanted.set(true);
    // A catalog still on its way belongs to the connection just left.
    ui.view_generation
        .set(ui.view_generation.get().wrapping_add(1));
    true
}

fn load_deferred_catalog(ui: &Rc<Ui>) {
    ui.switcher.deferring.set(false);
    if !ui.switcher.catalog_wanted.take() {
        return;
    }
    let Some(profile) = ui.current_profile.borrow().clone() else {
        return;
    };
    if block_if_broken(ui, &profile_session_key(&profile), None) {
        // The tree can still be drawn from memory.
        catalog_tree::render(ui);
    } else {
        show_table_catalog(ui);
    }
}

// Search --------------------------------------------------------------------

/// `query` is lowercase.
pub(super) fn profile_matches(profile: &ConnectionProfile, query: &str) -> bool {
    [&profile.name, &profile.host, &profile.database]
        .iter()
        .any(|field| field.to_lowercase().contains(query))
}

/// Connections matching the sidebar search, grouped the way the list shows them.
pub(super) fn filter_profiles<'a>(
    profiles: &'a [ConnectionProfile],
    query: &str,
) -> Vec<(EnvironmentTag, Vec<&'a ConnectionProfile>)> {
    let query = query.trim().to_lowercase();
    [
        EnvironmentTag::Prod,
        EnvironmentTag::Stage,
        EnvironmentTag::Local,
    ]
    .into_iter()
    .map(|environment| {
        let group = profiles
            .iter()
            .filter(|profile| {
                profile.environment.label() == environment.label()
                    && profile_matches(profile, &query)
            })
            .collect::<Vec<_>>();
        (environment, group)
    })
    .filter(|(_, group)| !group.is_empty())
    .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Tab,
    Profile,
    Database,
    Table,
    View,
    MaterializedView,
    ForeignTable,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Tab => "Вкладка",
            Self::Profile => "Подключение",
            Self::Database => "База",
            Self::Table => "Таблица",
            Self::View => "Представление",
            Self::MaterializedView => "Мат. представление",
            Self::ForeignTable => "Внешняя таблица",
        }
    }

    /// Tables and views are ranked together.
    fn rank(self) -> Self {
        match self {
            Self::View | Self::MaterializedView | Self::ForeignTable => Self::Table,
            other => other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Target {
    Tab {
        group: String,
        key: String,
    },
    Profile(String),
    Database {
        profile_id: String,
        database: String,
    },
    Object {
        profile_id: String,
        database: String,
        schema: String,
        name: String,
    },
}

#[derive(Clone, Debug)]
struct Entry {
    target: Target,
    kind: Kind,
    icon: &'static str,
    title: String,
    details: String,
    /// Lowercase name for ranking and the full lowercase text for matching.
    name: String,
    text: String,
}

impl Entry {
    fn new(
        target: Target,
        kind: Kind,
        icon: &'static str,
        name: &str,
        title: String,
        details: String,
    ) -> Self {
        Self {
            text: format!("{title} {details}").to_lowercase(),
            name: name.to_lowercase(),
            target,
            kind,
            icon,
            title,
            details,
        }
    }
}

/// Indexes of the first `limit` matches and the total number of matches.
/// `entries` keep their order within a kind; name-prefix matches come first.
fn search(entries: &[Entry], query: &str, limit: usize) -> (Vec<usize>, usize) {
    let query = query.trim().to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let mut rows: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| words.iter().all(|word| entry.text.contains(word)))
        .map(|(index, entry)| (entry.kind.rank(), !entry.name.starts_with(&query), index))
        .collect();
    rows.sort_unstable();
    let total = rows.len();
    let rows = rows.into_iter().take(limit).map(|(_, _, index)| index);
    (rows.collect(), total)
}

/// Saved connections plus open ones missing from the store.
pub(super) fn known_profiles(ui: &Ui) -> Vec<ConnectionProfile> {
    let mut profiles = ui
        .store
        .borrow()
        .as_ref()
        .map(|store| store.profiles.clone())
        .unwrap_or_default();
    for (profile, _) in ui.sessions.borrow().values() {
        if !profiles.iter().any(|known| known.id == profile.id) {
            profiles.push(profile.clone());
        }
    }
    profiles
}

fn connection_details(profile: &ConnectionProfile, database: &str) -> String {
    let mut details = format!(
        "{} · {} · {}:{}",
        profile.name,
        profile.environment.label(),
        profile.host,
        profile.port
    );
    if !database.is_empty() {
        details.push_str(" · ");
        details.push_str(database);
    }
    details
}

fn entries(ui: &Rc<Ui>) -> Vec<Entry> {
    let profiles = known_profiles(ui);
    let mut entries = tab_entries(ui);
    for (_, group) in filter_profiles(&profiles, "") {
        entries.extend(group.into_iter().map(|profile| {
            Entry::new(
                Target::Profile(profile.id.clone()),
                Kind::Profile,
                "database",
                &profile.name,
                profile.name.clone(),
                format!(
                    "{} · {}",
                    connection_details(profile, &profile.database),
                    if is_profile_connected(ui, &profile.id) {
                        "подключено"
                    } else {
                        "не подключено"
                    }
                ),
            )
        }));
    }
    entries.extend(catalog_entries(ui, &profiles));
    entries
}

/// Open tabs, most recent first; the visible one goes last, so Enter in an
/// untouched window returns to the previous tab.
fn tab_entries(ui: &Rc<Ui>) -> Vec<Entry> {
    let (_, active) = tab_strip::tabs(ui);
    let order = ui.switcher.order.borrow();
    let (visible, others): (Vec<_>, Vec<_>) = order
        .items()
        .iter()
        .partition(|tab| Some(*tab) == active.as_ref());
    others
        .into_iter()
        .chain(visible)
        .filter_map(|tab| {
            let session = workspace_ui::source(ui, &tab.group);
            let profile = ui.sessions.borrow().get(&session)?.0.clone();
            let (icon, name, title) = if let Some(id) = tab.key.strip_prefix("sql::") {
                let title = ui.sql_tabs.borrow().get(id)?.title.text().to_string();
                ("sql-query", title.clone(), title)
            } else {
                let object = ui.table_objects.borrow().get(&tab.key)?.clone();
                let title = object_title(&profile, &object.schema, &object.name);
                ("entity-table", object.name, title)
            };
            Some(Entry::new(
                Target::Tab {
                    group: tab.group.clone(),
                    key: tab.key.clone(),
                },
                Kind::Tab,
                icon,
                &name,
                title,
                connection_details(&profile, &profile.database),
            ))
        })
        .collect()
}

/// A MySQL/MariaDB schema is the database, which the details already show.
fn object_title(profile: &ConnectionProfile, schema: &str, name: &str) -> String {
    if matches!(profile.kind, DatabaseKind::PostgreSql) && !schema.is_empty() {
        format!("{schema}.{name}")
    } else {
        name.to_owned()
    }
}

/// Several sessions of one connection may list the same objects.
fn catalog_entries(ui: &Ui, profiles: &[ConnectionProfile]) -> Vec<Entry> {
    let find = |id: &str| profiles.iter().find(|profile| profile.id == id);
    let mut found = HashMap::new();
    let names = ui.switcher.databases.borrow();
    let catalogs = ui.switcher.catalogs.borrow();
    let listed = names
        .iter()
        .flat_map(|(id, names)| names.iter().map(move |name| (id, name)));
    let opened = catalogs.values().flat_map(|catalog| {
        let names = match &catalog.database {
            Some(name) => std::slice::from_ref(name),
            None => &catalog.schemas,
        };
        names.iter().map(|name| (&catalog.profile_id, name))
    });
    for (id, name) in listed.chain(opened) {
        let Some(profile) = find(id).filter(|_| !name.is_empty()) else {
            continue;
        };
        let target = Target::Database {
            profile_id: id.clone(),
            database: name.clone(),
        };
        found.entry(target.clone()).or_insert_with(|| {
            Entry::new(
                target,
                Kind::Database,
                "database",
                name,
                name.clone(),
                connection_details(profile, ""),
            )
        });
    }
    for catalog in catalogs.values() {
        let Some(profile) = find(&catalog.profile_id) else {
            continue;
        };
        for object in &catalog.objects {
            let database = catalog.database.as_ref().unwrap_or(&object.schema);
            let target = Target::Object {
                profile_id: profile.id.clone(),
                database: database.clone(),
                schema: object.schema.clone(),
                name: object.name.clone(),
            };
            let kind = match object.kind {
                database::DbObjectKind::Table => Kind::Table,
                database::DbObjectKind::View => Kind::View,
                database::DbObjectKind::MaterializedView => Kind::MaterializedView,
                database::DbObjectKind::ForeignTable => Kind::ForeignTable,
            };
            found.entry(target.clone()).or_insert_with(|| {
                Entry::new(
                    target,
                    kind,
                    "entity-table",
                    &object.name,
                    object_title(profile, &object.schema, &object.name),
                    connection_details(profile, database),
                )
            });
        }
    }
    let mut entries: Vec<_> = found.into_values().collect();
    entries.sort_by(|a, b| (&a.name, &a.text).cmp(&(&b.name, &b.text)));
    entries
}

// Opening -------------------------------------------------------------------

fn open(ui: &Rc<Ui>, entry: &Entry, new_tab: bool) {
    match &entry.target {
        Target::Tab { group, key } => open_tab(ui, group, key),
        Target::Profile(id) => {
            let profile = known_profiles(ui).into_iter().find(|p| p.id == *id);
            match profile {
                Some(profile) => activate_profile_row(ui, &profile),
                None => ui.status.set_text("Подключение уже удалено"),
            }
        }
        Target::Database {
            profile_id,
            database,
        } => {
            let Some((profile, pool)) = usable_session(ui, profile_id, database) else {
                return;
            };
            if matches!(profile.kind, DatabaseKind::PostgreSql) {
                with_database_session(ui, profile, pool, |ui, _| {
                    ui.sidebar_toggle.set_active(true)
                });
            } else {
                with_database_session(ui, profile, pool, |ui, key| {
                    let profile = ui.sessions.borrow().get(key).map(|(p, _)| p.clone());
                    if let Some(profile) = profile {
                        open_schema_group(ui, &profile, &profile.database);
                    }
                });
            }
        }
        Target::Object {
            profile_id,
            database,
            schema,
            name,
        } => {
            let Some((profile, pool)) = usable_session(ui, profile_id, database) else {
                return;
            };
            let object = DbObject {
                schema: schema.clone(),
                name: name.clone(),
                kind: match entry.kind {
                    Kind::View => database::DbObjectKind::View,
                    Kind::MaterializedView => database::DbObjectKind::MaterializedView,
                    Kind::ForeignTable => database::DbObjectKind::ForeignTable,
                    _ => database::DbObjectKind::Table,
                },
            };
            with_database_session(ui, profile, pool, move |ui, key| {
                let new_tab = new_tab || !replaceable_table(ui, key, &object.schema);
                open_table(ui, object, new_tab);
            });
        }
    }
}

fn open_tab(ui: &Rc<Ui>, group: &str, key: &str) {
    let (tabs, _) = tab_strip::tabs(ui);
    if !tabs.iter().any(|tab| tab.group == group && tab.key == key) {
        ui.status.set_text("Вкладка уже закрыта");
        return;
    }
    ui.switcher.deferring.set(true);
    tab_strip::activate(ui, group, Some(key));
    sync(ui);
    load_deferred_catalog(ui);
}

/// The profile pointed at `database`, with a pool able to open it. A lost
/// connection shows the reconnect banner instead.
fn usable_session(
    ui: &Rc<Ui>,
    profile_id: &str,
    database: &str,
) -> Option<(ConnectionProfile, DbPool)> {
    let sessions: Vec<_> = ui
        .sessions
        .borrow()
        .iter()
        .filter(|(_, (profile, _))| profile.id == profile_id)
        .map(|(key, (profile, pool))| (key.clone(), profile.clone(), pool.clone()))
        .collect();
    let is_broken = |key: &String| ui.broken_sessions.borrow().contains(key);
    let chosen = sessions
        .iter()
        .find(|(_, profile, _)| profile.database == database)
        .or_else(|| sessions.iter().find(|(key, _, _)| !is_broken(key)))
        .or_else(|| sessions.first());
    let Some((key, profile, pool)) = chosen else {
        ui.status
            .set_text("Подключение закрыто. Откройте его снова.");
        return None;
    };
    if block_if_broken(ui, key, None) {
        return None;
    }
    let mut target = profile.clone();
    target.database = database.to_owned();
    Some((target, pool.clone()))
}

/// Whether the tab shown in the group of `schema` is a table without unsaved
/// work. Opening the group first restores its SQL drafts, which may take over.
fn replaceable_table(ui: &Rc<Ui>, session_key: &str, schema: &str) -> bool {
    let group = workspace_ui::ensure(ui, session_key, Some(schema));
    ui.active_table_by_session
        .borrow()
        .get(&group)
        .is_some_and(|key| !key.starts_with("sql::") && !tab_strip::protected(ui, key))
}

// Window --------------------------------------------------------------------

pub(super) fn show(ui: &Rc<Ui>) {
    let shown = ui
        .switcher
        .window
        .borrow()
        .as_ref()
        .and_then(|w| w.upgrade());
    if shown.is_some_and(|window| window.is_visible()) {
        return; // Key repeat before the window took the focus.
    }
    sync(ui);
    let window = adw::Window::builder()
        .title("Быстрый переход")
        .transient_for(&ui.window)
        .modal(true)
        .default_width(680)
        .default_height(520)
        .build();
    window.set_widget_name("quick-switcher");
    add_escape_to_window(&window);
    *ui.switcher.window.borrow_mut() = Some(window.downgrade());
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    let query = gtk::SearchEntry::builder()
        .placeholder_text("Вкладка, подключение, база или таблица…")
        .build();
    query.set_widget_name("quick-switcher-search");
    let list = gtk::ListBox::new();
    list.set_widget_name("quick-switcher-list");
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.add_css_class("boxed-list");
    let empty = gtk::Label::new(Some(
        "Ничего не найдено. Таблицы ищутся в базах, открытых после запуска.",
    ));
    empty.set_wrap(true);
    empty.set_margin_top(16);
    empty.set_margin_bottom(16);
    empty.add_css_class("dim-label");
    list.set_placeholder(Some(&empty));
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let footer = gtk::Label::new(None);
    footer.set_widget_name("quick-switcher-footer");
    footer.set_xalign(0.0);
    footer.set_wrap(true);
    footer.add_css_class("dim-label");

    let entries = Rc::new(entries(ui));
    let rows = Rc::new(RefCell::new(Vec::new()));
    let truncated = ui
        .switcher
        .catalogs
        .borrow()
        .values()
        .any(|catalog| catalog.truncated);
    let fill = {
        let (entries, rows) = (entries.clone(), rows.clone());
        let (list, footer) = (list.clone(), footer.clone());
        let adjustment = scroll.vadjustment();
        move |query: &str| {
            let (found, total) = search(&entries, query, MAX_ROWS);
            while let Some(row) = list.row_at_index(0) {
                list.remove(&row);
            }
            for &index in &found {
                list.append(&row(&entries[index]));
            }
            list.select_row(list.row_at_index(0).as_ref());
            adjustment.set_value(adjustment.lower());
            footer.set_text(&footer_text(found.len(), total, truncated));
            *rows.borrow_mut() = found;
        }
    };
    fill("");
    query.connect_changed(move |query| fill(&query.text()));

    let weak_ui = Rc::downgrade(ui);
    let weak_window = window.downgrade();
    let invoke = Rc::new(move |row: Option<gtk::ListBoxRow>, new_tab: bool| {
        let (Some(ui), Some(window)) = (weak_ui.upgrade(), weak_window.upgrade()) else {
            return;
        };
        let index = row.and_then(|row| rows.borrow().get(row.index() as usize).copied());
        if let Some(index) = index.filter(|_| window.is_visible()) {
            window.close();
            open(&ui, &entries[index], new_tab);
        }
    });
    let clicked = invoke.clone();
    list.connect_row_activated(move |_, row| clicked(Some(row.clone()), false));
    let entered = invoke.clone();
    let selected = list.clone();
    query.connect_activate(move |_| entered(selected.selected_row(), false));

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let selected = list.clone();
    let adjustment = scroll.vadjustment();
    keys.connect_key_pressed(move |_, key, _, modifiers| {
        if shortcuts::matches("<Control>Return", key, modifiers) {
            invoke(selected.selected_row(), true);
            return gtk::glib::Propagation::Stop;
        }
        let step = match key {
            gtk::gdk::Key::Down => 1,
            gtk::gdk::Key::Up => -1,
            _ => return gtk::glib::Propagation::Proceed,
        };
        let current = selected.selected_row().map_or(-1, |row| row.index());
        if let Some(row) = selected.row_at_index((current + step).max(0)) {
            selected.select_row(Some(&row));
            let bounds = row.allocation();
            adjustment.clamp_page(
                f64::from(bounds.y()),
                f64::from(bounds.y() + bounds.height()),
            );
        }
        gtk::glib::Propagation::Stop
    });
    query.add_controller(keys);
    content.append(&query);
    content.append(&scroll);
    content.append(&footer);
    window.set_content(Some(&content));
    window.present();
    query.grab_focus();
}

/// Names come from servers and files: plain labels, never markup.
fn row(entry: &Entry) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_margin_top(6);
    row.set_margin_bottom(6);
    row.set_margin_start(8);
    row.set_margin_end(8);
    row.append(&penpot_icon_image(entry.icon));
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 2);
    texts.set_hexpand(true);
    for (text, dim) in [(&entry.title, false), (&entry.details, true)] {
        let label = gtk::Label::new(Some(text));
        label.set_xalign(0.0);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        if dim {
            label.add_css_class("dim-label");
        }
        texts.append(&label);
    }
    row.append(&texts);
    let kind = gtk::Label::new(Some(entry.kind.label()));
    kind.add_css_class("dim-label");
    row.append(&kind);
    row
}

fn footer_text(shown: usize, total: usize, truncated: bool) -> String {
    let mut parts = vec!["Enter - открыть, Ctrl+Enter - в новой вкладке".to_owned()];
    if shown < total {
        parts.push(format!("Показаны {shown} из {total}"));
    }
    if truncated {
        parts.push("В больших каталогах загружены только первые 1000 объектов".into());
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, name: &str, environment: &str) -> ConnectionProfile {
        serde_json::from_value(serde_json::json!({
            "id":id, "name":name, "kind":"postgre_sql", "host":"127.0.0.1", "port":5432,
            "database":"sales", "username":"test", "environment":environment,
            "color":"#94e2d5", "read_only":true
        }))
        .unwrap()
    }

    fn entry(kind: Kind, name: &str, details: &str) -> Entry {
        Entry::new(
            Target::Profile(format!("{name}{details}")),
            kind,
            "database",
            name,
            name.to_owned(),
            details.to_owned(),
        )
    }

    fn titles<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a str> {
        let (rows, _) = search(entries, query, MAX_ROWS);
        rows.into_iter()
            .map(|at| entries[at].title.as_str())
            .collect()
    }

    #[test]
    fn search_ranks_kinds_then_name_prefixes_and_needs_every_word() {
        let entries = [
            entry(Kind::View, "orders_view", "shop · LOCAL"),
            entry(Kind::Table, "old_orders", "shop · PROD"),
            entry(Kind::Table, "Orders", "shop · PROD"),
            entry(Kind::Profile, "my orders", "host"),
            entry(Kind::Tab, "orders", "shop · LOCAL"),
        ];
        assert_eq!(
            titles(&entries, "  ORDERS "),
            ["orders", "my orders", "orders_view", "Orders", "old_orders"]
        );
        assert_eq!(titles(&entries, "orders prod"), ["old_orders", "Orders"]);
        assert!(titles(&entries, "orders missing").is_empty());
        assert_eq!(titles(&entries, "").len(), entries.len());
    }

    #[test]
    fn search_limits_rows_but_counts_everything() {
        let entries: Vec<_> = (0..5000)
            .map(|at| entry(Kind::Table, &format!("t{at}"), "db"))
            .collect();
        let (rows, total) = search(&entries, "t", MAX_ROWS);
        assert_eq!((rows.len(), total), (MAX_ROWS, 5000));
        assert!(footer_text(rows.len(), total, false).contains("Показаны 100 из 5000"));
        assert!(!footer_text(3, 3, false).contains("Показаны"));
        assert!(footer_text(3, 3, true).contains("1000"));
    }

    #[test]
    fn profiles_are_grouped_by_environment_and_filtered() {
        let profiles = [
            profile("1", "Shop local", "local"),
            profile("2", "Shop", "prod"),
            profile("3", "Other", "stage"),
        ];
        let ids = |query| {
            filter_profiles(&profiles, query)
                .into_iter()
                .flat_map(|(_, group)| group)
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(""), ["2", "3", "1"]);
        assert_eq!(ids(" SHOP "), ["2", "1"]);
        assert!(ids("absent").is_empty());
    }
}

#[cfg(test)]
#[path = "../tests/support/quick_switcher_app.rs"]
mod app_tests;
