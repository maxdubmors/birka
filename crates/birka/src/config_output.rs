use std::{
    fmt::Display,
    io::{self, Write},
};

use birka::{Response, terminal_text};
use birka_core::{
    Result,
    config::{Config, Setting},
};

pub(super) fn inspect(json: bool) -> Result<Response> {
    let config = Config::load()?;
    if let Err(mut error) = config.validate() {
        if json {
            error
                .data
                .insert("config".into(), serde_json::to_value(&config)?);
        } else {
            write_config(&mut io::stderr().lock(), &config)?;
            // The full report already displayed this diagnostic.
            error.data.remove("detail");
        }
        return Err(error);
    }
    Ok(Response::Config(Box::new(config)))
}

fn line(out: &mut impl Write, value: impl Display) -> io::Result<()> {
    writeln!(
        out,
        "{}",
        terminal_text(value.to_string().as_bytes(), false)
    )
}

fn setting(out: &mut impl Write, name: &str, setting: &Setting<impl Display>) -> io::Result<()> {
    line(
        out,
        format_args!("{name} = {} ({})", setting.value, setting.source),
    )
}

pub(super) fn write_config(out: &mut impl Write, config: &Config) -> io::Result<()> {
    line(
        out,
        format_args!(
            "Directory: {} ({})",
            config.directory, config.directory_source
        ),
    )?;
    writeln!(out, "Files:")?;
    for file in &config.files {
        line(out, format_args!("  {file}"))?;
    }
    setting(out, "serve.port", &config.serve.port)?;
    let fallback = &config.actor.fallback;
    line(
        out,
        format_args!(
            "actor.fallback = {} ({})",
            fallback.value.as_deref().unwrap_or("<unset>"),
            fallback.source
        ),
    )?;
    for root in &config.root {
        writeln!(out, "[[root]]")?;
        setting(out, "  marker", &root.marker)?;
        setting(out, "  repo", &root.repo)?;
    }
    for session in &config.actor.session {
        writeln!(out, "[[actor.session]]")?;
        setting(out, "  env", &session.env)?;
        setting(out, "  prefix", &session.prefix)?;
    }
    if !config.errors.is_empty() {
        writeln!(out, "Errors:")?;
        for error in &config.errors {
            line(out, error)?;
        }
    }
    Ok(())
}
