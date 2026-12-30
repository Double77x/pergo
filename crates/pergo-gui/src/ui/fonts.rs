//! List the font families installed on the system (DirectWrite).

use pergo_core::base::util;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory,
};
use windows::core::BOOL;
use windows::core::PCWSTR;

/// Installed font family names, sorted and without duplicates.
pub fn system_fonts() -> Vec<String> {
    let mut names = collect().unwrap_or_default();
    names.sort_by(|a, b| util::cmp_ascii_lowercase(a, b));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

fn collect() -> Option<Vec<String>> {
    #[allow(unsafe_code)]
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let mut collection = None;
        factory
            .GetSystemFontCollection(&raw mut collection, false)
            .ok()?;
        let collection = collection?;
        let count = collection.GetFontFamilyCount();
        let locale: Vec<u16> = "en-us".encode_utf16().chain(std::iter::once(0)).collect();
        let locale = PCWSTR(locale.as_ptr());
        let mut out = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(family) = collection.GetFontFamily(i) else {
                continue;
            };
            let Ok(names) = family.GetFamilyNames() else {
                continue;
            };
            if names.GetCount() == 0 {
                continue;
            }
            let mut index = 0u32;
            let mut exists = BOOL(0);
            let _ = names.FindLocaleName(locale, &raw mut index, &raw mut exists);
            if !exists.as_bool() {
                index = 0;
            }
            let Ok(len) = names.GetStringLength(index) else {
                continue;
            };
            let mut buf = vec![0u16; len as usize + 1];
            if names.GetString(index, &mut buf).is_err() {
                continue;
            }
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            if !name.is_empty() {
                out.push(name);
            }
        }
        Some(out)
    }
}
