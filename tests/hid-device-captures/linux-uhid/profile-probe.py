"""Prepare only a disposable Linux source copy for the private evdev fixture."""
from pathlib import Path
import platform
import sys


def prepare(directory: Path) -> None:
    root = directory.resolve(strict=True)
    if platform.system() != "Linux" or ".research" not in root.parts:
        raise ValueError("Use a scratch source copy under .research inside the Linux build VM")
    if (root / ".git").exists() or root == Path(__file__).resolve().parents[3]:
        raise ValueError("Use an exported copy, separate from the maintained checkout")
    path = (root / "src-tauri/src/gateways.rs").resolve(strict=True)
    if not path.is_relative_to(root) or path.stat().st_nlink != 1:
        raise ValueError("The scratch copy must own the gateway source")
    source = path.read_text()
    normal = '''        let controllers = Arc::new(osg_controller_input::ControllerService::new(
            native.then(|| crate::config_paths::config_path().with_file_name("controllers.json")),
            native,
        ));'''
    probe = '''        let controllers = Arc::new(if native {
            assert!(cfg!(all(debug_assertions, target_os = "linux")));
            assert_eq!(std::env::var("OSG_MCP_TEST_PROFILE_CONTROLLER").as_deref(), Ok("1"));
            assert_eq!(std::fs::read_to_string("/etc/hostname").unwrap().trim(), "lima-osghid");
            osg_controller_input::ControllerService::qualification_probe()
        } else {
            osg_controller_input::ControllerService::new(None, false)
        });'''
    if source.count(normal) != 1:
        raise ValueError("Expected one unmodified desktop controller constructor")
    path.write_text(source.replace(normal, probe))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Pass the path to one disposable source copy")
    prepare(Path(sys.argv[1]))
