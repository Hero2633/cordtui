"""Offline failure paths, including a real contract assertion against a broken schema."""
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import check


class CompatibilityTests(unittest.TestCase):
    def test_only_fixed_api_receives_read_only_credentials(self):
        with mock.patch.object(check, "API_TOKEN", "placeholder"), \
                mock.patch.object(check.subprocess, "run") as run:
            check.fetch(check.API + "/releases/latest")
            args = run.call_args.args[0]
            self.assertNotIn("--location", args)
            self.assertNotIn("placeholder", " ".join(args))
            self.assertIn(b"placeholder", run.call_args.kwargs["input"])
            for url in (check.API + "-other/releases/latest",
                        "https://github.com/concord-net/concord/releases/download/v1/archive",
                        "https://raw.githubusercontent.com/concord-net/concord/example/schema/api.json"):
                check.fetch(url)
                self.assertEqual(run.call_args.kwargs["input"], b"")
                self.assertIn("--location", run.call_args.args[0])

    def test_release_filter_and_pinned_annotated_tag(self):
        sha = "b" * 40
        release = dict(tag_name="v0.1.1+10", target_commitish=sha, assets=[],
                       draft=False, prerelease=False)
        for change in (dict(draft=True), dict(prerelease=True), dict(tag_name="v0.1.1-beta"),
                       dict(tag_name="nightly"), dict(tag_name="main")):
            with mock.patch.object(check, "fetch", return_value=json.dumps(release | change)):
                with self.assertRaises(ValueError):
                    check.latest()
        with mock.patch.object(check, "fetch", side_effect=[
                json.dumps(release),
                json.dumps(dict(object=dict(type="tag", sha="a" * 40))),
                json.dumps(dict(object=dict(type="commit", sha=sha)))]) as fetch:
            self.assertEqual(check.latest(), ("v0.1.1+10", sha, set()))
            self.assertIn("v0.1.1%2B10", fetch.call_args_list[1].args[0])

    def test_network_error_is_not_incompatibility_or_reused_success(self):
        with tempfile.TemporaryDirectory() as temp:
            previous = Path(temp) / "previous.json"
            previous.write_text('{"status":"verified"}')
            new = Path(temp) / "next.json"
            with mock.patch.object(check, "fetch", side_effect=TimeoutError), \
                 mock.patch.object(sys, "argv", ["test", "--bin-dir", temp, "--report", str(new)]), \
                 contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(check.main(), 1)
            self.assertEqual(json.loads(new.read_bytes())["status"], "check_failed")
            self.assertEqual(previous.read_text(), '{"status":"verified"}')

    def test_wrong_platform_missing_and_duplicate_hashes_never_pass(self):
        for manifest in ("", "a" * 64 + "  kernel-arm\n", "xyz  kernel\n",
                         ("b" * 64 + "  kernel\n") * 2):
            with self.assertRaises(ValueError):
                check.entry(manifest, "kernel")

    def test_contract_regression_and_baseline_are_distinct(self):
        original = check.BASELINE.read_bytes()
        schema = json.loads(original)
        schema["methods"] = [m for m in schema["methods"] if m["name"] != "core.hello"]
        real_run = subprocess.run

        def quiet(*args, **kwargs):
            return real_run(*args, **kwargs, capture_output=True)

        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(check, "latest", return_value=("v0.1.1+3", "a" * 40, set())), \
                mock.patch.object(check, "binary", return_value=(None, {})), \
                mock.patch.object(check, "fetch", return_value=json.dumps(schema).encode()), \
                mock.patch.object(check, "exercise") as runtime, \
                mock.patch.object(check.subprocess, "run", side_effect=quiet):
            report = {"arch": "x86_64", "status": "check_failed"}
            check.assess(report, Path(temp), None)
            self.assertEqual(report["status"], "incompatible")
            self.assertEqual(report["absent_methods"], 1)
            runtime.assert_not_called()
        self.assertEqual(original, check.BASELINE.read_bytes())


if __name__ == "__main__":
    unittest.main()
