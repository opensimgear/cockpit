use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};
use uuid::Uuid;

const FILE_NAME: &str = "chatgpt-host-id";
const ID_LENGTH: usize = 36;

pub(super) async fn load() -> Result<Uuid, String> {
    let path = crate::config_paths::try_config_path()?.with_file_name(FILE_NAME);
    tokio::task::spawn_blocking(move || load_or_create(&path))
        .await
        .map_err(|_| "The ChatGPT host identity worker stopped.".to_owned())?
        .map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => {
                "Cockpit could not validate the saved ChatGPT host identity.".into()
            }
            _ => "Cockpit could not access its local ChatGPT host identity.".into(),
        })
}

fn load_or_create(path: &Path) -> io::Result<Uuid> {
    match read(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        existing => return existing,
    }
    let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(directory)?;
    let id = Uuid::new_v4();
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(id.to_string().as_bytes())?;
    temporary.as_file().sync_all()?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(id),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => read(path),
        Err(error) => Err(error.error),
    }
}

fn read(path: &Path) -> io::Result<Uuid> {
    let mut bytes = Vec::with_capacity(ID_LENGTH + 1);
    File::open(path)?
        .take((ID_LENGTH + 1) as u64)
        .read_to_end(&mut bytes)?;
    Uuid::try_parse_ascii(&bytes)
        .ok()
        .filter(|id| {
            id.get_version() == Some(uuid::Version::Random)
                && id.get_variant() == uuid::Variant::RFC4122
                && id.to_string().as_bytes() == bytes
        })
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_first_reads_converge_on_one_persisted_host() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("runtime").join(FILE_NAME);
        let barrier = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        load_or_create(&path).unwrap()
                    })
                })
                .collect();
            let persisted: Vec<_> = workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect();
            let expected = read(&path).unwrap();
            assert!(persisted.into_iter().all(|id| id == expected));
            assert_eq!(load_or_create(&path).unwrap(), expected);
        });
        assert_ne!(
            load_or_create(&path).unwrap(),
            load_or_create(&directory.path().join(FILE_NAME)).unwrap()
        );
    }

    #[test]
    fn malformed_host_is_rejected_without_replacing_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(FILE_NAME);
        for invalid in ["".to_owned(), "f".repeat(500), Uuid::nil().to_string()] {
            fs::write(&path, &invalid).unwrap();
            assert_eq!(
                load_or_create(&path).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        }
    }
}
