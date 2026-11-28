"""Release checks that must fail closed before they can update an install channel."""

import copy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
TARGETS = ["aarch64-apple-darwin", "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]
# Fields consumed from `dist plan -o json` and the merged dist 0.33.0 manifest.
PLAN = {
    "releases": [{"app_name": "birka", "app_version": "0.1.10"}],
    "ci": {"github": {"artifacts_matrix": {"include": [{"targets": [t]} for t in TARGETS]}}},
}


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / "dist-manifest.json").write_text(json.dumps(PLAN))

    def cli(self, name, body):
        path = self.root / name
        path.write_text("#!/usr/bin/env bash\nset -eu\n" + body)
        path.chmod(0o755)

    def script(self, name, *args, **env):
        return subprocess.run(
            ["bash", SCRIPTS / name, *args], cwd=self.root, capture_output=True, text=True,
            env={**os.environ, "PATH": f"{self.root}:{os.environ['PATH']}", **env},
        )

    def test_only_an_exact_stable_tag_can_publish(self):
        self.cli("dist", "cat dist-manifest.json")
        for ref, success, publish in [
            ("refs/heads/v0.1.10", True, False),
            ("refs/tags/release-test-1", True, False),
            ("refs/tags/v0.1.10", True, True),
            ("refs/tags/v0.1.1", False, False),
        ]:
            with self.subTest(ref=ref):
                result = self.script("plan-release.sh", GITHUB_REF=ref)
                self.assertEqual(result.returncode == 0, success, result.stderr)
                self.assertEqual("publish=true" in result.stdout.splitlines(), publish)

    def test_each_native_target_is_required(self):
        self.cli("dist", "cat dist-manifest.json")
        for missing in TARGETS:
            plan = copy.deepcopy(PLAN)
            plan["ci"]["github"]["artifacts_matrix"]["include"] = [
                {"targets": [target]} for target in TARGETS if target != missing
            ]
            (self.root / "dist-manifest.json").write_text(json.dumps(plan))
            result = self.script("plan-release.sh", GITHUB_REF="refs/tags/v0.1.10")
            self.assertNotEqual(result.returncode, 0, missing)
            self.assertNotIn("publish=true", result.stdout)

    def test_nightly_blocker_and_channel_order(self):
        # gh applies the actual --jq expression to the API page. An unavailable API
        # exits with an error, just as it does during an authenticated read.
        self.cli("gh", r"""
case "$3" in
    *issues\?*) page=issues ;;
    *releases\?*) page=releases ;;
    *) exit 2 ;;
esac
exec jq -r "${!#}" "$page.json"
""")
        releases = [{"tag_name": "v0.1.10", "draft": False, "prerelease": False}]
        (self.root / "releases.json").write_text(json.dumps(releases))
        issue = {"number": 7, "title": "nightly red"}
        for issues, tag, output in [
            ([issue], "v0.1.11", None),
            ([{**issue, "pull_request": {}}], "v0.1.11", "latest=true"),
            ([{**issue, "title": "investigate nightly red"}], "v0.1.10", "latest=true"),
            ([], "v0.1.9", "latest=false"),
        ]:
            with self.subTest(issues=issues, tag=tag):
                (self.root / "issues.json").write_text(json.dumps(issues))
                result = self.script("check-release-channel.sh", GITHUB_REF_NAME=tag)
                if output is None:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("#7", result.stderr)
                else:
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(result.stdout.strip(), output)
        (self.root / "issues.json").unlink()
        result = self.script("check-release-channel.sh", GITHUB_REF_NAME="v0.1.11")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")

    def test_formula_pins_each_archives_own_digest(self):
        entries = []
        sums = []
        for target in TARGETS:
            archive = f"birka-{target}.tar.xz"
            data = target.encode()
            (self.root / archive).write_bytes(data)
            digest = hashlib.sha256(data).hexdigest()
            sums.append(f"{digest} *{archive}\n")
            (self.root / f"{archive}.sha256").write_text(sums[-1])
            entries.append((f'    url "https://example.org/{archive}"', f'    sha256 "{digest}"'))
        (self.root / "sha256.sum").write_text("".join(sums))
        for offset in (0, 1):
            digests = [digest for _, digest in entries]
            ordered = digests[offset:] + digests[:offset]
            formula = "\n".join(f"{url}\n{digest}" for (url, _), digest in zip(entries, ordered))
            (self.root / "birka.rb").write_text(formula)
            result = self.script("check-release-files.sh")
            self.assertEqual(result.returncode == 0, offset == 0, result.stderr)

    def test_aur_recipes_pin_the_crate_and_both_native_archives(self):
        version = "0.1.10"
        (self.root / "packaging").symlink_to(SCRIPTS.parent / "packaging")
        files = [
            ("birka", "sha256sums", f"package/birka-{version}.crate"),
            ("birka-bin", "sha256sums_x86_64", "distrib/birka-x86_64-unknown-linux-musl.tar.xz"),
            ("birka-bin", "sha256sums_aarch64", "distrib/birka-aarch64-unknown-linux-musl.tar.xz"),
        ]
        for _, _, filename in files:
            archive = self.root / "target" / filename
            archive.parent.mkdir(parents=True, exist_ok=True)
            archive.write_bytes(filename.encode())

        result = self.script("prepare-aur.sh", version)
        self.assertEqual(result.returncode, 0, result.stderr)
        for package, variable, filename in files:
            recipe = self.root / "target/aur" / package / "PKGBUILD"
            digest = subprocess.check_output(
                ["bash", "-c", 'source "$1"; field=$2; printf %s "${!field}"', "makepkg", recipe, variable],
                text=True,
            )
            self.assertEqual(digest, hashlib.sha256(filename.encode()).hexdigest(), variable)

    def test_crate_publication_resumes_from_the_verified_registry_checksums(self):
        version = "0.1.10"
        candidates = self.root / "target/candidates"
        candidates.mkdir(parents=True)
        (self.root / "target/package").mkdir()
        (self.root / "crates/birka").mkdir(parents=True)
        (self.root / "scripts").symlink_to(SCRIPTS)
        bundle = self.root / f"birka-{version}" / "web-dist"
        bundle.mkdir(parents=True)
        with tarfile.open(candidates / f"birka-{version}.crate", "w:gz") as archive:
            archive.add(bundle, arcname=f"birka-{version}/web-dist")
        (candidates / f"birka-core-{version}.crate").write_bytes(b"core archive")

        self.cli("cargo", """
case "$1" in
    package) cp target/candidates/*.crate target/package ;;
    publish) echo "$*" >> uploads ;;
    *) exit 2 ;;
esac
""")
        self.cli("curl", """
url=${!#}
index="${url##*/}.index"
while [[ $1 != -o ]]; do shift; done
if [[ -f $index ]]; then cp "$index" "$2"; printf 200; else printf 404; fi
""")
        self.cli("gh", """printf '[]' | jq -r "${!#}" """)

        uploads = self.root / "uploads"
        for published, expected in [
            ([], "publish --locked --allow-dirty -p birka-core -p birka\n"),
            (["birka-core"], "publish --locked --allow-dirty -p birka\n"),
            (["birka-core", "birka"], ""),
        ]:
            for name in published:
                checksum = hashlib.sha256((candidates / f"{name}-{version}.crate").read_bytes()).hexdigest()
                (self.root / f"{name}.index").write_text(json.dumps({"vers": version, "cksum": checksum}))
            uploads.write_text("")
            result = self.script("publish-crates.sh", version)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(uploads.read_text(), expected)

        (self.root / "birka-core.index").write_text(json.dumps({"vers": version, "cksum": "0" * 64}))
        result = self.script("publish-crates.sh", version)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(uploads.read_text(), "")


if __name__ == "__main__":
    unittest.main()
