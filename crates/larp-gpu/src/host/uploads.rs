//! Submits uploads from a thread of their own (`LARP_UPLOAD_THREAD=1`; off by default).
//!
//! New data for a frame goes from system memory to the card on a copy queue. LMB records these
//! copies on the thread that submits the frame itself, and the title's next frame waits for that
//! thread. Where the card exposes all of its memory (Resizable BAR), most data is written there
//! directly and little is left to copy. Without it, everything goes this way: 7 of the 45 ms of a
//! frame on a PC with a Ryzen 5 3600 and an RTX 2070 Super.
//!
//! Here the frame's thread only hands over what is to be copied and continues. A thread of ours
//! processes everything for the copy queue in the order it was handed over: the copies, the signals
//! behind them and the waits before them. The copy queue therefore receives exactly what it
//! received before. The other queues are told to wait for a signal that may not have been submitted
//! yet, which Direct3D 12 allows: as before, nothing of a frame is drawn until its copies are done.
//!
//! What the copies read and write is kept until their submission has completed, as
//! `Host::copy_send` requires, and that lies behind the signal this thread gives last. The thread
//! takes no lock that is held while the GPU is waited for.
//!
//! The idea is Tequila's by recompdev (`submit_ahead.rs`, GPL-3.0-or-later), which gives the whole
//! submission to a thread of its own. LMB removed a version of that again because it gained nothing
//! on a PC with Resizable BAR.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};
use windows::core::Interface;

use super::{CopyClass, CopyRef, Host, fail};

const SWITCH: &str = "LARP_UPLOAD_THREAD";
/// Calls per log line: about one line a minute.
const LINE_EVERY: u64 = 20_000;

/// One copy; its two buffers as indices into the job's list.
struct Piece {
    class: CopyClass,
    to: usize,
    from: usize,
    offset: u64,
    at: u64,
    len: u64,
}

enum Job {
    /// Copies ahead of submission `number`, and the buffers they name.
    Copies {
        number: u64,
        pieces: Vec<Piece>,
        buffers: Vec<ID3D12Resource>,
    },
    /// The copy queue's fence, signalled after everything before it.
    Signal(u64),
    /// Nothing that follows runs before this fence has reached this value.
    Wait(ID3D12Fence, u64),
}

/// Jobs handed over and not taken yet.
struct Line {
    jobs: Mutex<VecDeque<Job>>,
    more: Condvar,
}

thread_local! {
    static HERE: Cell<bool> = const { Cell::new(false) };
}

/// Microseconds spent handing over on the frame's thread and submitting on ours; calls and copies
/// so far.
static PASSED_US: AtomicU64 = AtomicU64::new(0);
static SENT_US: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);
static PIECES: AtomicU64 = AtomicU64::new(0);

/// Whether this is the upload thread.
pub(super) fn here() -> bool {
    HERE.get()
}

fn line() -> Option<&'static Line> {
    static LINE: OnceLock<Option<Line>> = OnceLock::new();
    LINE.get_or_init(start).as_ref()
}

fn start() -> Option<Line> {
    if std::env::var(SWITCH).ok().as_deref().map(str::trim) != Some("1") {
        return None;
    }
    if crate::perf_flags::precise_copy_wait() {
        tracing::warn!("uploads: no upload thread together with LARP_PRECISE_COPY_WAIT ({SWITCH})");
        return None;
    }
    // It accesses the queue itself, which exists once this has returned.
    match std::thread::Builder::new()
        .name("larp-uploads".into())
        .spawn(run)
    {
        Ok(_) => {
            tracing::info!("uploads: submitted by a dedicated thread ({SWITCH})");
            Some(Line {
                jobs: Mutex::new(VecDeque::new()),
                more: Condvar::new(),
            })
        }
        Err(e) => {
            tracing::warn!("uploads: upload thread not started: {e} ({SWITCH})");
            None
        }
    }
}

impl Line {
    fn pass(&self, job: Job) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.push_back(job);
        // Our thread only sleeps when there is no work at all.
        let asleep = jobs.len() == 1;
        drop(jobs);
        if asleep {
            self.more.notify_one();
        }
    }

    /// Moves all pending jobs into `taken`, in order; sleeps while there are none.
    fn take(&self, taken: &mut VecDeque<Job>) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        while jobs.is_empty() {
            jobs = self.more.wait(jobs).unwrap_or_else(|e| e.into_inner());
        }
        std::mem::swap(&mut *jobs, taken);
    }
}

