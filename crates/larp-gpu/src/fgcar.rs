//! Corrects the inputs of FSR frame generation for moving vehicles and their shadows
//! (`LARP_FG_CAR=1`; off by default).
//!
//! FSR 3.1 generates every second frame from the two around it. For each position it decides
//! whether the previous frame showed that position or something in front of it: it carries this
//! frame's depth along the motion vectors to the previous frame and compares it with the nearest
//! depth there (`ffx_frameinterpolation_disocclusion_mask.h`). But a motion vector says where a
//! position was on screen, not how far away it was. Road that has just been uncovered by a car is
//! nearer to the camera by now than the back of the car, although it was behind it one frame ago.
//! With this frame's own depth it passes for something the previous frame showed and gets the back
//! of the car a second time. The shadow under a car lies on the road and has the road's motion
//! vectors, but moves with the car: it is drawn once more behind it, and the road under the car
//! stays bright. Both happen in every second frame only and are therefore seen as flicker.
//!
//! So the library is given two textures of ours. In the depth, static surfaces are as far away as
//! the camera of the previous frame saw them; whatever moves by itself keeps its own depth. In the
//! motion vectors, a position on the road where the previous frame does not fit by the road's
//! movement, but does by that of the vehicle above it, gets the vehicle's. The previous frame is
//! kept for that.
//!
//! The shader, its criteria and its constants are Darner's by TrustNo1 (`earlier_depth.hlsl` and
//! `render/fsr_generated.rs`, commits 3e078e39 and 305be3cc, GPL-3.0-or-later). Its author tested
//! it with AMD's library on a synthetic road, not in the title.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::host::transition;

const SOURCE: &str = r"
cbuffer Frame : register(b0) {
    row_major float4x4 to_earlier;  // From this camera's clip space to the previous one's (row vectors, no jitter).
    uint2 size;                     // The render resolution.
    uint2 vectors_size;             // The part of the motion vectors' texture that is used.
    float2 scale;                   // Converts a motion vector to pixels.
    uint2 shown;                    // The size of both frames; 0: there is no previous one.
};
Texture2D<float> depth_in : register(t0);
Texture2D<float2> vectors : register(t1);
Texture2D<float4> picture : register(t2);
Texture2D<float4> before : register(t3);
RWTexture2D<float> depth_out : register(u0);
RWTexture2D<float2> vectors_out : register(u1);

float2 raw(float2 uv) {
    return vectors.Load(int3(uv * float2(vectors_size), 0));
}

// In pixels of the render resolution.
float2 moves(float2 v) {
    return v * scale / float2(vectors_size) * float2(size);
}

bool stands_still(float2 uv, float depth, out float was_depth) {
    float4 was = mul(float4(uv.x * 2 - 1, 1 - uv.y * 2, depth, 1), to_earlier);
    float2 stands = (was.xy / was.w * float2(0.5, -0.5) + 0.5 - uv) * float2(size);
    was_depth = saturate(was.z / was.w);
    // (The frame is jittered by fractions of a pixel, and motion vectors have low precision.)
    return was.w > 0 && distance(stands, moves(raw(uv))) <= 1 + 0.06 * length(stands);
}

float light(Texture2D<float4> from, float2 uv) {
    float3 c = max(from.Load(int3(clamp(uv, 0, 0.99999) * float2(shown), 0)).rgb, 0);
    float l = dot(c, float3(0.25, 0.5, 0.25));
    // (Also for values above 1.)
    return l > 1 ? 2 - 1 / l : l;
}

