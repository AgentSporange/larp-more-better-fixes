//! Fixes for individual shaders of the title, each with a switch of its own (`1`: on; anything
//! else: as before).
//!
//! They are rules like those of [`super::CODE`], but kept apart from them: neither the translator's
//! identity nor the digest of its data includes this file, and the lines that use it stand in a
//! hook scope of their own (`program repairs`), which both leave out. Existing translations
//! therefore stay valid. A fix that is on enters the cache key of the shaders it names, and of no
//! other: through [`super::rules_for`], and through [`repair_mark`] for the native shaders, which
//! are keyed by their container alone.
use super::{Code, Feed};
use std::sync::OnceLock;

pub(crate) struct Repair {
    switch: &'static str,
    what: &'static str,
    /// The shaders, by their hash.
    programs: &'static [u64],
    code: &'static [Code],
}

const REPAIRS: &[Repair] = &[
    Repair {
        switch: "LARP_FAR_TREES",
        what: "distant trees and plants",
        programs: &[
            0x038b_dace_6570_bb21,
            0x1c4b_3c05_47e3_e6fa,
            0x508b_d37c_5156_bbe2,
            0x651c_3e09_4924_61e5,
            0x6798_8243_e32a_d516,
            0xa808_75c4_2562_d595,
        ],
        code: FAR_TREES,
    },
    Repair {
        switch: "LARP_SUN_TILES",
        what: "dark squares in sunlight",
        programs: &[0x2f03_a2df_1050_3cef, 0x6298_cb5b_feb3_8e94],
        code: SUN_TILES,
    },
    Repair {
        switch: "LARP_LIGHT_EDGES",
        what: "lights at tile edges",
        programs: &[0x5ad3_a82b_1c3c_c63a],
        code: LIGHT_EDGES,
    },
    Repair {
        switch: "LARP_EMITTER_COUNTS",
        what: "particle emitter counts",
        programs: &[0x369c_be90_6ea7_2764],
        code: EMITTER_COUNTS,
    },
    Repair {
        switch: "LARP_RAY_PEOPLE",
        what: "skin layers in ray tracing",
        programs: &[
            0x0ae6_9044_bfd1_5035,
            0x1a10_89a1_8f7f_f5f8,
            0x203f_78ef_ece5_bbdf,
            0x38e7_dedf_37c9_0130,
            0x4e69_dc87_70bf_27fc,
            0x52ab_310c_43b9_f99c,
            0x5c10_a560_26ce_13dd,
            0x695f_ebfd_5efc_ed05,
            0x7b95_6e1f_6d56_609f,
            0x810e_4e3c_f423_7f07,
            0x82d4_69a7_fec6_4cb4,
            0x842d_e0c3_2bc8_dcc5,
            0x9674_4a8c_d6c0_588f,
            0xa126_6cc7_391a_e0d6,
            0xa732_84b6_0aa3_03ed,
            0xb740_639a_48e6_88c6,
            0xbe85_f65a_5865_6cec,
            0xdbdb_f362_9872_7135,
            0xe2b8_58e5_6873_1a51,
            0xf018_c205_b519_9d39,
            0xfcd4_5c3d_0020_311b,
        ],
        code: RAY_PEOPLE,
    },
    // Their code is not patched: the optimizer asks [`road_normals`].
    Repair {
        switch: ROADS,
        what: "dark specks on roads in headlights",
        programs: &[
            0x023e_53b0_8ce0_1357,
            0x0746_f240_954d_3125,
            0x1359_95ff_ecbc_861a,
            0x149e_9a12_03ec_ddb3,
            0x17f0_5cc0_a2ff_4316,
            0x1dd9_6b17_7b71_fda2,
            0x2af2_776a_4074_8f7f,
            0x3c42_417f_3375_057e,
            0x419e_bf0b_f457_bb1c,
            0x4963_85b7_a540_0d0e,
            0x52c5_4614_953c_faf4,
            0x54fa_c5d3_e86f_9aa3,
            0x5a94_c88f_2ee4_0bc8,
            0x5bfc_2711_d761_4aac,
            0x64d9_a8c6_5c92_7eaf,
            0x6687_e330_10d0_4fa8,
            0x67e0_5575_327a_87af,
            0x6b6d_b9f1_a526_daeb,
            0x6c3a_24ab_3406_c760,
            0x6de7_0414_a201_c811,
            0x6e9e_6af0_7741_8e4b,
            0x6fa6_7c6b_b8d4_2ea3,
            0x70cb_520e_f827_5799,
            0x71f3_18de_cc12_33b0,
            0x7302_48aa_a698_7cc1,
            0x7da1_402a_bc1d_4af4,
            0x811d_ef3a_36d9_1267,
            0x89a4_90ad_57e1_8211,
            0x95d1_4fac_2a5b_5840,
            0xb6b2_c652_37da_725c,
            0xb77b_6edd_733f_b420,
            0xb99b_21da_73f6_267e,
            0xbb23_eaac_564f_1d86,
            0xbba9_63a7_3239_297d,
            0xcbfe_ba8f_ce1d_d1ae,
            0xce86_cdee_a9f1_b2c7,
            0xd4f7_cbbb_f181_e452,
            0xd54b_a0ff_001d_abdd,
            0xe5b2_121a_02f4_f741,
            0xec61_eb0b_02eb_d410,
            0xf583_acad_6877_a928,
            0xf6f8_ce9d_dc56_4d30,
        ],
        code: &[],
    },
];

