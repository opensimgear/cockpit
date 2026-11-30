//! Immutable artifact selection for the native approval dialog. Preparation
//! performs read-only acquisition; it never creates or replaces a cache file.
use super::*;

#[derive(Clone)]
pub(crate) struct FirmwareApproval {
    board: String,
    version: String,
    digest: String,
    published: Option<Asset>,
}

impl FirmwareApproval {
    pub(crate) fn validate_installed(&self, installed: &[String]) -> Result<(),String> {
        reject_downgrade(installed,&self.version)
    }
    pub(crate) fn preview(&self) -> Value {
        json!({"profile":self.board,"version":self.version,"digest":self.digest,
            "source":source(self.published.is_none())})
    }
    pub(crate) fn summary(&self) -> String {
        format!("{} firmware {} ({})\n{}", self.board, self.version,
            source(self.published.is_none()), self.digest)
    }
}

fn checksum(bytes: &[u8]) -> String { format!("sha256:{:x}", Sha256::digest(bytes)) }

fn embedded_identity(board: &str, version: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(b"osg-built-in-firmware\0");
    hash.update(board.as_bytes()); hash.update([0]);
    hash.update(version.as_bytes()); hash.update([0]);
    for segment in embedded(board) {
        hash.update(segment.offset.to_le_bytes());
        hash.update((segment.bytes.len() as u64).to_le_bytes());
        hash.update(segment.bytes);
    }
    format!("sha256:{:x}", hash.finalize())
}

fn download(asset: &Asset, deadline: Instant) -> Result<Vec<u8>, String> {
    let bytes = request(&asset.url, asset.size, deadline)?;
    if bytes.len() != asset.size {
        return Err(format!("Firmware download size differs from the release asset {}.", asset.name));
    }
    if asset.digest.as_ref().is_some_and(|digest| *digest != checksum(&bytes)) {
        return Err("Firmware archive checksum differs from its published identity.".into());
    }
    Ok(bytes)
}

impl Resolver {
    pub(crate) fn approval_preview(&self, board: &str, installed: &[String]) -> Result<FirmwareApproval, String> {
        let target = target(board)?;
        if self.development {
            let version = local_version(board).filter(|_|!embedded(board).is_empty())
                .ok_or("Build and stage local development firmware for this board first.")?;
            reject_downgrade(installed, version)?;
            osg_companion_serial::validate_firmware_for(target, embedded(board))?;
            return Ok(FirmwareApproval { board:board.into(), version:version.into(),
                digest:embedded_identity(board,version), published:None });
        }
        let _operation = self.operation.try_lock()
            .map_err(|_|"Another firmware check or download is running. Wait for it to finish and retry.")?;
        let deadline = Instant::now() + REQUEST_BUDGET;
        // Use an observed descriptor when available. With no prior explicit
        // check, obtain one locally without mutating ordinary status metadata.
        let observed = {
            let state = self.state.lock().unwrap_or_else(|p|p.into_inner());
            if let Some(error) = &state.error { return Err(error.clone()); }
            state.release.clone()
        };
        let release = match observed { Some(release) => release, None => release_catalog(deadline)? };
        reject_downgrade(installed, &release.version)?;
        let asset = release.assets.get(board).ok_or("The latest firmware release has no asset for this board.")?.clone();
        let digest = if let Some(digest) = &asset.digest { digest.clone() } else {
            let bytes = download(&asset,deadline)?;
            validate_archive(&bytes,board,&release.version)?;
            checksum(&bytes)
        };
        Ok(FirmwareApproval { board:board.into(), version:release.version, digest, published:Some(asset) })
    }

