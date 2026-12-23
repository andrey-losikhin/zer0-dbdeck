//! Widgets of the connection tree. Everything is drawn from the data kept in
//! `catalog_tree::State`; only expanded nodes get widgets.
use super::*;
use catalog_tree::Details;
use database_objects::ExtraObject;
use icons::ObjectIcon;

/// A search can match thousands of loaded objects; the rest is only counted.
const SEARCH_LIMIT: usize = 500;

/// Kinds that arrive with the catalog, in the order of the tree.
const CATALOG_GROUPS: [ObjectIcon; 4] = [
    ObjectIcon::Table,
    ObjectIcon::View,
    ObjectIcon::MaterializedView,
    ObjectIcon::ForeignTable,
];

pub(super) fn group_title(group: ObjectIcon) -> &'static str {
    match group {
        ObjectIcon::Table => "Таблицы",
        ObjectIcon::View => "Представления",
        ObjectIcon::MaterializedView => "Мат. представления",
        ObjectIcon::ForeignTable => "Внешние таблицы",
        ObjectIcon::Function => "Функции",
        ObjectIcon::Procedure => "Процедуры",
        ObjectIcon::Sequence => "Последовательности",
        ObjectIcon::Type => "Типы",
        other => other.label(),
    }
}

/// "12", or "1000+" when the list was cut.
fn counter(count: usize, cut: bool) -> String {
    format!("{count}{}", if cut { "+" } else { "" })
}

/// Lowercase search text; an empty one matches everything.
#[derive(Clone, Default)]
struct Query(String);

impl Query {
    fn active(&self) -> bool {
        !self.0.is_empty()
    }

    fn matches(&self, text: &str) -> bool {
        text.to_lowercase().contains(&self.0)
    }

    fn matches_catalog(&self, catalog: &TableCatalog) -> bool {
        catalog.schemas.iter().any(|schema| self.matches(schema))
            || catalog
                .objects
                .iter()
                .any(|object| self.matches(&object.name))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Connected,
    Connecting,
    Lost,
    Failed,
    Off,
}

impl Status {
    fn label(self) -> &'static str {
        match self {
            Self::Connected => "Подключено",
            Self::Connecting => "Подключается…",
            Self::Lost => "Соединение потеряно",
            Self::Failed => "Ошибка подключения",
            Self::Off => "Не подключено",
        }
    }

    fn class(self) -> &'static str {
        match self {
            Self::Connected => "status-dot-connected",
            Self::Connecting => "status-dot-connecting",
            Self::Lost => "status-dot-lost",
            Self::Failed => "status-dot-failed",
            Self::Off => "status-dot-off",
        }
    }

    fn dot(self) -> gtk::Box {
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.set_valign(gtk::Align::Center);
        dot.add_css_class("status-dot");
        dot.add_css_class(self.class());
        dot.set_tooltip_text(Some(self.label()));
        dot.update_property(&[gtk::accessible::Property::Label(self.label())]);
        dot
    }
}

fn profile_status(ui: &Ui, profile: &ConnectionProfile) -> Status {
    let connected = is_profile_connected(ui, &profile.id);
    match ui.profile_status.borrow().get(&profile.id) {
        Some(ProfileStatus::Connecting) => Status::Connecting,
        Some(ProfileStatus::Broken) => Status::Lost,
        _ if connected => Status::Connected,
        Some(ProfileStatus::Error(_)) => Status::Failed,
        _ => Status::Off,
    }
}

fn database_status(ui: &Ui, profile: &ConnectionProfile) -> Status {
    let key = profile_session_key(profile);
    if ui.broken_sessions.borrow().contains(&key) {
        Status::Lost
    } else if ui.sessions.borrow().contains_key(&key) {
        Status::Connected
    } else if ui.connect_requests.borrow().contains_key(&key) {
        Status::Connecting
    } else if catalog_tree::error(ui, profile).is_some() {
        Status::Failed
    } else {
        Status::Off
    }
}

/// Several changes in a row are drawn once.
pub(super) fn schedule(ui: &Rc<Ui>) {
    if ui.tree_dirty.replace(true) {
        return;
    }
    let weak = Rc::downgrade(ui);
    gtk::glib::idle_add_local_once(move || {
        if let Some(ui) = weak.upgrade()
            && ui.tree_dirty.get()
        {
            render(&ui);
        }
    });
}

struct Drawing<'a> {
    ui: &'a Rc<Ui>,
    /// Objects still allowed by `SEARCH_LIMIT`.
    left: Cell<usize>,
    skipped: Cell<usize>,
}

