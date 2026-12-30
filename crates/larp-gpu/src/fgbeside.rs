//! Runs FSR frame generation on a compute queue of its own, beside the next frame
//! (`LARP_FG_BESIDE=1`; off by default).
//!
//! A generated frame is compute work only, a few milliseconds at 2560x1440. LMB submits it to the
//! graphics queue behind the frame it belongs to, and the next frame waits until it is through.
//! That next frame begins with shadow maps and geometry, which keep the vertex units busy and leave
//! most of the shader units idle. So the generated frame goes to a compute queue: the graphics
//! queue only copies the finished frame aside and continues with the next one.
//!
//! - One list on the graphics queue makes the copies; [`Beside::ready`] is signalled behind it.
//! - The second list, on our queue, waits for that and generates the frame. It signals the
//!   presenter's own fence, which the present queue already waits for before it shows the frame.
//! - Our copies then rest in COMMON ([`rest`]): a compute queue does not know the pixel shader
//!   states, and both other queues can read them from there without a barrier.
//! - A list on the graphics queue that touches what the second list used waits for it
//!   ([`Beside::behind`]).
//!
//! That a queue of its own works for this, and what it needs, was shown by Leila (tshadofr,
//! `LEILA_FG_OFFLOAD`) and by port-gellhorn (luannzin, `GELLHORN_FG_BESIDE`: 0.8 of 2.5 ms per
//! frame at 2560x1440 on an RX 7600), both GPL-3.0-or-later. The code here is written for LMB's
//! presenter.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::host::Host;

/// Generated frames after which the log reports.
const COUNTED: u32 = 1000;

/// Whether the value turns it on (`1` or `on`).
pub(crate) fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        matches!(
            std::env::var("LARP_FG_BESIDE")
                .ok()
                .as_deref()
                .map(str::trim),
            Some("1" | "on")
        )
    })
}

/// The resting state of the presenter's copy of the frame and of the generated ones.
pub(crate) fn rest() -> D3D12_RESOURCE_STATES {
    rest_if(wanted())
}

fn rest_if(beside: bool) -> D3D12_RESOURCE_STATES {
    if beside {
        D3D12_RESOURCE_STATE_COMMON
    } else {
        crate::dlssfg::PICTURE_REST
    }
}

struct List {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    /// The presenter's fence value of its last execution.
    sent: u64,
}

/// The compute queue and its command lists.
pub(crate) struct Beside {
    queue: ID3D12CommandQueue,
    /// Signalled on the graphics queue after the copies.
    ready: ID3D12Fence,
    lists: Vec<List>,
    /// The list being recorded, and what the graphics queue waits for before the copies.
    open: Option<(usize, u64)>,
    /// The presenter's fence value of the last frame generated here.
    last: u64,
    /// Set after an error: generation stays on the graphics queue from then on.
    off: bool,
    /// Whether the last second list was not submitted.
    missed: bool,
}

/// A list whose last execution has completed.
fn free(sent: impl Iterator<Item = u64>, finished: u64) -> Option<usize> {
    sent.into_iter().position(|s| s <= finished)
}

/// The presenter's fence value that a list on the graphics queue has to wait for (0: none). With a
/// second list behind it that is `slot`, the last frame generated into the same textures; without
/// one, the last frame generated here at all.
fn waits(open: Option<u64>, last: u64, finished: u64) -> u64 {
    let behind = open.unwrap_or(last);
    if behind > finished { behind } else { 0 }
}

