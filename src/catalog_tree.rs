//! Data of the connection tree: databases, catalogs, expansion and background loading.
//! The widgets are built in `tree_view`.
use super::*;
use database_objects::{ColumnInfo, ExtraKind, ExtraObject};
use icons::ObjectIcon;

/// A lazily loaded node: the other objects of a schema, or the columns of `object`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct DetailNode {
    /// `catalog_key` of the database or connection.
    owner: String,
    pub schema: String,
    pub object: Option<String>,
}

#[derive(Debug)]
pub(super) enum Details {
    Extras(Vec<ExtraObject>),
    Columns(Vec<ColumnInfo>),
}

/// Old data stays visible while it is read again.
#[derive(Clone, Default)]
pub(super) struct Detail {
    request: u64,
    pub loading: bool,
    pub data: Option<Rc<Details>>,
    pub error: Option<String>,
}

#[derive(Default)]
pub(super) struct State {
    databases: HashMap<String, Vec<String>>,
    /// By `catalog_key`, like `requests`, `loading` and `errors`.
    catalogs: HashMap<String, Rc<TableCatalog>>,
    /// Connections and PostgreSQL databases opened or closed by the user.
    expanded: HashMap<String, bool>,
    pub schema_expanded: HashMap<(String, String), bool>,
    /// Object groups of a schema opened or closed by the user.
    groups: HashMap<(String, String, ObjectIcon), bool>,
    /// Tables whose columns are shown.
    columns_open: HashSet<DetailNode>,
    details: HashMap<DetailNode, Detail>,
    detail_requests: u64,
    /// Latest catalog request of each node.
    requests: HashMap<String, u64>,
    loading: HashSet<String>,
    errors: HashMap<String, String>,
    /// Sessions opened by the tree and never selected; their drafts are not restored yet.
    background: HashSet<String>,
    /// Profile ids being connected by expanding their row: they must not take the screen.
    quiet: HashSet<String>,
    /// The session a connection was last used with.
    last_session: HashMap<String, String>,
    last_click: Option<(String, std::time::Instant)>,
}

pub(super) fn profile_key(profile: &ConnectionProfile) -> String {
    format!("connection:{}", profile.id)
}

/// PostgreSQL catalogs belong to a database, MySQL ones to the whole connection.
pub(super) fn catalog_key(profile: &ConnectionProfile) -> String {
    if matches!(profile.kind, DatabaseKind::PostgreSql) {
        profile_session_key(profile)
    } else {
        root_key(profile)
    }
}

/// Saved connections, open ones missing from the store and the current one.
pub(super) fn profiles(ui: &Ui) -> Vec<ConnectionProfile> {
    let mut profiles = quick_switcher::known_profiles(ui);
    if let Some(current) = ui.current_profile.borrow().as_ref()
        && !profiles.iter().any(|profile| profile.id == current.id)
    {
        profiles.push(current.clone());
    }
    profiles
}

/// The PostgreSQL databases of a server as profiles pointed at them.
pub(super) fn databases(ui: &Ui, profile: &ConnectionProfile) -> Vec<ConnectionProfile> {
    ui.catalog_tree
        .borrow()
        .databases
        .get(&root_key(profile))
        .into_iter()
        .flatten()
        .map(|database| {
            let mut target = profile.clone();
            target.database = database.clone();
            target
        })
        .collect()
}

pub(super) fn catalog(ui: &Ui, profile: &ConnectionProfile) -> Option<Rc<TableCatalog>> {
    ui.catalog_tree
        .borrow()
        .catalogs
        .get(&catalog_key(profile))
        .cloned()
}

pub(super) fn error(ui: &Ui, profile: &ConnectionProfile) -> Option<String> {
    ui.catalog_tree
        .borrow()
        .errors
        .get(&catalog_key(profile))
        .cloned()
}

pub(super) fn is_loading(ui: &Ui, profile: &ConnectionProfile) -> bool {
    ui.catalog_tree
        .borrow()
        .loading
        .contains(&catalog_key(profile))
}

pub(super) fn is_expanded(ui: &Ui, key: &str) -> bool {
    ui.catalog_tree.borrow().expanded.get(key) == Some(&true)
}

