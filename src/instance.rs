use std::ptr::null;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows_sys::Win32::System::Threading::CreateMutexW;

pub const MUTEX_NAME: &str = "Local\\PauloPontarolo.AutoClicker.SingleInstance";

pub struct SingleInstance(usize);

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0 as HANDLE);
        }
    }
}

pub enum Acquired {
    First(SingleInstance),
    AlreadyRunning,
}

pub fn acquire(name: &str) -> Result<Acquired, u32> {
    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
    let error = unsafe { GetLastError() };
    if handle.is_null() {
        return Err(error);
    }
    let instance = SingleInstance(handle as usize);
    if error == ERROR_ALREADY_EXISTS {
        return Ok(Acquired::AlreadyRunning);
    }
    Ok(Acquired::First(instance))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_reports_running_until_first_is_released() {
        let name = format!("Local\\AutoClicker.Test.{}", std::process::id());
        let Ok(Acquired::First(first)) = acquire(&name) else {
            panic!("first acquire failed");
        };
        assert!(matches!(acquire(&name), Ok(Acquired::AlreadyRunning)));
        drop(first);
        assert!(matches!(acquire(&name), Ok(Acquired::First(_))));
    }
}
