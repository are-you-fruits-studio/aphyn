use aphyn_ffi::{FfiOption, FfiVec};
use aphyn_render_core::{
    GpuBinding, GpuComputePass, GpuComputeShader, GpuIndexBuffer, GpuUniformStorageBuffer, GpuVertexBuffer, RenderApi,
};
use aphyn_utils::mem::{AllBitsInit, as_bytes, as_bytes_slice};

use crate::{SkinnedVertices, StandardVertex, WgslComposer};

// wgpu's default `max_storage_buffer_binding_size`: every buffer the copy shaders bind must fit
pub const MAX_MESH_BUFFER_BYTES: usize = 128 << 20;
pub const MESH_COPY_NO_INSTANCE: u32 = u32::MAX;
// `mesh_batch_copy.wgsl` binds the vertex and index buffer of each page
pub const MESH_ARENA_PAGES: usize = 2;

const MIN_ARENA_VERTICES: usize = 1024;
const MIN_ARENA_INDICES: usize = 4096;
const MESH_COPY_WORKGROUP_SIZE: usize = 64;
const MAX_WORKGROUPS_PER_DIMENSION: usize = 65535;
const DEFRAG_VERTEX_FROM_TEMP: u32 = 1;
const DEFRAG_INDEX_FROM_TEMP: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct MeshSlot {
    pub page: u32,
    pub vertex_start: u32,
    pub vertex_count: u32,
    pub index_start: u32,
    pub index_count: u32,
}

impl MeshSlot {
    pub fn vertex_end(&self) -> u32 {
        self.vertex_start + self.vertex_count
    }

    pub fn index_end(&self) -> u32 {
        self.index_start + self.index_count
    }