pub(super) fn set_expanded(ui: &Ui, key: &str, expanded: bool) {
    ui.catalog_tree
        .borrow_mut()
        .expanded
        .insert(key.to_owned(), expanded);
}

/// Returns the new state.
pub(super) fn toggle(ui: &Ui, key: &str) -> bool {
    let expanded = !is_expanded(ui, key);
    set_expanded(ui, key, expanded);
    expanded
}

/// Until the user decides, `public` or the first own schema is open.
pub(super) fn schema_expanded(
    ui: &Ui,
    profile: &ConnectionProfile,
    catalog: &TableCatalog,
    schema: &str,
) -> bool {
    let chosen = ui
        .catalog_tree
        .borrow()
        .schema_expanded
        .get(&(catalog_key(profile), schema.to_owned()))
        .copied();
    chosen.unwrap_or_else(|| {
        let preferred = catalog
            .schemas
            .iter()
            .find(|name| !database::is_system_schema(profile.kind, name))
            .is_some_and(|name| name == schema);
        if matches!(profile.kind, DatabaseKind::PostgreSql) {
            schema == "public" || preferred
        } else if profile.database.is_empty() {
            preferred
        } else {
            schema == profile.database
        }
    })
}

pub(super) fn set_schema_expanded(
    ui: &Ui,
    profile: &ConnectionProfile,
    schema: &str,
    expanded: bool,
) {
    ui.catalog_tree
        .borrow_mut()
        .schema_expanded
        .insert((catalog_key(profile), schema.to_owned()), expanded);
}

const EXTRA_ICONS: [ObjectIcon; 4] = [
    ObjectIcon::Function,
    ObjectIcon::Procedure,
    ObjectIcon::Sequence,
    ObjectIcon::Type,
];

/// Object groups that are read from the server only when one of them is opened.
pub(super) fn extra_groups(kind: DatabaseKind) -> &'static [ObjectIcon] {
    match kind {
        DatabaseKind::PostgreSql => &EXTRA_ICONS,
        DatabaseKind::MariaDb => &EXTRA_ICONS[..3],
        DatabaseKind::MySql => &EXTRA_ICONS[..2],
    }
}

pub(super) fn extra_icon(kind: ExtraKind) -> ObjectIcon {
    match kind {
        ExtraKind::Function => ObjectIcon::Function,
        ExtraKind::Procedure => ObjectIcon::Procedure,
        ExtraKind::Sequence => ObjectIcon::Sequence,
        ExtraKind::Type => ObjectIcon::Type,
    }
}

/// Until the user decides, only the tables of a schema are listed.
pub(super) fn group_expanded(
    ui: &Ui,
    profile: &ConnectionProfile,
    schema: &str,
    group: ObjectIcon,
) -> bool {
    ui.catalog_tree
        .borrow()
        .groups
        .get(&(catalog_key(profile), schema.to_owned(), group))
        .copied()
        .unwrap_or(group == ObjectIcon::Table)
}

pub(super) fn set_group_expanded(
    ui: &Ui,
    profile: &ConnectionProfile,
    schema: &str,
    group: ObjectIcon,
    expanded: bool,
) {
    ui.catalog_tree
        .borrow_mut()
        .groups
        .insert((catalog_key(profile), schema.to_owned(), group), expanded);
}

/// Reads the other objects of a shown schema once; a failure is not repeated by redraws.
pub(super) fn request_extras(ui: &Rc<Ui>, profile: &ConnectionProfile, schema: &str) {
    let node = detail_node(profile, schema, None);
    if ui.catalog_tree.borrow().details.contains_key(&node) {
        return;
    }
    load_details(ui, profile, node, false);
}

/// For a schema the user opens again.
pub(super) fn retry_extras(ui: &Rc<Ui>, profile: &ConnectionProfile, schema: &str) {
    let node = detail_node(profile, schema, None);
    if detail(ui, &node).error.is_some() {
        load_details(ui, profile, node, true);
    }
}

pub(super) fn detail_node(
    profile: &ConnectionProfile,
    schema: &str,
    object: Option<&str>,
) -> DetailNode {
    DetailNode {
        owner: catalog_key(profile),
        schema: schema.to_owned(),
        object: object.map(str::to_owned),
    }
}

