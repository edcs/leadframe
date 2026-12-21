// Ported from KiCad: none (Leadframe's work shared between threads)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Work over many items shared out between threads, for edits to large footprints. The results
//! are those one thread would give, in the same order.

use std::ops::Range;

/// The threads [`map_in_blocks`] uses at most: as many as the machine runs at once, up to four.
pub fn threads() -> usize {
    if cfg!(target_arch = "wasm32") {
        return 1;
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

#[cfg(test)]
mod tests {
    use super::*;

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