/// Which of [`REPAIRS`] are on, in the order of the table.
fn on() -> &'static [bool] {
    static ON: OnceLock<Vec<bool>> = OnceLock::new();
    ON.get_or_init(|| {
        REPAIRS
            .iter()
            .map(|r| std::env::var(r.switch).is_ok_and(|v| v.trim() == "1"))
            .collect()
    })
}

fn active() -> impl Iterator<Item = &'static Repair> {
    REPAIRS
        .iter()
        .zip(on())
        .filter(|(_, on)| **on)
        .map(|(repair, _)| repair)
}

/// The rules of the fixes that are on.
pub(super) fn code() -> impl Iterator<Item = &'static Code> {
    active().flat_map(|repair| repair.code)
}

/// The switch of each fix that is on and what it fixes, for the log.
pub fn repairs_on() -> Vec<(&'static str, &'static str)> {
    active()
        .map(|repair| (repair.switch, repair.what))
        .collect()
}

/// A number for what the fixes that are on make of `program`; `None` where they leave it alone.
pub fn repair_mark(program: u64) -> Option<u64> {
    let mut mark = super::code_key(b"program repairs v1");
    let mut any = false;
    let mut add = |bytes: &[u8]| mark = mark.rotate_left(7) ^ super::code_key(bytes);
    for repair in active().filter(|repair| repair.programs.contains(&program)) {
        any = true;
        add(repair.switch.as_bytes());
        for rule in repair.code {
            add(&(rule.len as u64).to_le_bytes());
            add(&rule.fnv.to_le_bytes());
            add(&(rule.from as u64).to_le_bytes());
            add(&(rule.to as u64).to_le_bytes());
            rule.words.iter().for_each(|word| add(&word.to_le_bytes()));
        }
    }
    any.then_some(mark)
}

const ROADS: &str = "LARP_ROAD_NORMALS";

/// Whether `program` is a road material whose normal maps get explicit gradients
/// (`Module::road_normal_gradients`).
pub(crate) fn road_normals(program: u64) -> bool {
    active().any(|repair| repair.switch == ROADS && repair.programs.contains(&program))
}

const REPAIRS_TAG: u64 = 0x4c41_425f_5250_5253;

/// [`repair_mark`] for [`super::rules_for`].
pub(super) fn feed(program: u64, f: &mut Feed) -> bool {
    let Some(mark) = repair_mark(program) else {
        return false;
    };
    f.u64(REPAIRS_TAG);
    f.u64(mark);
    true
}