pub(super) fn detail(ui: &Ui, node: &DetailNode) -> Detail {
    ui.catalog_tree
        .borrow()
        .details
        .get(node)
        .cloned()
        .unwrap_or_default()
}

pub(super) fn columns_open(ui: &Ui, node: &DetailNode) -> bool {
    ui.catalog_tree.borrow().columns_open.contains(node)
}

pub(super) fn toggle_columns(ui: &Rc<Ui>, profile: &ConnectionProfile, object: &DbObject) {
    let node = detail_node(profile, &object.schema, Some(&object.name));
    let closed = ui.catalog_tree.borrow_mut().columns_open.remove(&node);
    if !closed {
        ui.catalog_tree
            .borrow_mut()
            .columns_open
            .insert(node.clone());
        load_details(ui, profile, node, false);
    }
}

/// `profile` must point at an open session.
fn load_details(ui: &Rc<Ui>, profile: &ConnectionProfile, node: DetailNode, again: bool) {
    let session = profile_session_key(profile);
    let pool = ui
        .sessions
        .borrow()
        .get(&session)
        .map(|(_, pool)| pool.clone());
    let lost = ui.broken_sessions.borrow().contains(&session);
    let request = {
        let mut state = ui.catalog_tree.borrow_mut();
        state.detail_requests += 1;
        let request = state.detail_requests;
        let detail = state.details.entry(node.clone()).or_default();
        if !again && (detail.loading || detail.data.is_some()) {
            return;
        }
        detail.error = (lost || pool.is_none()).then(|| "Соединение потеряно".into());
        detail.loading = detail.error.is_none();
        detail.request = request;
        request
    };
    let Some(pool) = pool.filter(|_| !lost) else {
        return;
    };
    let sender = ui.sender.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn(async move {
        let _guard = guard;
        let result = match &node.object {
            None => pool
                .list_extra_objects(&node.schema)
                .await
                .map(Details::Extras),
            Some(name) => {
                let object = DbObject {
                    schema: node.schema.clone(),
                    name: name.clone(),
                    kind: database::DbObjectKind::Table,
                };
                pool.list_columns(&object).await.map(Details::Columns)
            }
        };
        let result = report_lost(&pool, &sender, &session, result).await;
        let _ = sender.send(Event::TreeDetails(node, request, result));
    });
}

pub(super) fn details_loaded(
    ui: &Rc<Ui>,
    node: &DetailNode,
    request: u64,
    result: Result<Details, String>,
) {
    {
        let mut state = ui.catalog_tree.borrow_mut();
        let Some(detail) = state
            .details
            .get_mut(node)
            .filter(|detail| detail.request == request)
        else {
            return;
        };
        detail.loading = false;
        match result {
            Ok(details) => {
                detail.error = None;
                detail.data = Some(Rc::new(details));
            }
            Err(error) => detail.error = Some(error),
        }
    }
    render(ui);
}

/// After a catalog reload: what is open is read again, the rest is forgotten.
fn refresh_details(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    let owner = catalog_key(profile);
    let Some(catalog) = catalog(ui, profile) else {
        return;
    };
    let shown = session_profile(ui, profile);
    let expanded: HashSet<&str> = catalog
        .schemas
        .iter()
        .filter(|schema| schema_expanded(ui, &shown, &catalog, schema))
        .map(String::as_str)
        .collect();
    let open: Vec<_> = {
        let mut state = ui.catalog_tree.borrow_mut();
        let state = &mut *state;
        let columns = &mut state.columns_open;
        columns.retain(|node| {
            node.owner != owner
                || catalog.objects.iter().any(|object| {
                    object.schema == node.schema && Some(&object.name) == node.object.as_ref()
                })
        });
        state.details.retain(|node, _| {
            node.owner != owner
                || if node.object.is_some() {
                    columns.contains(node)
                } else {
                    expanded.contains(node.schema.as_str())
                }
        });
        state
            .details
            .keys()
            .filter(|node| node.owner == owner)
            .cloned()
            .collect()
    };
    for node in open {
        load_details(ui, profile, node, true);
    }
}

