"""Check Nx ownership of shared Rust crates and direct desktop dependencies."""
import json
from pathlib import Path
import subprocess
import unittest


ROOT = Path(__file__).resolve().parents[3]


def local_dependencies(manifest):
    # Cargo includes target-specific and development dependencies without building them.
    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--format-version', '1', '--offline', '--locked',
        '--no-deps', '--manifest-path', manifest,
    ], cwd=ROOT))
    package = next(item for item in metadata['packages'] if Path(item['manifest_path']) == manifest)
    return {Path(dep['path']).resolve() for dep in package['dependencies'] if dep.get('path')}


class NativeProjects(unittest.TestCase):
    def test_native_owners_and_direct_cargo_edges(self):
        manifests = sorted((ROOT / 'crates').glob('*/Cargo.toml'))
        self.assertTrue(manifests, 'Expected shared Cargo manifests')
        manifests.append(ROOT / 'src-tauri/Cargo.toml')
        projects = {}
        for manifest in manifests:
            path = manifest.with_name('project.json')
            self.assertTrue(path.is_file(), f'No Nx project owns {manifest.relative_to(ROOT)}')
            project = json.loads(path.read_text(encoding='utf-8'))
            self.assertIn('native', project.get('targets', {}), path)
            self.assertEqual(ROOT / project['root'], manifest.parent)
            projects[manifest.parent] = project

        for manifest in manifests:
            project = projects[manifest.parent]
            with self.subTest(project=project['name']):
                # Companion service uses a self dev-dependency for test-only features.
                dependencies = local_dependencies(manifest) - {manifest.parent}
                expected = {projects[path]['name'] for path in dependencies if path in projects}
                missing = expected.difference(project.get('implicitDependencies', []))
                self.assertFalse(missing, f"Missing direct Nx dependencies: {sorted(missing)}")


if __name__ == '__main__':
    unittest.main()
