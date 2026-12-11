//! macOS's Keychain through Security.framework: a generic password per extension and key.

use anyhow::bail;
use core_foundation::{
    base::{CFType, CFTypeRef, OSStatus, TCFType},
    boolean::CFBoolean,
    data::CFData,
    dictionary::CFDictionary,
    string::{CFString, CFStringRef},
};
use core_foundation_sys::{data::CFDataRef, dictionary::CFDictionaryRef};
use zeroize::Zeroizing;

use super::Vault;

const SUCCESS: OSStatus = 0;
const NOT_FOUND: OSStatus = -25300;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecClass: CFStringRef;
    static kSecClassGenericPassword: CFStringRef;
    static kSecAttrService: CFStringRef;
    static kSecAttrAccount: CFStringRef;
    static kSecValueData: CFStringRef;
    static kSecAttrLabel: CFStringRef;
    static kSecAttrAccessible: CFStringRef;
    static kSecAttrAccessibleWhenUnlockedThisDeviceOnly: CFStringRef;
    static kSecReturnData: CFStringRef;
    static kSecMatchLimit: CFStringRef;
    static kSecMatchLimitOne: CFStringRef;
    fn SecItemCopyMatching(query: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
    fn SecItemAdd(attributes: CFDictionaryRef, result: *mut CFTypeRef) -> OSStatus;
    fn SecItemUpdate(query: CFDictionaryRef, attributes: CFDictionaryRef) -> OSStatus;
    fn SecItemDelete(query: CFDictionaryRef) -> OSStatus;
}

/// The login Keychain, its items named `ELY Mux extension <id>`, their accounts the keys.
pub struct Keychain;

/// A Security constant as a dictionary key or value.
fn constant(name: CFStringRef) -> CFType {
    // SAFETY: Security's constants are valid strings for the process's life.
    unsafe { CFString::wrap_under_get_rule(name) }.as_CFType()
}

/// The item's service: `ELY Mux extension <id>`.
fn service(ext: &str) -> String {
    format!("{} extension {ext}", crate::identity::NAME)
}

/// The items' class and service, the account `key` if any, with `more`.
fn query(ext: &str, key: Option<&str>, more: &[(CFType, CFType)]) -> CFDictionary<CFType, CFType> {
    let service = service(ext);
    // SAFETY: the constants are Security's own, read after the framework links.
    let mut pairs = unsafe {
        vec![
            (constant(kSecClass), constant(kSecClassGenericPassword)),
            (
                constant(kSecAttrService),
                CFString::new(&service).as_CFType(),
            ),
        ]
    };
    if let Some(key) = key {
        // SAFETY: the constant is Security's own.
        let account = unsafe { constant(kSecAttrAccount) };
        pairs.push((account, CFString::new(key).as_CFType()));
    }
    pairs.extend(more.iter().cloned());
    CFDictionary::from_CFType_pairs(&pairs)
}

impl Vault for Keychain {
    fn read(&self, ext: &str, key: &str) -> anyhow::Result<Option<Zeroizing<String>>> {
        // SAFETY: the constants are Security's own.
        let more = unsafe {
            [
                (
                    constant(kSecReturnData),
                    CFBoolean::true_value().as_CFType(),
                ),
                (constant(kSecMatchLimit), constant(kSecMatchLimitOne)),
            ]
        };
        let asked = query(ext, Some(key), &more);
        let mut found: CFTypeRef = std::ptr::null();
        // SAFETY: a valid dictionary, and a place for the one result.
        let status = unsafe { SecItemCopyMatching(asked.as_concrete_TypeRef(), &mut found) };
        match status {
            NOT_FOUND => Ok(None),
            SUCCESS if !found.is_null() => {
                // SAFETY: kSecReturnData with one match gives a CFData the caller owns.
                let data = unsafe { CFData::wrap_under_create_rule(found as CFDataRef) };
                match std::str::from_utf8(data.bytes()) {
                    Ok(value) => Ok(Some(Zeroizing::new(value.to_string()))),
                    Err(_) => bail!("ext: {ext}'s Keychain item {key} is not UTF-8"),
                }
            }
            SUCCESS => bail!("ext: {ext}'s Keychain item {key} was found but gave no data"),
            status => bail!("ext: {ext}'s Keychain item {key} does not read, status {status}"),
        }
    }

    fn write(&self, ext: &str, key: &str, value: &str) -> anyhow::Result<()> {
        let item = query(ext, Some(key), &[]);
        if value.is_empty() {
            // SAFETY: a valid dictionary.
            let status = unsafe { SecItemDelete(item.as_concrete_TypeRef()) };
            if status != SUCCESS && status != NOT_FOUND {
                bail!("ext: {ext}'s Keychain item {key} is not removed, status {status}");
            }
            log::info!("ext: {ext}'s secret {key} is forgotten");
            return Ok(());
        }
        // SAFETY: the constant is Security's own.
        let data = unsafe {
            (
                constant(kSecValueData),
                CFData::from_buffer(value.as_bytes()).as_CFType(),
            )
        };
        let change = CFDictionary::from_CFType_pairs(std::slice::from_ref(&data));
        // SAFETY: valid dictionaries.
        let mut status =
            unsafe { SecItemUpdate(item.as_concrete_TypeRef(), change.as_concrete_TypeRef()) };
        if status == NOT_FOUND {
            let label = format!("{} {key}", service(ext));
            // SAFETY: the constants are Security's own.
            let more = unsafe {
                [
                    data,
                    (constant(kSecAttrLabel), CFString::new(&label).as_CFType()),
                    (
                        constant(kSecAttrAccessible),
                        constant(kSecAttrAccessibleWhenUnlockedThisDeviceOnly),
                    ),
                ]
            };
            let added = query(ext, Some(key), &more);
            // SAFETY: a valid dictionary; no result is asked.
            status = unsafe { SecItemAdd(added.as_concrete_TypeRef(), std::ptr::null_mut()) };
        }
        if status != SUCCESS {
            bail!("ext: {ext}'s Keychain item {key} is not kept, status {status}");
        }
        log::info!("ext: {ext}'s secret {key} is kept in the Keychain");
        Ok(())
    }

    fn forget(&self, ext: &str) -> anyhow::Result<()> {
        let items = query(ext, None, &[]);
        // SAFETY: a valid dictionary; a generic password's delete takes every match.
        let status = unsafe { SecItemDelete(items.as_concrete_TypeRef()) };
        if status != SUCCESS && status != NOT_FOUND {
            bail!("ext: {ext}'s Keychain items are not removed, status {status}");
        }
        log::info!("ext: {ext}'s Keychain items are forgotten");
        Ok(())
    }
}
