//! Copy engine: read the card once, hash while reading, write every
//! destination in parallel, and leave enough on disk to resume.

pub mod copy;
pub mod hash;

/// Cap concurrent file streams independently of the size of the card.
pub(crate) const MAX_FILES: usize = 12;
pub(crate) const CLIP_STREAMS: usize = 4;
/// Sidecars benefit from overlapping syncs and use far less memory than clips.
pub(crate) fn batch_width(sizes: impl Iterator<Item = u64>) -> usize {
    let small = sizes
        .take(MAX_FILES)
        .take_while(|&n| n <= 256 * 1024)
        .count();
    small.max(CLIP_STREAMS)
}

/// Run one bounded batch, retaining input order for manifests and errors.
/// The first item stays on the calling thread, even in a single-file batch.
pub(crate) fn map_batch<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(usize, &T) -> R + Sync,
) -> Vec<R> {
    assert!((1..=MAX_FILES).contains(&items.len()));
    std::thread::scope(|scope| {
        let work = &work;
        let workers: Vec<_> = items
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, item)| scope.spawn(move || work(i, item)))
            .collect();
        let mut results = Vec::with_capacity(items.len());
        results.push(work(0, &items[0]));
        for worker in workers {
            results.push(worker.join().expect("offload worker panicked"));
        }
        results
    })
}

/// A capacity-zero handoff lets one read overlap hashing without accumulating
/// queued media. Return the allocation when the last consumer has released it.
pub(crate) fn stream_file(
    mut file: std::fs::File,
    mut consume: impl FnMut(Vec<u8>) -> Vec<u8>,
) -> std::io::Result<()> {
    use std::io::{Read, Result};
    use std::sync::mpsc::sync_channel;
    const BLOCK: usize = 4 * 1024 * 1024;
    let size = file.metadata()?.len();
    let mut read = |mut buf: Vec<u8>| -> Result<Vec<u8>> {
        buf.clear();
        (&mut file).take(BLOCK as u64).read_to_end(&mut buf)?;
        Ok(buf)
    };
    if size <= BLOCK as u64 {
        let mut buf = Vec::with_capacity(size as usize);
        loop {
            let block = read(buf)?;
            if block.is_empty() {
                return Ok(());
            }
            buf = consume(block);
        }
    }
    std::thread::scope(|scope| {
        let (tx, rx) = sync_channel(0);
        let (recycle, pool) = sync_channel(1);
        let worker = scope.spawn(move || -> Result<()> {
            loop {
                let buf = pool
                    .try_recv()
                    .unwrap_or_else(|_| Vec::with_capacity(BLOCK));
                let block = read(buf)?;
                if block.is_empty() || tx.send(block).is_err() {
                    return Ok(());
                }
            }
        });
        for block in rx {
            let buf = consume(block);
            if buf.capacity() >= BLOCK {
                let _ = recycle.try_send(buf);
            }
        }
        worker
            .join()
            .map_err(|_| std::io::Error::other("media reader panicked"))?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_clips_and_sidecars_have_separate_bounds() {
        assert_eq!(batch_width([1024 * 1024; 16].into_iter()), 4);
        assert_eq!(batch_width([8192; 16].into_iter()), 12);
        assert_eq!(batch_width([0, 1, 2, 3, 4, u64::MAX, 0].into_iter()), 5);
    }
    #[test]
    fn prefetched_data_matches_the_original_at_block_boundaries() {
        use std::io::{Seek, Write};
        let mut file = tempfile::tempfile().unwrap();
        let data: Vec<_> = (0..8 * 1024 * 1024 + 57).map(|i| (i % 251) as u8).collect();
        file.write_all(&data).unwrap();
        file.rewind().unwrap();
        let mut actual = Vec::new();
        stream_file(file, |block| {
            actual.extend_from_slice(&block);
            block
        })
        .unwrap();
        assert_eq!(actual.len(), data.len());
        assert!(actual == data);
    }
}