pub(super) fn render(ui: &Rc<Ui>) {
    ui.tree_dirty.set(false);
    // An unnamed widget reports its type name, which many others share.
    let focused = gtk::prelude::RootExt::focus(&ui.window)
        .filter(|widget| widget.is_ancestor(&ui.objects))
        .filter(|widget| widget.widget_name() != widget.type_().name())
        .map(|widget| widget.widget_name());
    let profiles = catalog_tree::profiles(ui);
    let connected = profiles
        .iter()
        .filter(|profile| is_profile_connected(ui, &profile.id))
        .count();
    ui.connected_filter
        .set_label(&format!("{connected}/{}", profiles.len()));
    let query = Query(ui.table_filter.text().trim().to_lowercase());
    clear_box(&ui.objects);
    ui.table_list_items.borrow_mut().clear();
    ui.selected_table_button.borrow_mut().take();
    let drawing = Drawing {
        ui,
        left: Cell::new(SEARCH_LIMIT),
        skipped: Cell::new(0),
    };
    let connected_only = ui.connected_filter.is_active();
    let mut shown = 0;
    for (environment, group) in quick_switcher::filter_profiles(&profiles, "") {
        let label = environment.label();
        // A search shows every match regardless of collapsed groups.
        let collapsed = !query.active() && ui.collapsed_environments.borrow().contains(label);
        let group: Vec<_> = group
            .into_iter()
            .filter(|profile| !connected_only || is_profile_connected(ui, &profile.id))
            .filter_map(|profile| Some((profile, drawing.scope(profile, &query)?)))
            .collect();
        if group.is_empty() {
            continue;
        }
        shown += group.len();
        ui.objects
            .append(&environment_header(ui, label, group.len(), collapsed));
        if !collapsed {
            for (profile, query) in group {
                ui.objects.append(&drawing.profile(profile, &query));
            }
        }
    }
    let note = if profiles.is_empty() {
        Some("Подключений пока нет\nНажмите «+», чтобы создать первое".to_owned())
    } else if shown == 0 && query.active() {
        Some("Нет совпадений среди подключений и загруженных объектов".to_owned())
    } else if shown == 0 {
        Some("Нет открытых подключений".to_owned())
    } else if drawing.skipped.get() > 0 {
        Some(format!(
            "Показаны первые {SEARCH_LIMIT} совпадений, скрыто {}. Уточните поиск.",
            drawing.skipped.get()
        ))
    } else {
        None
    };
    if let Some(note) = note {
        let note = hint(&note);
        note.set_widget_name("tree-note");
        note.set_margin_top(12);
        ui.objects.append(&note);
    }
    if let Some(name) = focused {
        restore_focus(ui.objects.upcast_ref(), &name);
    }
}

fn restore_focus(widget: &gtk::Widget, name: &str) -> bool {
    if widget.widget_name() == name && widget.is_sensitive() && widget.grab_focus() {
        return true;
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if restore_focus(&widget, name) {
            return true;
        }
    }
    false
}

fn hint(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    label.add_css_class("tree-hint");
    label
}

fn error_row(error: &str) -> gtk::Box {
    let label = gtk::Label::new(Some(&format!("Не загружено: {error}")));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.add_css_class("status-error");
    label.add_css_class("tree-row-error");
    dialogs::copyable_label(&label)
}

fn children_box() -> gtk::Box {
    let children = gtk::Box::new(gtk::Orientation::Vertical, 0);
    children.set_margin_start(16);
    children
}

/// A database with its contents, set apart from its neighbours.
fn database_branch(expanded: bool) -> gtk::Box {
    let branch = gtk::Box::new(gtk::Orientation::Vertical, 0);
    branch.add_css_class("database-branch");
    if expanded {
        branch.add_css_class("database-branch-open");
    }
    branch
}

fn database_children() -> gtk::Box {
    let children = children_box();
    // The guide line and its padding take the rest of the usual indent.
    children.set_margin_start(10);
    children.add_css_class("database-branch-children");
    children
}

/// A row that opens nothing: a name with an optional note and a copy button.
/// `key` tells the copy button apart from all others.
fn leaf_row(
    ui: &Rc<Ui>,
    icon: ObjectIcon,
    text: &str,
    note: &str,
    name: &str,
    key: &str,
) -> gtk::Box {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    line.add_css_class("tree-row-line");
    line.add_css_class("tree-leaf");
    line.append(&icons::object(icon));
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    line.append(&label);
    if note.is_empty() {
        line.set_tooltip_text(Some(text));
    } else {
        line.set_tooltip_text(Some(&format!("{text}: {note}")));
        let note = gtk::Label::new(Some(note));
        note.set_ellipsize(gtk::pango::EllipsizeMode::End);
        note.set_max_width_chars(16);
        note.add_css_class("dim-label");
        note.add_css_class("tree-row-note");
        line.append(&note);
    }
    let copy = gtk::Button::from_icon_name("edit-copy-symbolic");
    copy.set_widget_name(&format!("copy:{key}"));
    copy.set_valign(gtk::Align::Center);
    copy.add_css_class("flat");
    copy.add_css_class("tree-row-action");
    copy.set_tooltip_text(Some("Скопировать имя"));
    let weak = Rc::downgrade(ui);
    let name = name.to_owned();
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&name);
        if let Some(ui) = weak.upgrade() {
            ui.status.set_text(&format!("Скопировано: {name}"));
        }
    });
    line.append(&copy);
    line
}

