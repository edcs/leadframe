// Ported from KiCad: none (Leadframe's work shared between threads)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Work over many items shared out between threads, for edits to large footprints. The results
//! are those one thread would give, in the same order.

use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The thread count tests force, or 0 for the machine's.
static FORCED: AtomicUsize = AtomicUsize::new(0);

/// Forces every threaded path, here and in the engines that ask [`forced`], to use `threads`
/// threads (0 gives the machine's back). It is for tests that compare one thread with several,
/// and applies to the whole process.
#[doc(hidden)]
pub fn force_threads(threads: usize) {
    FORCED.store(threads, Ordering::SeqCst);
}

/// The thread count [`force_threads`] set, if any.
#[doc(hidden)]
pub fn forced() -> Option<usize> {
    Some(FORCED.load(Ordering::SeqCst)).filter(|&n| n > 0)
}

/// The threads [`map_in_blocks`] uses at most: as many as the machine runs at once, up to four.
pub fn threads() -> usize {
    if cfg!(target_arch = "wasm32") {
        return 1;
    }
    if let Some(n) = forced() {
        return n;
    }
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
}

/// `work` of each of `0..len`, in order, worked out on up to `threads` threads in blocks of at
/// least `block` items. With one thread, or too few items for two blocks, it all runs on the
/// calling thread.
pub fn map_in_blocks<T: Send>(
    threads: usize,
    len: usize,
    block: usize,
    work: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let block = block.max(1);
    let threads = if cfg!(target_arch = "wasm32") {
        1
    } else {
        threads.min(len / block).max(1)
    };
    if threads == 1 {
        return (0..len).map(work).collect();
    }
    // Contiguous ranges, one for each thread, the calling thread taking the first.
    let ranges: Vec<Range<usize>> = (0..threads)
        .map(|t| len * t / threads..len * (t + 1) / threads)
        .collect();
    let run = |range: Range<usize>| range.map(&work).collect::<Vec<T>>();
    std::thread::scope(|scope| {
        let others: Vec<_> = ranges[1..]
            .iter()
            .map(|range| {
                let range = range.clone();
                scope.spawn(move || run(range))
            })
            .collect();
        let mut out = run(ranges[0].clone());
        out.reserve(len - out.len());
        for other in others {
            out.extend(
                other
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e)),
            );
        }
        out
    })
}

/// Sorts `items` by `order` as `sort_unstable_by` does: in runs on up to `threads` threads,
/// each of at least `block` items, which a merge on the calling thread then puts together.
/// Items that `order` finds equal may end up in any order, so this gives what one thread gives
/// only when equal items are alike.
pub fn sort_in_runs<T: Send>(
    threads: usize,
    block: usize,
    items: &mut [T],
    order: impl Fn(&T, &T) -> std::cmp::Ordering + Sync,
) {
    let runs = if cfg!(target_arch = "wasm32") {
        1
    } else {
        threads.min(items.len() / block.max(1)).max(1)
    };
    if runs == 1 {
        items.sort_unstable_by(order);
        return;
    }
    let size = items.len().div_ceil(runs);
    std::thread::scope(|scope| {
        let mut chunks = items.chunks_mut(size);
        let first = chunks.next();
        for chunk in chunks {
            scope.spawn(|| chunk.sort_unstable_by(&order));
        }
        if let Some(first) = first {
            first.sort_unstable_by(&order);
        }
    });
    // The stable sort finds the sorted runs and merges them.
    items.sort_by(order);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_sort_as_one_thread_does() {
        let mut state = 7_u64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 40) % 1000
        };
        for len in [0, 1, 5, 100, 1000, 4097] {
            let items: Vec<u64> = (0..len).map(|_| next()).collect();
            for threads in 1..=5 {
                for block in [1, 16, 256] {
                    let mut got = items.clone();
                    sort_in_runs(threads, block, &mut got, u64::cmp);
                    let mut want = items.clone();
                    want.sort_unstable();
                    assert_eq!(got, want, "len {len}, threads {threads}, block {block}");
                }
            }
        }
    }

    #[test]
    fn blocks_give_what_one_thread_gives_in_order() {
        for len in [0, 1, 7, 64, 65, 1000, 2104] {
            for threads in 1..=5 {
                for block in [1, 16, 64] {
                    let got = map_in_blocks(threads, len, block, |k| k * 3 + 1);
                    let want: Vec<usize> = (0..len).map(|k| k * 3 + 1).collect();
                    assert_eq!(got, want, "len {len}, threads {threads}, block {block}");
                }
            }
        }
    }
}
