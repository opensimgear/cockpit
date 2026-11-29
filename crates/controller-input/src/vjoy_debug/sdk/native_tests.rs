use super::*;
use std::cell::Cell;

#[test]
fn qualified_artifacts_are_pinned_before_loading_and_exports_are_checked() {
    unsafe {
        let directory = tempfile::tempdir().unwrap();
        let dll = directory.path().join("sdk.dll");
        let driver = directory.path().join("driver.sys");
        std::fs::write(&dll, b"authored SDK").unwrap();
        std::fs::write(&driver, b"authored driver").unwrap();
        let dll_hash = format!("{:x}", Sha256::digest(b"authored SDK"));
        let driver_hash = format!("{:x}", Sha256::digest(b"authored driver"));
        let loaded = Cell::new(false);
        let load = |_| {
            loaded.set(true);
            1usize as _
        };
        let resolve = |_, name: &[u8]| super::super::tests::symbol(name);
        assert!(Api::open_with(&dll, &driver, (DLL_HASH, &driver_hash), load, resolve).is_err());
        assert!(!loaded.get());
        assert!(Api::open_with(&dll, &driver, (&dll_hash, DRIVER_HASH), load, resolve).is_err());
        assert!(!loaded.get());
        let fixture =
            Api::open_with(&dll, &driver, (&dll_hash, &driver_hash), load, resolve).unwrap();
        assert!(loaded.get());
        assert!(fixture.check().is_ok());
        assert!(std::fs::write(&dll, b"replacement").is_err());
        assert!(std::fs::remove_file(&driver).is_err());
        drop(fixture);
        std::fs::write(&dll, b"authored SDK").unwrap();
        let failure = Api::open_with(
            &dll,
            &driver,
            (&dll_hash, &driver_hash),
            |_| std::ptr::null_mut(),
            resolve,
        )
        .err()
        .unwrap();
        assert!(failure.contains("Cannot load qualified vJoy DLL"));
        let failure = Api::open_with(&dll, &driver, (&dll_hash, &driver_hash), load, |_, _| {
            Err("missing export".into())
        })
        .err()
        .unwrap();
        assert_eq!(failure, "missing export");
        unsafe extern "C" fn disabled() -> i32 {
            0
        }
        let failure = Api::open_with(
            &dll,
            &driver,
            (&dll_hash, &driver_hash),
            load,
            |module, name| {
                if name == b"vJoyEnabled\0" {
                    Ok((disabled as *const ()).cast())
                } else {
                    resolve(module, name)
                }
            },
        )
        .err()
        .unwrap();
        assert!(failure.contains("disabled"));
    }
}