fn environment_header(
    ui: &Rc<Ui>,
    label: &'static str,
    count: usize,
    collapsed: bool,
) -> gtk::Button {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let arrow = gtk::Image::from_icon_name(if collapsed {
        "pan-end-symbolic"
    } else {
        "pan-down-symbolic"
    });
    arrow.set_pixel_size(12);
    content.append(&arrow);
    let title = gtk::Label::new(Some(label));
    title.set_xalign(0.0);
    title.set_hexpand(true);
    content.append(&title);
    content.append(&gtk::Label::new(Some(&count.to_string())));
    let header = gtk::Button::new();
    header.set_child(Some(&content));
    header.set_widget_name(&format!("environment:{label}"));
    header.add_css_class("flat");
    header.add_css_class("connection-group-header");
    header.set_tooltip_text(Some(if collapsed {
        "Развернуть группу"
    } else {
        "Свернуть группу"
    }));
    let weak = Rc::downgrade(ui);
    header.connect_clicked(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        {
            let mut collapsed = ui.collapsed_environments.borrow_mut();
            if !collapsed.remove(label) {
                collapsed.insert(label);
            }
        }
        render(&ui);
    });
    header
}

/// A row that expands; `content` is open for badges and dots after the name.
fn branch_row(
    key: &str,
    expanded: bool,
    icon: &gtk::Image,
    text: &str,
    tooltip: &str,
) -> (gtk::Button, gtk::Box) {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    let disclosure = gtk::Label::new(Some(if expanded { "▾" } else { "▸" }));
    disclosure.set_width_chars(2);
    disclosure.add_css_class("tree-disclosure");
    content.append(&disclosure);
    content.append(icon);
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    content.append(&label);
    let button = gtk::Button::new();
    button.set_child(Some(&content));
    button.set_widget_name(key);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("flat");
    button.add_css_class("schema-tree-row");
    button.update_state(&[gtk::accessible::State::Expanded(Some(expanded))]);
    (button, content)
}

/// Runs `action(ui, open)`; `open` is true for a double click.
fn on_click(
    ui: &Rc<Ui>,
    button: &gtk::Button,
    key: &str,
    action: impl Fn(&Rc<Ui>, bool) + 'static,
) {
    let weak = Rc::downgrade(ui);
    let pointer = catalog_tree::watch_pointer(button);
    let key = key.to_owned();
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            let open = catalog_tree::is_double_click(&ui, &pointer, &key);
            action(&ui, open);
        }
    });
}

