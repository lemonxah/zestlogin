#![allow(unsafe_code)]

use nix::unistd::User;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::Write;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use zeroize::Zeroizing;

const PROGRAM: &str = "/usr/bin/zestsecrets";
const PASSWORD: &CStr = c"zestsecrets_password";
const SUCCESS: c_int = 0;
const IGNORE: c_int = 25;
const NEW: c_int = 6;
const OLD: c_int = 7;
const UPDATE: c_int = 0x2000;
const REINITIALIZE: c_int = 0x8;
const REFRESH: c_int = 0x10;

type Handle = *mut c_void;
type Password = Zeroizing<Vec<u8>>;
type Cleanup = unsafe extern "C" fn(Handle, *mut c_void, c_int);

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_get_item(handle: Handle, kind: c_int, item: *mut *const c_void) -> c_int;
    fn pam_get_user(handle: Handle, user: *mut *const c_char, prompt: *const c_char) -> c_int;
    fn pam_get_data(handle: Handle, name: *const c_char, data: *mut *const c_void) -> c_int;
    fn pam_set_data(
        handle: Handle,
        name: *const c_char,
        data: *mut c_void,
        cleanup: Option<Cleanup>,
    ) -> c_int;
}

unsafe extern "C" fn forget(_: Handle, data: *mut c_void, _: c_int) {
    if !data.is_null() {
        drop(unsafe { Box::from_raw(data.cast::<Password>()) });
    }
}

unsafe fn item(handle: Handle, kind: c_int) -> Option<Password> {
    let mut found = null();
    let status = unsafe { pam_get_item(handle, kind, &raw mut found) };
    if status != SUCCESS || found.is_null() {
        return None;
    }
    let bytes = unsafe { CStr::from_ptr(found.cast()) }.to_bytes();
    (!bytes.is_empty()).then(|| Zeroizing::new(bytes.to_vec()))
}

unsafe fn keep(handle: Handle, password: Password) {
    let data = Box::into_raw(Box::new(password)).cast();
    let status = unsafe { pam_set_data(handle, PASSWORD.as_ptr(), data, Some(forget)) };
    if status != SUCCESS {
        unsafe { forget(handle, data, 0) };
    }
}

unsafe fn kept(handle: Handle) -> Option<Password> {
    let mut found = null();
    let status = unsafe { pam_get_data(handle, PASSWORD.as_ptr(), &raw mut found) };
    if status != SUCCESS || found.is_null() {
        return None;
    }
    let password = unsafe { &*found.cast::<Password>() }.clone();
    unsafe { pam_set_data(handle, PASSWORD.as_ptr(), null_mut(), None) };
    Some(password)
}

unsafe fn user(handle: Handle) -> Option<User> {
    let mut found = null();
    let status = unsafe { pam_get_user(handle, &raw mut found, null()) };
    if status != SUCCESS || found.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(found) }.to_str().ok()?;
    User::from_name(name).ok().flatten()
}

fn hand_over(user: &User, command: &str, words: &[u8]) -> bool {
    let child = Command::new(PROGRAM)
        .args([command, &user.uid.to_string(), &user.gid.to_string()])
        .env_clear()
        .env("HOME", &user.dir)
        .env("XDG_RUNTIME_DIR", format!("/run/user/{}", user.uid))
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else {
        return false;
    };
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(words);
    }
    child.wait().is_ok_and(|status| status.success())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pam_sm_authenticate(
    handle: Handle,
    _: c_int,
    _: c_int,
    _: *const *const c_char,
) -> c_int {
    if let Some(password) = unsafe { item(handle, NEW) } {
        unsafe { keep(handle, password) };
    }
    IGNORE
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pam_sm_open_session(
    handle: Handle,
    _: c_int,
    _: c_int,
    _: *const *const c_char,
) -> c_int {
    let password = unsafe { kept(handle) };
    if let Some(user) = unsafe { user(handle) } {
        let is_open = password.is_some_and(|password| hand_over(&user, "login", &password));
        if !is_open {
            hand_over(&user, "passwordless-login", &[]);
        }
    }
    IGNORE
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pam_sm_setcred(
    handle: Handle,
    flags: c_int,
    _: c_int,
    _: *const *const c_char,
) -> c_int {
    if flags & (REINITIALIZE | REFRESH) == 0 {
        return IGNORE;
    }
    let found = unsafe { kept(handle).zip(user(handle)) };
    if let Some((password, user)) = found {
        hand_over(&user, "reopen", &password);
    }
    IGNORE
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pam_sm_close_session(
    handle: Handle,
    _: c_int,
    _: c_int,
    _: *const *const c_char,
) -> c_int {
    if let Some(user) = unsafe { user(handle) } {
        hand_over(&user, "logout", &[]);
    }
    IGNORE
}

#[unsafe(no_mangle)]
unsafe extern "C" fn pam_sm_chauthtok(
    handle: Handle,
    flags: c_int,
    _: c_int,
    _: *const *const c_char,
) -> c_int {
    if flags & UPDATE == 0 {
        return IGNORE;
    }
    let found = unsafe { item(handle, OLD).zip(item(handle, NEW)).zip(user(handle)) };
    if let Some(((old, new), user)) = found {
        let words = Zeroizing::new([old.as_slice(), &[0], new.as_slice()].concat());
        hand_over(&user, "changed", &words);
        unsafe { keep(handle, new) };
    }
    IGNORE
}

macro_rules! ignored {
    ($($name:ident)*) => {
        $(
            #[unsafe(no_mangle)]
            unsafe extern "C" fn $name(
                _: Handle,
                _: c_int,
                _: c_int,
                _: *const *const c_char,
            ) -> c_int {
                IGNORE
            }
        )*
    };
}

ignored!(pam_sm_acct_mgmt);
