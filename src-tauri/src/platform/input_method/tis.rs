//! Text Input Sources (HIToolbox): register, enable, select and deselect the
//! Thoth Live Words input method.
//!
//! Since macOS 14 these calls assert the main thread: the caller runs them there.

use core_foundation::array::CFArray;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::{CFBoolean, CFBooleanRef};
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use core_foundation::url::{CFURL, CFURLRef};
use std::ffi::c_void;
use std::path::Path;

type OsStatus = i32;
type TisInputSourceRef = *const c_void;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyBundleID: CFStringRef;
    static kTISPropertyInputSourceIsEnabled: CFStringRef;

    fn TISRegisterInputSource(location: CFURLRef) -> OsStatus;
    fn TISCreateInputSourceList(
        properties: CFDictionaryRef,
        include_all_installed: u8,
    ) -> core_foundation::array::CFArrayRef;
    fn TISGetInputSourceProperty(source: TisInputSourceRef, key: CFStringRef) -> *const c_void;
    fn TISEnableInputSource(source: TisInputSourceRef) -> OsStatus;
    fn TISSelectInputSource(source: TisInputSourceRef) -> OsStatus;
    fn TISDeselectInputSource(source: TisInputSourceRef) -> OsStatus;
    #[cfg(test)]
    static kTISPropertyInputSourceID: CFStringRef;
    #[cfg(test)]
    static kTISPropertyInputSourceIsSelected: CFStringRef;
    #[cfg(test)]
    fn TISCopyCurrentKeyboardInputSource() -> TisInputSourceRef;
}

/// Tell the system an input method bundle is there. Returns the OSStatus.
pub(super) fn register(bundle: &Path) -> OsStatus {
    let Some(url) = CFURL::from_path(bundle, true) else {
        return -1;
    };
    // SAFETY: `url` is a live CFURL for the duration of the call.
    unsafe { TISRegisterInputSource(url.as_concrete_TypeRef()) }
}

pub(super) struct InputSource(CFType);

impl InputSource {
    /// The registered input source of an input method bundle, enabled or not.
    pub(super) fn find(bundle_id: &str) -> Option<Self> {
        // SAFETY: the key is a CoreFoundation constant exported by Carbon.
        let key = unsafe { CFString::wrap_under_get_rule(kTISPropertyBundleID) };
        let filter = CFDictionary::from_CFType_pairs(&[(
            key.as_CFType(),
            CFString::new(bundle_id).as_CFType(),
        )]);
        // SAFETY: `filter` is a live CFDictionary; the list is a Create-rule array.
        let list = unsafe { TISCreateInputSourceList(filter.as_concrete_TypeRef(), 1) };
        if list.is_null() {
            return None;
        }
        // SAFETY: non-null and owned by this call.
        let list: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(list) };
        list.get(0).map(|source| Self(source.clone()))
    }

    fn raw(&self) -> TisInputSourceRef {
        self.0.as_concrete_TypeRef().cast()
    }

    pub(super) fn is_enabled(&self) -> bool {
        // SAFETY: the key is a Carbon constant; the value is a CFBoolean owned by the source.
        unsafe {
            let value = TISGetInputSourceProperty(self.raw(), kTISPropertyInputSourceIsEnabled);
            !value.is_null() && bool::from(CFBoolean::wrap_under_get_rule(value as CFBooleanRef))
        }
    }

    /// Raises the system's one-time consent dialog the first time.
    pub(super) fn enable(&self) -> OsStatus {
        // SAFETY: `raw` is a live input source.
        unsafe { TISEnableInputSource(self.raw()) }
    }

    pub(super) fn select(&self) -> OsStatus {
        // SAFETY: `raw` is a live input source.
        unsafe { TISSelectInputSource(self.raw()) }
    }

    pub(super) fn deselect(&self) -> OsStatus {
        // SAFETY: `raw` is a live input source.
        unsafe { TISDeselectInputSource(self.raw()) }
    }
}

/// The id of the current keyboard layout source, for the real-path test.
#[cfg(test)]
pub(super) fn current_keyboard_id() -> Option<String> {
    // SAFETY: the copied source is a Create-rule CFType; the ID property is a CFString it owns.
    unsafe {
        let source = TISCopyCurrentKeyboardInputSource();
        if source.is_null() {
            return None;
        }
        let source = CFType::wrap_under_create_rule(source.cast());
        let id = TISGetInputSourceProperty(
            source.as_concrete_TypeRef().cast(),
            kTISPropertyInputSourceID,
        );
        (!id.is_null()).then(|| CFString::wrap_under_get_rule(id as CFStringRef).to_string())
    }
}

#[cfg(test)]
impl InputSource {
    pub(super) fn is_selected(&self) -> bool {
        // SAFETY: the key is a Carbon constant; the value is a CFBoolean owned by the source.
        unsafe {
            let value = TISGetInputSourceProperty(self.raw(), kTISPropertyInputSourceIsSelected);
            !value.is_null() && bool::from(CFBoolean::wrap_under_get_rule(value as CFBooleanRef))
        }
    }
}