/// `CS_Slod_BatchCull` and its five siblings: distant trees and plants. Each group of 64 threads
/// adds the plants it keeps to the draw arguments of its batch (`buffer_atomic_add` on the count).
/// Its first lane alone then takes the group off the batch's count of running groups, and the last
/// group packs the counts (plants, by 16, to instances). On the console the group is one wave, so
/// all adds precede the first lane's. With two host waves of 32, the first half could take the
/// group off while the second still had plants to add: counts were packed too early, and up to 16
/// plants of a batch were missing for a frame (about 1 frame in 12 for a batch observed, 0 in 1064
/// with the barrier). `s_barrier` where the halves meet: before the first lane's branch, in place
/// of the wait before `ds_write_b32` (which the translation drops), and in place of
/// `s_waitcnt_vscnt` before the result is read. (larp-more-better pull request 571 by manupa14,
/// GPL-3.0-or-later.)
const FAR_TREES: &[Code] = &[
    // CS_Slod_BatchCull (1c4b3c0547e3e6fa).
    Code {
        len: 21376,
        fnv: 0x0d55_91d8_3a5a_8bcb,
        from: 0x4ee8,
        to: 0x4f1c,
        every_host: false,
        words: &[
            0xBF8A_0000, // s_barrier
            0xBE86_2400, // s_and_saveexec_b64 s[6:7], s[0:1]
            0xBF88_000C, // s_cbranch_execz to +0x3c
            0xF408_0002, // s_load_dwordx4 s[0:3], s[4:5], 0x001720
            0xFA00_1720,
            0x8108_1F1B, // s_add_i32 s8, s27, s31
            0x7E02_02C1, // v_mov_b32 v1, -1
            0x9308_9408, // s_mul_i32 s8, s8, 20
            0x7E04_0280, // v_mov_b32 v2, 0
            0x8108_5108, // s_add_i32 s8, s8, s81
            0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
            0xE0C8_4000, // buffer_atomic_add v1, v0, s[0:3], s8 glc
            0x0800_0100,
        ],
    },
    Code {
        len: 21376,
        fnv: 0x0d55_91d8_3a5a_8bcb,
        from: 0x4f30,
        to: 0x4f34,
        every_host: false,
        words: &[0xBF8A_0000], // s_barrier
    },
    // CS_Slod_BatchCull_ImposterOnly (651c3e09492461e5).
    Code {
        len: 11136,
        fnv: 0x0454_e1ad_b35e_9aac,
        from: 0x26c8,
        to: 0x26fc,
        every_host: false,
        words: &[
            0xBF8A_0000, // s_barrier
            0xBE86_2400, // s_and_saveexec_b64 s[6:7], s[0:1]
            0xBF88_000C, // s_cbranch_execz to +0x3c
            0xF408_0002, // s_load_dwordx4 s[0:3], s[4:5], 0x001720
            0xFA00_1720,
            0x8108_2723, // s_add_i32 s8, s35, s39
            0x7E02_02C1, // v_mov_b32 v1, -1
            0x9308_9408, // s_mul_i32 s8, s8, 20
            0x7E04_0280, // v_mov_b32 v2, 0
            0x8108_4A08, // s_add_i32 s8, s8, s74
            0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
            0xE0C8_4000, // buffer_atomic_add v1, v0, s[0:3], s8 glc
            0x0800_0100,
        ],
    },
    Code {
        len: 11136,
        fnv: 0x0454_e1ad_b35e_9aac,
        from: 0x2710,
        to: 0x2714,
        every_host: false,
        words: &[0xBF8A_0000], // s_barrier
    },
    // CS_Slod_BatchCullReflect (038bdace6570bb21).
    Code {
        len: 8832,
        fnv: 0x3038_4946_b5c4_c819,
        from: 0x1e74,
        to: 0x1e9c,
        every_host: false,
        words: &[
            0xBF8A_0000, // s_barrier
            0xBE80_2400, // s_and_saveexec_b64 s[0:1], s[0:1]
            0xBF88_0009, // s_cbranch_execz to +0x30
            0x8102_563B, // s_add_i32 s2, s59, s86
            0x7E02_02C1, // v_mov_b32 v1, -1
            0x9302_9402, // s_mul_i32 s2, s2, 20
            0x7E04_0280, // v_mov_b32 v2, 0
            0x8102_4002, // s_add_i32 s2, s2, s64
            0xE0C8_4000, // buffer_atomic_add v1, v0, s[12:15], s2 glc
            0x0203_0100,
        ],
    },
    Code {
        len: 8832,
        fnv: 0x3038_4946_b5c4_c819,
        from: 0x1eb0,
        to: 0x1eb4,
        every_host: false,
        words: &[0xBF8A_0000], // s_barrier
    },
    // CS_Slod_BatchNoCull (508bd37c5156bbe2).
    Code {
        len: 8832,
        fnv: 0x9b23_a084_7bc3_2624,
        from: 0x1e74,
        to: 0x1e9c,
        every_host: false,
        words: &[
            0xBF8A_0000, // s_barrier
            0xBE80_2400, // s_and_saveexec_b64 s[0:1], s[0:1]
            0xBF88_0009, // s_cbranch_execz to +0x30
            0x8102_563B, // s_add_i32 s2, s59, s86
            0x7E02_02C1, // v_mov_b32 v1, -1
            0x9302_9402, // s_mul_i32 s2, s2, 20
            0x7E04_0280, // v_mov_b32 v2, 0
            0x8102_4002, // s_add_i32 s2, s2, s64
            0xE0C8_4000, // buffer_atomic_add v1, v0, s[12:15], s2 glc
            0x0203_0100,
        ],
    },
    Code {
        len: 8832,
        fnv: 0x9b23_a084_7bc3_2624,
        from: 0x1eb0,
        to: 0x1eb4,
        every_host: false,
        words: &[0xBF8A_0000], // s_barrier
    },
    // CS_Slod_BatchCull_ValidateInst (a80875c42562d595).
    Code {
        len: 19584,
        fnv: 0x3f88_2082_9385_7e16,
        from: 0x4808,
        to: 0x483c,
        every_host: false,
        words: &[
            0xBF8A_0000, // s_barrier
            0xBE86_2400, // s_and_saveexec_b64 s[6:7], s[0:1]
            0xBF88_000C, // s_cbranch_execz to +0x3c
            0xF408_0002, // s_load_dwordx4 s[0:3], s[4:5], 0x001720
            0xFA00_1720,
            0x8108_1F1B, // s_add_i32 s8, s27, s31
            0x7E02_02C1, // v_mov_b32 v1, -1
            0x9308_9408, // s_mul_i32 s8, s8, 20
            0x7E04_0280, // v_mov_b32 v2, 0
            0x8108_5308, // s_add_i32 s8, s8, s83
            0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
            0xE0C8_4000, // buffer_atomic_add v1, v0, s[0:3], s8 glc
            0x0800_0100,
        ],
    },
    Code {
        len: 19584,
        fnv: 0x3f88_2082_9385_7e16,
        from: 0x4850,
        to: 0x4854,
        every_host: false,
        words: &[0xBF8A_0000], // s_barrier
    },
    // CS_Slod_BatchCull_ValidateInstInv (67988243e32ad516).
    Code {
        len: 19584,
        fnv: 0xf37f_3f88_02d6_64ce,
        from: 0x4800,
        to: 0x4834,
        every_host: false,
        words: &[
            0xBF8A_0000, // s_barrier
            0xBE86_2400, // s_and_saveexec_b64 s[6:7], s[0:1]
            0xBF88_000C, // s_cbranch_execz to +0x3c
            0xF408_0002, // s_load_dwordx4 s[0:3], s[4:5], 0x001720
            0xFA00_1720,
            0x8108_1F1B, // s_add_i32 s8, s27, s31
            0x7E02_02C1, // v_mov_b32 v1, -1
            0x9308_9408, // s_mul_i32 s8, s8, 20
            0x7E04_0280, // v_mov_b32 v2, 0
            0x8108_5308, // s_add_i32 s8, s8, s83
            0xBF8C_C07F, // s_waitcnt lgkmcnt(0)
            0xE0C8_4000, // buffer_atomic_add v1, v0, s[0:3], s8 glc
            0x0800_0100,
        ],
    },
    Code {
        len: 19584,
        fnv: 0xf37f_3f88_02d6_64ce,
        from: 0x4848,
        to: 0x484c,
        every_host: false,
        words: &[0xBF8A_0000], // s_barrier
    },
];

