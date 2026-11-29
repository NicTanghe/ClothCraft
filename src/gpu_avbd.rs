//! GPU-resident independent finite-material AVBD / IPC-style barrier backend.
//! Geometry, force assembly, path bounds, global acceptance and integration are
//! WGSL. One accepted-state readback serves CPU consumers; no iteration readback.
//! This is an independent combination, not the authors' full AVBD/IPC algorithm.
use crate::{
    garment::CompiledGarment,
    model::State,
    vbd::{Grab, VbdMetrics, VbdSettings, VbdSolver, guide_smoothing::GuideSmoothing},
};
use glam::DVec3;
use std::{cell::RefCell, sync::Arc, time::Instant};
mod packing;
mod profile;
use packing::Packed;
pub use profile::StepProfile;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContactMethod {
    #[default]
    Ipc,
    BarrierAl,
}
impl ContactMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ipc => "WGSL AVBD / IPC",
            Self::BarrierAl => "WGSL AVBD / barrier AL (experimental)",
        }
    }
    pub fn backend(self) -> &'static str {
        match self {
            Self::Ipc => BACKEND,
            Self::BarrierAl => "wgsl-finite-avbd-barrier-al",
        }
    }
}

pub const BACKEND: &str = "wgsl-finite-avbd-ipc";
// Use the authored stiffness at gaps up to this distance. Far Solver Pull
// stitches start each post-join step with at most that much spring force.
const POST_JOIN_PULL_REFERENCE_M: f32 = 0.003;
const ENTRIES: &[&str] = &[
    "predict",
    "reset_stiffness",
    "begin_sweep",
    "refit",
    "search",
    "clear_heads",
    "link",
    "propose",
    "ccd",
    "trial",
    "accept",
    "commit",
    "ramp",
    "end_sweep",
    "finish",
    "probe_material",
    "al_initialize",
    "al_retain",
    "al_update",
    "al_history",
    "al_audit",
    "al_probe",
    "small_line_search",
    "limit_contact_motion",
    "cache_material",
    "cg_init",
    "cg_matvec",
    "cg_alpha",
    "cg_update",
    "cg_beta",
    "cg_search",
    "cache_contacts",
    "link_coupled",
    "place_guides",
    "move_joined_vertices",
];

#[repr(C)]
#[derive(Clone, Copy)]
struct Particle {
    initial: [f32; 4],
    velocity_mass: [f32; 4],
    target: [f32; 4],
    delta: [f32; 4],
    energy: [f32; 4],
    cg: [[f32; 4]; 7],
}
unsafe impl bytemuck::Zeroable for Particle {}
unsafe impl bytemuck::Pod for Particle {}

struct Resident {
    method: ContactMethod,
    garment: Arc<CompiledGarment>,
    fixed: Vec<DVec3>,
    faces: Vec<[usize; 3]>,
    world_id: u64,
    edges: Vec<[usize; 2]>,
    controls_key: Vec<u8>,
    origin: DVec3,
    packed: Packed,
    buffers: Vec<wgpu::Buffer>,
    bind: wgpu::BindGroup,
    read: wgpu::Buffer,
    expected: Option<State>,
    grab_key: Vec<u8>,
    capacity: usize,
    guide_vertices: Vec<usize>,
    guide_smoothing_offset: u32,
    joined_offset: u32,
    joined_groups: usize,
    last_positions: Vec<[f32; 4]>,
}

pub struct GpuAvbd {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    pipelines: Vec<wgpu::ComputePipeline>,
    resident: RefCell<Option<Resident>>,
    /// Analytic sphere for Project v1. The fitting pipeline uses triangle avatars.
    pub sphere: Option<crate::contact::Sphere>,
    pub contact_method: ContactMethod,
    /// Research ablation: false uses fixed contact stiffness as augmentation.
    pub balance_augmentation: bool,
    /// Research ablation for skipping reductions after Armijo acceptance.
    pub skip_accepted_reductions: bool,
    /// Equivalent one-workgroup Armijo path for at most 64 vertices.
    pub fuse_small_line_search: bool,
    /// Research ablation for the conservative per-vertex contact motion bounds.
    pub local_contact_bounds: bool,
    /// Numerical proposal envelope in contact radii; detection covers r+2L.
    pub motion_radius_scale: f32,
    pub coupled_iterations: u32,
    /// Explicit diagnostic; timestamps add overhead and are not complete step times.
    pub profile: bool,
    last_profile: RefCell<Option<StepProfile>>,
}

