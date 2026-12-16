//! Read-only schema introspection.

use crate::error::Result;
use crate::session::Database;

use super::info::*;

/// Reads a live database schema as [`SchemaInfo`].
///
/// Schema changes go through Split-YAML and reviewed migrations; this type
/// never defines schema.
pub struct SchemaManager<'db> {
    db: &'db Database,
}

impl<'db> SchemaManager<'db> {
    /// Create a schema reader for the given database.
    pub fn new(db: &'db Database) -> Self {
        Self { db }
    }

    /// Read the existing schema from the database and return it as [`SchemaInfo`].
    ///
    /// Exports the schema as TypeQL text and parses it. When the export
    /// fails, its error is returned.
    ///
    /// # Example
    ///
    /// This example is ignored because schema introspection requires a live
    /// TypeDB service.
    ///
    /// ```ignore
    /// let live = SchemaManager::new(&db).introspect().await?;
    /// println!("{} entity types", live.entities.len());
    /// ```
    #[tracing::instrument(skip(self))]
    pub async fn introspect(&self) -> Result<SchemaInfo> {
        Ok(SchemaInfo::from_typeql(&self.db.schema_text().await?)?)
    }
}