/// Dark squares of 16x16 pixels in sunlight. `CS_DepthProcessingHBO` (2f03a2df10503cef) and
/// `CS_DepthProcessing` (6298cb5bfeb38e94) pack two 4-bit numbers into one byte per tile. The upper
/// one is an `or` across a wave and can carry a fifth bit; the value stored then exceeds 255 and
/// sets marks of the lower number as well. The upper number is masked to four bits (in place of its
/// shift by 4) and shifted where the two are combined. The lower one has four bits already, and
/// nothing reads the SCC of either. (By frizzynero in Whiskey, the second shader by clemthohere in
/// NEAT; Tequila and Suspect have both, GPL-3.0-or-later.)
const SUN_TILES: &[Code] = &[
    // s_and_b32 s9, s20, 15 (in place of s_lshl_b32 s9, s20, 4), then s_lshl4_add_u32 s46, s9, s8
    // (s_or_b32 s46, s8, s9)
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1330,
        to: 0x1334,
        every_host: true,
        words: &[0x8709_8F14],
    },
    Code {
        len: 7424,
        fnv: 0x7c6d_ae8c_1b0c_607b,
        from: 0x1354,
        to: 0x1358,
        every_host: true,
        words: &[0x98AE_0809],
    },
    // s_and_b32 s11, s16, 15 (in place of s_lshl_b32 s11, s16, 4), then s_lshl4_add_u32 s44, s11,
    // s10 (s_or_b32 s44, s10, s11)
    Code {
        len: 5376,
        fnv: 0xef59_5edc_73bc_edba,
        from: 0xc6c,
        to: 0xc70,
        every_host: true,
        words: &[0x870B_8F10],
    },
    Code {
        len: 5376,
        fnv: 0xef59_5edc_73bc_edba,
        from: 0xca4,
        to: 0xca8,
        every_host: true,
        words: &[0x98AC_0A0B],
    },
];

