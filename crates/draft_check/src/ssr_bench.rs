use std::{f32::consts::PI, io::Write, time::Instant};

use aphyn::*;

const WARMUP_S: f64 = 1.5;
const MEASURE_S: f64 = 4.0;

struct BenchConfig {
    name: &'static str,
    ssr: Option<fn(&mut SsrResource)>,
}

fn configs() -> Vec<BenchConfig> {
    let filter = std::env::var("SSR_BENCH").ok();
    let all: Vec<BenchConfig> = vec![
        BenchConfig {
            name: "ssr off",
            ssr: None,
        },
        BenchConfig {
            name: "hiz (default)",
            ssr: Some(|_| {}),
        },
        BenchConfig {
            name: "half depth",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_HALF_DEPTH),
        },
        BenchConfig {
            name: "half history",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_HALF_HISTORY),
        },
        BenchConfig {
            name: "half trace",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_HALF_DEPTH | SSR_DEBUG_HALF_TRACE),
        },
        BenchConfig {
            name: "all halves",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_HALF_DEPTH | SSR_DEBUG_HALF_HISTORY | SSR_DEBUG_HALF_TRACE),
        },
        BenchConfig {
            name: "no refine",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_NO_REFINE),
        },
        BenchConfig {
            name: "skip trace",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_SKIP_TRACE),
        },
        BenchConfig {
            name: "skip trace+passes",
            ssr: Some(|s| s.debug_flags = SSR_DEBUG_SKIP_TRACE | SSR_DEBUG_SKIP_DEPTH_COPY | SSR_DEBUG_SKIP_HISTORY_COPY),
        },
    ];

    match filter {
        Some(filter) => all
            .into_iter()
            .filter(|c| filter.split(',').any(|f| c.name == f.trim()))
            .collect(),
        None => all,
    }
}

