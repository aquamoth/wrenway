//! A file only the core's own user may open, on Windows: what mode 0600 is on Unix.
//!
//! A file made on Windows takes the permissions of its directory, and `%LOCALAPPDATA%` may let other
//! accounts of the computer in (a sandbox's, a tool's). So the private key's file is given a
//! permission list of its own: the user the core runs as, and nobody else, not even through the
//! directory. It is set while the file is still empty, before the key is written to it.

use std::{fs::File, io, os::windows::io::AsRawHandle, ptr};

use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree},
    Security::{
        ACL,
        Authorization::{
            EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SET_ACCESS, SetEntriesInAclW, SetSecurityInfo,
            TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
        },
        DACL_SECURITY_INFORMATION, GetTokenInformation, NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{FILE_ALL_ACCESS, FILE_GENERIC_WRITE, WRITE_DAC},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// The access to open the file with, so that [`restrict`] may change its permissions: writing, and
/// changing who may open it (WRITE_DAC), which writing alone doesn't include.
pub(super) const WRITE_AND_SET_PERMISSIONS: u32 = FILE_GENERIC_WRITE | WRITE_DAC;

/// Lets only the core's own user open `file`, whatever its directory allows. The file must have
/// been opened with [`WRITE_AND_SET_PERMISSIONS`].
pub(super) fn restrict(file: &File) -> io::Result<()> {
    let user = current_user()?;
    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: user.sid().cast(),
        },
    };
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: `access` points at the user's SID, which `user` keeps alive for this call; the new list
    // is freed with LocalFree below, as SetEntriesInAclW asks.
    let made = unsafe { SetEntriesInAclW(1, &access, ptr::null(), &mut acl) };
    if made != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(made as i32));
    }
    // SAFETY: the handle is the open file's, and the list was just made. A protected list doesn't
    // take in what the directory allows.
    let set = unsafe {
        SetSecurityInfo(
            file.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        )
    };
    // SAFETY: made by SetEntriesInAclW above, and not used again.
    unsafe { LocalFree(acl.cast()) };
    if set != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(set as i32));
    }
    Ok(())
}

/// The user this process runs as: its token's TOKEN_USER, which holds the user's SID.
struct User {
    // u64s, so the TOKEN_USER at its start is aligned.
    buffer: Vec<u64>,
}

impl User {
    fn sid(&self) -> *mut core::ffi::c_void {
        // SAFETY: GetTokenInformation filled the buffer with a TOKEN_USER, whose SID points into it.
        unsafe { (*self.buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }
}

fn current_user() -> io::Result<User> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the current process's pseudo-handle, and a token handle closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut needed = 0u32;
    // SAFETY: asks only for the size: no buffer is written.
    unsafe { GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed) };
    let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
    // SAFETY: the buffer holds at least `needed` bytes.
    let read = unsafe { GetTokenInformation(token, TokenUser, buffer.as_mut_ptr().cast(), needed, &mut needed) };
    let error = io::Error::last_os_error();
    // SAFETY: opened above, and not used again.
    unsafe { CloseHandle(token) };
    if read == 0 {
        return Err(error);
    }
    Ok(User { buffer })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL_SIZE_INFORMATION, AclSizeInformation,
        Authorization::{ConvertSidToStringSidW, GetSecurityInfo},
        GetAce, GetAclInformation, GetSecurityDescriptorControl, PSECURITY_DESCRIPTOR, SE_DACL_PROTECTED,
    };

    /// Who may open the file at `path`: whether its list takes in its directory's, and the SID of
    /// each account its own list lets in, as text (`S-1-5-…`).
    #[derive(Debug, PartialEq)]
    pub struct Access {
        pub inherits: bool,
        pub accounts: Vec<String>,
    }

    pub fn current_user_sid() -> String {
        sid_text(current_user().unwrap().sid())
    }

    pub fn who_may_open(path: &std::path::Path) -> Access {
        let file = File::open(path).unwrap();
        let mut acl: *mut ACL = ptr::null_mut();
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: the open file's handle; the descriptor is freed with LocalFree below.
        let read = unsafe {
            GetSecurityInfo(
                file.as_raw_handle() as HANDLE,
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut acl,
                ptr::null_mut(),
                &mut descriptor,
            )
        };
        assert_eq!(read, ERROR_SUCCESS);
        let (mut control, mut revision) = (0u16, 0u32);
        let mut size = ACL_SIZE_INFORMATION { AceCount: 0, AclBytesInUse: 0, AclBytesFree: 0 };
        // SAFETY: the descriptor and its list as GetSecurityInfo gave them.
        let accounts = unsafe {
            GetSecurityDescriptorControl(descriptor, &mut control, &mut revision);
            GetAclInformation(
                acl,
                (&raw mut size).cast(),
                size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            );
            (0..size.AceCount)
                .map(|i| {
                    let mut ace = ptr::null_mut();
                    GetAce(acl, i, &mut ace);
                    let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
                    sid_text((&raw mut (*ace).SidStart).cast())
                })
                .collect()
        };
        // SAFETY: made by GetSecurityInfo above, and not used again.
        unsafe { LocalFree(descriptor) };
        Access { inherits: control & SE_DACL_PROTECTED == 0, accounts }
    }

    fn sid_text(sid: *mut core::ffi::c_void) -> String {
        let mut text: *mut u16 = ptr::null_mut();
        // SAFETY: a valid SID; the text is freed with LocalFree below.
        unsafe {
            assert_ne!(ConvertSidToStringSidW(sid, &mut text), 0);
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
            LocalFree(text.cast());
            s
        }
    }
}
