use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_security::{
    SecCopyErrorMessageString, SecItemAdd, SecItemCopyMatching, SecItemDelete, SecItemUpdate,
    errSecItemNotFound, errSecSuccess, kSecAttrAccount, kSecAttrService, kSecClass,
    kSecClassGenericPassword, kSecReturnData, kSecValueData,
};
use std::ptr::{self, NonNull};

const SERVICE: &str = "Sotto Groq key";

type Fields = CFRetained<CFDictionary<CFString, CFType>>;

pub fn load() -> Option<String> {
    read(SERVICE, &account())
}

pub fn save(key: &str) -> Result<(), String> {
    write(SERVICE, &account(), key)
}

fn account() -> String {
    crate::store::data_dir().to_string_lossy().into_owned()
}

fn read(service: &str, account: &str) -> Option<String> {
    let mut found: *const CFType = ptr::null();
    // SAFETY: the constants are always there, and `kSecReturnData` takes a boolean.
    let query = unsafe {
        item(
            service,
            account,
            Some((kSecReturnData, CFBoolean::new(true))),
        )
    };
    // SAFETY: the query is well formed, and `found` can hold the one result.
    let status = unsafe { SecItemCopyMatching(query.as_opaque(), &mut found) };
    if status != errSecSuccess {
        if status != errSecItemNotFound {
            eprintln!("could not read the key: {}", words(status));
        }
        return None;
    }
    // SAFETY: a found result belongs to us, so we release it.
    let found = unsafe { CFRetained::from_raw(NonNull::new(found.cast_mut())?) };
    String::from_utf8(found.downcast::<CFData>().ok()?.to_vec()).ok()
}

fn write(service: &str, account: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    let query = item(service, account, None);
    if key.is_empty() {
        // SAFETY: the query is well formed.
        let status = unsafe { SecItemDelete(query.as_opaque()) };
        if status == errSecSuccess || status == errSecItemNotFound {
            return Ok(());
        }
        return Err(format!("Couldn't delete the key: {}", words(status)));
    }
    let data = CFData::from_bytes(key.as_bytes());
    // SAFETY: the constants are always there, and `kSecValueData` takes data.
    let status = unsafe {
        let change = CFDictionary::<CFString, CFType>::from_slices(&[kSecValueData], &[&data]);
        let updated = SecItemUpdate(query.as_opaque(), change.as_opaque());
        if updated == errSecItemNotFound {
            let new = item(service, account, Some((kSecValueData, &data)));
            SecItemAdd(new.as_opaque(), ptr::null_mut())
        } else {
            updated
        }
    };
    if status == errSecSuccess {
        Ok(())
    } else {
        Err(format!("Couldn't save the key: {}", words(status)))
    }
}

fn item(service: &str, account: &str, extra: Option<(&CFString, &CFType)>) -> Fields {
    let (service, account) = (CFString::from_str(service), CFString::from_str(account));
    // SAFETY: the constants are always there.
    let fixed: [(&CFString, &CFType); 3] = unsafe {
        [
            (kSecClass, kSecClassGenericPassword),
            (kSecAttrService, &service),
            (kSecAttrAccount, &account),
        ]
    };
    let (names, values): (Vec<_>, Vec<_>) = fixed.into_iter().chain(extra).unzip();
    CFDictionary::from_slices(&names, &values)
}

fn words(status: i32) -> String {
    // SAFETY: the second argument is reserved and must be null.
    unsafe { SecCopyErrorMessageString(status, ptr::null_mut()) }
        .map_or(format!("macOS error {status}"), |words| words.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Cleanup<'a>(&'a str, &'a str);

    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = write(self.0, self.1, "");
        }
    }

    #[test]
    fn a_key_is_kept_replaced_and_deleted() {
        let service = format!("Sotto test {}", std::process::id());
        let account = "/made/up/Sotto Data";
        let _cleanup = Cleanup(&service, account);

        assert_eq!(read(&service, account), None);
        write(&service, account, "first").unwrap();
        assert_eq!(read(&service, account).as_deref(), Some("first"));
        assert_eq!(read(&service, "/another/copy"), None);
        write(&service, account, " second\n").unwrap();
        assert_eq!(read(&service, account).as_deref(), Some("second"));
        write(&service, account, "").unwrap();
        assert_eq!(read(&service, account), None);
        write(&service, account, "").unwrap();
    }
}
