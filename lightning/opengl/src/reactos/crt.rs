// Module: qemu_lightning.opengl.reactos.crt
// Purpose: Bounded C11/MSVC secure string primitives for the NT5 Khronos Vulkan loader.
// Created: 2026-12-25
// Architecture: Replaces reactos_crt.cpp and reactos_crt_tests.cpp with pure Rust extern "C" exports.

use std::ffi::{c_char, c_int};

pub const EINVAL: c_int = 22;
pub const ERANGE: c_int = 34;
pub const STRUNCATE: c_int = 80;

unsafe fn copy_string<T: Copy + PartialEq + From<u8>>(
    dst: *mut T,
    capacity: usize,
    src: *const T,
    count: usize,
    append: bool,
) -> c_int {
    let zero = T::from(0u8);
    if dst.is_null() || capacity == 0 {
        return EINVAL;
    }
    if src.is_null() && count != 0 {
        *dst = zero;
        return EINVAL;
    }
    let mut prefix = 0usize;
    if append {
        while prefix < capacity && *dst.add(prefix) != zero {
            prefix += 1;
        }
        if prefix == capacity {
            *dst = zero;
            return ERANGE;
        }
    }
    let available = capacity - prefix - 1;
    let mut copied = 0usize;
    while copied < count && !src.is_null() && *src.add(copied) != zero {
        if copied == available {
            if count == usize::MAX {
                *dst.add(prefix + copied) = zero;
                return STRUNCATE;
            }
            *dst = zero;
            return ERANGE;
        }
        *dst.add(prefix + copied) = *src.add(copied);
        copied += 1;
    }
    *dst.add(prefix + copied) = zero;
    0
}

#[no_mangle]
pub unsafe extern "C" fn ql_nt5_strncpy_s(
    destination: *mut c_char,
    capacity: usize,
    source: *const c_char,
    count: usize,
) -> c_int {
    copy_string(destination.cast::<u8>(), capacity, source.cast::<u8>(), count, false)
}

#[no_mangle]
pub unsafe extern "C" fn ql_nt5_strncat_s(
    destination: *mut c_char,
    capacity: usize,
    source: *const c_char,
    count: usize,
) -> c_int {
    copy_string(destination.cast::<u8>(), capacity, source.cast::<u8>(), count, true)
}

#[no_mangle]
pub unsafe extern "C" fn ql_nt5_wcsncpy_s(
    destination: *mut u16,
    capacity: usize,
    source: *const u16,
    count: usize,
) -> c_int {
    copy_string(destination, capacity, source, count, false)
}

unsafe fn is_delim(ch: u8, delims: *const u8) -> bool {
    let mut p = delims;
    while *p != 0 {
        if *p == ch {
            return true;
        }
        p = p.add(1);
    }
    false
}

