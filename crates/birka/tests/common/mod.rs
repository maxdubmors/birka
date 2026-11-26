use std::{error::Error, ffi::OsString, process::Output, sync::LazyLock};

use serde_json::Value;

pub static BIRKA: LazyLock<OsString> =
    LazyLock::new(|| birka_testkit::binary(env!("CARGO_BIN_EXE_birka")));
pub type TestResult = Result<(), Box<dyn Error>>;

pub fn success(output: &Output) -> Result<Value, Box<dyn Error>> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    Ok(serde_json::from_slice(&output.stdout)?)
}

pub fn failure(output: &Output, status: i32, code: &str) -> Result<Value, Box<dyn Error>> {
    assert_eq!(output.status.code(), Some(status));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    let envelope: Value = serde_json::from_slice(&output.stderr)?;
    let error = envelope.get("error").ok_or("missing error")?;
    assert_eq!(text(error, "code")?, code);
    // The message is one sentence for the caller. Usage text belongs in the hint.
    let message = text(error, "message")?;
    assert!(
        !message.is_empty() && !message.contains('\n') && !message.starts_with("error:"),
        "message must be a single line without a prefix: {message:?}"
    );
    assert!(error.get("hint").is_some());
    assert!(error.get("data").is_some_and(Value::is_object));
    Ok(error.clone())
}

pub fn text<'a>(object: &'a Value, field: &str) -> Result<&'a str, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing text field {field} in {object}"))
}
