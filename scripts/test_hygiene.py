"""Check test sources for fixed waits and ignored Rust tests without a tracking Issue."""

import doctest
import os
import re
import sys
from pathlib import Path


WEB_SUFFIXES = {".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs"}

# Consume comments and literals as whole tokens. A check starts in code, and
# may consume its own string argument (the ignore reason or shell program).
COMMENTS = r"//[^\n]*|/\*[\s\S]*?\*/"
STRING = r'"(?:\\[\s\S]|[^"\\])*"'
RUST = re.compile(
    rf'{COMMENTS}|{STRING}|(?:br|r)(?P<hashes>#*)".*?"(?P=hashes)|'
    r"(?P<ignore>#\s*\[\s*(?:cfg_attr\s*\([^]]*?,\s*)?ignore\b"
    r'(?:\s*=\s*"(?P<reason>[^"]*)")?)|'
    r"(?P<wait>\b(?:sleep|sleep_until|park_timeout)\s*\("
    r'|(?:\bCommand\s*::\s*new|\.\s*command)\s*\(\s*"(?:/bin/)?sleep"\s*\))',
    re.DOTALL,
)
WEB = re.compile(
    rf"{COMMENTS}|{STRING}|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|"
    r"(?P<wait>\b(?:waitForTimeout|sleep|sleepSync|setTimeout|setInterval)\s*\()",
    re.DOTALL,
)
QUARANTINE = re.compile(r"\bquarantine: birka#[1-9][0-9]*\b")
SHELL_SLEEP = re.compile(r"""\bsleep[ \t]+(?=[.\d'"$])""")
WAIT_MESSAGE = "wait for an event instead of a fixed delay"


def violations(path: Path, source: str):
    r"""
    >>> def lines(path, source):
    ...     return [line for line, _ in violations(Path(path), source)]
    >>> lines("src/lib.rs", '#[ignore]\n#[ignore = "later"]\n#[ignore = "quarantine: birka#23"]\n#[ignore = "quarantine: #23"]')
    [1, 2, 4]
    >>> lines("src/lib.rs", '#[cfg_attr(target_os = "linux", ignore)]\n#[ignore = "quarantine: birka#0"]')
    [1, 2]
    >>> lines("tests/a.rs", 'thread::sleep(Duration::ZERO);\ntokio::time::sleep_until(end).await;')
    [1, 2]
    >>> lines("web/tests/ui.ts", 'await page.waitForTimeout(50);\nawait new Promise(r => setTimeout(r, 50))')
    [1, 2]
    >>> lines("tests/cmd/a.md", "$ sh -c 'sleep 0.1; birka list'")
    [1]
    >>> lines("web/tests/ui.ts", 'await expect(page.locator("h1")).toBeVisible({ timeout: 5000 });')
    []
    >>> lines("tests/cmd/a.md", "$ sh -c 'sleep .1; birka list'")
    [1]
    >>> lines("src/lib.rs", '#[test] fn waits() { Command::new("sleep").arg("1"); }')
    [1]
    >>> lines("web/tests/x.spec.tsx", '// page.waitForTimeout(50)\nawait Bun.sleep(50)')
    [2]
    >>> lines("src/lib.rs", '// #[ignore]\n/* thread::sleep(t); */\nassert_eq!(example(), "#[ignore]");')
    []
    """
    if path.suffix == ".rs":
        pattern = RUST
    elif path.suffix in WEB_SUFFIXES:
        pattern = WEB
    else:
        for number, line in enumerate(source.splitlines(), 1):
            command = line.lstrip()
            if path.suffix == ".md" and not command.startswith(("$ ", "> ")):
                continue
            if not command.startswith("#") and SHELL_SLEEP.search(command):
                yield number, WAIT_MESSAGE
        return

    for match in pattern.finditer(source):
        if match["wait"]:
            yield source.count("\n", 0, match.start()) + 1, WAIT_MESSAGE
        elif pattern is RUST and match["ignore"] and not QUARANTINE.search(match["reason"] or ""):
            yield source.count("\n", 0, match.start()) + 1, 'use #[ignore = "quarantine: birka#N"]'


def diagnostics(directory):
    """
    >>> from tempfile import TemporaryDirectory
    >>> with TemporaryDirectory() as tmp:
    ...     tests = Path(tmp, "tests")
    ...     tests.mkdir()
    ...     expected = {".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts"}
    ...     for ext in expected:
    ...         _ = (tests / ("ui.spec" + ext)).write_text("await page.waitForTimeout(30)")
    ...     _ = (Path(tmp) / "app.ts").write_text("setInterval(refresh, 5000)")
    ...     assert {p.suffix for p, _, _ in diagnostics(tmp)} == expected
    """
    for root, dirs, files in os.walk(directory):
        # The same scan works in an unpacked checkout without Git metadata.
        dirs[:] = [
            d for d in dirs if not d.startswith(".")
            and d not in {"target", "node_modules", "web-dist", "test-results"}
        ]
        for name in files:
            path = Path(root, name)
            if path.suffix in {".rs", ".sh"} or (
                "tests" in path.parts and path.suffix in WEB_SUFFIXES | {".md"}
            ):
                for line, message in violations(path, path.read_text(encoding="utf-8")):
                    yield path, line, message


if __name__ == "__main__":
    passed = doctest.testmod().failed == 0
    for file, line, message in diagnostics("."):
        print(f"{file}:{line}: {message}", file=sys.stderr)
        passed = False
    sys.exit(0 if passed else 1)