pub(super) fn collapse_all(ui: &Rc<Ui>) {
    {
        let mut state = ui.catalog_tree.borrow_mut();
        // Kept as "closed", so selecting a tab does not open them again.
        state.expanded.values_mut().for_each(|open| *open = false);
        state.schema_expanded.clear();
        state.groups.clear();
        state.columns_open.clear();
        // Failed reads are tried again when their schema is shown again.
        state
            .details
            .retain(|_, detail| detail.error.is_none() || detail.data.is_some());
    }
    render(ui);
}

/// Remembers which session a connection was used with.
pub(super) fn selected(ui: &Ui, profile: &ConnectionProfile) {
    ui.catalog_tree
        .borrow_mut()
        .last_session
        .insert(profile.id.clone(), profile_session_key(profile));
}

/// The open session that stands for a connection: the last used one,
/// then the saved database, then any.
pub(super) fn session_profile(ui: &Ui, profile: &ConnectionProfile) -> ConnectionProfile {
    let last = ui
        .catalog_tree
        .borrow()
        .last_session
        .get(&profile.id)
        .cloned();
    let sessions = ui.sessions.borrow();
    let mut open: Vec<_> = sessions
        .iter()
        .filter(|(_, (candidate, _))| candidate.id == profile.id)
        .collect();
    let main = profile_session_key(profile);
    open.sort_by_key(|(key, _)| (Some(*key) != last.as_ref(), **key != main, (*key).clone()));
    open.first()
        .map_or_else(|| profile.clone(), |(_, (candidate, _))| candidate.clone())
}

/// Set by a pointer press, so `clicked` from the keyboard never counts as a double click.
pub(super) fn watch_pointer(button: &gtk::Button) -> Rc<Cell<bool>> {
    let pressed = Rc::new(Cell::new(false));
    let gesture = gtk::GestureClick::new();
    gesture.set_propagation_phase(gtk::PropagationPhase::Capture);
    let flag = pressed.clone();
    gesture.connect_pressed(move |_, _, _, _| flag.set(true));
    button.add_controller(gesture);
    pressed
}

/// True for the second pointer click on the same row. GTK's own press counter
/// restarts when the tree is rendered between the clicks.
pub(super) fn is_double_click(ui: &Ui, pointer: &Cell<bool>, row: &str) -> bool {
    let mut state = ui.catalog_tree.borrow_mut();
    let previous = state.last_click.take();
    if !pointer.take() {
        return false;
    }
    let now = std::time::Instant::now();
    let interval = gtk::Settings::default().map_or(400, |s| s.gtk_double_click_time());
    let double = previous.is_some_and(|(key, at)| {
        key == row && now.duration_since(at) <= Duration::from_millis(interval.max(0) as u64)
    });
    if !double {
        state.last_click = Some((row.to_owned(), now));
    }
    double
}

pub(super) fn begin_request(ui: &Ui, profile: &ConnectionProfile) -> CatalogRequest {
    let key = catalog_key(profile);
    let mut state = ui.catalog_tree.borrow_mut();
    state.errors.remove(&key);
    state.loading.insert(key.clone());
    let id = state.requests.entry(key).or_insert(0);
    *id += 1;
    CatalogRequest {
        profile: profile.clone(),
        id: *id,
    }
}

/// Connects like any explicit request, but the screen stays where it is.
pub(super) fn connect_quietly(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    connect_profile(ui, profile.clone());
    // After the call: every explicit connect removes the mark.
    ui.catalog_tree
        .borrow_mut()
        .quiet
        .insert(profile.id.clone());
}

/// True if the connection was still a quiet one.
pub(super) fn take_quiet(ui: &Ui, profile_id: &str) -> bool {
    ui.catalog_tree.borrow_mut().quiet.remove(profile_id)
}

/// Session keys are JSON arrays starting with the profile id.
fn belongs_to(key: &str, profile_id: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(key)
        .ok()
        .is_some_and(|parts| parts.get(0).and_then(|id| id.as_str()) == Some(profile_id))
}

