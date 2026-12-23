//! What the connection tree shows below a schema besides tables and views:
//! routines, sequences, types and the columns of a table.
use crate::database::{DbObject, DbPool, MAX_CATALOG_OBJECTS, db_error};
use crate::db_error::DbError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtraKind {
    Function,
    Procedure,
    Sequence,
    Type,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraObject {
    pub kind: ExtraKind,
    pub name: String,
    /// Arguments of a PostgreSQL routine, otherwise empty.
    pub arguments: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub primary_key: bool,
}

impl DbPool {
    /// Up to `MAX_CATALOG_OBJECTS + 1` names of each kind, so a cut list is visible.
    pub async fn list_extra_objects(&self, schema: &str) -> Result<Vec<ExtraObject>, DbError> {
        let limit = MAX_CATALOG_OBJECTS + 1;
        let rows: Vec<(String, String, String)> = match self {
            Self::PostgreSql(pool) => {
                // `prokind` appeared in PostgreSQL 11; through JSON it is NULL on older servers.
                let routines = |procedure: &str| {
                    format!(
                        "(SELECT '{procedure}'::text, p.proname::text, \
                                 pg_catalog.pg_get_function_identity_arguments(p.oid)::text \
                          FROM pg_catalog.pg_proc p \
                          JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace \
                          WHERE n.nspname = $1 \
                            AND (COALESCE(pg_catalog.to_jsonb(p)->>'prokind', 'f') = 'p') = ('{procedure}' = 'p') \
                          ORDER BY 2, 3 LIMIT {limit})"
                    )
                };
                // Sequences of identity columns and automatic array, row and multirange
                // types are details of other objects.
                sqlx::query_as(&format!(
                    "{} UNION ALL {} UNION ALL \
                     (SELECT 's'::text, c.relname::text, ''::text \
                      FROM pg_catalog.pg_class c \
                      JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                      WHERE n.nspname = $1 AND c.relkind = 'S' \
                        AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_depend d \
                            WHERE d.classid = 'pg_catalog.pg_class'::pg_catalog.regclass \
                              AND d.objid = c.oid AND d.deptype = 'i') \
                      ORDER BY 2 LIMIT {limit}) UNION ALL \
                     (SELECT 't'::text, t.typname::text, ''::text \
                      FROM pg_catalog.pg_type t \
                      JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
                      LEFT JOIN pg_catalog.pg_class c ON c.oid = t.typrelid \
                      WHERE n.nspname = $1 \
                        AND (t.typtype IN ('d', 'e', 'r') OR (t.typtype = 'c' AND c.relkind = 'c')) \
                      ORDER BY 2 LIMIT {limit})",
                    routines("f"),
                    routines("p"),
                ))
                .bind(schema)
                .fetch_all(pool)
                .await
            }
            Self::MySql(pool) => {
                let routines = |kind: &str, code: &str| {
                    format!(
                        "(SELECT '{code}', CAST(ROUTINE_NAME AS CHAR), '' \
                          FROM information_schema.ROUTINES \
                          WHERE ROUTINE_SCHEMA = ? AND ROUTINE_TYPE = '{kind}' \
                          ORDER BY 2 LIMIT {limit})"
                    )
                };
                // Only MariaDB has sequences; MySQL returns no rows for them.
                sqlx::query_as(&format!(
                    "{} UNION ALL {} UNION ALL \
                     (SELECT 's', CAST(TABLE_NAME AS CHAR), '' FROM information_schema.TABLES \
                      WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'SEQUENCE' ORDER BY 2 LIMIT {limit})",
                    routines("FUNCTION", "f"),
                    routines("PROCEDURE", "p"),
                ))
                .bind(schema)
                .bind(schema)
                .bind(schema)
                .fetch_all(pool)
                .await
            }
        }
        .map_err(|error| db_error(&error))?;
        Ok(rows
            .into_iter()
            .map(|(kind, name, arguments)| ExtraObject {
                kind: match kind.as_str() {
                    "f" => ExtraKind::Function,
                    "p" => ExtraKind::Procedure,
                    "s" => ExtraKind::Sequence,
                    _ => ExtraKind::Type,
                },
                name,
                arguments,
            })
            .collect())
    }

    /// All columns of a table, view, materialized view or foreign table.
    pub async fn list_columns(&self, object: &DbObject) -> Result<Vec<ColumnInfo>, DbError> {
        let rows: Vec<(String, String, bool)> = match self {
            Self::PostgreSql(pool) => {
                sqlx::query_as(
                    "SELECT a.attname::text, \
                            pg_catalog.format_type(a.atttypid, a.atttypmod)::text, \
                            EXISTS (SELECT 1 FROM pg_catalog.pg_index i \
                                    WHERE i.indrelid = c.oid AND i.indisprimary \
                                      AND a.attnum = ANY (i.indkey)) \
                     FROM pg_catalog.pg_attribute a \
                     JOIN pg_catalog.pg_class c ON c.oid = a.attrelid \
                     JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                     WHERE n.nspname = $1 AND c.relname = $2 \
                       AND a.attnum > 0 AND NOT a.attisdropped \
                     ORDER BY a.attnum",
                )
                .bind(&object.schema)
                .bind(&object.name)
                .fetch_all(pool)
                .await
            }
            Self::MySql(pool) => {
                sqlx::query_as(
                    "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), \
                            CAST(COLUMN_KEY AS CHAR) = 'PRI' \
                     FROM information_schema.COLUMNS \
                     WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? \
                     ORDER BY ORDINAL_POSITION",
                )
                .bind(&object.schema)
                .bind(&object.name)
                .fetch_all(pool)
                .await
            }
        }
        .map_err(|error| db_error(&error))?;
        Ok(rows
            .into_iter()
            .map(|(name, data_type, primary_key)| ColumnInfo {
                name,
                data_type,
                primary_key,
            })
            .collect())
    }
}