#[derive(Resource)]
struct BenchState {
    configs: Vec<BenchConfig>,
    index: usize,
    config_start: Option<Instant>,
    last_frame: Option<Instant>,
    frame_times_ms: Vec<f64>,
    results: Vec<(&'static str, f64, f64, usize)>,
}

pub fn run() {
    launch_app_statically(|mut ctx| {
        ctx.window.size = [1920, 1080];
        ctx.window.is_vsync = false;
        ctx.window.is_resizable = false;
        ctx.window.title = "ssr bench".into();

        ctx.data.resources_mut().insert(BenchState {
            configs: configs(),
            index: 0,
            config_start: None,
            last_frame: None,
            frame_times_ms: Vec::new(),
            results: Vec::new(),
        });

        let mut start = ctx.behavior.as_mut();
        let mut start = start.get_mut(Schedule::Start);
        start.insert_system(spawn_scene);
        start.order_group(SYSTEM_GROUP_RENDER).before_system(spawn_scene);

        ctx.behavior.get_mut(Schedule::Update).insert_system(bench_system);
    });
}

fn bench_system(mut state: ResMut<BenchState>, mut ssr: ResMut<SsrResource>) {
    let now = Instant::now();
    let state = &mut *state;

    if state.index >= state.configs.len() {
        return;
    }

    let config_start = *state.config_start.get_or_insert_with(|| {
        apply(&state.configs[state.index], &mut ssr);
        now
    });
    let elapsed = (now - config_start).as_secs_f64();

    if let Some(last) = state.last_frame.replace(now)
        && elapsed > WARMUP_S
    {
        state.frame_times_ms.push((now - last).as_secs_f64() * 1000.0);
    }

    if elapsed < WARMUP_S + MEASURE_S || std::env::var("SSR_BENCH_HOLD").is_ok() {
        return;
    }

    let mut times = std::mem::take(&mut state.frame_times_ms);
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len().max(1) as f64;
    let p95 = times.get(times.len() * 95 / 100).copied().unwrap_or(0.0);
    let name = state.configs[state.index].name;
    println!(
        "{name:<24} mean {mean:>7.3} ms  p95 {p95:>7.3} ms  fps {:>6.1}  frames {}",
        1000.0 / mean,
        times.len()
    );
    std::io::stdout().flush().ok();
    state.results.push((name, mean, p95, times.len()));

    state.index += 1;
    state.config_start = None;
    state.last_frame = None;

    if state.index >= state.configs.len() {
        std::process::exit(0);
    }
}

fn apply(config: &BenchConfig, ssr: &mut SsrResource) {
    *ssr = SsrResource::default();

    if let Some(f) = config.ssr {
        ssr.is_enabled = true;
        ssr.debug_flags = 0;
        f(ssr);
    }
}

fn spawn_scene(mut world: WorldDataMut) {
    let (mut res, mut ec, _) = world.as_tuple_mut();

    let render_api = res.get::<RenderApiResource>().unwrap().clone();

    let sky = res
        .get::<AssetStorageResource<Shader>>()
        .unwrap()
        .get_registered(BUILTIN_SHADER_SKYBOX_GRADIENT)
        .unwrap()
        .clone();
    res.get_mut::<SkyboxResource>().unwrap().shader = sky;
    res.get_mut::<AmbientLightResource>().unwrap().color = Vec3::splat(0.2);

    let material = |res: &ResourcesHolderMut, color: Vec4<f32>, metallic: f32, roughness: f32| {
        let mut data = MaterialData::new();
        data.insert("color", MaterialDataValue::Color(color.into()));
        data.insert("metallic", MaterialDataValue::F32(metallic));
        data.insert("roughness", MaterialDataValue::F32(roughness));
        create_material_from_template_key(res.as_ref(), BUILTIN_TEMPLATE_OPAQUE_LIT, data).unwrap()
    };

    let floor_material = material(&res, Vec4::new(0.6, 0.6, 0.65, 1.0), 0.8, 0.1);
    let sphere_materials: Vec<_> = (0..6)
        .map(|i| {
            let hue = i as f32 / 6.0;
            let color = Vec4::new(
                0.5 + 0.5 * (hue * 2.0 * PI).cos(),
                0.5 + 0.5 * (hue * 2.0 * PI + 2.0).cos(),
                0.5 + 0.5 * (hue * 2.0 * PI + 4.0).cos(),
                1.0,
            );
            material(&res, color, 0.3, i as f32 * 0.1)
        })
        .collect();

    let (floor_v, floor_i) = make_floor(40.0);
    let (sphere_v, sphere_i) = make_sphere(0.6);
    let floor_mesh = render_api.create_mesh(MeshBatchingMode::Cpu, &floor_v, &floor_i, None);
    let sphere_mesh = render_api.create_mesh(MeshBatchingMode::Cpu, &sphere_v, &sphere_i, None);

    let meshes = res.get_mut::<AssetStorageResource<StandardMesh>>().unwrap();
    let floor_mesh = meshes.insert(floor_mesh);
    let sphere_mesh = meshes.insert(sphere_mesh);

    let materials = res.get_mut::<AssetStorageResource<Material>>().unwrap();
    let floor_material = materials.insert(floor_material);
    let sphere_materials: Vec<_> = sphere_materials.into_iter().map(|m| materials.insert(m)).collect();

    let floor = ec.create_entity();
    ec.set_components(
        floor,
        (
            LocalTransform::IDENTITY,
            MeshComponent { mesh: floor_mesh },
            MaterialComponent {
                material: floor_material,
            },
        ),
    );

    for z in 0..4 {
        for x in 0..6 {
            let entity = ec.create_entity();
            ec.set_components(
                entity,
                (
                    LocalTransform {
                        position: Vec3::new((x as f32 - 2.5) * 1.6, 0.6, z as f32 * 1.8),
                        ..LocalTransform::IDENTITY
                    },
                    MeshComponent {
                        mesh: sphere_mesh.clone(),
                    },
                    MaterialComponent {
                        material: sphere_materials[(x + z) % 6].clone(),
                    },
                ),
            );
        }
    }

    let sun = ec.create_entity();
    ec.set_components(
        sun,
        (
            StandardLightComponent::Directional {
                color: Vec3::splat(2.0),
                shadows: false,
            },
            LocalTransform {
                rotation: Quat::rotation_y(0.7) * Quat::rotation_x(0.8),
                ..LocalTransform::IDENTITY
            },
        ),
    );

    let camera_position = Vec3::new(0.0, 2.2, -7.0);
    let camera = ec.create_entity();
    ec.set_components(
        camera,
        (
            LocalTransform {
                position: camera_position,
                rotation: Quat::look_rotation(Vec3::new(0.0, 0.4, 2.5) - camera_position, Vec3::Y),
                ..LocalTransform::IDENTITY
            },
            CameraComponent(Camera {
                near: 0.1,
                far: 200.0,
                projection: CameraProjection::Perspective {
                    fov: 70_f32.to_radians(),
                },
            }),
        ),
    );
}

fn vertex(position: [f32; 3], normal: [f32; 3], tangent: [f32; 4], uv: [f32; 2]) -> StandardVertex {
    StandardVertex {
        position,
        normal,
        tangent,
        color: [1.0; 4],
        uv,
    }
}

// front faces are wound so that cross(b - a, c - a) points into the solid
fn push_front_tri(vertices: &[StandardVertex], indices: &mut Vec<u32>, tri: [u32; 3], outward: [f32; 3]) {
    let p = |i: u32| Vec3::from(vertices[i as usize].position);
    let face_normal = Vec3::cross(p(tri[1]) - p(tri[0]), p(tri[2]) - p(tri[0]));

    if Vec3::dot(face_normal, Vec3::from(outward)) > 0.0 {
        indices.extend_from_slice(&[tri[0], tri[2], tri[1]]);
    } else {
        indices.extend_from_slice(&tri);
    }
}

fn make_floor(half: f32) -> (Vec<StandardVertex>, Vec<u32>) {
    let up = [0.0, 1.0, 0.0];
    let tangent = [1.0, 0.0, 0.0, 1.0];
    let vertices = vec![
        vertex([-half, 0.0, -half], up, tangent, [0.0, 0.0]),
        vertex([half, 0.0, -half], up, tangent, [1.0, 0.0]),
        vertex([half, 0.0, half], up, tangent, [1.0, 1.0]),
        vertex([-half, 0.0, half], up, tangent, [0.0, 1.0]),
    ];
    let mut indices = Vec::new();
    push_front_tri(&vertices, &mut indices, [0, 1, 2], up);
    push_front_tri(&vertices, &mut indices, [0, 2, 3], up);

    (vertices, indices)
}

fn make_sphere(radius: f32) -> (Vec<StandardVertex>, Vec<u32>) {
    const STACKS: usize = 24;
    const SLICES: usize = 40;

    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    for i in 0..=STACKS {
        let phi = PI * i as f32 / STACKS as f32;
        for j in 0..=SLICES {
            let theta = 2.0 * PI * j as f32 / SLICES as f32;
            let n = [phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin()];
            vertices.push(vertex(
                n.map(|c| c * radius),
                n,
                [-theta.sin(), 0.0, theta.cos(), 1.0],
                [j as f32 / SLICES as f32, i as f32 / STACKS as f32],
            ));
        }
    }

    let cols = (SLICES + 1) as u32;
    for i in 0..STACKS as u32 {
        for j in 0..SLICES as u32 {
            let first = i * cols + j;
            let second = first + cols;
            for tri in [[first, second, first + 1], [first + 1, second, second + 1]] {
                let outward = vertices[tri[0] as usize].normal;
                push_front_tri(&vertices, &mut indices, tri, outward);
            }
        }
    }

    (vertices, indices)
}