impl Drawing<'_> {
    /// The search to use inside a connection, `None` when nothing there matches.
    /// A connection found by its own name keeps its usual contents.
    fn scope(&self, profile: &ConnectionProfile, query: &Query) -> Option<Query> {
        if !query.active() || self.has_matches(profile, query) {
            return Some(query.clone());
        }
        quick_switcher::profile_matches(profile, &query.0).then(Query::default)
    }

    /// Matches among the catalog and the already loaded other objects.
    fn catalog_matches(&self, profile: &ConnectionProfile, query: &Query) -> bool {
        catalog_tree::catalog(self.ui, profile).is_some_and(|catalog| {
            query.matches_catalog(&catalog)
                || catalog
                    .schemas
                    .iter()
                    .any(|schema| !self.found_extras(profile, schema, query).is_empty())
        })
    }

    fn found_extras(
        &self,
        profile: &ConnectionProfile,
        schema: &str,
        query: &Query,
    ) -> Vec<ExtraObject> {
        let node = catalog_tree::detail_node(profile, schema, None);
        match catalog_tree::detail(self.ui, &node).data.as_deref() {
            Some(Details::Extras(extras)) => extras
                .iter()
                .filter(|extra| query.matches(&extra.name))
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn has_matches(&self, profile: &ConnectionProfile, query: &Query) -> bool {
        if !matches!(profile.kind, DatabaseKind::PostgreSql) {
            return self.catalog_matches(profile, query);
        }
        catalog_tree::databases(self.ui, profile)
            .iter()
            .any(|database| {
                query.matches(&database.database) || self.catalog_matches(database, query)
            })
    }

    fn profile(&self, profile: &ConnectionProfile, query: &Query) -> gtk::Box {
        let ui = self.ui;
        let key = catalog_tree::profile_key(profile);
        let branch = gtk::Box::new(gtk::Orientation::Vertical, 0);
        branch.add_css_class("connection-branch");
        set_profile_accent(&branch, &profile.color);
        let expanded = query.active() || catalog_tree::is_expanded(ui, &key);
        branch.append(&self.profile_line(profile, &key, expanded));
        let failure = match ui.profile_status.borrow().get(&profile.id) {
            Some(ProfileStatus::Error(error)) => Some((format!("Ошибка: {error}"), true)),
            Some(ProfileStatus::Verified) => Some(("Проверка подключения успешна".into(), false)),
            _ => None,
        };
        if let Some((text, failed)) = failure {
            let status = gtk::Label::new(Some(&text));
            status.set_xalign(0.0);
            status.set_wrap(true);
            status.add_css_class("connection-status");
            if failed {
                status.add_css_class("status-error");
                branch.append(&dialogs::copyable_label(&status));
            } else {
                status.add_css_class("status-success");
                branch.append(&status);
            }
        }
        if expanded {
            let children = children_box();
            if !is_profile_connected(ui, &profile.id) {
                match profile_status(ui, profile) {
                    Status::Connecting => {
                        children.append(&loading_row(Status::Connecting.label()));
                    }
                    Status::Failed => children.append(&hint(
                        "Раскройте ещё раз или нажмите Enter, чтобы повторить",
                    )),
                    _ => children.append(&hint(
                        "Раскройте ещё раз или нажмите Enter, чтобы подключиться",
                    )),
                }
            } else if matches!(profile.kind, DatabaseKind::PostgreSql) {
                self.databases(&children, profile, query);
            } else {
                self.contents(
                    &children,
                    &catalog_tree::session_profile(ui, profile),
                    query,
                );
            }
            branch.append(&children);
        }
        branch
    }

    fn profile_line(&self, profile: &ConnectionProfile, key: &str, expanded: bool) -> gtk::Box {
        let ui = self.ui;
        let status = profile_status(ui, profile);
        let connected = is_profile_connected(ui, &profile.id);
        let default_brand = match profile.kind {
            DatabaseKind::PostgreSql => "postgresql",
            DatabaseKind::MySql => "mysql",
            DatabaseKind::MariaDb => "mariadb",
        };
        let brand = ui
            .server_icons
            .borrow()
            .get(&profile_session_key(profile))
            .copied()
            .unwrap_or(default_brand);
        let icon = small_icon(brand, 16);
        let database = if profile.database.trim().is_empty() {
            String::new()
        } else {
            format!(" · {}", profile.database)
        };
        let (button, content) = branch_row(
            key,
            expanded,
            &icon,
            &profile.name,
            &format!(
                "{}\n{} · {}:{}{database}\n{}",
                profile.name,
                profile.kind.label(),
                profile.host,
                profile.port,
                status.label()
            ),
        );
        button.add_css_class("connection-tree-row");
        if matches!(profile.environment, EnvironmentTag::Prod) {
            let prod = gtk::Label::new(Some("PROD"));
            prod.set_valign(gtk::Align::Center);
            prod.add_css_class("status-badge");
            prod.add_css_class("status-badge-prod");
            content.append(&prod);
        }
        content.append(&status.dot());
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.add_css_class("tree-row-line");
        line.add_css_class("connection-row");
        if ui
            .current_profile
            .borrow()
            .as_ref()
            .is_some_and(|current| current.id == profile.id)
        {
            line.add_css_class("connection-row-active");
        }
        button.set_hexpand(true);
        line.append(&button);
        if connected {
            let sql = tree_sql_button(&profile.name);
            sql.set_widget_name(&format!("sql:{key}"));
            let weak = Rc::downgrade(ui);
            let target = profile.clone();
            sql.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    let session = profile_session_key(&catalog_tree::session_profile(&ui, &target));
                    select_session(&ui, &session);
                    create_sql_tab(&ui, &session);
                }
            });
            line.append(&sql);
        }
        line.append(&connect_button(ui, &line, profile, status, connected));
        backup_ui::install(ui, &line, profile);
        if !connected {
            // Enter on a closed connection opens it on screen; a click only in the tree.
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let weak = Rc::downgrade(ui);
            let target = profile.clone();
            keys.connect_key_pressed(move |_, key, _, state| {
                if (shortcuts::matches("Return", key, state))
                    && let Some(ui) = weak.upgrade()
                {
                    connect_unless_busy(&ui, &target);
                    return gtk::glib::Propagation::Stop;
                }
                gtk::glib::Propagation::Proceed
            });
            button.add_controller(keys);
        }
        let target = profile.clone();
        let node = key.to_owned();
        on_click(ui, &button, key, move |ui, open| {
            if open {
                catalog_tree::set_expanded(ui, &node, true);
                if is_profile_connected(ui, &target.id) {
                    let session = catalog_tree::session_profile(ui, &target);
                    select_session(ui, &profile_session_key(&session));
                } else {
                    connect_unless_busy(ui, &target);
                }
            } else if catalog_tree::toggle(ui, &node) {
                if is_profile_connected(ui, &target.id) {
                    catalog_tree::load_profile(ui, &target);
                } else if profile_status(ui, &target) != Status::Connecting {
                    catalog_tree::connect_quietly(ui, &target);
                }
            }
            render(ui);
        });
        line
    }

    fn databases(&self, parent: &gtk::Box, profile: &ConnectionProfile, query: &Query) {
        let ui = self.ui;
        let databases = catalog_tree::databases(ui, profile);
        if databases.is_empty() {
            let mut root = profile.clone();
            root.database.clear();
            self.missing(parent, &root, "Загрузка списка баз…");
            return;
        }
        for target in databases {
            let own = query.matches(&target.database);
            if !own && !self.catalog_matches(&target, query) {
                continue;
            }
            let key = profile_session_key(&target);
            let expanded = query.active() || catalog_tree::is_expanded(ui, &key);
            let branch = database_branch(expanded);
            branch.append(&self.database_line(profile, &target, &key, expanded));
            if expanded {
                let children = database_children();
                let query = if own { &Query::default() } else { query };
                self.contents(&children, &target, query);
                branch.append(&children);
            }
            parent.append(&branch);
        }
    }

    fn database_line(
        &self,
        saved: &ConnectionProfile,
        target: &ConnectionProfile,
        key: &str,
        expanded: bool,
    ) -> gtk::Box {
        let ui = self.ui;
        let status = database_status(ui, target);
        let icon = icons::object(ObjectIcon::Database);
        if expanded {
            set_penpot_icon(&icon, "database-open", false);
        }
        let (button, content) = branch_row(
            key,
            expanded,
            &icon,
            &target.database,
            &format!("Открыть базу {}", target.database),
        );
        button.add_css_class("database-tree-row");
        if saved.database == target.database {
            let default = gtk::Label::new(Some("По умолчанию"));
            default.add_css_class("dim-label");
            default.add_css_class("tree-row-note");
            content.append(&default);
        }
        content.append(&status.dot());
        if status == Status::Off {
            button.add_css_class("database-tree-row-off");
        }
        if ui
            .current_profile
            .borrow()
            .as_ref()
            .is_some_and(|current| profile_session_key(current) == key)
        {
            button.add_css_class("database-tree-row-active");
        }
        let opened = target.clone();
        let node = key.to_owned();
        on_click(ui, &button, key, move |ui, open| {
            if open {
                catalog_tree::set_expanded(ui, &node, true);
            }
            if open || catalog_tree::toggle(ui, &node) {
                catalog_tree::load_database(ui, &opened);
            }
            if open && let Some(pool) = catalog_tree::profile_pool(ui, &opened) {
                open_database_session(ui, opened.clone(), pool, &opened.database);
            }
            render(ui);
        });
        let sql = tree_sql_button(&target.database);
        sql.set_widget_name(&format!("sql:{key}"));
        let weak = Rc::downgrade(ui);
        let target = target.clone();
        sql.connect_clicked(move |_| {
            let Some(ui) = weak.upgrade() else { return };
            let Some(pool) = catalog_tree::profile_pool(&ui, &target) else {
                ui.status
                    .set_text("Подключение закрыто. Откройте его снова.");
                return;
            };
            catalog_tree::set_expanded(&ui, &profile_session_key(&target), true);
            with_database_session(&ui, target.clone(), pool, create_sql_tab);
        });
        tree_line(&button, &sql)
    }

    /// Schemas of a PostgreSQL database or databases of a MySQL server.
    fn contents(&self, parent: &gtk::Box, profile: &ConnectionProfile, query: &Query) {
        let Some(catalog) = catalog_tree::catalog(self.ui, profile) else {
            self.missing(parent, profile, "Загрузка объектов…");
            return;
        };
        if let Some(error) = catalog_tree::error(self.ui, profile) {
            parent.append(&error_row(&error));
        }
        for schema in &catalog.schemas {
            let own = query.matches(schema);
            let objects: Vec<_> = catalog
                .objects
                .iter()
                .filter(|object| &object.schema == schema && (own || query.matches(&object.name)))
                .collect();
            let every = Query::default();
            let extras = self.found_extras(profile, schema, if own { &every } else { query });
            if own || !objects.is_empty() || !extras.is_empty() {
                let found = (objects.as_slice(), extras.as_slice());
                self.schema(parent, profile, &catalog, schema, found, query.active());
            }
        }
        if catalog.schemas.is_empty() {
            parent.append(&hint("Нет доступных схем"));
        }
    }

    /// What to show while a node has no data.
    fn missing(&self, parent: &gtk::Box, profile: &ConnectionProfile, loading: &str) {
        if catalog_tree::is_loading(self.ui, profile) {
            parent.append(&loading_row(loading));
        } else if let Some(error) = catalog_tree::error(self.ui, profile) {
            parent.append(&error_row(&error));
        } else {
            parent.append(&hint("Нажмите строку ещё раз, чтобы загрузить объекты"));
        }
    }

    fn schema(
        &self,
        parent: &gtk::Box,
        profile: &ConnectionProfile,
        catalog: &TableCatalog,
        schema: &str,
        (objects, extras): (&[&DbObject], &[ExtraObject]),
        searching: bool,
    ) {
        let ui = self.ui;
        let postgres = matches!(profile.kind, DatabaseKind::PostgreSql);
        let opened = catalog_tree::schema_expanded(ui, profile, catalog, schema);
        let expanded = searching || opened;
        let (icon, tooltip) = if postgres {
            (
                icons::object(ObjectIcon::Schema),
                format!("{}: {schema}", profile.database),
            )
        } else {
            let icon = icons::object(ObjectIcon::Database);
            if expanded {
                set_penpot_icon(&icon, "database-open", false);
            }
            (icon, format!("Открыть базу {schema}"))
        };
        let key = format!("{}/{schema}", catalog_tree::catalog_key(profile));
        let (button, content) = branch_row(&key, expanded, &icon, schema, &tooltip);
        if !postgres {
            button.add_css_class("database-tree-row");
            if catalog_tree::scope(ui, profile).database == schema {
                let default = gtk::Label::new(Some("По умолчанию"));
                default.add_css_class("dim-label");
                default.add_css_class("tree-row-note");
                content.append(&default);
            }
            content.append(&self.mysql_status(profile, schema).dot());
        }
        let current = ui.current_profile.borrow().clone();
        let active = current.is_some_and(|current| {
            // Any session of a MySQL server lists all its databases.
            if !postgres {
                return current.id == profile.id && current.database == schema;
            }
            if profile_session_key(&current) != profile_session_key(profile) {
                return false;
            }
            let group = workspace_ui::active(ui, &profile_session_key(&current));
            ui.workspace_groups
                .borrow()
                .get(&group)
                .is_some_and(|group| group.schema.as_deref() == Some(schema))
        });
        if active {
            button.add_css_class(if postgres {
                "schema-tree-row-active"
            } else {
                "database-tree-row-active"
            });
        }
        let target = profile.clone();
        let name = schema.to_owned();
        on_click(ui, &button, &key, move |ui, open| {
            catalog_tree::set_schema_expanded(ui, &target, &name, open || !opened);
            if !opened {
                catalog_tree::retry_extras(ui, &target, &name);
            }
            if open {
                open_schema_in_tree(ui, &target, &name);
            }
            render(ui);
        });
        let sql = tree_sql_button(&if postgres {
            format!("{}.{schema}", profile.database)
        } else {
            schema.to_owned()
        });
        sql.set_widget_name(&format!("sql:{key}"));
        let weak = Rc::downgrade(ui);
        let target = profile.clone();
        let name = schema.to_owned();
        sql.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                open_sql_in_schema(&ui, &target, &name);
            }
        });
        // A MySQL row is a database, so it gets a branch of its own.
        let container = if postgres {
            parent.clone()
        } else {
            let branch = database_branch(expanded);
            parent.append(&branch);
            branch
        };
        container.append(&tree_line(&button, &sql));
        if !expanded {
            return;
        }
        let children = if postgres {
            children_box()
        } else {
            database_children()
        };
        if !searching {
            catalog_tree::request_extras(ui, profile, schema);
        }
        let detail = catalog_tree::detail(ui, &catalog_tree::detail_node(profile, schema, None));
        // Until the other objects are read, the schema is not known to be empty.
        let pending = detail.loading && detail.data.is_none();
        if objects.is_empty() && extras.is_empty() && !pending {
            children.append(&hint(if catalog.truncated {
                "Объекты не загружены: лимит каталога"
            } else {
                "Нет таблиц и представлений"
            }));
        }
        for group in CATALOG_GROUPS {
            let members: Vec<_> = objects
                .iter()
                .filter(|object| ObjectIcon::from(&object.kind) == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            let count = counter(members.len(), catalog.truncated);
            let Some(rows) = self.group(&children, profile, schema, group, &count, searching)
            else {
                continue;
            };
            for object in members {
                if self.allowed(searching) {
                    self.object(&rows, profile, object);
                }
            }
        }
        self.extras(&children, profile, schema, extras, searching);
        if let Some(error) = &detail.error {
            children.append(&error_row(error));
        }
        container.append(&children);
    }

    /// Counts a found object against `SEARCH_LIMIT`.
    fn allowed(&self, searching: bool) -> bool {
        if !searching {
            return true;
        }
        if self.left.get() == 0 {
            self.skipped.set(self.skipped.get() + 1);
            return false;
        }
        self.left.set(self.left.get() - 1);
        true
    }

    /// Adds the row of an object group; returns the box for its members when it is open.
    fn group(
        &self,
        parent: &gtk::Box,
        profile: &ConnectionProfile,
        schema: &str,
        group: ObjectIcon,
        count: &str,
        forced: bool,
    ) -> Option<gtk::Box> {
        let ui = self.ui;
        let opened = catalog_tree::group_expanded(ui, profile, schema, group);
        let expanded = forced || opened;
        let key = format!(
            "{}/{schema}/{}",
            catalog_tree::catalog_key(profile),
            group.class()
        );
        let title = group_title(group);
        let (button, content) = branch_row(&key, expanded, &icons::object(group), title, title);
        button.add_css_class("tree-group-row");
        let count = gtk::Label::new(Some(count));
        count.add_css_class("dim-label");
        count.add_css_class("tree-row-note");
        content.append(&count);
        let target = profile.clone();
        let schema = schema.to_owned();
        on_click(ui, &button, &key, move |ui, open| {
            catalog_tree::set_group_expanded(ui, &target, &schema, group, open || !opened);
            render(ui);
        });
        parent.append(&button);
        expanded.then(|| {
            let rows = children_box();
            parent.append(&rows);
            rows
        })
    }

    /// Routines, sequences and types: names only, read when a group is opened.
    fn extras(
        &self,
        parent: &gtk::Box,
        profile: &ConnectionProfile,
        schema: &str,
        extras: &[ExtraObject],
        searching: bool,
    ) {
        for group in catalog_tree::extra_groups(profile.kind) {
            let members: Vec<_> = extras
                .iter()
                .filter(|extra| catalog_tree::extra_icon(extra.kind) == *group)
                .collect();
            if members.is_empty() {
                continue;
            }
            let shown = members.len().min(database::MAX_CATALOG_OBJECTS);
            let count = counter(shown, members.len() > shown);
            let rows = self.group(parent, profile, schema, *group, &count, searching);
            let Some(rows) = rows else { continue };
            for extra in &members[..shown] {
                if self.allowed(searching) {
                    let text = if extra.arguments.is_empty() {
                        extra.name.clone()
                    } else {
                        format!("{}({})", extra.name, extra.arguments)
                    };
                    let key = format!(
                        "{}/{schema}/{}/{text}",
                        catalog_tree::catalog_key(profile),
                        group.class()
                    );
                    let row = leaf_row(self.ui, *group, &text, "", &extra.name, &key);
                    // In line with the tables, which have an arrow before the icon.
                    row.set_margin_start(16);
                    rows.append(&row);
                }
            }
        }
    }

    /// A table or view with its columns.
    fn object(&self, parent: &gtk::Box, profile: &ConnectionProfile, object: &DbObject) {
        let ui = self.ui;
        let node = catalog_tree::detail_node(profile, &object.schema, Some(&object.name));
        let open = catalog_tree::columns_open(ui, &node);
        let row = object_row(ui, profile, object);
        let arrow = gtk::Button::with_label(if open { "▾" } else { "▸" });
        arrow.set_widget_name(&format!("columns:{}", row.widget_name()));
        arrow.add_css_class("flat");
        arrow.add_css_class("tree-row-arrow");
        arrow.set_tooltip_text(Some(if open {
            "Скрыть колонки"
        } else {
            "Показать колонки"
        }));
        arrow.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
        let weak = Rc::downgrade(ui);
        let target = profile.clone();
        let table = object.clone();
        arrow.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                catalog_tree::toggle_columns(&ui, &target, &table);
                render(&ui);
            }
        });
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.add_css_class("tree-row-line");
        row.set_hexpand(true);
        line.append(&arrow);
        line.append(&row);
        parent.append(&line);
        if !open {
            return;
        }
        let columns = children_box();
        columns.set_margin_start(32);
        let detail = catalog_tree::detail(ui, &node);
        if let Some(Details::Columns(list)) = detail.data.as_deref() {
            for column in list {
                let icon = if column.primary_key {
                    ObjectIcon::Key
                } else {
                    ObjectIcon::Column
                };
                columns.append(&leaf_row(
                    ui,
                    icon,
                    &column.name,
                    &column.data_type,
                    &column.name,
                    &format!(
                        "{}/{}/{}/{}",
                        catalog_tree::catalog_key(profile),
                        object.schema,
                        object.name,
                        column.name
                    ),
                ));
            }
            if list.is_empty() {
                columns.append(&hint("Нет колонок"));
            }
        } else if detail.loading {
            columns.append(&loading_row("Загрузка колонок…"));
        }
        if let Some(error) = &detail.error {
            columns.append(&error_row(error));
        }
        parent.append(&columns);
    }

    /// Every MySQL database is readable through any open one.
    fn mysql_status(&self, profile: &ConnectionProfile, database: &str) -> Status {
        let mut target = profile.clone();
        target.database = database.to_owned();
        match database_status(self.ui, &target) {
            Status::Off | Status::Failed => database_status(self.ui, profile),
            status => status,
        }
    }
}