/// Forgets everything that is still being opened for a profile.
pub(super) fn cancel_opens(ui: &Ui, profile_id: &str) {
    ui.connect_requests
        .borrow_mut()
        .retain(|key, _| !belongs_to(key, profile_id));
    ui.pending_database_opens
        .borrow_mut()
        .retain(|key| !belongs_to(key, profile_id));
    let mut state = ui.catalog_tree.borrow_mut();
    state.loading.retain(|key| !belongs_to(key, profile_id));
    state.quiet.remove(profile_id);
}

/// True once for a session the tree connected without selecting it.
pub(super) fn take_background(ui: &Ui, key: &str) -> bool {
    ui.catalog_tree.borrow_mut().background.remove(key)
}

/// Fills a database node without selecting its session.
pub(super) fn load_database(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    let key = profile_session_key(profile);
    {
        let mut state = ui.catalog_tree.borrow_mut();
        if state.catalogs.contains_key(&key) || !state.loading.insert(key.clone()) {
            return;
        }
        state.errors.remove(&key);
    }
    if ui.connect_requests.borrow().contains_key(&key) {
        return; // Already opening; the result reaches this node as well.
    }
    let session = ui.sessions.borrow().get(&key).map(|(_, pool)| pool.clone());
    if let Some(pool) = session {
        if ui.broken_sessions.borrow().contains(&key) {
            block_if_broken(ui, &key, None);
            failed(ui, profile, "Соединение потеряно".into());
        } else {
            load_catalog(ui, profile, pool);
        }
        return;
    }
    let source = ui
        .sessions
        .borrow()
        .iter()
        .find(|(key, (candidate, _))| {
            candidate.id == profile.id && !ui.broken_sessions.borrow().contains(*key)
        })
        .map(|(_, (_, pool))| pool.clone());
    let Some(source) = source else {
        if profile_has_broken_session(ui, &profile.id) {
            show_connection_banner(ui, &profile.id);
        }
        failed(ui, profile, "Соединение потеряно".into());
        return;
    };
    if ui.sessions.borrow().len() + ui.pending_database_opens.borrow().len() >= 16 {
        failed(
            ui,
            profile,
            "Достигнут лимит 16 открытых баз. Отключите ненужное подключение.".into(),
        );
        return;
    }
    // A stale wish for this session must not turn the background load into a selection.
    if ui.desired_database_session.borrow().as_deref() == Some(key.as_str()) {
        *ui.desired_database_session.borrow_mut() = ui
            .current_profile
            .borrow()
            .as_ref()
            .map(profile_session_key);
    }
    let request = Uuid::new_v4().to_string();
    ui.pending_database_opens.borrow_mut().insert(key.clone());
    ui.connect_requests
        .borrow_mut()
        .insert(key, request.clone());
    let sender = ui.sender.clone();
    let profile = profile.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn(async move {
        let _guard = guard;
        let result = source.connect_database(&profile.database).await;
        let _ = sender.send(Event::BackgroundConnected(request, profile, result));
    });
}

/// Loads what an open connection should show and does not have yet.
pub(super) fn load_profile(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    if !is_profile_connected(ui, &profile.id) {
        return;
    }
    let session = session_profile(ui, profile);
    let postgres = matches!(profile.kind, DatabaseKind::PostgreSql);
    let known = if postgres {
        !databases(ui, profile).is_empty()
    } else {
        catalog(ui, profile).is_some()
    };
    let mut root = profile.clone();
    root.database.clear();
    if known || is_loading(ui, &root) {
        return;
    }
    let Some(pool) = profile_pool(ui, profile) else {
        return;
    };
    if postgres {
        load_databases(ui, &session, pool);
    } else {
        load_catalog(ui, &session, pool);
    }
}

/// Reads the names of all databases of a PostgreSQL server.
pub(super) fn load_databases(ui: &Rc<Ui>, profile: &ConnectionProfile, pool: DbPool) {
    {
        let mut state = ui.catalog_tree.borrow_mut();
        state.errors.remove(&root_key(profile));
        state.loading.insert(root_key(profile));
    }
    let profile = profile.clone();
    let sender = ui.sender.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn(async move {
        let _guard = guard;
        let result = pool.postgres_databases().await;
        let key = profile_session_key(&profile);
        let result = report_lost(&pool, &sender, &key, result).await;
        let _ = sender.send(Event::ServerDatabases(profile, result));
    });
}

