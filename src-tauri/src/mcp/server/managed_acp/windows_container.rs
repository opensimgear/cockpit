//! Private AppContainer identity and access grants for staged ACP files.
use std::{
    ffi::{OsStr, c_void},
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, LocalFree},
    Security::{
        ACL,
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, EXPLICIT_ACCESS_W, GRANT_ACCESS,
            GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetEntriesInAclW,
            SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
        },
        CopySid, DACL_SECURITY_INFORMATION, FreeSid, GetLengthSid, GetSecurityDescriptorSacl,
        IsValidSid,
        Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile},
        LABEL_SECURITY_INFORMATION, NO_INHERITANCE, PSID, SECURITY_CAPABILITIES,
        SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    },
    Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE,
    },
};

fn failure(action: &str, code: u32) -> String {
    format!("Cockpit could not {action} for the ACP container (Windows error {code}).")
}

fn last_failure(action: &str) -> String {
    failure(
        action,
        std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or_default() as u32,
    )
}

fn wide(text: &OsStr) -> Result<Vec<u16>, String> {
    let mut value: Vec<_> = text.encode_wide().collect();
    if value.contains(&0) {
        return Err("The ACP container path contains an embedded null character.".into());
    }
    value.push(0);
    Ok(value)
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // GetNamedSecurityInfo, SetEntriesInAcl, and the SDDL converter each
        // return LocalAlloc storage, exclusively owned by this guard.
        unsafe { LocalFree(self.0) };
    }
}

struct AllocatedSid(PSID);

impl Drop for AllocatedSid {
    fn drop(&mut self) {
        unsafe { FreeSid(self.0) };
    }
}

pub(super) struct Container {
    name: Vec<u16>,
    // Keep an aligned, immutable SID copy. This ordinary owned storage can
    // cross async worker boundaries without transferring a raw allocation.
    sid: Vec<usize>,
}

impl Container {
    pub(super) fn new() -> Result<Self, String> {
        let name = wide(OsStr::new(&format!(
            "OpenSimGear.ACP.{}",
            uuid::Uuid::new_v4().simple()
        )))?;
        let display = wide(OsStr::new("OpenSimGear ACP session"))?;
        let description = wide(OsStr::new("Temporary offline ACP session"))?;
        let mut allocated = ptr::null_mut();
        let result = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                display.as_ptr(),
                description.as_ptr(),
                ptr::null(),
                0,
                &mut allocated,
            )
        };
        if result < 0 {
            return Err(failure("create a private profile", result as u32));
        }
        let allocated = AllocatedSid(allocated);
        let mut container = Self {
            name,
            sid: Vec::new(),
        };
        if allocated.0.is_null() || unsafe { IsValidSid(allocated.0) } == 0 {
            return Err("Windows returned an invalid ACP container identity.".into());
        }
        let bytes = unsafe { GetLengthSid(allocated.0) };
        if bytes == 0 {
            return Err(last_failure("measure the package identity"));
        }
        container
            .sid
            .resize((bytes as usize).div_ceil(size_of::<usize>()), 0);
        if unsafe { CopySid(bytes, container.sid.as_mut_ptr().cast(), allocated.0) } == 0 {
            return Err(last_failure("retain the package identity"));
        }
        Ok(container)
    }

    fn sid(&self) -> PSID {
        self.sid.as_ptr().cast_mut().cast()
    }

    pub(super) fn capabilities(&self) -> SECURITY_CAPABILITIES {
        SECURITY_CAPABILITIES {
            AppContainerSid: self.sid(),
            Capabilities: ptr::null_mut(),
            CapabilityCount: 0,
            Reserved: 0,
        }
    }

    pub(super) fn grant_read(&self, path: &Path, directory: bool) -> Result<(), String> {
        self.grant(path, directory, FILE_GENERIC_READ | FILE_GENERIC_EXECUTE)
    }

    pub(super) fn grant_workspace(&self, path: &Path) -> Result<(), String> {
        self.grant(
            path,
            true,
            FILE_GENERIC_READ
                | FILE_GENERIC_WRITE
                | FILE_GENERIC_EXECUTE
                | DELETE
                | FILE_DELETE_CHILD,
        )?;
        let path = checked_path(path, true)?;
        let label = wide(OsStr::new("S:(ML;OICI;NW;;;LW)"))?;
        let mut descriptor = ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                label.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(last_failure("construct the workspace integrity label"));
        }
        let descriptor = LocalAllocation(descriptor);
        let mut present = 0;
        let mut defaulted = 0;
        let mut label_acl = ptr::null_mut();
        if unsafe {
            GetSecurityDescriptorSacl(descriptor.0, &mut present, &mut label_acl, &mut defaulted)
        } == 0
            || present == 0
            || label_acl.is_null()
        {
            return Err(last_failure("read the workspace integrity label"));
        }
        let status = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
                label_acl,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(failure("label the session workspace", status));
        }
        Ok(())
    }

    fn grant(&self, path: &Path, directory: bool, access: u32) -> Result<(), String> {
        let path = checked_path(path, directory)?;
        let mut existing: *mut ACL = ptr::null_mut();
        let mut descriptor = ptr::null_mut();
        let status = unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut existing,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(failure("read staged file permissions", status));
        }
        let _descriptor = LocalAllocation(descriptor);
        if existing.is_null() {
            return Err("The staged ACP path must have an explicit access control list.".into());
        }
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: access,
            grfAccessMode: GRANT_ACCESS,
            grfInheritance: if directory {
                SUB_CONTAINERS_AND_OBJECTS_INHERIT
            } else {
                NO_INHERITANCE
            },
            Trustee: TRUSTEE_W {
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: self.sid().cast(),
                ..Default::default()
            },
        };
        let mut merged = ptr::null_mut();
        let status = unsafe { SetEntriesInAclW(1, &entry, existing, &mut merged) };
        if status != ERROR_SUCCESS {
            return Err(failure("merge staged file permissions", status));
        }
        let merged = LocalAllocation(merged.cast());
        // Only the DACL changes. Existing owner/group information and ACEs
        // survive the package-SID grant.
        let status = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                merged.0.cast(),
                ptr::null(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(failure("grant staged file permissions", status));
        }
        Ok(())
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // The launcher retains this profile until its process has been reaped.
        unsafe { DeleteAppContainerProfile(self.name.as_ptr()) };
    }
}

fn checked_path(path: &Path, directory: bool) -> Result<Vec<u16>, String> {
    if !path.is_absolute() {
        return Err("The staged ACP path must be absolute.".into());
    }
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| "Cockpit could not inspect the staged ACP path.")?;
    if metadata.is_dir() != directory
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err("The staged ACP path has an unexpected file type.".into());
    }
    wide(path.as_os_str())
}
