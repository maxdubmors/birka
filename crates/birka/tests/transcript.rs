use std::{env, error::Error, path::Path};

use birka_testkit::Sandbox;

#[test]
fn cli_transcript() -> Result<(), Box<dyn Error>> {
    // Markdown steps inherit trycmd's environment. Run the driver itself inside
    // the sandbox so every step gets the same clean environment and directory.
    const CHILD: &str = "isolated-trycmd-driver";
    if env::args_os().any(|arg| arg == CHILD) {
        trycmd::TestCases::new()
            .register_bin("birka", Path::new(env!("CARGO_BIN_EXE_birka")))
            .case(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/cmd/issues.md"))
            .run();
    } else {
        let sandbox = Sandbox::new()?;
        let output = sandbox.run(sandbox.command(env::current_exe()?).args([
            "--exact",
            "cli_transcript",
            CHILD,
            "--nocapture",
        ]))?;
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}