/// Create a compute device independently of rendering. Call only when the
/// caller has selected GPU computation; CPU tests never call this function.
pub fn request_device() -> Result<(wgpu::Device, wgpu::Queue), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|e| {
        format!(
            "WGSL solver needs a GPU adapter: {e}. Select --cpu or --reference for CPU execution"
        )
    })?;
    if adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        return Err("WGSL default requires a hardware GPU; select --cpu for CPU execution".into());
    }
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("Resident AVBD IPC compute"),
        required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
        ..Default::default()
    }))
    .map_err(|e| e.to_string())
}
impl GpuAvbd {
    /// Reset resident resources when a workspace generation is replaced.
    pub fn reset(&self) {
        *self.resident.borrow_mut() = None;
    }
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let entries: Vec<_> = (0..9)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: if binding == 8 {
                        wgpu::BufferBindingType::Uniform
                    } else {
                        wgpu::BufferBindingType::Storage {
                            read_only: binding == 3,
                        }
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(BACKEND),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(BACKEND),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(BACKEND),
            source: wgpu::ShaderSource::Wgsl(
                include_str!(concat!(env!("OUT_DIR"), "/avbd.wgsl")).into(),
            ),
        });
        let pipelines = ENTRIES
            .iter()
            .map(|entry| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: Some(&pipeline_layout),
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        Self {
            device,
            queue,
            layout,
            pipelines,
            resident: RefCell::new(None),
            sphere: None,
            contact_method: ContactMethod::Ipc,
            balance_augmentation: true,
            skip_accepted_reductions: true,
            fuse_small_line_search: true,
            local_contact_bounds: true,
            motion_radius_scale: 0.25,
            coupled_iterations: 8,
            profile: false,
            last_profile: RefCell::new(None),
        }
    }
    pub fn take_profile(&self) -> Option<StepProfile> {
        self.last_profile.borrow_mut().take()
    }
    fn allocate(
        &self,
        solver: &VbdSolver,
        state: &State,
        grab: Option<&Grab>,
        capacity: usize,
        guides: &[(usize, DVec3)],
    ) -> Result<Resident, String> {
        let origin = state.x[0];
        let packed = Packed::new(solver, grab, origin)?;
        let n = state.x.len();
        let guide_end = packed.geometry.len() + guides.len() * 4;
        let smoothing = if guides.is_empty() {
            Vec::new()
        } else {
            GuideSmoothing::new(solver, guides.iter().map(|&(v, _)| v)).pack()
        };
        // A later guide can move a shared seam endpoint. Build groups only
        // after the final guided batch hands off to ordinary simulation.
        let (joined, joined_groups) = if guides.is_empty() && !solver.joined_seams.is_empty() {
            packing::joined_vertices(solver, state)
        } else {
            (Vec::new(), 0)
        };
        let joined_offset = guide_end + smoothing.len();
        let total = n + solver.world.fixed.len();
        let sizes = [
            total * 16,
            n * std::mem::size_of::<Particle>(),
            (packed.terms.len() * std::mem::size_of::<packing::Term>())
                .max(std::mem::size_of::<packing::Term>()),
            (joined_offset + joined.len()) * 4,
            16 + if self.contact_method == ContactMethod::BarrierAl {
                (2 * capacity + solver.garment.mesh.triangles.len()) * 96
            } else {
                (capacity + solver.garment.mesh.triangles.len()) * 96
            },
            n * if self.contact_method == ContactMethod::BarrierAl {
                8
            } else {
                4
            },
            (packed.nodes.len() * 48).max(48),
            64,
            176,
        ];
        let limits = self.device.limits();
        if limits.max_storage_buffers_per_shader_stage < 8
            || packed.nodes.len() > limits.max_compute_workgroups_per_dimension as usize
            || (total + solver.world.topology.edges.len()).div_ceil(64)
                > limits.max_compute_workgroups_per_dimension as usize
            || capacity.div_ceil(64) > limits.max_compute_workgroups_per_dimension as usize
            || sizes[..8].iter().any(|s| {
                (*s).max(16) > limits.max_storage_buffer_binding_size as usize
                    || *s as u64 > limits.max_buffer_size
            })
        {
            return Err(
                "WGSL AVBD scene/contact capacity exceeds device limits; state unchanged".into(),
            );
        }
        let buffers: Vec<_> = sizes
            .into_iter()
            .enumerate()
            .map(|(i, size)| {
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(BACKEND),
                    size: size.max(16) as u64,
                    usage: if i == 8 {
                        wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST
                    } else {
                        wgpu::BufferUsages::STORAGE
                            | wgpu::BufferUsages::COPY_DST
                            | wgpu::BufferUsages::COPY_SRC
                    },
                    mapped_at_creation: false,
                })
            })
            .collect();
        let entries: Vec<_> = buffers
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(BACKEND),
            layout: &self.layout,
            entries: &entries,
        });
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("AVBD accepted state snapshot"),
            size: (n * 16 + 80) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        if !packed.terms.is_empty() {
            self.queue
                .write_buffer(&buffers[2], 0, bytemuck::cast_slice(&packed.terms));
        }
        self.queue
            .write_buffer(&buffers[3], 0, bytemuck::cast_slice(&packed.geometry));
        if !smoothing.is_empty() {
            self.queue.write_buffer(
                &buffers[3],
                (guide_end * 4) as u64,
                bytemuck::cast_slice(&smoothing),
            );
        }
        if joined_groups > 0 {
            self.queue.write_buffer(
                &buffers[3],
                (joined_offset * 4) as u64,
                bytemuck::cast_slice(&joined),
            );
        }
        if !packed.nodes.is_empty() {
            self.queue
                .write_buffer(&buffers[6], 0, bytemuck::cast_slice(&packed.nodes));
        }
        Ok(Resident {
            method: self.contact_method,
            garment: solver.garment.clone(),
            fixed: solver.world.fixed.clone(),
            faces: solver.world.topology.triangles.clone(),
            world_id: solver.world.topology_id(),
            edges: solver.world.topology.edges.clone(),
            controls_key: grab_controls_key(grab),
            origin,
            packed,
            buffers,
            bind,
            read,
            expected: None,
            grab_key: grab_key(grab),
            capacity,
            guide_vertices: guides.iter().map(|&(vertex, _)| vertex).collect(),
            guide_smoothing_offset: if smoothing.is_empty() {
                0
            } else {
                guide_end as u32
            },
            joined_offset: joined_offset as u32,
            joined_groups,
            last_positions: Vec::new(),
        })
    }
    pub fn step(
        &self,
        solver: &mut VbdSolver,
        state: &mut State,
        settings: &VbdSettings,
        grab: Option<&Grab>,
    ) -> Result<VbdMetrics, String> {
        self.step_with_guides(solver, state, settings, grab, &[])
    }

    /// Apply contact-bounded guide positions on the device before advancing
    /// the free cloth. The regular resident state stays live between steps.
    pub(crate) fn step_with_guides(
        &self,
        solver: &mut VbdSolver,
        state: &mut State,
        settings: &VbdSettings,
        grab: Option<&Grab>,
        guides: &[(usize, DVec3)],
    ) -> Result<VbdMetrics, String> {
        let started = Instant::now();
        *self.last_profile.borrow_mut() = None;
        let mut metrics = self.step_inner(solver, state, settings, grab, guides)?;
        let elapsed = started.elapsed().as_secs_f64() * 1000.;
        metrics.step_ms = elapsed;
        metrics.solve_ms = elapsed;
        Ok(metrics)
    }
    fn step_inner(
        &self,
        solver: &mut VbdSolver,
        state: &mut State,
        settings: &VbdSettings,
        grab: Option<&Grab>,
        guides: &[(usize, DVec3)],
    ) -> Result<VbdMetrics, String> {
        settings.validate()?;
        if self.coupled_iterations > 64 {
            return Err("WGSL coupled budget exceeds 64; state unchanged".into());
        }
        if !self.motion_radius_scale.is_finite()
            || !(0.0..=4.0).contains(&self.motion_radius_scale)
            || self.motion_radius_scale == 0.
        {
            return Err("Invalid WGSL proposal envelope; state unchanged".into());
        }
        if [
            settings.dt,
            settings.damping,
            settings.contact.radius,
            settings.contact.stiffness,
            settings.gravity.x,
            settings.gravity.y,
            settings.gravity.z,
        ]
        .iter()
        .any(|v| !(*v as f32).is_finite())
        {
            return Err("WGSL AVBD settings exceed f32 range; state unchanged".into());
        }
        let n = solver.garment.mesh.uv.len();
        if n == 0
            || state.x.len() != n
            || state.v.len() != n
            || !state.time.is_finite()
            || !(state.time + settings.dt).is_finite()
            || state.time + settings.dt <= state.time
            || state.x.iter().chain(&state.v).any(|p| !p.is_finite())
        {
            return Err("Invalid WGSL AVBD state; state unchanged".into());
        }
        if solver.world.moving != n
            || solver.world.experimental_interior_edges
            || solver.world.experimental_primitive_distances
        {
            return Err(
                "WGSL AVBD does not support OGC research contact laws or a changed world".into(),
            );
        }
        if let Some(grab) = grab
            && (grab.vertices.iter().any(|v| *v >= n)
                || !grab.target.is_finite()
                || !grab.stiffness.is_finite()
                || grab.stiffness < 0.
                || grab.weights.iter().any(|w| !w.is_finite() || *w < 0.)
                || (grab.weights.iter().sum::<f64>() - 1.).abs() > 1e-8
                || grab.vertices[0] == grab.vertices[1]
                || grab.vertices[0] == grab.vertices[2]
                || grab.vertices[1] == grab.vertices[2]
                || !grab.valid_patch(n))
        {
            return Err("Invalid WGSL AVBD grab; state unchanged".into());
        }
        if let Some(sphere) = &self.sphere {
            sphere.validate()?;
            if !(sphere.stiffness as f32).is_finite() {
                return Err("Sphere stiffness exceeds f32 range".into());
            }
        }
        for (i, pin) in solver.garment.mesh.pins.iter().enumerate() {
            if pin.is_some_and(|p| p.distance(state.x[i]) > 1e-10) {
                return Err("WGSL AVBD pin position changed without recompilation".into());
            }
        }
        let mut guided = Vec::new();
        if !guides.is_empty() {
            guided.resize(n, None);
            for &(v, target) in guides {
                if v >= n
                    || !target.is_finite()
                    || solver.garment.mesh.pins[v].is_some()
                    || guided[v].replace(target).is_some()
                {
                    return Err("Invalid WGSL seam guide".into());
                }
            }
        }
        let started = Instant::now();
        let mut storage = self.resident.borrow_mut();
        let key = grab_key(grab);
        if storage.as_ref().is_none_or(|r| {
            r.method != self.contact_method
                || !Arc::ptr_eq(&r.garment, &solver.garment)
                || r.fixed != solver.world.fixed
                || r.faces != solver.world.topology.triangles
                || r.world_id != solver.world.topology_id()
                || r.edges != solver.world.topology.edges
                || r.grab_key != key
                || !r
                    .guide_vertices
                    .iter()
                    .copied()
                    .eq(guides.iter().map(|&(v, _)| v))
        }) {
            *storage = Some(self.allocate(solver, state, grab, (n * 32).max(1024), guides)?);
        }
        let r = storage.as_mut().unwrap();
        let controls_key = grab_controls_key(grab);
        if r.controls_key != controls_key {
            let terms = packing::grab_terms(grab, r.origin);
            if terms
                .iter()
                .flat_map(|t| t.a.iter().chain(&t.c))
                .any(|v| !v.is_finite())
            {
                return Err("WGSL attachment exceeds f32 range".into());
            }
            if !terms.is_empty() {
                self.queue.write_buffer(
                    &r.buffers[2],
                    (r.packed.material_terms * std::mem::size_of::<packing::Term>()) as u64,
                    bytemuck::cast_slice(&terms),
                );
            }
            r.controls_key = controls_key;
        }
        loop {
            let r = storage.as_mut().unwrap();
            let all = solver.world.positions(&state.x);
            let scale = all
                .iter()
                .map(|p| (*p - r.origin).abs().max_element())
                .fold(1., f64::max);
            if scale > 1000. {
                return Err(
                    "WGSL AVBD coordinate range exceeds 1000 m; reinitialize near the cloth".into(),
                );
            }
            let scale = scale
                + self.motion_radius_scale as f64
                    * settings.contact.radius
                    * settings.iterations as f64;
            let world_scale = all.iter().map(|p| p.abs().max_element()).fold(1., f64::max);
            let clearance =
                (64. * f32::EPSILON as f64 * scale + 64. * f64::EPSILON * world_scale).max(1e-7);
            let continuing = r
                .expected
                .as_ref()
                .is_some_and(|s| s.x == state.x && s.v == state.v && s.time == state.time);
            if !continuing {
                solver.world.validate_start(&all)?;
                let positions: Vec<_> = all
                    .iter()
                    .enumerate()
                    .map(|(i, p)| {
                        let p = (*p - r.origin).as_vec3();
                        [
                            p.x,
                            p.y,
                            p.z,
                            if i >= n || solver.garment.mesh.pins[i].is_some() {
                                1.
                            } else {
                                0.
                            },
                        ]
                    })
                    .collect();
                let particles: Vec<_> = (0..n)
                    .map(|i| {
                        let v = state.v[i].as_vec3();
                        Particle {
                            cg: [[0.; 4]; 7],
                            initial: positions[i],
                            velocity_mass: [v.x, v.y, v.z, solver.garment.mesh.masses[i] as f32],
                            target: [0.; 4],
                            delta: [0.; 4],
                            energy: [0.; 4],
                        }
                    })
                    .collect();
                if positions
                    .iter()
                    .flatten()
                    .chain(particles.iter().flat_map(|p| &p.velocity_mass))
                    .any(|v| !v.is_finite())
                {
                    return Err("WGSL AVBD state exceeds f32 range".into());
                }
                r.last_positions = positions[..n].to_vec();
                self.queue
                    .write_buffer(&r.buffers[0], 0, bytemuck::cast_slice(&positions));
                self.queue
                    .write_buffer(&r.buffers[1], 0, bytemuck::cast_slice(&particles));
            }
            let nt = solver.world.topology.triangles.len();
            let ne = solver.world.topology.edges.len();
            let sphere = self
                .sphere
                .as_ref()
                .map(|s| {
                    let p = s.center - r.origin;
                    [p.x as f32, p.y as f32, p.z as f32, s.radius as f32]
                })
                .unwrap_or([0.; 4]);
            let mut config = Vec::<u32>::new();
            config.extend([n as u32, all.len() as u32, nt as u32, ne as u32]);
            config.extend([
                r.packed.terms.len() as u32,
                r.packed.nodes.len() as u32,
                r.capacity as u32,
                settings.iterations as u32,
            ]);
            config.extend(r.packed.roots);
            config.extend(r.packed.offsets);
            config.extend([
                r.packed.face_rows,
                solver.garment.mesh.triangles.len() as u32,
                self.sphere
                    .as_ref()
                    .map_or(0, |s| (s.stiffness as f32).to_bits()),
                r.packed.face_areas,
            ]);
            config.extend(
                [
                    settings.dt as f32,
                    settings.damping as f32,
                    settings.contact.radius as f32,
                    settings.contact.stiffness as f32,
                ]
                .map(f32::to_bits),
            );
            config.extend(
                [
                    settings.gravity.x as f32,
                    settings.gravity.y as f32,
                    settings.gravity.z as f32,
                    clearance as f32,
                ]
                .map(f32::to_bits),
            );
            config.extend(sphere.map(f32::to_bits));
            config.extend([
                u32::from(self.contact_method == ContactMethod::BarrierAl),
                u32::from(!self.balance_augmentation),
                u32::from(!self.skip_accepted_reductions),
                self.motion_radius_scale.to_bits(),
            ]);
            let guide_offset = r.packed.geometry.len();
            config.extend([
                self.coupled_iterations,
                guide_offset as u32,
                guides.len() as u32,
                r.guide_smoothing_offset,
            ]);
            let pull_cap: f32 = if guides.is_empty() && !solver.joined_seams.is_empty() {
                POST_JOIN_PULL_REFERENCE_M
            } else {
                0.0
            };
            config.extend([
                r.joined_offset,
                r.joined_groups as u32,
                pull_cap.to_bits(),
                0,
            ]);
            let guide_rows: Vec<_> = guides
                .iter()
                .map(|&(v, p)| {
                    let [x, y, z] = (p - r.origin).as_vec3().to_array().map(f32::to_bits);
                    [v as u32, x, y, z]
                })
                .collect();
            if !guide_rows.is_empty() {
                self.queue.write_buffer(
                    &r.buffers[3],
                    (guide_offset * 4) as u64,
                    bytemuck::cast_slice(&guide_rows),
                );
            }
            self.queue
                .write_buffer(&r.buffers[8], 0, bytemuck::cast_slice(&config));
            r.expected = None;
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let mut profile;
            encoder.clear_buffer(&r.buffers[7], 0, None);
            {
                let mut dispatches = Vec::new();
                let mut dispatch = |index: usize, count: usize| {
                    if count > 0 {
                        dispatches.push((index, count as u32));
                    }
                };
                dispatch(33, guides.len().div_ceil(64));
                dispatch(0, n.div_ceil(64));
                dispatch(1, r.packed.terms.len().div_ceil(64));
                for _ in 0..settings.iterations {
                    dispatch(2, 1);
                    dispatch(3, r.packed.nodes.len());
                    dispatch(4, (all.len() + ne).div_ceil(64));
                    dispatch(5, n.div_ceil(64));
                    dispatch(6, r.capacity.div_ceil(64));
                    if self.contact_method == ContactMethod::BarrierAl {
                        dispatch(
                            16,
                            r.capacity
                                .max(solver.garment.mesh.triangles.len())
                                .div_ceil(64),
                        );
                        dispatch(17, r.capacity.div_ceil(64));
                        dispatch(5, n.div_ceil(64));
                        dispatch(6, r.capacity.div_ceil(64));
                    }
                    if self.coupled_iterations > 0 {
                        dispatch(24, r.packed.terms.len().div_ceil(64));
                        dispatch(
                            31,
                            r.capacity
                                .max(solver.garment.mesh.triangles.len())
                                .div_ceil(64),
                        );
                        dispatch(25, n.div_ceil(64));
                        // Only PCG may omit exactly zero curvature. Restore the
                        // complete candidate incidence before path/trial checks.
                        dispatch(5, n.div_ceil(64));
                        dispatch(32, r.capacity.div_ceil(64));
                        for _ in 0..self.coupled_iterations {
                            dispatch(26, n.div_ceil(64));
                            dispatch(27, 1);
                            dispatch(28, n.div_ceil(64));
                            dispatch(29, 1);
                            dispatch(30, n.div_ceil(64));
                        }
                        dispatch(5, n.div_ceil(64));
                        dispatch(6, r.capacity.div_ceil(64));
                    }
                    dispatch(7, n.div_ceil(64));
                    if self.local_contact_bounds {
                        dispatch(23, n.div_ceil(64));
                    }
                    dispatch(34, r.joined_groups.div_ceil(64));
                    dispatch(
                        8,
                        r.capacity
                            .max(solver.garment.mesh.triangles.len())
                            .div_ceil(64),
                    );
                    if self.fuse_small_line_search && n <= 64 {
                        dispatch(22, 1);
                    } else {
                        for _ in 0..16 {
                            dispatch(9, n.div_ceil(64));
                            dispatch(10, 1);
                        }
                    }
                    dispatch(11, n.div_ceil(64));
                    if self.contact_method == ContactMethod::BarrierAl {
                        dispatch(
                            18,
                            r.capacity
                                .max(solver.garment.mesh.triangles.len())
                                .div_ceil(64),
                        );
                        dispatch(19, r.capacity.max(n).div_ceil(64));
                    }
                    dispatch(12, r.packed.terms.len().div_ceil(64));
                    dispatch(13, 1);
                }
                if self.contact_method == ContactMethod::BarrierAl {
                    if self.coupled_iterations > 0 {
                        dispatch(24, r.packed.terms.len().div_ceil(64));
                    }
                    dispatch(20, n.div_ceil(64));
                }
                dispatch(14, n.div_ceil(64));
                profile = self
                    .profile
                    .then(|| profile::Recorder::new(&self.device, dispatches.len()))
                    .transpose()?;
                if let Some(p) = &mut profile {
                    p.encode(&mut encoder, &self.pipelines, &r.bind, &dispatches);
                } else {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some(BACKEND),
                        ..Default::default()
                    });
                    pass.set_bind_group(0, &r.bind, &[]);
                    for (index, count) in dispatches {
                        pass.set_pipeline(&self.pipelines[index]);
                        pass.dispatch_workgroups(count, 1, 1);
                    }
                }
            }
            if let Some(p) = &profile {
                p.resolve(&mut encoder);
            }
            let bytes = (n * 16) as u64;
            encoder.copy_buffer_to_buffer(&r.buffers[0], 0, &r.read, 0, bytes);
            encoder.copy_buffer_to_buffer(&r.buffers[7], 0, &r.read, bytes, 64);
            encoder.copy_buffer_to_buffer(&r.buffers[4], 0, &r.read, bytes + 64, 16);
            let submission = self.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            r.read.map_async(wgpu::MapMode::Read, .., move |result| {
                let _ = tx.send(result);
            });
            self.device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(submission),
                    timeout: None,
                })
                .map_err(|e| e.to_string())?;
            rx.recv()
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
            let data = r.read.get_mapped_range(..).map_err(|e| e.to_string())?;
            let header: &[u32] = bytemuck::cast_slice(&data[n * 16..]);
            let error = header[0];
            let contact_count = header[16] as usize;
            let al = (self.contact_method == ContactMethod::BarrierAl).then(|| {
                crate::barrier_al::Diagnostics {
                    primal_m: f32::from_bits(header[8]) as f64,
                    slack_stationarity_n: f32::from_bits(header[9]) as f64,
                    dual_change_n: f32::from_bits(header[10]) as f64,
                    original_force_max_n: f32::from_bits(header[11]) as f64,
                    armijo_trials: header[12],
                    matched_pairs: header[7],
                }
            });
            let active = header[5] as usize;
            let minimum = f32::from_bits(header[4]) as f64;
            if error != 0 {
                drop(data);
                r.read.unmap();
                r.expected = None;
                if error == 1 {
                    let capacity = r
                        .capacity
                        .checked_mul(2)
                        .ok_or("WGSL contact capacity overflow")?;
                    *storage = Some(self.allocate(solver, state, grab, capacity, guides)?);
                    continue;
                }
                return Err(format!(
                    "WGSL AVBD rejected step (flags {error:#x}: overflow=1, degenerate=2, clearance=4, incidence=8, solve=16, slack bracket=32, slack residual=64, slack finite=128, preconditioner=256, cg alpha=512, cg update=1024; diagnostics {al:?}); state unchanged"
                ));
            }
            let values: &[[f32; 4]] = bytemuck::cast_slice(&data[..n * 16]);
            let raw = values.to_vec();
            // Confirm the on-device pins before handing exact f64 centers
            // back to the authoring and seam-completion code.
            if guide_rows.iter().any(|row| {
                let actual = raw[row[0] as usize];
                actual[3] != 1.0
                    || [actual[0], actual[1], actual[2]]
                        != [row[1], row[2], row[3]].map(f32::from_bits)
            }) {
                drop(data);
                r.read.unmap();
                return Err("WGSL AVBD did not retain the prescribed seam guides".into());
            }
            let new: Vec<_> = values
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if let Some(target) = guided.get(i).copied().flatten() {
                        target
                    } else if solver.garment.mesh.pins[i].is_some() {
                        state.x[i]
                    } else {
                        DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) + r.origin
                    }
                })
                .collect();
            if new.iter().any(|p| !p.is_finite()) {
                drop(data);
                r.read.unmap();
                r.expected = None;
                return Err("Non-finite WGSL AVBD output; state unchanged".into());
            }
            drop(data);
            r.read.unmap();
            if let Some(p) = &profile {
                *self.last_profile.borrow_mut() =
                    Some(p.collect(&self.device, self.queue.get_timestamp_period())?);
            }
            for i in 0..n {
                state.v[i] = if solver.garment.mesh.pins[i].is_some()
                    || guided.get(i).is_some_and(Option::is_some)
                {
                    DVec3::ZERO
                } else {
                    // Mirror the resident f32 velocity exactly for checkpoint consumers.
                    let old = glam::Vec3::from_array(r.last_positions[i][..3].try_into().unwrap());
                    let p = glam::Vec3::from_array(raw[i][..3].try_into().unwrap());
                    ((p - old) / (settings.dt as f32)).as_dvec3()
                };
                state.x[i] = new[i];
            }
            r.last_positions = raw;
            state.time += settings.dt;
            r.expected = Some(state.clone());
            let extension = crate::garment::diagnostics::extension_percent(&solver.garment, state);
            let elapsed = started.elapsed().as_secs_f64() * 1000.;
            return Ok(VbdMetrics {
                barrier_al: al,
                time_s: state.time,
                dt_s: settings.dt,
                step_ms: elapsed,
                detection_ms: f64::NAN,
                solve_ms: elapsed,
                iterations: settings.iterations,
                contacts: active,
                contact_terms: contact_count,
                minimum_distance_m: if minimum < 1e29 {
                    minimum
                } else {
                    f64::INFINITY
                },
                detection_updates: settings.iterations,
                max_seam_gap_m: solver.garment.max_seam_gap(&state.x),
                extension_p95_percent: extension[0],
                extension_max_percent: extension[1],
                ..Default::default()
            });
        }
    }
}
fn grab_key(grab: Option<&Grab>) -> Vec<u8> {
    let Some(g) = grab else {
        return Vec::new();
    };
    let mut key = Vec::new();
    for v in g.vertices {
        key.extend(v.to_le_bytes());
    }
    for p in &g.patch {
        key.extend(p.vertex.to_le_bytes());
    }
    key
}

