# Changelog

Notable user-facing changes are recorded here. The project uses
[Semantic Versioning](https://semver.org/); pre-1.0 behavior may change.

## [Unreleased]

### Added

- Initial public source distribution of the 0.1.0 development codebase.
- PostgreSQL/MySQL/MariaDB browsing, SQL sessions and staged editing.
- Encrypted portable connection storage and keyring/gopass integrations.
- Streaming table CSV export, mapped CSV import and native backup/restore.
- Keyboard command palette, shortcut reference and themed native UI.
- Community documentation, contribution/security policies and local validation commands.
- Object search in the connection tree, named table views and a task menu with
  progress and cancellation.
- SQL completion from catalog metadata, local SQL formatting and estimated query
  plans for PostgreSQL, MySQL and MariaDB.
- Related rows by foreign key, table structure comparison and Markdown reports.
- SSH, SOCKS5 and HTTP CONNECT routes for PostgreSQL and MySQL/MariaDB profiles.
- Quick switcher (`Ctrl+P`) for open tabs, connections, and the databases and
  tables loaded since start. Enter in the connection search opens the first result.
- One tree for all connections with their state, a filter for open ones and one
  search over connections and loaded objects.
- Object groups with counters, table columns, foreign tables, materialized views,
  functions, procedures, sequences and types in the tree.
- Application logo and name in the header above the connection tree.
- Colored icons per object type and an icon color setting.
- The storage key can be kept in a private file on this computer to start without
  a password prompt.
- Export and import of selected connections in a file with its own password.
- Expanding a closed connection connects it without leaving the current database;
  the tree separates databases and highlights the active one.

### Changed

- The tree replaces the left icon rail and the separate connection page.
  Expanding a database no longer opens a tab or changes the active database.
- Improved layouts for smaller windows, tab management, connection forms and
  filter controls.
- Expanded cell previews and previews of pending table edits. Table browsing
  uses cursor pagination for supported primary-key orders.
- Table CSV exports use distinct suggested filenames for shown rows and all rows.
- `Ctrl+Tab` and `Ctrl+Shift+Tab` switch tabs of all connections in recently used
  order. `Ctrl+PageUp` and `Ctrl+PageDown` still follow the tab order in a group.

### Fixed

- Resizing the sidebar in a narrow window preserves space for the table controls.

No release tag or prebuilt package has been published as part of the initial
repository setup. See Git history for subsequent development changes.