    pub fn is_empty(&self) -> bool {
        self.vertex_count == 0 && self.index_count == 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct BatchRequest {
    pub src_vertex: u32,
    pub dst_vertex: u32,
    pub vertex_count: u32,
    pub src_index: u32,
    pub dst_index: u32,
    pub index_count: u32,
    pub base_vertex: u32,
    pub instance_index: u32,
    pub src_page: u32,
}

unsafe impl AllBitsInit for BatchRequest {}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct MeshCopyParams {
    count: u32,
    vertex_base: u32,
    index_base: u32,
    mode: u32,
}

unsafe impl AllBitsInit for MeshCopyParams {}

#[repr(C)]
#[derive(Clone, Copy)]
struct ArenaSlotEntry {
    slot: MeshSlot,
    is_alive: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct MeshArenaLayout {
    slots: FfiVec<ArenaSlotEntry>,
    free_ids: FfiVec<u32>,
    // ids of the live non-empty slots by position, the same order in both buffers
    order: FfiVec<u32>,
    vertex_tail: u32,
    index_tail: u32,
    // no gap before `order[gap_hint]`
    gap_hint: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefragPlan {
    pub pass1: BatchRequest,
    pub pass2: [BatchRequest; 2],
    pub temp_vertices: u32,
    pub temp_indices: u32,
    pub window: MeshSlot,
}

impl MeshArenaLayout {
    pub fn allocate(&mut self, vertex_count: u32, index_count: u32) -> u32 {
        let slot = match vertex_count == 0 && index_count == 0 {
            true => MeshSlot::default(),
            false => MeshSlot {
                page: 0,
                vertex_start: self.vertex_tail,
                vertex_count,
                index_start: self.index_tail,
                index_count,
            },
        };
        let entry = ArenaSlotEntry { slot, is_alive: true };

        let id = match self.free_ids.pop() {
            Some(id) => {
                self.slots[id as u64] = entry;
                id
            }
            None => {
                self.slots.push(entry);
                self.slots.len() as u32 - 1
            }
        };

        if !slot.is_empty() {
            self.vertex_tail = slot.vertex_end();
            self.index_tail = slot.index_end();
            self.order.push(id);
        }

        id
    }

    pub fn free(&mut self, id: u32) {
        let Some(entry) = self.slots.get_mut(id as u64).filter(|entry| entry.is_alive) else {
            return;
        };
        entry.is_alive = false;
        let slot = entry.slot;
        self.free_ids.push(id);

        if slot.is_empty() {
            return;
        }

        let Some(position) = self.order.iter().position(|&live| live == id) else {
            return;
        };
        self.order.remove(position as u64);
        self.gap_hint = self.gap_hint.min(position as u32);

        if position == self.order.len() as usize {
            let last = self
                .order
                .last()
                .map(|&last| self.slots[last as u64].slot)
                .unwrap_or_default();
            self.vertex_tail = last.vertex_end();
            self.index_tail = last.index_end();
        }
    }

    pub fn slot(&self, id: u32) -> MeshSlot {
        self.slots
            .get(id as u64)
            .filter(|entry| entry.is_alive)
            .map(|entry| entry.slot)
            .unwrap_or_default()
    }

    pub fn vertex_tail(&self) -> u32 {
        self.vertex_tail
    }

    pub fn index_tail(&self) -> u32 {
        self.index_tail
    }

    pub fn live_count(&self) -> usize {
        self.order.len() as usize
    }

    pub fn plan_defrag(&mut self, budget_vertices: u32) -> Option<DefragPlan> {
        let slot_at = |layout: &Self, position: usize| layout.slots[layout.order[position as u64] as u64].slot;

        let mut position = self.gap_hint as usize;
        let (mut end_vertex, mut end_index) = match position {
            0 => (0, 0),
            _ => {
                let previous = slot_at(self, position - 1);
                (previous.vertex_end(), previous.index_end())
            }
        };

        while position < self.order.len() as usize {
            let slot = slot_at(self, position);
            if slot.vertex_start != end_vertex || slot.index_start != end_index {
                break;
            }
            end_vertex = slot.vertex_end();
            end_index = slot.index_end();
            position += 1;
        }

        self.gap_hint = position as u32;
        if position == self.order.len() as usize {
            return None;
        }

        let first = slot_at(self, position);
        let (run_vertex, run_index) = (first.vertex_start, first.index_start);
        let (shift_vertex, shift_index) = (run_vertex - end_vertex, run_index - end_index);

        let (mut cursor_vertex, mut cursor_index) = (run_vertex, run_index);
        let mut run_end = position;
        while run_end < self.order.len() as usize {
            let slot = slot_at(self, run_end);
            let is_contiguous = slot.vertex_start == cursor_vertex && slot.index_start == cursor_index;
            let fits = run_end == position || cursor_vertex - run_vertex + slot.vertex_count <= budget_vertices;
            if !is_contiguous || !fits {
                break;
            }
            cursor_vertex = slot.vertex_end();
            cursor_index = slot.index_end();
            run_end += 1;
        }

        let (len_vertex, len_index) = (cursor_vertex - run_vertex, cursor_index - run_index);
        // sources a pass-2 write would overwrite: they go through the temp buffers
        let (risk_vertex, risk_index) = (len_vertex.saturating_sub(shift_vertex), len_index.saturating_sub(shift_index));

        let pass1 = BatchRequest {
            src_vertex: run_vertex,
            dst_vertex: 0,
            vertex_count: risk_vertex,
            src_index: run_index,
            dst_index: 0,
            index_count: risk_index,
            base_vertex: 0,
            instance_index: 0,
            src_page: 0,
        };
        let pass2 = [
            BatchRequest {
                src_vertex: 0,
                dst_vertex: end_vertex,
                vertex_count: risk_vertex,
                src_index: 0,
                dst_index: end_index,
                index_count: risk_index,
                base_vertex: 0,
                instance_index: DEFRAG_VERTEX_FROM_TEMP | DEFRAG_INDEX_FROM_TEMP,
                src_page: 0,
            },
            BatchRequest {
                src_vertex: run_vertex + risk_vertex,
                dst_vertex: end_vertex + risk_vertex,
                vertex_count: len_vertex - risk_vertex,
                src_index: run_index + risk_index,
                dst_index: end_index + risk_index,
                index_count: len_index - risk_index,
                base_vertex: 0,
                instance_index: 0,
                src_page: 0,
            },
        ];

        for moved in position..run_end {
            let id = self.order[moved as u64];
            let slot = &mut self.slots[id as u64].slot;
            slot.vertex_start -= shift_vertex;
            slot.index_start -= shift_index;
        }

        if run_end == self.order.len() as usize {
            self.vertex_tail = cursor_vertex - shift_vertex;
            self.index_tail = cursor_index - shift_index;
        }
        self.gap_hint = run_end as u32;

        Some(DefragPlan {
            pass1,
            pass2,
            temp_vertices: risk_vertex,
            temp_indices: risk_index,
            window: MeshSlot {
                page: 0,
                vertex_start: end_vertex,
                vertex_count: len_vertex,
                index_start: end_index,
                index_count: len_index,
            },
        })
    }
}

#[repr(C)]
pub struct MeshArenaPage {
    layout: MeshArenaLayout,
    vertices: GpuVertexBuffer,
    indices: GpuIndexBuffer,
}

impl MeshArenaPage {
    fn new(core: &RenderApi) -> Self {
        Self {
            layout: MeshArenaLayout::default(),
            vertices: core.create_vertex_buffer(Some("mesh arena vertices"), MIN_ARENA_VERTICES, StandardVertex::desc()),
            indices: core.create_index_buffer(Some("mesh arena indices"), MIN_ARENA_INDICES),
        }
    }

    pub fn layout(&self) -> &MeshArenaLayout {
        &self.layout
    }

    pub fn vertices(&self) -> &GpuVertexBuffer {
        &self.vertices
    }

    pub fn indices(&self) -> &GpuIndexBuffer {
        &self.indices
    }

    fn allocate(&mut self, core: &RenderApi, vertices: &[StandardVertex], indices: &[u32]) -> u32 {
        let vertex_len = self.layout.vertex_tail as usize + vertices.len();
        let index_len = self.layout.index_tail as usize + indices.len();

        if vertex_len > self.vertices.len() {
            let len = grown_len(self.vertices.len(), vertex_len, size_of::<StandardVertex>());
            let grown = core.create_vertex_buffer(Some("mesh arena vertices"), len, StandardVertex::desc());
            let used = self.layout.vertex_tail as usize * size_of::<StandardVertex>();
            core.copy_buffer(&self.vertices, 0, &grown, 0, used);
            self.vertices = grown;
        }

        if index_len > self.indices.len() {
            let len = grown_len(self.indices.len(), index_len, size_of::<u32>());
            let grown = core.create_index_buffer(Some("mesh arena indices"), len);
            let used = self.layout.index_tail as usize * size_of::<u32>();
            core.copy_buffer(&self.indices, 0, &grown, 0, used);
            self.indices = grown;
        }

        let id = self.layout.allocate(vertices.len() as u32, indices.len() as u32);
        let slot = self.layout.slot(id);
        crate::write_buffer_bytes(
            core,
            &self.vertices,
            slot.vertex_start as usize * size_of::<StandardVertex>(),
            as_bytes_slice(vertices),
        );
        crate::write_buffer_bytes(
            core,
            &self.indices,
            slot.index_start as usize * size_of::<u32>(),
            as_bytes_slice(indices),
        );

        id
    }
}

#[repr(C)]
pub struct MeshArena {
    pages: [MeshArenaPage; MESH_ARENA_PAGES],
    next_defrag_page: u32,
    temp_vertices: GpuVertexBuffer,
    temp_indices: GpuIndexBuffer,
    params: GpuUniformStorageBuffer,
    requests: GpuUniformStorageBuffer,
    defrag_shader: FfiOption<GpuComputeShader>,
    batch_shader: FfiOption<GpuComputeShader>,
    skinning_shader: FfiOption<GpuComputeShader>,
}

impl MeshArena {
    pub(crate) fn new(core: &RenderApi) -> Self {
        let composer = WgslComposer::with_engine_libraries();
        let compile = |name: &str, source: &str| {
            let shader = composer
                .compose(name, source, &[])
                .map_err(|err| eprintln!("failed to compose {name}: {err}"))
                .ok()
                .and_then(|wgsl| core.create_compute_shader(Some(name), &wgsl));
            if shader.is_none() {
                eprintln!("failed to create {name}, meshes are neither defragmented nor batched");
            }
            shader.into()
        };

        Self {
            pages: std::array::from_fn(|_| MeshArenaPage::new(core)),
            next_defrag_page: 0,
            temp_vertices: core.create_vertex_buffer(Some("mesh arena temp vertices"), MIN_ARENA_VERTICES, StandardVertex::desc()),
            temp_indices: core.create_index_buffer(Some("mesh arena temp indices"), MIN_ARENA_INDICES),
            params: core.create_uniform_storage_buffer(Some("mesh copy params"), size_of::<MeshCopyParams>()),
            requests: core.create_uniform_storage_buffer(Some("mesh defrag requests"), 2 * size_of::<BatchRequest>()),
            defrag_shader: compile("mesh_defrag.wgsl", include_str!("./assets/wgsl/mesh_defrag.wgsl")),
            batch_shader: compile("mesh_batch_copy.wgsl", include_str!("./assets/wgsl/mesh_batch_copy.wgsl")),
            skinning_shader: compile("mesh_skinning.wgsl", include_str!("./assets/wgsl/mesh_skinning.wgsl")),
        }
    }

    pub fn pages(&self) -> &[MeshArenaPage; MESH_ARENA_PAGES] {
        &self.pages
    }

    // an out-of-range page or a dead id resolves to an empty slot
    pub fn slot(&self, page: u32, id: u32) -> MeshSlot {
        match self.pages.get(page as usize) {
            Some(arena_page) => MeshSlot {
                page,
                ..arena_page.layout.slot(id)
            },
            None => MeshSlot::default(),
        }
    }

    pub fn vertices(&self, page: u32) -> &GpuVertexBuffer {
        &self.pages[page as usize].vertices
    }

    pub fn indices(&self, page: u32) -> &GpuIndexBuffer {
        &self.pages[page as usize].indices
    }

    // appends at the tail of the first page that fits and never reuses gaps, so the ranges of earlier draws
    // stay valid; returns `(page, id)`
    pub(crate) fn allocate(&mut self, core: &RenderApi, vertices: &[StandardVertex], indices: &[u32]) -> (u32, u32) {
        let tails = self
            .pages
            .each_ref()
            .map(|page| (page.layout.vertex_tail, page.layout.index_tail));

        let Some(page) = choose_page(&tails, vertices.len(), indices.len()) else {
            eprintln!(
                "mesh of {} vertices and {} indices skipped: the {MESH_ARENA_PAGES} mesh arena pages are limited to \
                 {MAX_MESH_BUFFER_BYTES} bytes per buffer",
                vertices.len(),
                indices.len()
            );
            return (0, self.pages[0].layout.allocate(0, 0));
        };

        (page as u32, self.pages[page].allocate(core, vertices, indices))
    }

    // overwrites the slot's data in place, the counts must match the slot's
    pub(crate) fn write(&self, core: &RenderApi, page: u32, id: u32, vertices: &[StandardVertex], indices: Option<&[u32]>) {
        let slot = self.slot(page, id);
        if slot.is_empty() {
            return;
        }

        let arena_page = &self.pages[page as usize];
        crate::write_buffer_bytes(
            core,
            &arena_page.vertices,
            slot.vertex_start as usize * size_of::<StandardVertex>(),
            as_bytes_slice(vertices),
        );
        if let Some(indices) = indices {
            crate::write_buffer_bytes(
                core,
                &arena_page.indices,
                slot.index_start as usize * size_of::<u32>(),
                as_bytes_slice(indices),
            );
        }
    }

    pub(crate) fn free(&mut self, page: u32, id: u32) {
        if let Some(page) = self.pages.get_mut(page as usize) {
            page.layout.free(id);
        }
    }

    // returns whether anything was moved
    pub fn defragment(&mut self, core: &RenderApi, budget_vertices: u32) -> bool {
        let FfiOption::Some(shader) = self.defrag_shader.clone() else {
            return false;
        };
        let mut layouts = self.pages.each_mut().map(|page| &mut page.layout);
        let Some((page, plan)) = plan_round_robin_defrag(&mut layouts, &mut self.next_defrag_page, budget_vertices) else {
            return false;
        };

        if self.temp_vertices.len() < plan.temp_vertices as usize {
            let len = grown_len(
                self.temp_vertices.len(),
                plan.temp_vertices as usize,
                size_of::<StandardVertex>(),
            );
            self.temp_vertices = core.create_vertex_buffer(Some("mesh arena temp vertices"), len, StandardVertex::desc());
        }
        if self.temp_indices.len() < plan.temp_indices as usize {
            let len = grown_len(self.temp_indices.len(), plan.temp_indices as usize, size_of::<u32>());
            self.temp_indices = core.create_index_buffer(Some("mesh arena temp indices"), len);
        }

        fn bindings(this: &MeshArena, page: usize) -> [(usize, GpuBinding<'_>); 4] {
            [
                (2, GpuBinding::VertexBuffer(&this.pages[page].vertices)),
                (3, GpuBinding::IndexBuffer(&this.pages[page].indices)),
                (4, GpuBinding::VertexBuffer(&this.temp_vertices)),
                (5, GpuBinding::IndexBuffer(&this.temp_indices)),
            ]
        }

        let pass1_count = plan.temp_vertices.max(plan.temp_indices);
        if pass1_count > 0 {
            let params = MeshCopyParams {
                count: 1,
                vertex_base: 0,
                index_base: 0,
                mode: 0,
            };
            crate::write_buffer_bytes(core, &self.requests, 0, as_bytes(&plan.pass1));
            self.dispatch_copy(
                core,
                "mesh defrag to temp",
                &shader,
                params,
                &bindings(self, page),
                pass1_count,
            );
        }

        let params = MeshCopyParams {
            count: 2,
            vertex_base: plan.window.vertex_start,
            index_base: plan.window.index_start,
            mode: 1,
        };
        crate::write_buffer_bytes(core, &self.requests, 0, as_bytes_slice(&plan.pass2));
        let pass2_count = plan.window.vertex_count.max(plan.window.index_count);
        self.dispatch_copy(
            core,
            "mesh defrag to final",
            &shader,
            params,
            &bindings(self, page),
            pass2_count,
        );

        true
    }

    pub fn copy_batches(
        &self,
        core: &RenderApi,
        requests: &GpuUniformStorageBuffer,
        count: u32,
        instances: &GpuVertexBuffer,
        dst_vertices: &GpuVertexBuffer,
        dst_indices: &GpuIndexBuffer,
        invocations: u32,
    ) -> bool {
        let FfiOption::Some(shader) = &self.batch_shader else {
            return false;
        };
        if count == 0 || invocations == 0 {
            return true;
        }

        let params = MeshCopyParams {
            count,
            vertex_base: 0,
            index_base: 0,
            mode: 0,
        };
        // 8 storage bindings with the requests: wgpu's default `max_storage_buffers_per_shader_stage`
        let bindings = [
            (1, GpuBinding::Buffer(requests)),
            (2, GpuBinding::VertexBuffer(&self.pages[0].vertices)),
            (3, GpuBinding::IndexBuffer(&self.pages[0].indices)),
            (4, GpuBinding::VertexBuffer(&self.pages[1].vertices)),
            (5, GpuBinding::IndexBuffer(&self.pages[1].indices)),
            (6, GpuBinding::VertexBuffer(instances)),
            (7, GpuBinding::VertexBuffer(dst_vertices)),
            (8, GpuBinding::IndexBuffer(dst_indices)),
        ];

        self.dispatch_copy(core, "mesh batch copy", shader, params, &bindings, invocations)
    }

    pub(crate) fn dispatch_skinning(
        &self,
        core: &RenderApi,
        src_vertices: &GpuVertexBuffer,
        skin_vertices: &GpuUniformStorageBuffer,
        skinned: &SkinnedVertices,
    ) -> bool {
        let FfiOption::Some(shader) = &self.skinning_shader else {
            return false;
        };

        core.dispatch(&GpuComputePass {
            label: Some("mesh skinning"),
            shader,
            bind_groups: &[&[
                (0, GpuBinding::Buffer(skinned.data())),
                (1, GpuBinding::VertexBuffer(src_vertices)),
                (2, GpuBinding::Buffer(skin_vertices)),
                (3, GpuBinding::VertexBuffer(skinned.vertices())),
            ]],
            workgroups: copy_workgroups(skinned.vertex_count() as usize),
        })
    }

    fn dispatch_copy(
        &self,
        core: &RenderApi,
        label: &str,
        shader: &GpuComputeShader,
        params: MeshCopyParams,
        bindings: &[(usize, GpuBinding)],
        invocations: u32,
    ) -> bool {
        crate::write_buffer_bytes(core, &self.params, 0, as_bytes(&params));

        let mut group = vec![(0, GpuBinding::Buffer(&self.params))];
        if !bindings.iter().any(|(binding, _)| *binding == 1) {
            group.push((1, GpuBinding::Buffer(&self.requests)));
        }
        group.extend_from_slice(bindings);

        core.dispatch(&GpuComputePass {
            label: Some(label),
            shader,
            bind_groups: &[&group],
            workgroups: copy_workgroups(invocations as usize),
        })
    }
}

// the first page whose `(vertex_tail, index_tail)` leaves room for the mesh within `MAX_MESH_BUFFER_BYTES`
fn choose_page(tails: &[(u32, u32)], vertex_count: usize, index_count: usize) -> Option<usize> {
    tails.iter().position(|&(vertex_tail, index_tail)| {
        (vertex_tail as usize + vertex_count) * size_of::<StandardVertex>() <= MAX_MESH_BUFFER_BYTES
            && (index_tail as usize + index_count) * size_of::<u32>() <= MAX_MESH_BUFFER_BYTES
    })
}

// plans on `next_page`, or the next page with a gap, then moves `next_page` past the planned page
fn plan_round_robin_defrag(
    layouts: &mut [&mut MeshArenaLayout],
    next_page: &mut u32,
    budget_vertices: u32,
) -> Option<(usize, DefragPlan)> {
    let count = layouts.len();

    for offset in 0..count {
        let page = (*next_page as usize + offset) % count;
        if let Some(plan) = layouts[page].plan_defrag(budget_vertices) {
            *next_page = ((page + 1) % count) as u32;
            return Some((page, plan));
        }
    }

    None
}

fn grown_len(current: usize, needed: usize, element_size: usize) -> usize {
    needed.max(current * 2).min(MAX_MESH_BUFFER_BYTES / element_size).max(needed)
}

fn copy_workgroups(invocations: usize) -> [usize; 3] {
    let groups = invocations.div_ceil(MESH_COPY_WORKGROUP_SIZE).max(1);
    let x = groups.min(MAX_WORKGROUPS_PER_DIMENSION);
    [x, groups.div_ceil(x), 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    // one word per vertex, with the copy shaders' parallel semantics: every pass reads before it writes
    fn apply_pass(requests: &[BatchRequest], base: MeshSlot, invocations: u32, mode: u32, mesh: &mut [u32], temp: &mut [u32]) {
        let find = |dst: u32, dst_of: fn(&BatchRequest) -> (u32, u32)| {
            requests.iter().find(|request| {
                let (start, count) = dst_of(request);
                dst >= start && dst < start + count
            })
        };

        let mut writes = Vec::new();
        for invocation in 0..invocations {
            let dst = base.vertex_start + invocation;
            if let Some(request) = find(dst, |r| (r.dst_vertex, r.vertex_count)) {
                let src = request.src_vertex + dst - request.dst_vertex;
                let from_temp = mode == 1 && request.instance_index & DEFRAG_VERTEX_FROM_TEMP != 0;
                let value = if mode == 0 || !from_temp {
                    mesh[src as usize]
                } else {
                    temp[src as usize]
                };
                writes.push((mode == 0, dst, value));
            }
        }

        for (to_temp, dst, value) in writes {
            match to_temp {
                true => temp[dst as usize] = value,
                false => mesh[dst as usize] = value,
            }
        }
    }

    fn apply(plan: &DefragPlan, mesh: &mut [u32]) {
        let mut temp = vec![0; plan.temp_vertices as usize];
        apply_pass(&[plan.pass1], MeshSlot::default(), plan.temp_vertices, 0, mesh, &mut temp);
        apply_pass(&plan.pass2, plan.window, plan.window.vertex_count, 1, mesh, &mut temp);
    }

    struct Model {
        layout: MeshArenaLayout,
        mesh: Vec<u32>,
        // (id, contents)
        live: Vec<(u32, Vec<u32>)>,
        next_value: u32,
    }

    impl Model {
        fn new() -> Self {
            Self {
                layout: MeshArenaLayout::default(),
                mesh: vec![0; 4096],
                live: Vec::new(),
                next_value: 1,
            }
        }

        fn allocate(&mut self, len: u32) {
            let id = self.layout.allocate(len, len * 3);
            let slot = self.layout.slot(id);
            let contents: Vec<u32> = (0..len).map(|i| self.next_value + i).collect();
            self.next_value += len;
            self.mesh[slot.vertex_start as usize..slot.vertex_end() as usize].copy_from_slice(&contents);
            self.live.push((id, contents));
        }

        fn free(&mut self, live_index: usize) {
            let (id, _) = self.live.remove(live_index);
            self.layout.free(id);
        }

        fn check(&self) {
            for (id, contents) in &self.live {
                let slot = self.layout.slot(*id);
                assert_eq!(
                    &self.mesh[slot.vertex_start as usize..slot.vertex_end() as usize],
                    contents.as_slice()
                );
                assert_eq!(slot.index_start, slot.vertex_start * 3, "indices move with vertices");
            }
        }
    }

    #[test]
    fn allocation_appends_and_freeing_the_last_slot_shrinks_the_tail() {
        let mut layout = MeshArenaLayout::default();
        let a = layout.allocate(4, 6);
        let empty = layout.allocate(0, 0);
        let b = layout.allocate(2, 3);

        assert_eq!(
            layout.slot(b),
            MeshSlot {
                page: 0,
                vertex_start: 4,
                vertex_count: 2,
                index_start: 6,
                index_count: 3
            }
        );
        assert_eq!(layout.slot(empty), MeshSlot::default());
        assert_eq!(layout.live_count(), 2);

        layout.free(b);
        assert_eq!((layout.vertex_tail(), layout.index_tail()), (4, 6));
        assert_eq!(layout.slot(b), MeshSlot::default());

        let c = layout.allocate(1, 1);
        assert_eq!(c, b, "slot ids are reused");
        assert_eq!(layout.slot(c).vertex_start, 4);

        layout.free(a);
        layout.free(a);
        assert_eq!(layout.live_count(), 1);
        assert_eq!(layout.plan_defrag(100).unwrap().window.vertex_start, 0);
        assert_eq!(layout.slot(c).vertex_start, 0);
        assert_eq!((layout.vertex_tail(), layout.index_tail()), (1, 1));
        assert!(layout.plan_defrag(100).is_none());
    }

    #[test]
    fn overlapping_moves_go_through_temp() {
        let mut model = Model::new();
        model.allocate(2);
        model.allocate(10);
        model.free(0);

        let plan = model.layout.plan_defrag(100).unwrap();
        assert_eq!(plan.temp_vertices, 8);
        assert_eq!(
            plan.window,
            MeshSlot {
                page: 0,
                vertex_start: 0,
                vertex_count: 10,
                index_start: 0,
                index_count: 30
            }
        );

        apply(&plan, &mut model.mesh);
        model.check();
    }

    #[test]
    fn the_budget_limits_moves_but_moves_at_least_one_slot() {
        let mut model = Model::new();
        for len in [5, 50, 3, 4] {
            model.allocate(len);
        }
        model.free(0);

        let plan = model.layout.plan_defrag(10).unwrap();
        assert_eq!(plan.window.vertex_count, 50, "a slot over the budget still moves");
        apply(&plan, &mut model.mesh);
        model.check();

        let plan = model.layout.plan_defrag(10).unwrap();
        assert_eq!(plan.window.vertex_count, 7);
        apply(&plan, &mut model.mesh);
        model.check();

        assert!(model.layout.plan_defrag(10).is_none());
        assert_eq!(model.layout.vertex_tail(), 57);
    }

    #[test]
    fn random_allocations_and_frees_stay_consistent() {
        let mut model = Model::new();
        let mut seed = 0x2545f491u32;
        let mut random = move |range: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % range
        };

        for _ in 0..400 {
            match random(3) {
                0 if !model.live.is_empty() => {
                    let index = random(model.live.len() as u32) as usize;
                    model.free(index);
                }
                _ if model.layout.vertex_tail() < 3000 => model.allocate(1 + random(20)),
                _ => {}
            }

            if let Some(plan) = model.layout.plan_defrag(1 + random(30)) {
                apply(&plan, &mut model.mesh);
            }
            model.check();
        }

        while let Some(plan) = model.layout.plan_defrag(25) {
            apply(&plan, &mut model.mesh);
        }
        model.check();

        let used: u32 = model.live.iter().map(|(_, contents)| contents.len() as u32).sum();
        assert_eq!(model.layout.vertex_tail(), used, "fully defragmented");
    }

    #[test]
    fn meshes_go_into_the_first_page_that_fits() {
        let max_vertices = (MAX_MESH_BUFFER_BYTES / size_of::<StandardVertex>()) as u32;
        let max_indices = (MAX_MESH_BUFFER_BYTES / size_of::<u32>()) as u32;

        assert_eq!(choose_page(&[(0, 0), (0, 0)], 10, 30), Some(0));
        assert_eq!(
            choose_page(&[(max_vertices - 5, 0), (0, 0)], 10, 30),
            Some(1),
            "vertices overflow page 0"
        );
        assert_eq!(
            choose_page(&[(0, max_indices - 5), (0, 0)], 10, 30),
            Some(1),
            "indices overflow page 0"
        );
        assert_eq!(
            choose_page(&[(max_vertices - 10, 0), (0, 0)], 10, 30),
            Some(0),
            "an exact fit stays"
        );
        assert_eq!(choose_page(&[(max_vertices, 0), (max_vertices, 0)], 1, 0), None);
    }

    #[test]
    fn defrag_alternates_pages_and_skips_pages_without_a_gap() {
        let fragmented = || {
            let mut layout = MeshArenaLayout::default();
            let first = layout.allocate(4, 4);
            for _ in 0..3 {
                layout.allocate(4, 4);
            }
            layout.free(first);
            layout
        };
        let (mut a, mut b) = (fragmented(), fragmented());
        let mut next = 0;

        let planned_page = |a: &mut MeshArenaLayout, b: &mut MeshArenaLayout, next: &mut u32| {
            plan_round_robin_defrag(&mut [a, b], next, 4).map(|(page, _)| page)
        };

        assert_eq!(planned_page(&mut a, &mut b, &mut next), Some(0));
        assert_eq!(planned_page(&mut a, &mut b, &mut next), Some(1));
        assert_eq!(planned_page(&mut a, &mut b, &mut next), Some(0));
        assert_eq!(planned_page(&mut a, &mut b, &mut next), Some(1));
        assert_eq!(planned_page(&mut a, &mut b, &mut next), Some(0));
        assert_eq!(planned_page(&mut a, &mut b, &mut next), Some(1));
        assert_eq!(planned_page(&mut a, &mut b, &mut next), None, "both pages are compact");

        let mut c = fragmented();
        let mut compact = MeshArenaLayout::default();
        compact.allocate(4, 4);
        let mut next = 1;
        assert_eq!(
            planned_page(&mut c, &mut compact, &mut next),
            Some(0),
            "the page without a gap is skipped"
        );
        assert_eq!(next, 1);
    }

    #[test]
    fn workgroups_split_over_two_dimensions() {
        assert_eq!(copy_workgroups(1), [1, 1, 1]);
        assert_eq!(copy_workgroups(64 * 65535 + 1), [65535, 2, 1]);
    }
}