/// `ps_light_proxy_conservative` (5ad3a82b1c3cc63a) writes which lights reach which tile. It is
/// drawn over the outline of each light, with one pixel per tile of 32x32. The vertex shaders place
/// the outline by the true size of the view (width / (tiles * 32)), while this shader took the
/// edges of a tile as fractions of the number of whole tiles. Both only agree if the size is a
/// multiple of 32. At 1712x960 they are apart by half a tile at the right edge, so lights were left
/// out of tiles they reach: dark triangles on glass. The edges follow the true size here as well. A
/// tile that extends past the picture ends at its edge, where it did before, which is what the
/// cells of a doorway's mask are looked up with. The words are the title's except for the seven
/// marked, moved up over the six it begins with, which do nothing. (clancy-larp by ka1qux,
/// GPL-3.0-or-later.)
const LIGHT_EDGES: &[Code] = &[Code {
    len: 47232,
    fnv: 0xe7e7_54db_dba2_9163,
    from: 0x0,
    to: 0xf4,
    every_host: true,
    words: &[
        0xBFA0_0003, // +0x00 s_inst_prefetch 0x0003
        0xBEB0_0309, // +0x04 s_mov_b32 s48, s9
        0xBEB1_0380, // +0x08 s_mov_b32 s49, 0
        0xBE89_0380, // +0x0c s_mov_b32 s9, 0
        0xF408_0818,
        0xFA00_0000, // +0x10 s_load_dwordx4 s[32:35], s[48:49], null
        0xF408_0418,
        0xFA00_0060, // +0x18 s_load_dwordx4 s[16:19], s[48:49], 0x000060
        0xF408_0704,
        0xFA00_00A0, // +0x20 s_load_dwordx4 s[28:31], s[8:9], 0x0000a0
        0xF40C_0004,
        0xFA00_0140, // +0x28 s_load_dwordx8 s[0:7], s[8:9], 0x000140
        0xF408_0A04,
        0xFA00_0040, // +0x30 s_load_dwordx4 s[40:43], s[8:9], 0x000040
        0xF408_0504,
        0xFA00_0080, // +0x38 s_load_dwordx4 s[20:23], s[8:9], 0x000080
        0x7E00_0F02, // +0x40 v_cvt_u32_f32 v0, v2
        0xBEFC_030A, // +0x44 s_mov_b32 m0, s10
        0x7E04_02FF,
        0x0000_0400, // +0x48 v_mov_b32 v2, lit(0x00000400)
        0xC8A2_0002, // +0x50 v_interp_mov_f32 v40, p0, attr0.x
        0x7E02_0F03, // +0x54 v_cvt_u32_f32 v1, v3
        0x7E0C_0D00, // +0x58 v_cvt_f32_u32 v6, v0
        0xBE8A_047E, // +0x5c s_mov_b64 s[10:11], exec
        0x7E08_0D01, // +0x60 v_cvt_f32_u32 v4, v1
        0x060A_0CF2, // +0x64 v_add_f32 v5, 1.0, v6
        0x0616_08F2, // +0x68 v_add_f32 v11, 1.0, v4
        0xBF8C_C07F, // +0x6c s_waitcnt lgkmcnt(0)
        0xF428_0308,
        0xFA00_0028, // +0x70 s_buffer_load_dwordx4 s[12:15], s[16:19], 0x000028
        0xF428_0908,
        0xFA00_0010, // +0x78 s_buffer_load_dwordx4 s[36:39], s[16:19], 0x000010
        0xF424_0B08,
        0xFA00_0044, // +0x80 s_buffer_load_dwordx2 s[44:45], s[16:19], 0x000044 (the view's width and height)
        0xF428_0408,
        0xFA00_001C, // +0x88 s_buffer_load_dwordx4 s[16:19], s[16:19], 0x00001c
        0xE000_2000,
        0x800A_1A02, // +0x90 buffer_load_format_x v26, v2, s[40:43], 0 idxen
        0xF428_060A,
        0xFA00_050C, // +0x98 s_buffer_load_dwordx4 s[24:27], s[20:23], 0x00050c
        0xF000_1308,
        0x0000_1000, // +0xa0 image_load v[16:17], v[0:1], s[0:7] dmask:0x3 dim:SQ_RSRC_IMG_2D unorm
        0xBF8C_C07F, // +0xa8 s_waitcnt lgkmcnt(0)
        0x7E0E_562C, // +0xac v_rcp_iflag_f32 v7, s44 (of the width, not of the count of tiles in s24)
        0x7E04_562D, // +0xb0 v_rcp_iflag_f32 v2, s45 (of the height, not of the count in s25)
        0x7E48_0C1A, // +0xb4 v_cvt_f32_u32 v36, s26
        0x0E0E_0EFF,
        0x4200_0000, // +0xb8 v_mul_legacy_f32 v7, lit(0x42000000), v7 (32: how much of the width a tile is)
        0x0E04_04FF,
        0x4200_0000, // +0xc0 v_mul_legacy_f32 v2, lit(0x42000000), v2 (and of the height)
        0x7E3A_5724, // +0xc8 v_rcp_iflag_f32 v29, v36
        0x0E58_0F06, // +0xcc v_mul_legacy_f32 v44, v6, v7
        0xD507_802A,
        0x0002_0F05, // +0xd0 v_mul_legacy_f32 v42, v5, v7 clamp (the clamp is new)
        0xE030_200C,
        0x8008_0728, // +0xd8 buffer_load_dword v7, v40, s[32:35], 0 idxen offset:12
        0x0E56_0504, // +0xe0 v_mul_legacy_f32 v43, v4, v2
        0xD507_8029,
        0x0002_050B, // +0xe4 v_mul_legacy_f32 v41, v11, v2 clamp (the clamp is new)
        0xE034_2080,
        0x8008_2628, // +0xec buffer_load_dwordx2 v[38:39], v40, s[32:35], 0 idxen offset:128
    ],
}];