impl Beside {
    /// Creates the queue if it is asked for and possible.
    pub(crate) fn new(host: &Host) -> Option<Beside> {
        if !wanted() {
            return None;
        }
        let desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
            ..Default::default()
        };
        // SAFETY: plain creation of objects.
        let made = unsafe {
            host.device
                .CreateCommandQueue::<ID3D12CommandQueue>(&desc)
                .and_then(|queue| {
                    Ok((
                        queue,
                        host.device
                            .CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE)?,
                    ))
                })
        };
        match made {
            Ok((queue, ready)) => {
                crate::host::name(&queue, || "frame generation, beside".to_owned());
                tracing::info!(
                    "frame generation: FSR runs on a compute queue of its own (LARP_FG_BESIDE)"
                );
                Some(Beside {
                    queue,
                    ready,
                    lists: Vec::new(),
                    open: None,
                    last: 0,
                    off: false,
                    missed: false,
                })
            }
            Err(error) => {
                tracing::warn!(%error, "frame generation: compute queue not created; it stays on the graphics queue (LARP_FG_BESIDE)");
                None
            }
        }
    }

    /// Opens the second list for a frame whose copies go where the frame of fence value `slot` was
    /// generated. `None` on failure; the frame is then generated on the graphics queue.
    pub(crate) fn open(
        &mut self,
        device: &ID3D12Device,
        finished: u64,
        slot: u64,
    ) -> Option<ID3D12GraphicsCommandList> {
        if self.off || self.open.is_some() {
            return None;
        }
        // SAFETY: plain creation; an allocator is reset once its list's last run has finished.
        let opened = unsafe {
            (|| -> windows::core::Result<usize> {
                if let Some(i) = free(self.lists.iter().map(|l| l.sent), finished) {
                    let l = &self.lists[i];
                    l.allocator.Reset()?;
                    l.list.Reset(&l.allocator, None)?;
                    return Ok(i);
                }
                let allocator: ID3D12CommandAllocator =
                    device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
                // (A new list is created open.)
                let list: ID3D12GraphicsCommandList = device.CreateCommandList(
                    0,
                    D3D12_COMMAND_LIST_TYPE_COMPUTE,
                    &allocator,
                    None,
                )?;
                self.lists.push(List {
                    allocator,
                    list,
                    sent: 0,
                });
                Ok(self.lists.len() - 1)
            })()
        };
        match opened {
            Ok(i) => {
                self.open = Some((i, slot));
                Some(self.lists[i].list.clone())
            }
            Err(error) => {
                self.give_up(&error);
                None
            }
        }
    }

    /// Whether a second list is open, in which case the first signals [`Beside::ready`] and not the
    /// presenter's fence.
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(crate) fn ready(&self) -> &ID3D12Fence {
        &self.ready
    }

    /// See [`waits`].
    pub(crate) fn behind(&self, finished: u64) -> u64 {
        waits(self.open.map(|(_, slot)| slot), self.last, finished)
    }

    /// Submits the second list behind the first, which signals [`Beside::ready`] with `value`, and
    /// signals `fence` with `value` after it. If that fails, the graphics queue signals it, as it
    /// does without a second list.
    pub(crate) fn send(&mut self, host: &Host, fence: &ID3D12Fence, value: u64) {
        let Some((i, _)) = self.open.take() else {
            return;
        };
        // SAFETY: a list of ours that is closed here, our queue, and live fences.
        let sent = unsafe {
            (|| -> windows::core::Result<()> {
                self.lists[i].list.Close()?;
                let list: ID3D12CommandList = self.lists[i].list.cast()?;
                self.queue.Wait(&self.ready, value)?;
                crate::residency::execute(&self.queue, &[Some(list)])?;
                self.queue.Signal(fence, value)
            })()
        };
        if let Err(error) = sent {
            self.missed = true;
            self.give_up(&error);
            let last = self.last;
            // SAFETY: live fences. The last picture made here has signalled first: the fence
            // doesn't go back.
            let _ = host.with_queue(crate::queues::GRAPHICS, |graphics| unsafe {
                graphics.Wait(fence, last)?;
                graphics.Signal(fence, value)
            });
            return;
        }
        self.lists[i].sent = value;
        self.last = value;
        count();
    }

    /// Whether the second list opened for this frame did not run. One that is still open is closed.
    pub(crate) fn not_sent(&mut self) -> bool {
        if let Some((i, _)) = self.open.take() {
            self.missed = true;
            // SAFETY: an open list of ours.
            if let Err(error) = unsafe { self.lists[i].list.Close() } {
                self.give_up(&error);
            }
        }
        std::mem::take(&mut self.missed)
    }

    fn give_up(&mut self, error: &windows::core::Error) {
        // (The lists are kept: one of them may still be executing.)
        self.off = true;
        tracing::warn!(%error, "frame generation: compute queue failed; back to the graphics queue (LARP_FG_BESIDE)");
    }
}

fn count() {
    static MADE: AtomicU32 = AtomicU32::new(0);
    if MADE.load(Relaxed) < COUNTED && MADE.fetch_add(1, Relaxed) + 1 == COUNTED {
        tracing::info!(
            "frame generation: {COUNTED} frames generated on the compute queue (LARP_FG_BESIDE)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_used_again_once_it_has_run() {
        assert_eq!(free([].into_iter(), 9), None);
        assert_eq!(free([4, 5].into_iter(), 3), None);
        assert_eq!(free([5, 4].into_iter(), 4), Some(1));
        assert_eq!(free([0].into_iter(), 0), Some(0));
    }

    #[test]
    fn the_graphics_queue_waits_only_for_what_it_touches() {
        // On the compute queue: the copies overwrite the input of the frame before last, not of the
        // last one.
        assert_eq!(waits(Some(8), 9, 7), 8);
        assert_eq!(waits(Some(8), 9, 8), 0);
        assert_eq!(waits(Some(0), 9, 7), 0, "nothing was made there yet");
        // Back on the graphics queue after that: the library's own textures are shared, and the
        // fence must not go backwards.
        assert_eq!(waits(None, 9, 8), 9);
        assert_eq!(waits(None, 9, 9), 0);
        assert_eq!(waits(None, 0, 0), 0);
    }

    #[test]
    fn without_the_switch_the_pictures_rest_as_ever() {
        assert_eq!(rest_if(false), crate::dlssfg::PICTURE_REST);
        assert_eq!(rest_if(true), D3D12_RESOURCE_STATE_COMMON);
        // Textures in COMMON can be read by copies and pixel shaders without a barrier, but not
        // written.
        let read = D3D12_RESOURCE_STATE_COPY_SOURCE | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        assert_eq!(crate::dlssfg::PICTURE_REST, read);
    }
}
