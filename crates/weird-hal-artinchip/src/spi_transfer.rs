//! Buffer adaptation for the QSPI controller's bounded full-duplex FIFO chunks.
pub(crate) fn transfer<E>(
    read: &mut [u8],
    write: &[u8],
    mut shift: impl FnMut(&mut [u8]) -> Result<(), E>,
) -> Result<(), E> {
    let total = read.len().max(write.len());
    for offset in (0..total).step_by(64) {
        let count = (total - offset).min(64);
        let mut bytes = [0xff; 64];
        let sent = write.len().saturating_sub(offset).min(count);
        if sent != 0 {
            bytes[..sent].copy_from_slice(&write[offset..offset + sent]);
        }
        shift(&mut bytes[..count])?;
        let received = read.len().saturating_sub(offset).min(count);
        if received != 0 {
            read[offset..offset + received].copy_from_slice(&bytes[..received]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unequal_lengths_and_fifo_boundaries_are_full_duplex() {
        for (r, w) in [(0, 0), (130, 3), (3, 130), (129, 129)] {
            let tx: std::vec::Vec<u8> = (0..w).map(|n| n as u8).collect();
            let mut rx = std::vec![0; r];
            let mut clocked = 0;
            transfer(&mut rx, &tx, |bytes| {
                assert!(bytes.len() <= 64);
                for byte in bytes {
                    assert_eq!(*byte, tx.get(clocked).copied().unwrap_or(0xff));
                    *byte = (clocked as u8).wrapping_add(1);
                    clocked += 1;
                }
                Ok::<_, ()>(())
            })
            .unwrap();
            assert_eq!(clocked, r.max(w));
            assert!(
                rx.iter()
                    .enumerate()
                    .all(|(n, &b)| b == (n as u8).wrapping_add(1))
            );
        }
    }
    #[test]
    fn failure_stops_clocking_and_does_not_publish_partial_chunk() {
        let mut rx = [0; 130];
        let mut calls = 0;
        assert_eq!(
            transfer(&mut rx, &[], |bytes| {
                calls += 1;
                bytes.fill(9);
                if calls == 2 { Err(7) } else { Ok(()) }
            }),
            Err(7)
        );
        assert_eq!(calls, 2);
        assert!(rx[..64].iter().all(|&b| b == 9));
        assert!(rx[64..].iter().all(|&b| b == 0));
    }
}