/// `CS_Visibility` (369cbe906ea72764), the counts of the particle emitters. Its two nested loops
/// run over counts read from constants (512 emitters in groups of 64, 3 views). With counts from
/// other data in their place, 4,096 x 4,096 iterations kept the GPU in one thread group until
/// Windows reset it. The groups of emitters now end at 64 and the views at 32 (their bit is taken
/// from the low 5 bits of the index). No count the title produces changes. In addition, its three
/// reads of an emitter's alive count, from which the collision shaders subtract the particles they
/// kill: an emitter whose update did not run would fall below 0, which as unsigned asks for 2^26
/// groups in the next frame. Each read takes max(count, 0) as signed, in place of a wait. (Suspect
/// by DKSuspect, GPL-3.0-or-later.)
const EMITTER_COUNTS: &[Code] = &[
    // s_add_i32 s2, s37, 63; s_lshr_b32 s94, s2, 6; s_min_u32 s94, s94, 64
    Code {
        len: 1792,
        fnv: 0xab7f_5616_e2ee_8cca,
        from: 0x98,
        to: 0xa4,
        every_host: true,
        words: &[0x8102_BF25, 0x905E_8602, 0x83DE_C05E],
    },
    // s_min_u32 s36, s36, 32
    Code {
        len: 1792,
        fnv: 0xab7f_5616_e2ee_8cca,
        from: 0x114,
        to: 0x118,
        every_host: true,
        words: &[0x83A4_A024],
    },
    // v_max_i32 of v3, v13 and v4 with 0
    Code {
        len: 1792,
        fnv: 0xab7f_5616_e2ee_8cca,
        from: 0x3a0,
        to: 0x3a4,
        every_host: true,
        words: &[0x2406_0680],
    },
    Code {
        len: 1792,
        fnv: 0xab7f_5616_e2ee_8cca,
        from: 0x418,
        to: 0x41c,
        every_host: true,
        words: &[0x241A_1A80],
    },
    Code {
        len: 1792,
        fnv: 0xab7f_5616_e2ee_8cca,
        from: 0x55c,
        to: 0x560,
        every_host: true,
        words: &[0x2408_0880],
    },
];

