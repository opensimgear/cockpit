"""Exercise portable ZIP staging without building or running an application."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import zipfile


@unittest.skipUnless(os.name == "nt" and shutil.which("pwsh"), "Native Windows PowerShell packaging")
class PortableWindowsRelease(unittest.TestCase):
    def test_only_portable_archive_contains_the_adjacent_database_marker(self):
        repository = Path(__file__).resolve().parents[1]
        scratch = repository / ".research/windows-package-tests"
        scratch.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch) as directory:
            root = Path(directory)
            for folder in ("scripts", "docs", "src-tauri/target/release/bundle/nsis"):
                (root / folder).mkdir(parents=True, exist_ok=True)
            shutil.copyfile(repository / "scripts/package-windows-release.ps1",
                            root / "scripts/package-windows-release.ps1")
            # The separately tested mapping stage owns signatures/dependencies.
            # This fixture only supplies its executable to the release wrapper.
            (root / "scripts/package-windows-mapping.ps1").write_text(
                "param($Executable, $OutputDirectory, $BuildKind)\n"
                "New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null\n"
                "Copy-Item -LiteralPath $Executable -Destination (Join-Path $OutputDirectory 'osg-cockpit.exe')\n")
            version = "0.1.0-alpha"
            for name in ("package.json", "src-tauri/tauri.conf.json"):
                (root / name).write_text(json.dumps({"version": version}))
            (root / "docs/windows-release-notes.md").write_text("Portable release fixture\n")
            build = root / "src-tauri/target/release"
            executable = b"Executable fixture, never run."
            installer = b"Installer fixture, never run."
            (build / "osg-cockpit.exe").write_bytes(executable)
            (build / "bundle/nsis/fixture-setup.exe").write_bytes(installer)
            environment = dict(os.environ)
            environment.pop("GITHUB_REF", None)
            environment.pop("GITHUB_REF_NAME", None)
            result = subprocess.run(
                [shutil.which("pwsh"), "-NoLogo", "-NoProfile", "-NonInteractive", "-File",
                 str(root / "scripts/package-windows-release.ps1")],
                cwd=root, env=environment, text=True, capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            artifacts = root / ".research/windows-release/artifacts"
            with zipfile.ZipFile(next(artifacts.glob("*-portable.zip"))) as archive:
                files = {name.replace("\\", "/"): name for name in archive.namelist()}
                prefix = "OpenSimGear-Cockpit/"
                self.assertIn(prefix + "cockpit.portable", files)
                self.assertEqual(archive.read(files[prefix + "osg-cockpit.exe"]), executable)
                self.assertFalse(any(name.endswith(".sqlite3") for name in files))
            self.assertEqual(next(artifacts.glob("*-setup.exe")).read_bytes(), installer)
            self.assertFalse((build / "cockpit.portable").exists(), "Installed build stays unmarked")
            self.assertFalse((build / "cockpit.sqlite3").exists())


if __name__ == "__main__":
    unittest.main()