/// Native adapter for the historical Project v1 rest mesh. No serialized fields
/// or reference solver API change. Reconstruction follows mesh/material edits.
pub struct ProjectAvbd {
    gpu: GpuAvbd,
    cache: Option<(Arc<crate::model::Mesh>, String, VbdSolver)>,
}
impl ProjectAvbd {
    pub fn set_contact_method(&mut self, method: ContactMethod) {
        self.gpu.contact_method = method;
    }
    pub fn reset(&mut self) {
        self.cache = None;
        self.gpu.reset();
    }
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self {
            gpu: GpuAvbd::new(device, queue),
            cache: None,
        }
    }
    pub fn step(
        &mut self,
        project: &crate::project::Project,
        mesh: &Arc<crate::model::Mesh>,
        state: &mut State,
    ) -> Result<VbdMetrics, String> {
        let key = serde_json::to_string(&(&project.material, &project.sphere))
            .map_err(|e| e.to_string())?;
        if self
            .cache
            .as_ref()
            .is_none_or(|(m, k, _)| !Arc::ptr_eq(m, mesh) || *k != key)
        {
            let n = mesh.uv.len();
            let garment = Arc::new(CompiledGarment {
                mesh: (**mesh).clone(),
                initial_state: state.clone(),
                arrangement_positions: state.x.clone(),
                legacy_pins: mesh.pins.clone(),
                authored_holds: vec![false; n],
                materials: vec![project.material.clone()],
                vertex_material: vec![0; n],
                seams: vec![],
                panels: vec![],
                warnings: vec![],
            });
            let solver = VbdSolver::new(garment, None, state)?;
            self.cache = Some((mesh.clone(), key, solver));
        }
        self.gpu.sphere = project.sphere.clone().map(|mut s| {
            s.radius += project.material.thickness * 0.5;
            s
        });
        let settings = VbdSettings {
            dt: project.solver.dt,
            damping: project.solver.damping,
            gravity: project.solver.gravity,
            ..Default::default()
        };
        self.gpu
            .step(&mut self.cache.as_mut().unwrap().2, state, &settings, None)
    }
}

fn grab_controls_key(grab: Option<&Grab>) -> Vec<u8> {
    let Some(g) = grab else {
        return Vec::new();
    };
    let mut key = Vec::new();
    for w in g.weights {
        key.extend(w.to_le_bytes());
    }
    for v in g.target.to_array().into_iter().chain([g.stiffness]) {
        key.extend(v.to_le_bytes());
    }
    for p in &g.patch {
        key.extend(p.vertex.to_le_bytes());
        key.extend(p.weight.to_le_bytes());
        for v in p.offset.to_array() {
            key.extend(v.to_le_bytes());
        }
    }
    key
}

#[cfg(test)]
mod tests;