/// `CS_RaytracingResolve` for characters, in twenty variants, and `CS_TraceShadowRays_FullAdaptive`
/// (dbdbf36298727135), which shade what a ray hits. Skin has layers, and a scalar register holds
/// the texture index of a layer, 0 for none (it is shifted by 5 for the descriptor right behind the
/// test). The same register holds a lane mask on the path around the block that loads the index, so
/// the translator took `s_cmp_eq_u32 s9, 0` for a test of a mask: each lane followed its own bit of
/// the index, and only some of 32 pixels got the layer that all of them have. The tests are written
/// as `s_cmp_lt_u32 .., 1` and `s_cmp_gt_u32 .., 0` here, which is equivalent and never read as a
/// mask. (The fault: larp-more-better pull request 830 by MaximiliumM, which fixes the translator;
/// this workaround: Suspect by DKSuspect, for the last of these shaders. Both GPL-3.0-or-later.)
const RAY_PEOPLE: &[Code] = &[
    // 842de0c32bc8dcc5
    Code {
        len: 41472,
        fnv: 0xe1b5_d857_9c99_aee5,
        from: 0x79a0,
        to: 0x79a4,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41472,
        fnv: 0xe1b5_d857_9c99_aee5,
        from: 0x7fd8,
        to: 0x7fdc,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 1a1089a18f7ff5f8
    Code {
        len: 41600,
        fnv: 0x5e05_3b8b_17d2_d69e,
        from: 0x7a38,
        to: 0x7a3c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41600,
        fnv: 0x5e05_3b8b_17d2_d69e,
        from: 0x8070,
        to: 0x8074,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 38e7dedf37c90130
    Code {
        len: 41664,
        fnv: 0xbc8a_ecc9_443c_a950,
        from: 0x7a48,
        to: 0x7a4c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41664,
        fnv: 0xbc8a_ecc9_443c_a950,
        from: 0x8080,
        to: 0x8084,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 5c10a56026ce13dd
    Code {
        len: 41664,
        fnv: 0xe215_80a0_c565_f8cb,
        from: 0x7a38,
        to: 0x7a3c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41664,
        fnv: 0xe215_80a0_c565_f8cb,
        from: 0x8070,
        to: 0x8074,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 810e4e3cf4237f07
    Code {
        len: 41664,
        fnv: 0x68fc_9621_27d2_e5c9,
        from: 0x7a38,
        to: 0x7a3c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41664,
        fnv: 0x68fc_9621_27d2_e5c9,
        from: 0x8070,
        to: 0x8074,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 96744a8cd6c0588f
    Code {
        len: 41664,
        fnv: 0xc381_9e6b_39e8_ebf0,
        from: 0x7a50,
        to: 0x7a54,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41664,
        fnv: 0xc381_9e6b_39e8_ebf0,
        from: 0x8088,
        to: 0x808c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // b740639a48e688c6
    Code {
        len: 41664,
        fnv: 0x4b28_89d3_e88b_ea62,
        from: 0x7a50,
        to: 0x7a54,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41664,
        fnv: 0x4b28_89d3_e88b_ea62,
        from: 0x8088,
        to: 0x808c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // e2b858e568731a51
    Code {
        len: 41664,
        fnv: 0x35c2_543c_7eca_1e5f,
        from: 0x7a38,
        to: 0x7a3c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41664,
        fnv: 0x35c2_543c_7eca_1e5f,
        from: 0x8070,
        to: 0x8074,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 7b956e1f6d56609f
    Code {
        len: 41792,
        fnv: 0xcb4d_f4fa_3523_40cd,
        from: 0x7af0,
        to: 0x7af4,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41792,
        fnv: 0xcb4d_f4fa_3523_40cd,
        from: 0x8128,
        to: 0x812c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // fcd45c3d0020311b
    Code {
        len: 41792,
        fnv: 0xcacc_fcbc_5630_6e81,
        from: 0x7ae8,
        to: 0x7aec,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41792,
        fnv: 0xcacc_fcbc_5630_6e81,
        from: 0x8120,
        to: 0x8124,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 695febfd5efced05
    Code {
        len: 41856,
        fnv: 0x3ff7_a087_c2e5_15ad,
        from: 0x7ae0,
        to: 0x7ae4,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41856,
        fnv: 0x3ff7_a087_c2e5_15ad,
        from: 0x8118,
        to: 0x811c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // 82d469a7fec64cb4
    Code {
        len: 41984,
        fnv: 0x422d_2478_8be5_3700,
        from: 0x7b88,
        to: 0x7b8c,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    Code {
        len: 41984,
        fnv: 0x422d_2478_8be5_3700,
        from: 0x81c0,
        to: 0x81c4,
        every_host: true,
        words: &[0xbf0a_8109],
    },
    // dbdbf36298727135
    Code {
        len: 72512,
        fnv: 0xb9d2_35c2_9630_452e,
        from: 0x888c,
        to: 0x8890,
        every_host: true,
        words: &[0xbf08_802b],
    },
    Code {
        len: 72512,
        fnv: 0xb9d2_35c2_9630_452e,
        from: 0x99c4,
        to: 0x99c8,
        every_host: true,
        words: &[0xbf0a_812b],
    },
    // 0ae69044bfd15035
    Code {
        len: 100544,
        fnv: 0xc3dd_20db_1d7c_eb1d,
        from: 0x432c,
        to: 0x4330,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 100544,
        fnv: 0xc3dd_20db_1d7c_eb1d,
        from: 0x5354,
        to: 0x5358,
        every_host: true,
        words: &[0xbf0a_8101],
    },
    Code {
        len: 100544,
        fnv: 0xc3dd_20db_1d7c_eb1d,
        from: 0x56cc,
        to: 0x56d0,
        every_host: true,
        words: &[0xbf0a_8102],
    },
    // be85f65a58656cec
    Code {
        len: 100608,
        fnv: 0xfb7d_0824_2ad2_b437,
        from: 0x4334,
        to: 0x4338,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 100608,
        fnv: 0xfb7d_0824_2ad2_b437,
        from: 0x535c,
        to: 0x5360,
        every_host: true,
        words: &[0xbf0a_8101],
    },
    Code {
        len: 100608,
        fnv: 0xfb7d_0824_2ad2_b437,
        from: 0x56d4,
        to: 0x56d8,
        every_host: true,
        words: &[0xbf0a_8102],
    },
    // 52ab310c43b9f99c
    Code {
        len: 102912,
        fnv: 0x5654_5d99_60d1_7e61,
        from: 0x48a4,
        to: 0x48a8,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 102912,
        fnv: 0x5654_5d99_60d1_7e61,
        from: 0x54c0,
        to: 0x54c4,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 102912,
        fnv: 0x5654_5d99_60d1_7e61,
        from: 0x59b8,
        to: 0x59bc,
        every_host: true,
        words: &[0xbf08_8001],
    },
    Code {
        len: 102912,
        fnv: 0x5654_5d99_60d1_7e61,
        from: 0x5b08,
        to: 0x5b0c,
        every_host: true,
        words: &[0xbf08_8009],
    },
    Code {
        len: 102912,
        fnv: 0x5654_5d99_60d1_7e61,
        from: 0x679c,
        to: 0x67a0,
        every_host: true,
        words: &[0xbf08_8009],
    },
    // a1266cc7391ae0d6
    Code {
        len: 103424,
        fnv: 0x8b95_4223_29c6_cf58,
        from: 0x48c0,
        to: 0x48c4,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 103424,
        fnv: 0x8b95_4223_29c6_cf58,
        from: 0x54e0,
        to: 0x54e4,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 103424,
        fnv: 0x8b95_4223_29c6_cf58,
        from: 0x59d8,
        to: 0x59dc,
        every_host: true,
        words: &[0xbf08_8001],
    },
    // 203f78efece5bbdf
    Code {
        len: 103616,
        fnv: 0x8903_d198_22ab_c11b,
        from: 0x4770,
        to: 0x4774,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 103616,
        fnv: 0x8903_d198_22ab_c11b,
        from: 0x5398,
        to: 0x539c,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 103616,
        fnv: 0x8903_d198_22ab_c11b,
        from: 0x5890,
        to: 0x5894,
        every_host: true,
        words: &[0xbf08_8001],
    },
    // f018c205b5199d39
    Code {
        len: 108608,
        fnv: 0xa961_afae_69a4_387c,
        from: 0x4cec,
        to: 0x4cf0,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 108608,
        fnv: 0xa961_afae_69a4_387c,
        from: 0x5900,
        to: 0x5904,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 108608,
        fnv: 0xa961_afae_69a4_387c,
        from: 0x5df8,
        to: 0x5dfc,
        every_host: true,
        words: &[0xbf08_8001],
    },
    // 4e69dc8770bf27fc
    Code {
        len: 109312,
        fnv: 0x31e9_b30b_0ea1_1734,
        from: 0x4bb0,
        to: 0x4bb4,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 109312,
        fnv: 0x31e9_b30b_0ea1_1734,
        from: 0x57d8,
        to: 0x57dc,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 109312,
        fnv: 0x31e9_b30b_0ea1_1734,
        from: 0x5cd0,
        to: 0x5cd4,
        every_host: true,
        words: &[0xbf08_8001],
    },
    Code {
        len: 109312,
        fnv: 0x31e9_b30b_0ea1_1734,
        from: 0x5e18,
        to: 0x5e1c,
        every_host: true,
        words: &[0xbf08_8006],
    },
    // a73284b60aa303ed
    Code {
        len: 109440,
        fnv: 0x3d01_288c_d1fb_91cc,
        from: 0x4d28,
        to: 0x4d2c,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 109440,
        fnv: 0x3d01_288c_d1fb_91cc,
        from: 0x5948,
        to: 0x594c,
        every_host: true,
        words: &[0xbf0a_8100],
    },
    Code {
        len: 109440,
        fnv: 0x3d01_288c_d1fb_91cc,
        from: 0x5e40,
        to: 0x5e44,
        every_host: true,
        words: &[0xbf08_8001],
    },
    Code {
        len: 109440,
        fnv: 0x3d01_288c_d1fb_91cc,
        from: 0x5f88,
        to: 0x5f8c,
        every_host: true,
        words: &[0xbf08_8006],
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_stays_inside_the_code_it_replaces() {
        for repair in REPAIRS {
            for rule in repair.code {
                assert!(
                    rule.from < rule.to && rule.to <= rule.len,
                    "{}",
                    repair.switch
                );
                assert!(rule.from % 4 == 0 && rule.to % 4 == 0, "{}", repair.switch);
                assert!(
                    4 * rule.words.len() <= rule.to - rule.from,
                    "{}",
                    repair.switch
                );
            }
        }
    }

    #[test]
    fn rules_for_the_same_code_do_not_overlap() {
        let rules: Vec<&Code> = REPAIRS.iter().flat_map(|repair| repair.code).collect();
        for (i, a) in rules.iter().enumerate() {
            for b in &rules[i + 1..] {
                let same = (a.len, a.fnv) == (b.len, b.fnv);
                assert!(
                    !same || a.to <= b.from || b.to <= a.from,
                    "{:#x}, {:#x}",
                    a.from,
                    b.from
                );
            }
        }
    }

    #[test]
    fn each_fix_has_a_switch_of_its_own_and_names_a_shader_once() {
        for (i, repair) in REPAIRS.iter().enumerate() {
            assert!(
                REPAIRS[..i]
                    .iter()
                    .all(|other| other.switch != repair.switch)
            );
            assert!(
                repair.programs.windows(2).all(|pair| pair[0] < pair[1]),
                "{}",
                repair.switch
            );
        }
    }

    /// The tests run without the switches: no rule applies, and no shader gets another cache key.
    #[test]
    fn nothing_changes_while_every_switch_is_off() {
        assert!(repairs_on().is_empty() && code().next().is_none());
        let mut programs = REPAIRS.iter().flat_map(|repair| repair.programs);
        assert!(programs.all(|&program| repair_mark(program).is_none() && !road_normals(program)));
    }
}
