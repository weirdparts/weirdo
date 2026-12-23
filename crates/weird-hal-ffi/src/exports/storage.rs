use super::*;
/// Claim the configured filesystem partition. No formatting or erasing occurs.
/// The bootloader and application regions are never exposed through this handle.
#[unsafe(no_mangle)]
pub extern "C" fn weird_storage_open() -> WeirdResult {
    #[cfg(not(feature = "storage"))]
    {
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "storage")]
    result(with(|s| {
        let h = s.handles.vacant()?;
        if s.platform.storage.is_none() {
            return Err(WEIRD_NOT_SUPPORTED);
        }
        if s.platform.storage_claimed {
            return Err(WEIRD_BUSY);
        }
        s.platform.storage_claimed = true;
        s.handles.insert(h, Resource::Storage);
        Ok(h)
    }))
}
#[cfg(feature = "storage")]
fn storage(s: &mut State, handle: u32) -> Result<&mut crate::backend::Storage, u32> {
    if !matches!(s.handles.get(handle)?, Resource::Storage) {
        return Err(WEIRD_INVALID_HANDLE);
    }
    s.platform.storage.as_mut().ok_or(WEIRD_NOT_SUPPORTED)
}
/// Erase block size in bytes: WEIRD_STORAGE_BLOCK_SIZE on D121, 256 on CH32X035.
#[unsafe(no_mangle)]
pub extern "C" fn weird_storage_block_size(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "storage"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "storage")]
    result(with(|s| Ok(storage(s, handle)?.block_size())))
}
/// Number of erase blocks (see weird_storage_block_size); also validates a live handle.
#[unsafe(no_mangle)]
pub extern "C" fn weird_storage_blocks(handle: u32) -> WeirdResult {
    #[cfg(not(feature = "storage"))]
    {
        let _ = handle;
        result(Err(WEIRD_NOT_SUPPORTED))
    }
    #[cfg(feature = "storage")]
    result(with(|s| Ok(storage(s, handle)?.blocks())))
}
fn valid(address: usize, len: u32) -> bool {
    len <= WEIRD_MAX_TRANSFER
        && (len == 0 || (address != 0 && address.checked_add(len as usize).is_some()))
}
/// Read partition-relative bytes. len <= WEIRD_MAX_TRANSFER; null only for len=0.
/// No caller storage is retained.
/// # Safety
/// For nonzero len, data covers writable bytes in one allocation, exclusively
/// accessible during the call, not overlapping Rust state or registers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_storage_read(
    handle: u32,
    offset: u32,
    data: *mut u8,
    len: u32,
) -> u32 {
    if !valid(data as usize, len) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (handle, offset);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "storage")]
    with(|s| {
        // SAFETY: caller owns writable storage; null is never made a reference.
        let bytes = if len == 0 {
            &mut []
        } else {
            unsafe { core::slice::from_raw_parts_mut(data, len as usize) }
        };
        storage(s, handle)?.read(offset, bytes)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
/// Program partition-relative bytes, checking erased-bit constraints and verifying
/// written data. Never erases implicitly; len <= WEIRD_MAX_TRANSFER.
/// # Safety
/// For nonzero len, data covers initialized readable bytes in one allocation,
/// unchanged during the call, not overlapping Rust state or registers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn weird_storage_program(
    handle: u32,
    offset: u32,
    data: *const u8,
    len: u32,
) -> u32 {
    if !valid(data as usize, len) {
        return WEIRD_INVALID_ARGUMENT;
    }
    #[cfg(not(feature = "storage"))]
    {
        let _ = (handle, offset);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "storage")]
    with(|s| {
        // SAFETY: caller owns initialized storage, unmodified for this call.
        let bytes = if len == 0 {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(data, len as usize) }
        };
        storage(s, handle)?.program(offset, bytes)
    })
    .err()
    .unwrap_or(WEIRD_OK)
}
/// Erase one partition-relative block. Rejects every block outside the partition.
#[unsafe(no_mangle)]
pub extern "C" fn weird_storage_erase(handle: u32, block: u32) -> u32 {
    #[cfg(not(feature = "storage"))]
    {
        let _ = (handle, block);
        WEIRD_NOT_SUPPORTED
    }
    #[cfg(feature = "storage")]
    with(|s| storage(s, handle)?.erase(block))
        .err()
        .unwrap_or(WEIRD_OK)
}