fn kept(copies: &[CopyRef<'_>]) -> (Vec<Piece>, Vec<ID3D12Resource>) {
    let mut buffers: Vec<ID3D12Resource> = Vec::new();
    // Copies of the same buffer are usually adjacent.
    let mut last = [usize::MAX; 2];
    let mut place = |side: usize, buffer: &ID3D12Resource| {
        if buffers
            .get(last[side])
            .is_none_or(|b| b.as_raw() != buffer.as_raw())
        {
            last[side] = buffers.len();
            buffers.push(buffer.clone());
        }
        last[side]
    };
    let pieces = copies
        .iter()
        .map(|c| Piece {
            class: c.class,
            to: place(0, c.to),
            from: place(1, c.from),
            offset: c.offset,
            at: c.at,
            len: c.len,
        })
        .collect();
    (pieces, buffers)
}

/// Hands copies over. Returns false if the caller has to submit them itself: there is no such
/// thread, or this is it.
pub(super) fn copies(number: u64, copies: &[CopyRef<'_>]) -> bool {
    if here() {
        return false;
    }
    let Some(line) = line() else { return false };
    let began = Instant::now();
    let (pieces, buffers) = kept(copies);
    PIECES.fetch_add(pieces.len() as u64, Ordering::Relaxed);
    line.pass(Job::Copies {
        number,
        pieces,
        buffers,
    });
    PASSED_US.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
    let calls = CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    if calls.is_multiple_of(LINE_EVERY) {
        let of = |sum: &AtomicU64| sum.swap(0, Ordering::Relaxed) / LINE_EVERY;
        tracing::info!(
            "uploads: the last {LINE_EVERY} calls had {} copies each; passing them on took {} us on the frame's thread, sending them {} us here ({SWITCH})",
            of(&PIECES),
            of(&PASSED_US),
            of(&SENT_US)
        );
    }
    true
}

/// Hands over a signal after everything so far. Returns false if the caller has to give it itself.
pub(super) fn signal(value: u64) -> bool {
    line()
        .inspect(|line| line.pass(Job::Signal(value)))
        .is_some()
}

/// Hands over a wait before everything that follows. Returns false if the caller has to insert it
/// itself.
pub(super) fn wait(fence: &ID3D12Fence, value: u64) -> bool {
    line()
        .inspect(|line| line.pass(Job::Wait(fence.clone(), value)))
        .is_some()
}

fn run() {
    HERE.set(true);
    super::frame_thread();
    // The GPU waits for this thread, so it ranks above the title's worker threads.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    let Some(line) = line() else { return };
    let mut jobs = VecDeque::new();
    loop {
        line.take(&mut jobs);
        let Some(host) = super::host() else { return };
        for job in jobs.drain(..) {
            host.upload_job(job);
        }
    }
}

impl Host {
    fn upload_job(&self, job: Job) {
        match job {
            Job::Copies {
                number,
                pieces,
                buffers,
            } => {
                let began = Instant::now();
                let copies: Vec<CopyRef<'_>> = pieces
                    .iter()
                    .map(|p| CopyRef {
                        class: p.class,
                        to: &buffers[p.to],
                        from: &buffers[p.from],
                        offset: p.offset,
                        at: p.at,
                        len: p.len,
                        shadow: None,
                    })
                    .collect();
                self.copy_send_refs(number, &copies);
                SENT_US.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
            }
            Job::Signal(value) => {
                // SAFETY: our queue and its fence.
                if let Err(e) = unsafe { self.copy_queue.Signal(&self.copy_fence, value) } {
                    fail(format_args!(
                        "the copy queue's fence could not be signalled ({e})"
                    ));
                }
            }
            Job::Wait(fence, value) => {
                // SAFETY: our queue and a live fence, at a value whose signal is on another queue
                // by now.
                if let Err(e) = unsafe { self.copy_queue.Wait(&fence, value) } {
                    fail(format_args!(
                        "the copy queue could not be told to wait ({e})"
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queues::{COMPUTE, GRAPHICS};
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

    const SIZE: usize = 1 << 16;

    fn buffer(host: &Host, kind: D3D12_HEAP_TYPE, state: D3D12_RESOURCE_STATES) -> ID3D12Resource {
        let heap = D3D12_HEAP_PROPERTIES {
            Type: kind,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: SIZE as u64,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let mut made = None;
        // SAFETY: plain descriptions; `made` outlives the call.
        unsafe {
            host.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut made,
            )
        }
        .expect("buffer");
        made.expect("buffer")
    }

    fn mapped(buffer: &ID3D12Resource) -> *mut u8 {
        let mut at = std::ptr::null_mut();
        // SAFETY: a buffer of the PC's memory; `at` outlives the call.
        unsafe { buffer.Map(0, None, Some(&mut at)) }.expect("Map");
        at.cast()
    }

    /// Copies that overwrite each other, waits and signals between them, and lists on the other
    /// queues that read what they wrote: each sees everything copied before it, and nothing later.
    /// With `LARP_UPLOAD_THREAD=1`, through the thread.
    #[test]
    #[ignore = "requires real D3D12 queues"]
    fn what_is_read_is_what_was_copied_before() {
        let host = super::super::host().expect("D3D12 device required");
        let mut submitted = host.submitted.lock().unwrap_or_else(|e| e.into_inner());
        let mut dice = 0x2545_F491_4F6C_DD1Du64;
        let mut roll = move |n: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % n as u64) as usize
        };
        let up = [(); 3].map(|()| {
            buffer(
                host,
                D3D12_HEAP_TYPE_UPLOAD,
                D3D12_RESOURCE_STATE_GENERIC_READ,
            )
        });
        let bytes: [Vec<u8>; 3] =
            std::array::from_fn(|_| (0..SIZE).map(|_| roll(256) as u8).collect());
        for (buffer, bytes) in up.iter().zip(&bytes) {
            // SAFETY: mapped memory of that size.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), mapped(buffer), SIZE) };
        }
        let card =
            [(); 4].map(|()| buffer(host, D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_COMMON));
        let mut should = [(); 4].map(|()| vec![0u8; SIZE]);
        let mut first = true;
        let mut reads = Vec::new();
        for round in 0..120 {
            for _ in 0..1 + roll(3) {
                let mut copies = Vec::new();
                // The first copies write every byte once.
                let n = if first { card.len() } else { 1 + roll(300) };
                for i in 0..n {
                    let (from, to) = (roll(up.len()), if first { i } else { roll(card.len()) });
                    let len = if first { SIZE } else { 1 + roll(4096) };
                    let (offset, at) = (roll(SIZE - len + 1), roll(SIZE - len + 1));
                    should[to][at..at + len].copy_from_slice(&bytes[from][offset..offset + len]);
                    let (offset, at, len) = (offset as u64, at as u64, len as u64);
                    copies.push(CopyRef {
                        class: CopyClass::Heap,
                        to: &card[to],
                        from: &up[from],
                        offset,
                        at,
                        len,
                        shadow: None,
                    });
                }
                first = false;
                host.copy_send_refs(u64::MAX, &copies);
                if roll(4) == 0 {
                    host.geometry_tiles_sent();
                    host.copies_behind_tiles();
                }
            }
            let (queue, which) = ([GRAPHICS, COMPUTE][roll(2)], roll(card.len()));
            host.behind_copies(queue);
            let back = buffer(
                host,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_STATE_COPY_DEST,
            );
            // SAFETY: a list of our own; what it names is kept in `reads` until all of it is done.
            let (allocator, list) = unsafe {
                let ty = host.queues[queue].GetDesc().Type;
                let allocator: ID3D12CommandAllocator =
                    host.device.CreateCommandAllocator(ty).expect("allocator");
                let list: ID3D12GraphicsCommandList = host
                    .device
                    .CreateCommandList(0, ty, &allocator, None::<&ID3D12PipelineState>)
                    .expect("list");
                list.CopyBufferRegion(&back, 0, &card[which], 0, SIZE as u64);
                list.Close().expect("close");
                (allocator, list)
            };
            let lists = [Some(list.cast::<ID3D12CommandList>().expect("list"))];
            let value = host
                .send_lists(&mut submitted, queue, &lists, None)
                .expect("sent");
            // The next copies overwrite what this list reads, so they wait for it, as a list of the
            // title's would require.
            let done = host.fences[queue].clone();
            if !wait(&done, value) {
                // SAFETY: our queue and a signal that is on its way.
                unsafe { host.copy_queue.Wait(&done, value) }.expect("wait");
            }
            reads.push((
                round,
                back,
                should[which].clone(),
                done,
                value,
                allocator,
                list,
            ));
        }
        for (round, back, should, done, value, ..) in &reads {
            // SAFETY: a null event: the call returns once the value is there.
            unsafe {
                done.SetEventOnCompletion(*value, windows::Win32::Foundation::HANDLE::default())
            }
            .expect("done");
            // SAFETY: mapped memory of that size, which no list writes any more.
            let seen = unsafe { std::slice::from_raw_parts(mapped(back), SIZE) };
            let wrong = seen.iter().zip(should).filter(|(a, b)| a != b).count();
            assert_eq!(
                wrong,
                0,
                "bytes that differ in round {round}, by the uploads' own thread: {}",
                line().is_some()
            );
        }
        // SAFETY: a plain question.
        unsafe { host.device.GetDeviceRemovedReason() }.expect("the card is still there");
        println!(
            "{} lists read what was copied before them; the uploads' own thread: {}",
            reads.len(),
            line().is_some()
        );
    }
}