// The difference between the neighbourhood of a position and that in the previous frame, displaced
// by `moved` pixels.
float differs(float2 uv, float2 moved) {
    float all = 0;
    for (int y = -1; y <= 1; y++)
        for (int x = -1; x <= 1; x++) {
            float2 at = uv + float2(x, y) * 2 / float2(size);
            all += abs(light(picture, at) - light(before, at + moved / float2(size)));
        }
    return all / 9;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size))
        return;
    float depth = depth_in.Load(int3(id.xy, 0));
    float2 uv = (float2(id.xy) + 0.5) / float2(size);
    float was_depth;
    bool still = stands_still(uv, depth, was_depth);
    float2 here = raw(uv);
    float2 moved = moves(here);
    float2 with = here;
    float far = still ? was_depth : depth;
    if (still && shown.x != 0 && length(moved) >= 2) {
        float road = differs(uv, moved);
        if (road >= 0.05) {
            // The vehicle is above its shadow: up to a fifth of the frame's height.
            [loop] for (int i = 1; i <= 20; i++) {
                float2 up = uv - float2(0, i * 0.01);
                if (up.y < 0)
                    break;
                float there = depth_in.Load(int3(up * float2(size), 0));
                float unused;
                if (!stands_still(up, there, unused)) {
                    float2 its = raw(up);
                    if (differs(uv, moves(its)) < 0.4 * road) {
                        far = depth;
                        with = its;
                    }
                    break;
                }
            }
        }
    }
    depth_out[id.xy] = far;
    vectors_out[id.xy] = with;
}
";

const WORDS: u32 = 24;
/// t0 to t3, u0 and u1.
const READS: u32 = 4;
const TABLE: u32 = READS + 2;
/// More than there are of our lists in flight.
const TABLES: u32 = 16;
/// The resting state of the inputs and the frame, of the outputs, and of our copy of the frame.
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
/// Frames after which the log reports.
const COUNTED: u32 = 1000;

/// The shader's constants for a frame.
pub(crate) struct Given<'a> {
    pub depth: &'a ID3D12Resource,
    pub vectors: &'a ID3D12Resource,
    /// The frame that the next one is interpolated from.
    pub picture: &'a ID3D12Resource,
    pub render: [u32; 2],
    pub vectors_size: [u32; 2],
    pub vectors_scale: [f32; 2],
    /// From this camera's clip space to the previous one's; `None`: the history starts anew with
    /// this frame.
    pub to_earlier: Option<[[f32; 4]; 4]>,
}

struct Pass {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    views: ID3D12DescriptorHeap,
    next: AtomicU32,
}

// SAFETY: D3D12 objects are free-threaded.
unsafe impl Send for Pass {}
// SAFETY: as above.
unsafe impl Sync for Pass {}

/// A texture's width, height and format.
type Like = (u64, u32, i32);

/// Our textures, one per size and format: a list in flight may still use one of another.
struct Made {
    /// The depth and the motion vectors.
    pairs: Vec<([u32; 2], [ID3D12Resource; 2])>,
    pictures: Vec<(Like, ID3D12Resource)>,
    /// Which of the two holds the previous frame.
    before: Option<Like>,
}
// SAFETY: as above.
unsafe impl Send for Made {}
static MADE: Mutex<Made> = Mutex::new(Made {
    pairs: Vec::new(),
    pictures: Vec::new(),
    before: None,
});
/// After a failure: the length of the pause, and how many frames of it are left. A temporary fault,
/// such as no memory for a texture or another resolution while the upscaler changes, therefore does
/// not switch the correction off for the session. A permanent one costs an attempt now and then:
/// each pause is twice as long as the one before.
static PAUSE: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
/// The first pause, in frames.
const FIRST_PAUSE: u32 = 100;
/// Frames since the start, and those of them with a previous camera.
static SEEN: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];

fn wanted() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        matches!(
            std::env::var("LARP_FG_CAR").ok().as_deref().map(str::trim),
            Some("1" | "on")
        )
    })
}

fn pass(device: &ID3D12Device) -> Result<&'static Pass, String> {
    static PASS: OnceLock<Result<Pass, String>> = OnceLock::new();
    PASS.get_or_init(|| make(device))
        .as_ref()
        .map_err(Clone::clone)
}