fn connect_unless_busy(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    // Also when it is already connecting: now the user wants it on screen.
    catalog_tree::take_quiet(ui, &profile.id);
    if profile_status(ui, profile) != Status::Connecting {
        connect_profile(ui, profile.clone());
    }
}

fn small_icon(name: &str, size: i32) -> gtk::Image {
    let icon = penpot_icon_image(name);
    icon.remove_css_class("penpot-icon");
    icon.set_pixel_size(size);
    icon.set_size_request(size, size);
    icon
}

fn connect_button(
    ui: &Rc<Ui>,
    line: &gtk::Box,
    profile: &ConnectionProfile,
    status: Status,
    connected: bool,
) -> gtk::Button {
    let button = gtk::Button::new();
    button.add_css_class("flat");
    button.add_css_class("connection-action");
    button.set_widget_name(&format!("connect:{}", catalog_tree::profile_key(profile)));
    let weak = Rc::downgrade(ui);
    if connected {
        button.set_child(Some(&small_icon("status-connected", 18)));
        button.add_css_class("connected-action");
        button.set_tooltip_text(Some("Отключить"));
        let id = profile.id.clone();
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                close_profile_sessions(&ui, &id);
            }
        });
    } else {
        if status == Status::Connecting {
            button.set_tooltip_text(Some("Подключение..."));
            button.set_sensitive(false);
            let spinner = adw::Spinner::new();
            spinner.set_size_request(18, 18);
            button.set_child(Some(&spinner));
        } else {
            let icon = small_icon("status-idle", 18);
            button.set_child(Some(&icon));
            set_penpot_icon_hover(&button, &icon, "status-idle");
            button.add_css_class("connection-hover-action");
            button.set_tooltip_text(Some("Подключить"));
        }
        let target = profile.clone();
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                connect_profile(&ui, target.clone());
            }
        });
    }
    shortcuts::button(line, &button, "<Alt>Return");
    button
}