#[no_mangle]
pub unsafe extern "C" fn ql_nt5_strtok_s(
    input: *mut c_char,
    delimiters: *const c_char,
    context: *mut *mut c_char,
) -> *mut c_char {
    if delimiters.is_null() || context.is_null() || (input.is_null() && (*context).is_null()) {
        return std::ptr::null_mut();
    }
    let delims = delimiters.cast::<u8>();
    let mut cursor = if !input.is_null() {
        input.cast::<u8>()
    } else {
        (*context).cast::<u8>()
    };
    while *cursor != 0 && is_delim(*cursor, delims) {
        cursor = cursor.add(1);
    }
    if *cursor == 0 {
        *context = cursor.cast::<c_char>();
        return std::ptr::null_mut();
    }
    let result = cursor;
    while *cursor != 0 && !is_delim(*cursor, delims) {
        cursor = cursor.add(1);
    }
    if *cursor != 0 {
        *cursor = 0;
        cursor = cursor.add(1);
    }
    *context = cursor.cast::<c_char>();
    result.cast::<c_char>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn exhaustive_strncpy_s_guard_and_truncation_matrix() {
        let source = b"0123456789abcdef\0";
        const GUARD: u8 = 0xa7;
        for capacity in 1..=source.len() {
            for count in 0..=source.len() {
                let mut storage = vec![GUARD; source.len() + 2];
                let dst = storage.as_mut_ptr().wrapping_add(1).cast::<c_char>();
                let length = count.min(source.len() - 1);
                let rc = unsafe { ql_nt5_strncpy_s(dst, capacity, source.as_ptr().cast(), count) };
                assert_eq!(storage[0], GUARD);
                assert_eq!(storage[capacity + 1], GUARD);
                if length < capacity {
                    assert_eq!(rc, 0);
                    assert_eq!(&storage[1..1 + length], &source[..length]);
                    assert_eq!(storage[1 + length], 0);
                } else {
                    assert_eq!(rc, ERANGE);
                    assert_eq!(storage[1], 0);
                }

                storage.fill(GUARD);
                let shortened = unsafe {
                    ql_nt5_strncpy_s(dst, capacity, source.as_ptr().cast(), usize::MAX)
                };
                let copied = capacity - 1;
                assert_eq!(storage[0], GUARD);
                assert_eq!(storage[capacity + 1], GUARD);
                assert_eq!(
                    shortened,
                    if copied < source.len() - 1 { STRUNCATE } else { 0 }
                );
                assert_eq!(&storage[1..1 + copied], &source[..copied]);
                assert_eq!(storage[1 + copied], 0);
            }
        }
    }

    #[test]
    fn strncat_wcsncpy_and_independent_strtok_contexts() {
        let mut narrow = *b"abc\0\0\0\0\0";
        assert_eq!(
            unsafe { ql_nt5_strncat_s(narrow.as_mut_ptr().cast(), narrow.len(), b"de\0".as_ptr().cast(), 2) },
            0
        );
        assert_eq!(unsafe { CStr::from_ptr(narrow.as_ptr().cast()) }.to_str().unwrap(), "abcde");
        assert_eq!(
            unsafe { ql_nt5_strncat_s(narrow.as_mut_ptr().cast(), narrow.len(), b"fgh\0".as_ptr().cast(), 3) },
            ERANGE
        );
        assert_eq!(narrow[0], 0);

        narrow.fill(b'x');
        assert_eq!(
            unsafe { ql_nt5_strncat_s(narrow.as_mut_ptr().cast(), narrow.len(), b"\0".as_ptr().cast(), 0) },
            ERANGE
        );
        assert_eq!(
            unsafe { ql_nt5_strncpy_s(narrow.as_mut_ptr().cast(), narrow.len(), std::ptr::null(), 0) },
            0
        );
        assert_eq!(
            unsafe { ql_nt5_strncpy_s(narrow.as_mut_ptr().cast(), narrow.len(), std::ptr::null(), 1) },
            EINVAL
        );
        assert_eq!(
            unsafe { ql_nt5_strncpy_s(std::ptr::null_mut(), 0, b"a\0".as_ptr().cast(), 1) },
            EINVAL
        );

        let mut wide = [0u16; 4];
        let abc: Vec<u16> = "abc\0".encode_utf16().collect();
        let abcd: Vec<u16> = "abcd\0".encode_utf16().collect();
        assert_eq!(unsafe { ql_nt5_wcsncpy_s(wide.as_mut_ptr(), 4, abc.as_ptr(), 3) }, 0);
        assert_eq!(&wide[..4], &abc[..4]);
        assert_eq!(unsafe { ql_nt5_wcsncpy_s(wide.as_mut_ptr(), 4, abcd.as_ptr(), 4) }, ERANGE);
        assert_eq!(wide[0], 0);

        let mut first = *b",a,,b;\0";
        let mut second = *b"x:y\0";
        let mut c1: *mut c_char = std::ptr::null_mut();
        let mut c2: *mut c_char = std::ptr::null_mut();
        let tok = |p: *mut c_char| unsafe { CStr::from_ptr(p).to_str().unwrap().to_string() };
        assert_eq!(tok(unsafe { ql_nt5_strtok_s(first.as_mut_ptr().cast(), b",;\0".as_ptr().cast(), &mut c1) }), "a");
        assert_eq!(tok(unsafe { ql_nt5_strtok_s(second.as_mut_ptr().cast(), b":\0".as_ptr().cast(), &mut c2) }), "x");
        assert_eq!(tok(unsafe { ql_nt5_strtok_s(std::ptr::null_mut(), b",;\0".as_ptr().cast(), &mut c1) }), "b");
        assert_eq!(tok(unsafe { ql_nt5_strtok_s(std::ptr::null_mut(), b":\0".as_ptr().cast(), &mut c2) }), "y");
        assert!(unsafe { ql_nt5_strtok_s(std::ptr::null_mut(), b",;\0".as_ptr().cast(), &mut c1) }.is_null());
        assert!(unsafe { ql_nt5_strtok_s(std::ptr::null_mut(), b":\0".as_ptr().cast(), &mut c2) }.is_null());
        assert!(unsafe { ql_nt5_strtok_s(first.as_mut_ptr().cast(), std::ptr::null(), &mut c1) }.is_null());
    }
}
