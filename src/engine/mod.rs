//! Copy engine: read the card once, hash while reading, write every
//! destination in parallel, and leave enough on disk to resume.

pub mod copy;
pub mod hash;

/// Cap concurrent file streams independently of the size of the card.
pub(crate) const MAX_FILES: usize = 3;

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