fn make(device: &ID3D12Device) -> Result<Pass, String> {
    let range = |kind, count, at| D3D12_DESCRIPTOR_RANGE {
        RangeType: kind,
        NumDescriptors: count,
        BaseShaderRegister: 0,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: at,
    };
    let ranges = [
        range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, READS, 0),
        range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, TABLE - READS, READS),
    ];
    let params = [
        crate::host::root_param_constants(0, WORDS),
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                    NumDescriptorRanges: ranges.len() as u32,
                    pDescriptorRanges: ranges.as_ptr(),
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let root = crate::host::root_signature_from_params(device, &params)
        .map_err(|e| format!("no root signature ({e})"))?;
    let code = crate::host::compile(
        SOURCE,
        windows::core::s!("main"),
        windows::core::s!("cs_5_1"),
    )
    .map_err(|e| format!("the program did not compile ({e})"))?;
    // SAFETY: the description points at the live code and root signature through the call; plain
    // creation of a heap.
    let (pipeline, views) = unsafe {
        let pipeline = device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            })
            .map_err(|e| format!("no pipeline ({e})"))?;
        let views = device
            .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: TABLE * TABLES,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
            .map_err(|e| format!("no heap ({e})"))?;
        (pipeline, views)
    };
    Ok(Pass {
        root,
        pipeline,
        views,
        next: AtomicU32::new(0),
    })
}

/// Creates the shader's pipeline at start and logs the result.
pub(crate) fn prepare() {
    if !wanted() {
        return;
    }
    match crate::host::host()
        .ok_or_else(|| "no host device".to_owned())
        .and_then(|host| pass(&host.device).map(|_| ()))
    {
        Ok(()) => tracing::info!(
            "frame generation: FSR gets corrected depth and motion vectors for vehicles (LARP_FG_CAR)"
        ),
        Err(why) => {
            tracing::warn!("frame generation: FSR gets uncorrected depth and motion vectors: {why}")
        }
    }
}

/// Whether this frame falls into the pause after a failure.
fn pauses() -> bool {
    let left = PAUSE[1].load(Relaxed);
    if left != 0 {
        PAUSE[1].store(left - 1, Relaxed);
    }
    left != 0
}

/// Records a failure. Returns the pause that begins with it, in frames: [`FIRST_PAUSE`], and from
/// then on twice the last.
fn gave_up() -> u32 {
    let pause = match PAUSE[0].load(Relaxed) {
        0 => FIRST_PAUSE,
        last => last.saturating_mul(2),
    };
    PAUSE[0].store(pause, Relaxed);
    PAUSE[1].store(pause, Relaxed);
    pause
}

/// Records the corrected depth and motion vectors for the library into `list`, and keeps the frame
/// for the next one. Both are in [`REST`], as the inputs and the frame are. `None` if it is not
/// asked for, if the history starts anew, or if it is not possible, now or in the pause after a
/// failure; the uncorrected inputs are used then.
pub(crate) fn inputs(list: &ID3D12GraphicsCommandList, f: &Given) -> Option<[ID3D12Resource; 2]> {
    if !wanted() {
        return None;
    }
    let made = if pauses() {
        None
    } else {
        match record(list, f) {
            Ok(made) => {
                PAUSE[0].store(0, Relaxed);
                made
            }
            Err(why) => {
                // By the next attempt, the kept frame is out of date.
                MADE.lock().unwrap_or_else(|e| e.into_inner()).before = None;
                let pause = gave_up();
                tracing::warn!(
                    "frame generation: FSR gets uncorrected depth and motion vectors for the next {pause} frames: {why} (LARP_FG_CAR)"
                );
                None
            }
        }
    };
    if SEEN[0].load(Relaxed) < COUNTED {
        let with =
            SEEN[1].fetch_add(u32::from(made.is_some()), Relaxed) + u32::from(made.is_some());
        if SEEN[0].fetch_add(1, Relaxed) + 1 == COUNTED {
            tracing::info!(
                "frame generation: {with} of the first {COUNTED} frames had a previous camera and were corrected (LARP_FG_CAR)"
            );
        }
    }
    made
}