/// Reads again everything the tree shows, for example after a schema change.
pub(super) fn reload(ui: &Rc<Ui>) {
    let current = ui.current_profile.borrow().as_ref().map(catalog_key);
    let mut sessions: Vec<_> = ui
        .sessions
        .borrow()
        .iter()
        .filter(|(key, _)| !ui.broken_sessions.borrow().contains(*key))
        .map(|(_, session)| session.clone())
        .collect();
    sessions.sort_by_key(|(profile, _)| profile_session_key(profile));
    let mut done: HashSet<String> = current.into_iter().collect();
    for (profile, pool) in sessions {
        let postgres = matches!(profile.kind, DatabaseKind::PostgreSql);
        if postgres && done.insert(format!("databases:{}", profile.id)) {
            load_databases(ui, &profile, pool.clone());
        }
        if (!postgres || !profile.database.is_empty()) && done.insert(catalog_key(&profile)) {
            load_catalog(ui, &profile, pool);
        }
    }
    show_table_catalog(ui);
}

/// A MySQL database opened from the server tree keeps listing the saved scope.
pub(super) fn scope(ui: &Ui, profile: &ConnectionProfile) -> ConnectionProfile {
    let mut scope = profile.clone();
    if !matches!(profile.kind, DatabaseKind::PostgreSql)
        && let Some(saved) = ui
            .store
            .borrow()
            .as_ref()
            .and_then(|store| store.profiles.iter().find(|p| p.id == profile.id))
    {
        scope.database = saved.database.clone();
    }
    scope
}

fn load_catalog(ui: &Rc<Ui>, profile: &ConnectionProfile, pool: DbPool) {
    let request = begin_request(ui, profile);
    let key = profile_session_key(profile);
    let include_system = show_system_schemas(ui);
    let scope = scope(ui, profile);
    let sender = ui.sender.clone();
    let guard = ui.activity.start();
    ui.runtime.spawn(async move {
        let _guard = guard;
        let result = pool.list_tables_with_system(&scope, include_system).await;
        let result = report_lost(&pool, &sender, &key, result).await;
        let _ = sender.send(Event::CatalogLoaded(request, result));
    });
}

pub(super) fn connected(
    ui: &Rc<Ui>,
    request: &str,
    profile: ConnectionProfile,
    result: Result<DbPool, String>,
) {
    let key = profile_session_key(&profile);
    if ui.connect_requests.borrow().get(&key).map(String::as_str) != Some(request) {
        return;
    }
    ui.connect_requests.borrow_mut().remove(&key);
    ui.pending_database_opens.borrow_mut().remove(&key);
    attach(ui, profile, result);
}

/// Registers a pool for its tree node. The session is selected only if the
/// user asked for it while it was connecting.
pub(super) fn attach(ui: &Rc<Ui>, profile: ConnectionProfile, result: Result<DbPool, String>) {
    let key = profile_session_key(&profile);
    let wanted = ui.desired_database_session.borrow().as_deref() == Some(key.as_str());
    match result {
        Ok(pool) => {
            {
                let mut state = ui.catalog_tree.borrow_mut();
                state.background.insert(key.clone());
                state.loading.insert(key.clone());
            }
            ui.sessions
                .borrow_mut()
                .insert(key.clone(), (profile.clone(), pool.clone()));
            if wanted {
                select_session(ui, &key);
            } else {
                load_catalog(ui, &profile, pool);
            }
        }
        Err(error) => {
            if wanted {
                show_error_dialog(ui, "Ошибка подключения", &error);
            }
            failed(ui, &profile, error);
        }
    }
}