    pub(crate) fn load_approved(&self, plan: &FirmwareApproval, installed: &[String]) -> Result<Vec<OwnedFirmwareSegment>, String> {
        plan.validate_installed(installed)?;
        if self.development != plan.published.is_none() {
            return Err("Firmware source changed after preview. Request approval again.".into());
        }
        if let Some(asset) = &plan.published {
            let _operation = self.operation.try_lock()
                .map_err(|_|"Another firmware check or download is running. Wait for it to finish and retry.")?;
            let deadline = Instant::now() + REQUEST_BUDGET;
            // Recheck selection, but never substitute a newly published release
            // or a changed asset for the version shown by the desktop prompt.
            let release = release_catalog(deadline)?;
            validate_release(plan, &release)?;
            let bytes = download(asset,deadline)?;
            return approved_archive(plan,&bytes);
        }
        if local_version(&plan.board) != Some(plan.version.as_str())
            || embedded_identity(&plan.board,&plan.version) != plan.digest {
            return Err("Built-in firmware changed after preview. Request approval again.".into());
        }
        self.load(Path::new(""), &plan.board, installed)
    }
}

fn validate_release(plan: &FirmwareApproval, release: &Release) -> Result<(),String> {
    if release.version != plan.version || release.assets.get(&plan.board) != plan.published.as_ref() {
        return Err("Published firmware selection changed after preview. Request approval again.".into());
    }
    Ok(())
}

fn approved_archive(plan: &FirmwareApproval, bytes: &[u8]) -> Result<Vec<OwnedFirmwareSegment>,String> {
    if checksum(bytes) != plan.digest {
        return Err("Firmware bytes changed after preview. Request approval again.".into());
    }
    validate_archive(bytes,&plan.board,&plan.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> FirmwareApproval {
        FirmwareApproval { board:"sunton-3248s035r".into(),version:"1.2.3".into(),digest:checksum(b"approved"),
            published:Some(Asset{name:"approved.zip".into(),url:"https://github.com/opensimgear/cockpit/releases/download/esp32-companion-v1.2.3/approved.zip".into(),size:8,digest:None}) }
    }

    #[test]
    fn selection_revalidation_never_substitutes_a_new_version_or_asset() {
        let plan=plan();
        let mut release=Release{version:plan.version.clone(),assets:BTreeMap::from([(plan.board.clone(),plan.published.clone().unwrap())])};
        assert!(validate_release(&plan,&release).is_ok());
        release.version="1.2.4".into();assert!(validate_release(&plan,&release).is_err());
        release.version=plan.version.clone();release.assets.get_mut(&plan.board).unwrap().size+=1;
        assert!(validate_release(&plan,&release).is_err());
    }

    #[test]
    fn preview_exposes_identity_without_urls_or_firmware_bytes() {
        let plan=plan();let preview=plan.preview();
        assert_eq!(preview["version"],"1.2.3");assert_eq!(preview["source"],"github-release");
        assert_eq!(preview["digest"],checksum(b"approved"));
        assert!(!preview.to_string().contains("https://"));
        assert!(plan.summary().contains(&plan.digest));
    }

    #[test]
    fn stale_built_in_identity_and_source_are_rejected_before_acquisition() {
        let resolver=Resolver::default();
        let mut plan=plan();
        plan.published=if resolver.development{Some(plan.published.unwrap())}else{None};
        assert!(resolver.load_approved(&plan,&[]).unwrap_err().contains("source changed"));
        if resolver.development {
            plan.published=None;
            assert!(resolver.load_approved(&plan,&[]).unwrap_err().contains("Built-in firmware changed"));
        }
    }

    #[test]
    fn approved_archive_requires_the_exact_bytes_board_and_version() {
        let mut plan=plan();
        let bytes=super::super::tests::archive(&plan.board,|_,_|{});
        plan.digest=checksum(&bytes);
        assert_eq!(approved_archive(&plan,&bytes).unwrap().len(),3);
        let mut changed=bytes.clone();changed[0]^=1;
        assert!(approved_archive(&plan,&changed).unwrap_err().contains("changed after preview"));
        plan.version="1.2.4".into();assert!(approved_archive(&plan,&bytes).is_err());
        plan.version="1.2.3".into();plan.board="waveshare-lcd7-s3".into();
        assert!(approved_archive(&plan,&bytes).is_err());
    }

    #[test]
    fn a_newer_installed_version_is_rejected_before_any_network_acquisition() {
        let resolver=Resolver{development:false,..Resolver::default()};
        assert!(resolver.load_approved(&plan(),&["1.2.4".into()]).unwrap_err().contains("Refusing to downgrade"));
    }
}