fn words(f: &Given, to_earlier: &[[f32; 4]; 4], shown: [u32; 2]) -> [u32; WORDS as usize] {
    let mut words = [0; WORDS as usize];
    words
        .iter_mut()
        .zip(to_earlier.iter().flatten())
        .for_each(|(w, v)| *w = v.to_bits());
    words[16..18].copy_from_slice(&f.render);
    words[18..20].copy_from_slice(&f.vectors_size);
    // (As passed to AMD's library: a scale of 0 means none.)
    words[20..22].copy_from_slice(
        &f.vectors_scale
            .map(|v| if v == 0.0 { 1.0f32 } else { v }.to_bits()),
    );
    words[22..].copy_from_slice(&shown);
    words
}

/// Creates one of our textures.
fn texture(
    (width, height, format): Like,
    flags: D3D12_RESOURCE_FLAGS,
) -> Result<ID3D12Resource, String> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: width,
        Height: height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT(format),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Flags: flags,
        ..Default::default()
    };
    crate::dlssfg::texture(&desc, REST).ok_or_else(|| "no texture for it".to_owned())
}

const INTO: [DXGI_FORMAT; 2] = [DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R16G16_FLOAT];

fn record(
    list: &ID3D12GraphicsCommandList,
    f: &Given,
) -> Result<Option<[ID3D12Resource; 2]>, String> {
    let device = &crate::host::host().ok_or("no host device")?.device;
    let pass = pass(device)?;
    // SAFETY: plain queries of live textures.
    let [depth, vectors, picture] =
        unsafe { [f.depth.GetDesc(), f.vectors.GetDesc(), f.picture.GetDesc()] };
    if (
        picture.MipLevels,
        picture.DepthOrArraySize,
        picture.SampleDesc.Count,
    ) != (1, 1, 1)
    {
        return Err("the picture is no plain one".to_owned());
    }
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let like = (picture.Width, picture.Height, picture.Format.0);
    let kept = match made.pictures.iter().find(|(of, _)| *of == like) {
        Some((_, texture)) => texture.clone(),
        None => {
            let texture = texture(like, D3D12_RESOURCE_FLAG_NONE)?;
            made.pictures.push((like, texture.clone()));
            texture
        }
    };
    let there = made.before.take() == Some(like);
    let found = match f
        .to_earlier
        .filter(|m| m.iter().flatten().all(|v| v.is_finite()))
    {
        Some(to_earlier) => {
            let holds = |d: &D3D12_RESOURCE_DESC, of: [u32; 2]| {
                d.Width >= u64::from(of[0]) && d.Height >= of[1]
            };
            if !holds(&depth, f.render)
                || !holds(&vectors, f.vectors_size)
                || f.render.contains(&0)
                || f.vectors_size.contains(&0)
            {
                return Err(
                    "the frame's depth or its motion vectors are smaller than it says".to_owned(),
                );
            }
            if f.vectors_size != f.render {
                return Err("the motion vectors are of another size than the depth".to_owned());
            }
            let size = [
                u32::try_from(depth.Width).map_err(|_| "a depth texture without a size")?,
                depth.Height,
            ];
            let into = match made.pairs.iter().find(|(of, _)| *of == size) {
                Some((_, pair)) => pair.clone(),
                None => {
                    let of = |format: DXGI_FORMAT| {
                        texture(
                            (depth.Width, depth.Height, format.0),
                            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                        )
                    };
                    let pair = [of(INTO[0])?, of(INTO[1])?];
                    made.pairs.push((size, pair.clone()));
                    pair
                }
            };
            let shown = [picture.Width as u32, picture.Height];
            let words = words(f, &to_earlier, if there { shown } else { [0; 2] });
            let slot = pass.next.fetch_add(1, Relaxed) % TABLES * TABLE;
            // SAFETY: an open list; live textures in the states named, which they are left in;
            // slots of our heap that no list in flight names any more; what the list names lives
            // for the run, or until it has run (the caller's).
            unsafe {
                let step =
                    device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV);
                let first = pass.views.GetCPUDescriptorHandleForHeapStart().ptr;
                let cpu = |at: usize| D3D12_CPU_DESCRIPTOR_HANDLE {
                    ptr: first + (slot * step) as usize + at * step as usize,
                };
                let seen = [
                    (f.depth, depth.Format),
                    (f.vectors, vectors.Format),
                    (f.picture, picture.Format),
                    (&kept, picture.Format),
                ];
                for (at, (texture, format)) in seen.into_iter().enumerate() {
                    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        Format: crate::mvfg::read_format(format),
                        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                            Texture2D: D3D12_TEX2D_SRV {
                                MipLevels: 1,
                                ..Default::default()
                            },
                        },
                    };
                    device.CreateShaderResourceView(texture, Some(&desc), cpu(at));
                }
                for (at, (texture, format)) in into.iter().zip(INTO).enumerate() {
                    let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: format,
                        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                            Texture2D: D3D12_TEX2D_UAV {
                                MipSlice: 0,
                                PlaneSlice: 0,
                            },
                        },
                    };
                    device.CreateUnorderedAccessView(
                        texture,
                        None::<&ID3D12Resource>,
                        Some(&desc),
                        cpu(READS as usize + at),
                    );
                }
                list.ResourceBarrier(
                    &into
                        .each_ref()
                        .map(|t| transition(t, REST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)),
                );
                list.SetDescriptorHeaps(&[Some(pass.views.clone())]);
                list.SetComputeRootSignature(&pass.root);
                list.SetPipelineState(&pass.pipeline);
                list.SetComputeRoot32BitConstants(0, WORDS, words.as_ptr().cast(), 0);
                let table =
                    pass.views.GetGPUDescriptorHandleForHeapStart().ptr + u64::from(slot * step);
                list.SetComputeRootDescriptorTable(1, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: table });
                list.Dispatch(f.render[0].div_ceil(8), f.render[1].div_ceil(8), 1);
                list.ResourceBarrier(
                    &into
                        .each_ref()
                        .map(|t| transition(t, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, REST)),
                );
            }
            Some(into)
        }
        None => None,
    };
    // This frame is the previous one for the next.
    unsafe {
        list.ResourceBarrier(&[
            transition(f.picture, REST, D3D12_RESOURCE_STATE_COPY_SOURCE),
            transition(&kept, REST, D3D12_RESOURCE_STATE_COPY_DEST),
        ]);
        list.CopyResource(&kept, f.picture);
        list.ResourceBarrier(&[
            transition(f.picture, D3D12_RESOURCE_STATE_COPY_SOURCE, REST),
            transition(&kept, D3D12_RESOURCE_STATE_COPY_DEST, REST),
        ]);
    }
    made.before = Some(like);
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_compiles() {
        crate::host::compile(
            SOURCE,
            windows::core::s!("main"),
            windows::core::s!("cs_5_1"),
        )
        .unwrap();
    }

    #[test]
    fn a_try_that_fails_is_followed_by_a_pause_twice_as_long_each_time() {
        assert!(!pauses(), "none before the first");
        assert_eq!(gave_up(), FIRST_PAUSE);
        assert_eq!((0..150).filter(|_| pauses()).count(), 100);
        assert_eq!(gave_up(), 200);
        assert_eq!((0..500).filter(|_| pauses()).count(), 200);
        // After a success, the next failure starts with the first pause again.
        PAUSE[0].store(0, Relaxed);
        assert_eq!(gave_up(), FIRST_PAUSE);
        PAUSE.iter().for_each(|p| p.store(0, Relaxed));
    }
}