fn object_row(ui: &Rc<Ui>, profile: &ConnectionProfile, object: &DbObject) -> gtk::Button {
    let session_key = profile_session_key(profile);
    let table_key = format!("{session_key}:{}.{}", object.schema, object.name);
    let button = table_object_button(object);
    button.add_css_class("table-nav-item");
    button.set_widget_name(&table_key);
    button.set_tooltip_text(Some(&format!("{}.{}", object.schema, object.name)));
    let active = ui
        .current_profile
        .borrow()
        .as_ref()
        .is_some_and(|current| profile_session_key(current) == session_key)
        && ui
            .active_table_by_session
            .borrow()
            .get(&workspace_ui::active(ui, &session_key))
            == Some(&table_key);
    if active {
        button.add_css_class("table-nav-item-selected");
        *ui.selected_table_button.borrow_mut() = Some(button.clone());
    }
    install_table_context_menu(
        ui,
        &button,
        profile.clone(),
        object.clone(),
        table_key.clone(),
    );
    let weak = Rc::downgrade(ui);
    let selected = object.clone();
    button.connect_clicked(move |_| {
        let Some(ui) = weak.upgrade() else { return };
        if !ui.sessions.borrow().contains_key(&session_key) {
            ui.status.set_text("База отключена. Раскройте её заново.");
            return;
        }
        let current = ui
            .current_profile
            .borrow()
            .as_ref()
            .map(profile_session_key);
        if current.as_deref() != Some(session_key.as_str()) {
            select_session(&ui, &session_key);
        }
        select_table_button(&ui, &table_key);
        open_table(&ui, selected.clone(), false);
    });
    ui.table_list_items
        .borrow_mut()
        .push((button.clone(), object.clone()));
    button
}

