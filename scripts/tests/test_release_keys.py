#!/usr/bin/env python3
"""Tests for scripts/release_keys.py and the release workflow's signing-key checks."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import release_keys  # noqa: E402

RELEASE_YML = ROOT / ".github" / "workflows" / "release.yml"
REAL_VERIFY_RS = ROOT / "engine" / "crates" / "launcher" / "src" / "updater" / "verify.rs"
RELEASE_KEY = "RWSU6VwSxGL/41MXdM0wyfsbKc4ALZEvFhSExZ4vhLTKTKdFZGAEHiTr"
SPARE_KEY = "RWReYprukd9qQ5gpE+OeDOXBN+Msuo9upLToR0F33PXcAo7ibjz17NPf"


def verify_rs_text(*keys: str, commented: tuple[str, ...] = ()) -> str:
    lines = [f'    "{k}",' for k in keys] + [f'    // "{k}",' for k in commented]
    return (
        "/// Keys.\npub const EMBEDDED_SIGNING_PUBKEYS: &[&str] = &[\n"
        + "\n".join(lines)
        + "\n];\n\npub fn other() {}\n"
    )


def workflow_step_script(name: str) -> str:
    """The run: block of the release.yml step called `name`, dedented."""
    lines = RELEASE_YML.read_text(encoding="utf-8").splitlines()
    for i, ln in enumerate(lines):
        if ln.strip() == f"- name: {name}":
            step_indent = len(ln) - len(ln.lstrip())
            break
    else:
        raise AssertionError(f"release.yml has no step named {name!r}")
    j = i + 1
    while not lines[j].strip().startswith("run: |"):
        if lines[j].strip().startswith("- name:"):
            raise AssertionError(f"step {name!r} has no run block")
        j += 1
    run_indent = len(lines[j]) - len(lines[j].lstrip())
    body = []
    for ln in lines[j + 1 :]:
        if ln.strip() and len(ln) - len(ln.lstrip()) <= max(run_indent, step_indent):
            break
        body.append(ln)
    return textwrap.dedent("\n".join(body)) + "\n"


class TestReleaseKeys(unittest.TestCase):
    def test_real_verify_rs_embeds_release_key_then_spare(self) -> None:
        keys = release_keys.read_pubkeys(REAL_VERIFY_RS)
        release_keys.require_keys(keys)
        self.assertEqual(keys, [RELEASE_KEY, SPARE_KEY])
        # Key IDs must match docs/release-signing.md.
        self.assertEqual(release_keys.key_id(keys[0]), "E3FF62C4125CE994")
        self.assertEqual(release_keys.key_id(keys[1]), "436ADF91EE9A625E")
        doc = (ROOT / "docs" / "release-signing.md").read_text(encoding="utf-8")
        for k in keys:
            self.assertIn(release_keys.key_id(k), doc)

    def test_too_few_keys_or_commented_keys_fail(self) -> None:
        for text in (
            "pub const EMBEDDED_SIGNING_PUBKEYS: &[&str] = &[];\n",
            verify_rs_text(RELEASE_KEY),
            verify_rs_text(RELEASE_KEY, commented=(SPARE_KEY,)),
        ):
            keys = release_keys.parse_pubkeys(text)
            with self.assertRaisesRegex(RuntimeError, "need at least 2"):
                release_keys.require_keys(keys)
        with self.assertRaisesRegex(RuntimeError, "twice"):
            release_keys.require_keys([RELEASE_KEY, RELEASE_KEY])

    def test_malformed_key_or_missing_const_fails(self) -> None:
        with self.assertRaisesRegex(RuntimeError, "not found"):
            release_keys.parse_pubkeys("pub const OTHER: &[&str] = &[];\n")
        with self.assertRaisesRegex(RuntimeError, "not a minisign|not base64"):
            release_keys.parse_pubkeys(verify_rs_text(RELEASE_KEY, "RWnotakey"))

    def test_cli_check_and_key(self) -> None:
        with tempfile.TemporaryDirectory() as tmp_str:
            vrs = Path(tmp_str) / "verify.rs"
            vrs.write_text(verify_rs_text(RELEASE_KEY), encoding="utf-8")
            res = subprocess.run(
                [sys.executable, "-I", str(SCRIPTS_DIR / "release_keys.py"), "check", "--verify-rs", str(vrs)],
                capture_output=True, text=True,
            )
            self.assertEqual(res.returncode, 1, res.stdout)
            vrs.write_text(verify_rs_text(RELEASE_KEY, SPARE_KEY), encoding="utf-8")
            res = subprocess.run(
                [sys.executable, "-I", str(SCRIPTS_DIR / "release_keys.py"), "key", "--index", "0", "--verify-rs", str(vrs)],
                capture_output=True, text=True, check=True,
            )
            self.assertEqual(res.stdout.strip(), RELEASE_KEY)


class TestReleaseWorkflowKeyChecks(unittest.TestCase):
    def test_verify_job_requires_two_embedded_keys(self) -> None:
        text = RELEASE_YML.read_text(encoding="utf-8")
        verify_job = text.split("\n  build-linux:", 1)[0]
        self.assertIn("scripts/release_keys.py check --min 2", verify_job)

    def test_publish_verifies_signature_after_signing_without_the_secret(self) -> None:
        text = RELEASE_YML.read_text(encoding="utf-8")
        publish = text.split("\n  publish:", 1)[1]
        sign_at = publish.index("- name: Sign SHA256SUMS.txt")
        verify_at = publish.index("- name: Verify the signature with the launcher's release key")
        upload_at = publish.index("- name: Publish draft GitHub Release")
        self.assertLess(sign_at, verify_at)
        self.assertLess(verify_at, upload_at)
        # Only the sign step sees the secret.
        self.assertEqual(text.count("secrets.MINISIGN_SECRET_KEY"), 1)
        step = workflow_step_script("Verify the signature with the launcher's release key (fail closed)")
        self.assertNotIn("$MINISIGN_SECRET_KEY", step)
        self.assertNotIn("minisign.key", step)

    @unittest.skipIf(os.name == "nt" or shutil.which("bash") is None, "needs bash")
    def test_verify_step_script_accepts_only_the_release_key_and_tag(self) -> None:
        script = workflow_step_script("Verify the signature with the launcher's release key (fail closed)")
        fake_minisign = textwrap.dedent(
            """\
            #!/bin/sh
            # Fake minisign -V: verifies iff -P is SIGNED_WITH; prints the trusted comment for -Q.
            key=""
            while [ $# -gt 0 ]; do
              case "$1" in -P) key="$2"; shift 2;; *) shift;; esac
            done
            [ "$key" = "$SIGNED_WITH" ] || { echo "Signature verification failed" >&2; exit 1; }
            printf 'timestamp:1\\tfile:SHA256SUMS.txt\\ttag:%s\\n' "$SIGNED_TAG"
            """
        )
        cases = [
            (RELEASE_KEY, "v0.2.0", 0),
            (SPARE_KEY, "v0.2.0", 1),  # secret holds a key other than the release key
            ("RWQotherkeyotherkeyotherkeyotherkeyotherkeyother", "v0.2.0", 1),
            (RELEASE_KEY, "v0.1.0", 1),  # signature binds another tag
        ]
        with tempfile.TemporaryDirectory() as tmp_str:
            tmp = Path(tmp_str)
            (tmp / "dist").mkdir()
            (tmp / "bin").mkdir()
            shutil.copytree(SCRIPTS_DIR, tmp / "scripts", ignore=shutil.ignore_patterns("__pycache__", "tests"))
            vrs = tmp / "engine" / "crates" / "launcher" / "src" / "updater" / "verify.rs"
            vrs.parent.mkdir(parents=True)
            shutil.copyfile(REAL_VERIFY_RS, vrs)
            ms = tmp / "bin" / "minisign"
            ms.write_text(fake_minisign, encoding="utf-8")
            ms.chmod(0o755)
            for signed_with, signed_tag, want in cases:
                with self.subTest(signed_with=signed_with[:12], signed_tag=signed_tag):
                    env = dict(os.environ)
                    env.update(
                        PATH=f"{tmp / 'bin'}{os.pathsep}{env.get('PATH', '')}",
                        RELEASE_TAG="v0.2.0",
                        SIGNED_WITH=signed_with,
                        SIGNED_TAG=signed_tag,
                    )
                    res = subprocess.run(
                        ["bash", "-e", "-c", script], cwd=tmp / "dist", env=env,
                        capture_output=True, text=True,
                    )
                    self.assertEqual(res.returncode != 0, bool(want), res.stdout + res.stderr)

    def test_secret_error_text_names_the_environment_secret_setup(self) -> None:
        text = RELEASE_YML.read_text(encoding="utf-8")
        self.assertRegex(text, r"environment secret of the 'release' environment")
        self.assertIn("v* tags", text)
        doc = (ROOT / "docs" / "release-signing.md").read_text(encoding="utf-8")
        self.assertRegex(doc, r"(?i)no repository[- ]level")


class TestThirdPartyNoticeConfig(unittest.TestCase):
    def test_about_accepts_font_licences_and_fails_on_unmet(self) -> None:
        toml = (ROOT / "engine" / "about.toml").read_text(encoding="utf-8")
        for lic in ("OFL-1.1", "Ubuntu-font-1.0"):
            self.assertIn(f'"{lic}"', toml)
        gen = RELEASE_YML.read_text(encoding="utf-8").split("cargo about generate", 1)[1].split("test -s", 1)[0]
        self.assertIn("--fail", gen)

    def test_about_template_never_html_escapes(self) -> None:
        hbs = (ROOT / "engine" / "about.hbs").read_text(encoding="utf-8")
        # Every value substitution uses triple braces; only helpers and count stay double.
        doubles = re.findall(r"(?<!\{)\{\{(?!\{)\s*([^#/}][^}]*?)\s*\}\}(?!\})", hbs)
        self.assertEqual([d for d in doubles if d != "count"], [])
        self.assertIn("&(quot|lt|gt|#x27|#39);", RELEASE_YML.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