/// The result of `connect_quietly` while another database is on screen: only the
/// tree changes, drafts wait for the first selection.
pub(super) fn attach_quietly(
    ui: &Rc<Ui>,
    profile: ConnectionProfile,
    result: Result<DbPool, String>,
) {
    let pool = match result {
        Ok(pool) => pool,
        Err(error) => {
            ui.profile_status
                .borrow_mut()
                .insert(profile.id.clone(), ProfileStatus::Error(error.clone()));
            ui.status.set_text(&error);
            refresh_profiles(ui);
            failed(ui, &profile, error);
            return;
        }
    };
    let key = profile_session_key(&profile);
    ui.profile_status
        .borrow_mut()
        .insert(profile.id.clone(), ProfileStatus::Connected);
    ui.sessions
        .borrow_mut()
        .insert(key.clone(), (profile.clone(), pool.clone()));
    ui.catalog_tree.borrow_mut().background.insert(key.clone());
    selected(ui, &profile);
    detect_server_icon(ui, key, pool.clone());
    ui.status.set_text(&format!("Подключено: {}", profile.name));
    let postgres = matches!(profile.kind, DatabaseKind::PostgreSql);
    if postgres {
        load_databases(ui, &profile, pool.clone());
    }
    if !postgres || !profile.database.is_empty() {
        load_catalog(ui, &profile, pool);
    }
    refresh_profiles(ui);
    prepare(ui, &profile);
}

/// A catalog that is not (or no longer) on the main screen.
pub(super) fn finished(ui: &Rc<Ui>, request: CatalogRequest, result: Result<TableCatalog, String>) {
    let profile = request.profile;
    let open = if matches!(profile.kind, DatabaseKind::PostgreSql) {
        ui.sessions
            .borrow()
            .contains_key(&profile_session_key(&profile))
    } else {
        is_profile_connected(ui, &profile.id)
    };
    if ui
        .catalog_tree
        .borrow()
        .requests
        .get(&catalog_key(&profile))
        != Some(&request.id)
        || !open
    {
        return;
    }
    match result {
        Ok(catalog) => {
            quick_switcher::catalog_loaded(ui, &profile, &catalog);
            loaded(ui, &profile, catalog);
        }
        Err(error) => failed(ui, &profile, error),
    }
}

pub(super) fn failed(ui: &Rc<Ui>, profile: &ConnectionProfile, error: String) {
    let key = catalog_key(profile);
    {
        let mut state = ui.catalog_tree.borrow_mut();
        state.loading.remove(&key);
        state.errors.insert(key, error);
    }
    render(ui);
}

/// Loads again the expanded nodes that failed while the connection was down.
pub(super) fn retry_failed(ui: &Rc<Ui>, profile_id: &str) {
    let Some(profile) = profiles(ui).into_iter().find(|p| p.id == profile_id) else {
        return;
    };
    if matches!(profile.kind, DatabaseKind::PostgreSql) {
        for target in databases(ui, &profile) {
            if error(ui, &target).is_some() && is_expanded(ui, &profile_session_key(&target)) {
                load_database(ui, &target);
            }
        }
    }
    load_profile(ui, &profile);
    retry_details(ui, &profile);
    render(ui);
}

/// Reads again the columns and other objects that failed while the connection was down.
fn retry_details(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    let targets = if matches!(profile.kind, DatabaseKind::PostgreSql) {
        databases(ui, profile)
    } else {
        vec![session_profile(ui, profile)]
    };
    for target in targets {
        let session = profile_session_key(&target);
        if !ui.sessions.borrow().contains_key(&session)
            || ui.broken_sessions.borrow().contains(&session)
        {
            continue;
        }
        let owner = catalog_key(&target);
        let failed: Vec<_> = ui
            .catalog_tree
            .borrow()
            .details
            .iter()
            .filter(|(node, detail)| node.owner == owner && detail.error.is_some())
            .map(|(node, _)| node.clone())
            .collect();
        for node in failed {
            load_details(ui, &target, node, true);
        }
    }
}

fn root_key(profile: &ConnectionProfile) -> String {
    let mut root = profile.clone();
    root.database.clear();
    profile_session_key(&root)
}

/// Opens the path to a database that comes on screen, unless the user closed it.
pub(super) fn prepare(ui: &Rc<Ui>, profile: &ConnectionProfile) {
    {
        let mut state = ui.catalog_tree.borrow_mut();
        state.expanded.entry(profile_key(profile)).or_insert(true);
        if matches!(profile.kind, DatabaseKind::PostgreSql) && !profile.database.is_empty() {
            state
                .databases
                .entry(root_key(profile))
                .or_insert_with(|| vec![profile.database.clone()]);
            state
                .expanded
                .entry(profile_session_key(profile))
                .or_insert(true);
        }
    }
    render(ui);
}

