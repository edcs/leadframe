// Ported from KiCad: none (Leadframe's clock for time budgets)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A monotonic clock in milliseconds, for work done to a time budget. `std::time::Instant`
//! panics in the browser, so there it is `performance.now()`.

/// Milliseconds since some fixed moment.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn now_ms() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
}

#[cfg(target_arch = "wasm32")]
mod js {
    use wasm_bindgen::prelude::wasm_bindgen;

    #[wasm_bindgen]
    extern "C" {
        /// `performance.now()`, in a window or a worker.
        #[wasm_bindgen(js_namespace = performance, js_name = now)]
        pub fn performance_now() -> f64;
    }
}

/// Milliseconds since some fixed moment.
#[cfg(target_arch = "wasm32")]
pub(crate) fn now_ms() -> f64 {
    js::performance_now()
}
