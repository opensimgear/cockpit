import importlib.util
from pathlib import Path
import tempfile
import unittest


spec = importlib.util.spec_from_file_location(
    'profiles_coverage', Path(__file__).with_name('profiles-coverage.py'))
coverage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(coverage)


class ProfilesCoverageTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.source = Path(temporary.name).resolve()

    def write(self, name, contents):
        path = self.source / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents, encoding='utf-8')
        return path

    def test_discovers_nested_modules_and_gates_included_code_with_its_owner(self):
        library = self.write('lib.rs', 'mod feature;\nfn start() {}')
        feature = self.write('feature.rs', 'mod status;\ninclude!("feature/fragment.rs");')
        status = self.write('feature/status.rs', 'fn status() {}')
        self.write('feature/fragment.rs', 'fn included() {}')
        self.write('feature/tests.rs', 'fn helper() {}')
        self.write('feature/tests/support.rs', 'fn helper() {}')
        self.write('feature_tests.rs', 'fn helper() {}')
        self.write('fixture.rs', '#[cfg(test)]\nfn fixture() {}')
        self.assertEqual(coverage.coverage_modules(self.source), sorted([library, feature, status]))

    def test_empty_source_set_cannot_pass(self):
        self.write('tests.rs', 'fn fixture() {}')
        with self.assertRaisesRegex(RuntimeError, 'No production profiles modules'):
            coverage.coverage_modules(self.source)

    def test_profiles_gate_includes_delivery_identity_and_persisted_evidence(self):
        source = Path(__file__).resolve().parents[1] / 'crates/profiles/src'
        modules = {path.relative_to(source).as_posix() for path in coverage.coverage_modules(source)}
        self.assertLessEqual({
            'copy_name.rs', 'desktop_blocks.rs', 'resources/preparation_identity.rs',
            'service/reset_evidence.rs',
        }, modules)


if __name__ == '__main__':
    unittest.main()