/// Enter in the search field: the first connection found by its own name,
/// otherwise the first object.
pub(super) fn activate_first(ui: &Rc<Ui>) {
    render(ui);
    let query = ui.table_filter.text().trim().to_lowercase();
    if query.is_empty() {
        return;
    }
    let profiles = catalog_tree::profiles(ui);
    let first = quick_switcher::filter_profiles(&profiles, &query)
        .first()
        .and_then(|(_, group)| group.first().map(|profile| (*profile).clone()));
    if let Some(profile) = first {
        activate_profile_row(ui, &profile);
        return;
    }
    let first = ui
        .table_list_items
        .borrow()
        .first()
        .map(|(button, _)| button.clone());
    if let Some(button) = first {
        button.emit_clicked();
    }
}

/// Opens the path to the visible table and scrolls to it.
pub(super) fn reveal_active(ui: &Rc<Ui>) {
    let Some(profile) = ui.current_profile.borrow().clone() else {
        ui.status.set_text("Нет открытой таблицы");
        return;
    };
    let session = profile_session_key(&profile);
    let object = ui
        .active_table_by_session
        .borrow()
        .get(&workspace_ui::active(ui, &session))
        .and_then(|key| ui.table_objects.borrow().get(key).cloned());
    ui.collapsed_environments
        .borrow_mut()
        .remove(profile.environment.label());
    catalog_tree::set_expanded(ui, &catalog_tree::profile_key(&profile), true);
    if matches!(profile.kind, DatabaseKind::PostgreSql) && !profile.database.is_empty() {
        catalog_tree::set_expanded(ui, &session, true);
        catalog_tree::load_database(ui, &profile);
    }
    match &object {
        Some(object) => {
            catalog_tree::set_schema_expanded(ui, &profile, &object.schema, true);
            let group = ObjectIcon::from(&object.kind);
            catalog_tree::set_group_expanded(ui, &profile, &object.schema, group, true);
        }
        None => ui.status.set_text("Нет открытой таблицы"),
    }
    ui.table_filter.set_text("");
    render(ui);
    let weak = Rc::downgrade(ui);
    // The new rows get their positions with the next frame.
    gtk::glib::timeout_add_local_once(Duration::from_millis(60), move || {
        let Some(ui) = weak.upgrade() else { return };
        let Some(button) = ui.selected_table_button.borrow().clone() else {
            return;
        };
        if let Some(bounds) = button.compute_bounds(&ui.objects) {
            let top = f64::from(bounds.y());
            let bottom = top + f64::from(bounds.height());
            ui.objects_scroll
                .vadjustment()
                .clamp_page(top - 40.0, bottom + 40.0);
        }
    });
}
