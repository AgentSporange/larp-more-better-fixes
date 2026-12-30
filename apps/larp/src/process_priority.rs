//! Raises the priority class of the process by one step (`LARP_PROCESS_PRIORITY=above`; off by
//! default).
//!
//! At normal priority, a browser, a chat client or an updater that wakes up competes with the title
//! on equal terms and preempts one of its threads. On a processor with six cores that is sooner or
//! later a thread the others are waiting for. `ABOVE_NORMAL_PRIORITY_CLASS` puts the process one
//! class above them. The order among its own threads does not change, as their priorities are
//! relative to the class. Higher classes would compete with Windows' own work and are not offered.

use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, NORMAL_PRIORITY_CLASS,
    SetPriorityClass,
};

const SWITCH: &str = "LARP_PROCESS_PRIORITY";

fn wanted(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim().eq_ignore_ascii_case("above"))
}

/// Call before the title runs.
pub fn install() {
    if !wanted(std::env::var(SWITCH).ok().as_deref()) {
        return;
    }
    // SAFETY: plain calls about this process.
    let (now, done) = unsafe {
        let now = GetPriorityClass(GetCurrentProcess());
        // A class set from outside, such as in the Task Manager, is respected.
        (
            now,
            now == NORMAL_PRIORITY_CLASS
                && SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS) != 0,
        )
    };
    if done {
        tracing::info!("process priority: above normal ({SWITCH})");
    } else {
        tracing::info!("process priority: unchanged, {now:#x} ({SWITCH})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_above_counts() {
        assert_eq!(
            [
                None,
                Some(""),
                Some("1"),
                Some("high"),
                Some("above"),
                Some(" Above ")
            ]
            .map(wanted),
            [false, false, false, false, true, true]
        );
    }
}
