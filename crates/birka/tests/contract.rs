//! The committed JSON Schemas in `docs/contract/` must match the CLI output types.
//! `cargo xtask schema` regenerates them, and `cargo xtask ci` checks that they
//! only grow relative to the Git base.

use std::{env, error::Error, fs, path::Path};

use birka::{ErrorResponse, Response};
use schemars::{JsonSchema, generate::SchemaSettings};

fn schema<T: JsonSchema>() -> serde_json::Result<String> {
    let mut settings = SchemaSettings::draft2020_12().for_serialize();
    // Private Rust type names should not become part of the published wire contract.
    settings.inline_subschemas = true;
    let schema = settings.into_generator().into_root_schema_for::<T>();
    Ok(serde_json::to_string_pretty(&schema)? + "\n")
}

#[test]
fn committed_schemas_match_the_cli_output_types() -> Result<(), Box<dyn Error>> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contract");
    let update = env::var_os("BIRKA_UPDATE_CONTRACT").is_some();
    for (name, contents) in [
        ("response.schema.json", schema::<Response>()?),
        ("error.schema.json", schema::<ErrorResponse>()?),
    ] {
        let path = dir.join(name);
        if update {
            fs::create_dir_all(&dir)?;
            fs::write(&path, contents)?;
        } else {
            assert!(
                fs::read_to_string(&path).is_ok_and(|committed| committed == contents),
                "docs/contract/{name} differs from the CLI types. Run cargo xtask schema."
            );
        }
    }
    Ok(())
}
