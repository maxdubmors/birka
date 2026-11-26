//! Ratchet for ADR 0002: every schema change bumps `SCHEMA_VERSION`, ships a
//! migration and freezes the new schema as `fixtures/schema_v<N>.sql`.

use std::{error::Error, fs, path::Path};

use birka_core::Store;
use birka_testkit::Sandbox;
use rusqlite::Connection;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

fn fixtures() -> Result<Vec<(u32, String)>, Box<dyn Error>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(FIXTURES)? {
        let path = entry?.path();
        let Some(version) = path.file_name().and_then(|name| {
            name.to_str()?
                .strip_prefix("schema_v")?
                .strip_suffix(".sql")
        }) else {
            continue;
        };
        found.push((version.parse()?, fs::read_to_string(&path)?));
    }
    found.sort();
    Ok(found)
}

/// Objects as SQLite stores them, with whitespace collapsed: a migration may
/// format its DDL differently from `schema.sql`.
fn objects(db: &Path) -> Result<Vec<String>, Box<dyn Error>> {
    let conn = Connection::open(db)?;
    let mut stmt =
        conn.prepare("SELECT type, name, COALESCE(sql, '') FROM sqlite_schema ORDER BY name")?;
    let rows = stmt.query_map([], |row| {
        let sql: String = row.get(2)?;
        Ok(format!(
            "{} {}: {}",
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            sql.split_whitespace().collect::<Vec<_>>().join(" ")
        ))
    })?;
    let mut objects = rows.collect::<Result<Vec<_>, _>>()?;
    objects.push(format!(
        "user_version {}",
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))?
    ));
    Ok(objects)
}

#[test]
fn the_current_schema_is_frozen_under_its_own_version() -> Result<(), Box<dyn Error>> {
    let fixtures = fixtures()?;
    let (latest, sql) = fixtures.last().ok_or("no schema fixtures")?;
    assert_eq!(
        sql.as_str(),
        include_str!("../src/schema.sql"),
        "src/schema.sql differs from schema_v{latest}.sql: bump SCHEMA_VERSION, \
         add a migration and freeze the new schema as a fixture (ADR 0002)"
    );
    let sandbox = Sandbox::new()?;
    let fresh = sandbox.root().join("fresh");
    Store::open(&fresh)?;
    let conn = Connection::open(fresh.join("birka.db"))?;
    let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    assert_eq!(
        version, *latest,
        "SCHEMA_VERSION differs from the latest fixture"
    );
    // Only a migration of existing data needs a backup.
    assert!(!fresh.join("backups").exists());
    Ok(())
}

#[test]
fn every_previous_schema_migrates_to_the_current_one() -> Result<(), Box<dyn Error>> {
    let sandbox = Sandbox::new()?;
    let fresh = sandbox.root().join("fresh");
    Store::open(&fresh)?;
    let expected = objects(&fresh.join("birka.db"))?;
    let fixtures = fixtures()?;
    let (_, previous) = fixtures.split_last().ok_or("no schema fixtures")?;
    for (version, sql) in previous {
        let dir = sandbox.root().join(format!("v{version}"));
        fs::create_dir(&dir)?;
        let old = Connection::open(dir.join("birka.db"))?;
        old.execute_batch(sql)?;
        old.pragma_update(None, "user_version", version)?;
        drop(old);
        Store::open(&dir)?;
        assert_eq!(
            objects(&dir.join("birka.db"))?,
            expected,
            "migrating schema {version}"
        );
    }
    Ok(())
}
