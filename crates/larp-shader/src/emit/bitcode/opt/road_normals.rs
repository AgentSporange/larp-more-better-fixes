//! Explicit gradients for the normal maps of road materials (`LARP_ROAD_NORMALS`,
//! `crate::emit::by_hash::repairs`).
use super::*;

impl Module {
    /// A road material samples the normals of its four layers each in a branch of its own, all at
    /// one of the same two parallax-corrected coordinate pairs. Neighbouring pixels can skip
    /// different layers, so the implicit gradient of such a sample can include a pixel that never
    /// computed the coordinates. The result is a steep normal on a single pixel, which flashes dark
    /// under headlights.
    ///
    /// The gradients of both pairs are computed where the pairs join, above every branch, and each
    /// sample takes those of the pair it selects. The samples stay in their branches: their number,
    /// their views, the level clamp and the sampler bias do not change. Nothing changes unless all
    /// four samples have this shape.
    ///
    /// (By rison1337 for one road material, VODKA #1566; ClemEsBot1's Vodka Continued found the
    /// others; in the form of Octumbra. All GPL-3.0-or-later.)
    pub(super) fn road_normal_gradients(&mut self) -> bool {
        let Some(&sample) = self.func_ids.get("dx.op.sample.f32") else {
            return false;
        };
        let reached = self.reached();
        let blocks = || self.blocks.iter().enumerate().filter(|(b, _)| reached[*b]);
        let mut joins = HashMap::default();
        let mut channels: HashMap<u32, u32> = HashMap::default();
        for (block, b) in blocks() {
            joins.extend(b.phis.iter().map(|&id| (V::Inst(id), block)));
            for &id in &b.body {
                if let Op::Extract(V::Inst(read), channel) = self.insts[id as usize].op {
                    *channels.entry(read).or_default() |= 1 << channel;
                }
            }
        }

        // The normals are the only two-channel samples (dmask 3) at a selected pair. Register and
        // block numbers differ between hosts.
        let mut sites = Vec::new();
        for (block, b) in blocks() {
            for (at, &id) in b.body.iter().enumerate() {
                let Op::Call(f, args) = &self.insts[id as usize].op else {
                    continue;
                };
                if *f != sample || args.len() != 11 || channels.get(&id) != Some(&3) {
                    continue;
                }
                let (Some(&Op::Select(cond, u, s)), Some(&Op::Select(other, v, t))) =
                    (self.op_of(args[3]), self.op_of(args[4]))
                else {
                    continue;
                };
                let uv = [u, v, s, t];
                let Some(&join) = joins.get(&u) else { continue };
                if cond == other && uv.iter().all(|x| joins.get(x) == Some(&join)) {
                    sites.push((block, at, id, cond, join, uv));
                }
            }
        }
        let &[(.., join, uv), _, _, _] = sites.as_slice() else {
            return false;
        };
        let tree = self.dominator_tree();
        if !sites.iter().all(|&(block, .., j, pairs)| {
            j == join && pairs == uv && block != join && tree.dominates(join, block)
        }) {
            return false;
        }

        // At the end of the join block: after its phis, before its branch. (85, 86: the fine
        // derivatives.)
        let float = self.float();
        let gradients = [85, 86].map(|fine| {
            uv.map(|x| self.emit_dx_op(join, "unary.f32", Attr::ReadNone, float, fine, &[x]))
        });
        let undef = self.undef(float);
        // From the last sample of a block to its first, so that `at` stays valid.
        for &(block, at, id, cond, ..) in sites.iter().rev() {
            let rest = self.blocks[block].body.split_off(at);
            let axes = gradients.map(|[u, v, s, t]| {
                let x = self.select(block, cond, u, s);
                [x, self.select(block, cond, v, t), undef]
            });
            let Op::Call(_, args) = &self.insts[id as usize].op else {
                unreachable!()
            };
            // The same arguments, with the gradients before the level clamp.
            let mut args = args[1..].to_vec();
            args.splice(9..9, axes.into_iter().flatten());
            let ret = self.insts[id as usize].ty;
            let V::Inst(read) =
                self.emit_dx_op(block, "sampleGrad.f32", Attr::ReadOnly, ret, 63, &args)
            else {
                unreachable!()
            };
            // The sample keeps its id, so the instructions that extract from it stay valid.
            self.blocks[block].body.pop();
            self.insts[id as usize].op = self.insts[read as usize].op.clone();
            self.blocks[block].body.extend(rest);
        }
        // The validator rejects unused declarations, in case these were the program's only implicit
        // samples.
        self.drop_unused_functions();
        true
    }
}
