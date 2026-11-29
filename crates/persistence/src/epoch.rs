//! A restore changes the database incarnation even when revisions match.
use super::*;
pub(crate) fn read(connection: &Connection) -> Result<String, String> {
    let value: String = connection
        .query_row(
            "SELECT epoch FROM incarnation WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .map_err(|error| {
            // This fixed query exposes missing schema/rows or malformed cells.
            // Lock contention and storage failures retain their operational
            // diagnostics, so callers never mistake a retry for schema damage.
            let incompatible = matches!(
                &error,
                rusqlite::Error::QueryReturnedNoRows
                    | rusqlite::Error::InvalidColumnType(..)
                    | rusqlite::Error::FromSqlConversionFailure(..)
                    | rusqlite::Error::Utf8Error(..)
                    | rusqlite::Error::SqlInputError { .. }
            ) || error.sqlite_error_code() == Some(rusqlite::ErrorCode::Unknown);
            if incompatible {
                "SQLite layout differs from this development build. Start with a fresh database."
                    .to_string()
            } else {
                failure(error)
            }
        })?;
    if value.len() != 32
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("Invalid database incarnation. Preserve the database for inspection.".into());
    }
    Ok(value)
}

#[cfg(test)]
mod tests;
