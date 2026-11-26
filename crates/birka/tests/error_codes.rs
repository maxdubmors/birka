use std::{collections::BTreeMap, error::Error};

use birka_core::ErrorCode;

#[test]
fn every_json_code_and_exit_status_agrees_with_adr_0006() -> Result<(), Box<dyn Error>> {
    let adr = include_str!("../../../docs/adr/0006-cli-contract.md");
    let mut documented = BTreeMap::new();
    let (_, table) = adr
        .split_once("| Exit | `error.code` |\n")
        .ok_or("missing ADR error table")?;
    for row in table
        .lines()
        .skip(1)
        .take_while(|line| line.starts_with('|'))
    {
        let mut cells = row.split('|').skip(1).map(str::trim);
        let status = cells.next().ok_or("missing exit status")?;
        let code = cells.next().ok_or("missing error code")?.trim_matches('`');
        assert!(
            documented
                .insert(status.parse::<u8>()?, serde_json::Value::from(code))
                .is_none(),
            "duplicate exit {status}"
        );
    }

    let mut actual = BTreeMap::new();
    for &code in ErrorCode::ALL {
        actual.insert(code as u8, serde_json::to_value(code)?);
    }
    assert_eq!(actual, documented);
    Ok(())
}