pub(super) fn databases_loaded(
    ui: &Rc<Ui>,
    profile: &ConnectionProfile,
    mut databases: Vec<String>,
) {
    if !profile.database.is_empty() && !databases.contains(&profile.database) {
        databases.insert(0, profile.database.clone());
    }
    quick_switcher::databases_loaded(ui, profile, &databases);
    {
        let mut state = ui.catalog_tree.borrow_mut();
        state.loading.remove(&root_key(profile));
        state.errors.remove(&root_key(profile));
        state.databases.insert(root_key(profile), databases);
    }
    render(ui);
}

/// The list was read for the tree only, so an error stays in its row.
pub(super) fn server_databases(
    ui: &Rc<Ui>,
    profile: &ConnectionProfile,
    result: Result<Vec<String>, String>,
) {
    if !is_profile_connected(ui, &profile.id) {
        return;
    }
    match result {
        Ok(databases) => databases_loaded(ui, profile, databases),
        Err(error) => {
            let mut root = profile.clone();
            root.database.clear();
            ui.status
                .set_text(&format!("Список баз не загружен: {error}"));
            failed(ui, &root, error);
        }
    }
}

pub(super) fn loaded(ui: &Rc<Ui>, profile: &ConnectionProfile, catalog: TableCatalog) {
    if matches!(profile.kind, DatabaseKind::PostgreSql) {
        namespace_ui::schemas_loaded(ui, profile, catalog.schemas.clone());
    }
    {
        let key = catalog_key(profile);
        let mut state = ui.catalog_tree.borrow_mut();
        state.loading.remove(&key);
        state.errors.remove(&key);
        state.catalogs.insert(key, Rc::new(catalog));
    }
    refresh_details(ui, profile);
    render(ui);
}

/// The session is already removed from `ui.sessions`.
pub(super) fn forget(ui: &Ui, profile: &ConnectionProfile) {
    let connected = is_profile_connected(ui, &profile.id);
    let session = profile_session_key(profile);
    if !connected {
        cancel_opens(ui, &profile.id);
    }
    let mut state = ui.catalog_tree.borrow_mut();
    state.background.remove(&session);
    let mut gone = Vec::new();
    if matches!(profile.kind, DatabaseKind::PostgreSql) {
        gone.push(session);
    }
    if !connected {
        gone.push(root_key(profile));
        gone.push(profile_key(profile));
        state.databases.remove(&root_key(profile));
        state.last_session.remove(&profile.id);
    }
    for key in gone {
        state.catalogs.remove(&key);
        state.expanded.remove(&key);
        state.loading.remove(&key);
        state.errors.remove(&key);
        state.schema_expanded.retain(|(owner, _), _| *owner != key);
        state.groups.retain(|(owner, _, _), _| *owner != key);
        state.columns_open.retain(|node| node.owner != key);
        state.details.retain(|node, _| node.owner != key);
    }
}

/// A pool of this profile able to open `profile.database`, a live one if possible.
pub(super) fn profile_pool(ui: &Ui, profile: &ConnectionProfile) -> Option<DbPool> {
    let sessions = ui.sessions.borrow();
    let broken = ui.broken_sessions.borrow();
    let mut pools: Vec<_> = sessions
        .iter()
        .filter(|(_, (candidate, _))| candidate.id == profile.id)
        .collect();
    pools.sort_by_key(|(key, _)| (broken.contains(*key), (*key).clone()));
    pools.first().map(|(_, (_, pool))| pool.clone())
}

pub(super) fn render(ui: &Rc<Ui>) {
    tree_view::render(ui);
}

#[cfg(test)]
pub(super) fn has_object(ui: &Ui, schema: &str, name: &str) -> bool {
    ui.catalog_tree.borrow().catalogs.values().any(|catalog| {
        catalog
            .objects
            .iter()
            .any(|object| object.schema == schema && (name.is_empty() || object.name == name))
    })
}
