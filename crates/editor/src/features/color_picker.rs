use crate::{
    features::{
        generic_dropdown::fit_dropdown_into_window,
        input_field::{
            InputFieldComponent, InputFieldTextChangedEvent, SelectedInputFieldResource, update_selected_input_field_text_system,
        },
        inspector_window::utils::entries::spawn_input_area_ent,
    },
    theme::{self, PAL},
    *,
};

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx {
        mut data, mut behavior, ..
    } = ctx;
    data.resources_mut().insert(ColorPickerResource::default());

    let mut start = behavior.get_mut(Schedule::Start);
    start.insert_system(create_color_picker_materials_system);
    start
        .order_group(SYSTEM_GROUP_RENDER)
        .before_system(create_color_picker_materials_system);

    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(close_color_picker_system)
        .insert_child_system(drag_color_picker_system)
        .insert_child_system(apply_color_picker_text_system)
        .insert_child_system(spawn_color_picker_system)
        .insert_child_system(update_color_picker_visuals_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(close_color_picker_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(drag_color_picker_system);

    update
        .order_system(update_selected_input_field_text_system)
        .before_system(apply_color_picker_text_system);

    update
        .order_system(close_color_picker_system)
        .before_system(drag_color_picker_system);

    update
        .order_system(close_color_picker_system)
        .before_system(apply_color_picker_text_system);

    update
        .order_system(close_color_picker_system)
        .before_system(spawn_color_picker_system);

    update
        .order_system(spawn_color_picker_system)
        .before_system(update_color_picker_visuals_system);
}

//

pub const COLOR_PICKER_TEMPLATE_SV: &str = "aphyn_editor/templates/color_picker_sv";
pub const COLOR_PICKER_TEMPLATE_HUE: &str = "aphyn_editor/templates/color_picker_hue";
pub const COLOR_PICKER_TEMPLATE_ALPHA: &str = "aphyn_editor/templates/color_picker_alpha";

const COLOR_PICKER_WGSL: &str = include_str!("color_picker.wgsl");

const PAD: f32 = theme::PAD_X;
const GAP: f32 = 6.0;
const SV_WIDTH: f32 = 196.0;
const SV_HEIGHT: f32 = 150.0;
const HUE_WIDTH: f32 = 16.0;
const ALPHA_HEIGHT: f32 = 14.0;
const ROW_HEIGHT: f32 = theme::CONTROL_H;
const PICKER_WIDTH: f32 = PAD + SV_WIDTH + GAP + HUE_WIDTH + PAD;
const PICKER_HEIGHT: f32 = PAD + SV_HEIGHT + GAP + ALPHA_HEIGHT + GAP + ROW_HEIGHT + GAP + ROW_HEIGHT + PAD;
const SV_MARKER_SIZE: f32 = 10.0;
const BAR_MARKER_THICKNESS: f32 = 4.0;

#[derive(Clone)]
struct ColorPickerMaterials {
    sv: AssetHandle<Material>,
    hue: AssetHandle<Material>,
    alpha: AssetHandle<Material>,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum ColorPickerDrag {
    Sv,
    Hue,
    Alpha,
}

#[derive(Resource, Default)]
pub struct ColorPickerResource {
    last_id: u64,
    is_open: bool,
    position: Vec2<f32>,
    color: Color,
    // kept apart from the color so the hue and saturation survive a black or grey color
    hsv: [f32; 4],
    is_changed: bool,
    drag: Option<ColorPickerDrag>,
    materials: Option<ColorPickerMaterials>,
}

impl ColorPickerResource {
    pub fn request(&mut self, color: Color, position: Vec2<f32>) -> u64 {
        self.last_id = self.last_id.wrapping_add(1).max(1);
        self.is_open = true;
        self.position = position;
        self.color = color;
        self.hsv = color.to_hsv();
        self.is_changed = false;
        self.drag = None;
        self.last_id
    }

    pub fn is_open(&self, id: u64) -> bool {
        self.is_open && id != 0 && self.last_id == id
    }

    pub fn is_any_open(&self) -> bool {
        self.is_open
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.drag = None;
    }

    pub fn take_changed(&mut self, id: u64) -> Option<Color> {
        if !self.is_open(id) || !self.is_changed {
            return None;
        }

        self.is_changed = false;
        Some(self.color)
    }

    fn set_hsv(&mut self, hsv: [f32; 4]) {
        self.hsv = hsv;
        self.color = Color::from_hsv(hsv);
        self.is_changed = true;
    }

    fn set_color(&mut self, color: Color) {
        let [h, s, v, a] = color.to_hsv();
        let [last_h, last_s, ..] = self.hsv;
        self.hsv = match (v > 0.0, s > 0.0) {
            (false, _) => [last_h, last_s, v, a],
            (true, false) => [last_h, s, v, a],
            (true, true) => [h, s, v, a],
        };
        self.color = color;
        self.is_changed = true;
    }
}

#[derive(Component)]
pub struct ColorPickerComponent {
    id: u64,
    sv: EntityId,
    sv_marker: EntityId,
    sv_marker_center: EntityId,
    hue: EntityId,
    hue_marker: EntityId,
    alpha: EntityId,
    alpha_marker: EntityId,
    preview: EntityId,
    hex_input: EntityId,
    channel_inputs: [EntityId; 4],
}

impl ColorPickerComponent {
    fn inputs(&self) -> impl Iterator<Item = EntityId> {
        std::iter::once(self.hex_input).chain(self.channel_inputs)
    }
}

pub fn create_color_picker_materials_system(mut world: WorldDataMut) {
    let mut res = world.resources_mut();
    let Some(render_api) = res.get::<RenderApiResource>().map(RenderApiResource::clone) else {
        return;
    };

    let mut create = |template_key: &str, define: &str| -> Option<AssetHandle<Material>> {
        let shader_key = template_key.replace("/templates/", "/shaders/");
        let code = WgslComposer::with_engine_libraries()
            .compose("color_picker.wgsl", COLOR_PICKER_WGSL, &[define])
            .unwrap();
        let shader = render_api.create_shader(&shader_key, &code, standard_shader_desc(false), None)?;
        let shader = res
            .get_mut::<AssetStorageResource<Shader>>()?
            .insert_and_register(shader, shader_key.into());

        let mut template = standard_material_template(shader, false, None, None);
        template.skip_frustum_culling = true;
        template.should_use_vertex_batching = true;
        res.get_mut::<AssetStorageResource<MaterialTemplate>>()?
            .insert_and_register(template, template_key.into());

        let material = create_material_from_template_key(res.as_ref(), template_key, MaterialData::new())?;
        Some(res.get_mut::<AssetStorageResource<Material>>()?.insert(material))
    };

    let materials = (|| {
        Some(ColorPickerMaterials {
            sv: create(COLOR_PICKER_TEMPLATE_SV, "PICKER_SV")?,
            hue: create(COLOR_PICKER_TEMPLATE_HUE, "PICKER_HUE")?,
            alpha: create(COLOR_PICKER_TEMPLATE_ALPHA, "PICKER_ALPHA")?,
        })
    })();

    if materials.is_none() {
        eprintln!("[color picker] failed to create the picker materials");
    }

    if let Some(picker_res) = res.get_mut::<ColorPickerResource>() {
        picker_res.materials = materials;
    }
}

pub fn close_color_picker_system(
    input_res: Res<InputResource>,
    mut picker_res: ResMut<ColorPickerResource>,
    picker_q: WorldQuery<(EntityId, &ColorPickerComponent)>,
    rect_q: WorldQuery<&GlobalRectComponent>,
) {
    if !picker_res.is_open || picker_res.drag.is_some() {
        return;
    }

    if input_res.keyboard.is_just_pressed(KeyCode::Escape) {
        picker_res.close();
        return;
    }

    let is_pressed = input_res.mouse.is_just_pressed(MouseButton::Left) || input_res.mouse.is_just_pressed(MouseButton::Right);
    if !is_pressed {
        return;
    }

    let mouse = Vec2::from_array(input_res.mouse.position.map(|v| v as f32));
    let is_inside = picker_q
        .iter()
        .filter(|(_, picker_c)| picker_c.id == picker_res.last_id)
        .filter_map(|(ent_picker, _)| rect_q.get(ent_picker))
        .any(|rect| {
            let min = rect.center - rect.scale * 0.5;
            let max = rect.center + rect.scale * 0.5;
            (0..2).all(|i| mouse[i] >= min[i] && mouse[i] <= max[i])
        });

    // the press that opened the picker happens before its popup exists
    let is_spawned = picker_q.iter().any(|(_, picker_c)| picker_c.id == picker_res.last_id);
    if is_spawned && !is_inside {
        picker_res.close();
    }
}

pub fn drag_color_picker_system(
    input_res: Res<InputResource>,
    mut picker_res: ResMut<ColorPickerResource>,
    picker_q: WorldQuery<&ColorPickerComponent>,
    area_q: WorldQuery<(&ButtonComponent, &GlobalRectComponent)>,
) {
    if !input_res.mouse.is_pressed(MouseButton::Left) {
        picker_res.drag = None;
        return;
    }

    let Some(picker_c) = picker_q.iter().find(|picker_c| picker_c.id == picker_res.last_id) else {
        picker_res.drag = None;
        return;
    };

    let areas = [
        (ColorPickerDrag::Sv, picker_c.sv),
        (ColorPickerDrag::Hue, picker_c.hue),
        (ColorPickerDrag::Alpha, picker_c.alpha),
    ];

    if input_res.mouse.is_just_pressed(MouseButton::Left) {
        picker_res.drag = areas
            .iter()
            .find(|(_, ent_area)| {
                area_q
                    .get(*ent_area)
                    .is_some_and(|(button_c, _)| button_c.was_clicked_this_frame)
            })
            .map(|(drag, _)| *drag);
    }

    let Some(drag) = picker_res.drag else {
        return;
    };
    let Some((_, rect)) = areas
        .iter()
        .find(|(area_drag, _)| *area_drag == drag)
        .and_then(|(_, ent_area)| area_q.get(*ent_area))
    else {
        return;
    };

    let mouse = Vec2::from_array(input_res.mouse.position.map(|v| v as f32));
    let min = rect.center - rect.scale * 0.5;
    // 0..1 from the left and from the top edge
    let uv = Vec2::from_fn(|i| ((mouse[i] - min[i]) / rect.scale[i].max(1.0)).clamp(0.0, 1.0));

    let [h, s, v, a] = picker_res.hsv;
    let hsv = match drag {
        ColorPickerDrag::Sv => [h, uv.x, 1.0 - uv.y, a],
        ColorPickerDrag::Hue => [uv.y, s, v, a],
        ColorPickerDrag::Alpha => [h, s, v, uv.x],
    };

    if hsv != picker_res.hsv {
        picker_res.set_hsv(hsv);
    }
}

pub fn apply_color_picker_text_system(
    text_changed_evt: Evt<InputFieldTextChangedEvent>,
    mut picker_res: ResMut<ColorPickerResource>,
    picker_q: WorldQuery<&ColorPickerComponent>,
    input_q: WorldQuery<&InputFieldComponent>,
    text_q: WorldQuery<&TextComponent>,
) {
    let Some(picker_c) = picker_q.iter().find(|picker_c| picker_c.id == picker_res.last_id) else {
        return;
    };

    for evt in text_changed_evt.iter() {
        let Some(text) = input_q
            .get(evt.input_field)
            .and_then(|input_c| text_q.get(input_c.text))
            .map(|text_c| text_c.text.to_string())
        else {
            continue;
        };

        if evt.input_field == picker_c.hex_input {
            if let Some(color) = Color::from_srgba_hex(&text) {
                picker_res.set_color(color);
            }
            continue;
        }

        let Some(channel) = picker_c.channel_inputs.iter().position(|&e| e == evt.input_field) else {
            continue;
        };
        let Ok(value) = text.trim().parse::<f32>() else {
            continue;
        };

        let mut rgba = picker_res.color.into_array();
        rgba[channel] = value;
        picker_res.set_color(Color::from_array(rgba));
    }
}

fn spawn_picker_panel(
    mut ent: EntitiesHolderMut,
    ent_parent: EntityId,
    offset: Vec2<f32>,
    scale: Vec2<f32>,
    material: &AssetHandle<Material>,
    color: Color,
) -> EntityId {
    let entity = ent.create_entity();
    ent.set_components(
        entity,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                anchor: Vec2::splat(0.0),
                pivot: Vec2::splat(0.0),
                offset: offset.map(UiVal::px),
                scale: scale.map(|v| Some(UiVal::px(v)).into()),
                ..Default::default()
            },
            BatchedMeshComponent::default(),
            MaterialComponent {
                material: material.clone(),
            },
            ImageComponent {
                color,
                ..Default::default()
            },
        ),
    );
    if ent_parent != EntityId::EMPTY {
        set_parent(ent.as_mut(), entity, ent_parent);
    }
    entity
}

// a black outline around a white fill; returns the outline and the fill
fn spawn_picker_marker(
    mut ent: EntitiesHolderMut,
    ent_parent: EntityId,
    size: Vec2<f32>,
    material: &AssetHandle<Material>,
) -> (EntityId, EntityId) {
    let ent_outer = spawn_picker_panel(ent.as_mut(), ent_parent, Vec2::splat(0.0), size, material, Color::BLACK);
    let ent_inner = spawn_picker_panel(
        ent.as_mut(),
        ent_outer,
        Vec2::splat(1.0),
        size - Vec2::splat(2.0),
        material,
        Color::WHITE,
    );
    (ent_outer, ent_inner)
}

fn spawn_picker_input(
    mut ent: EntitiesHolderMut,
    ent_parent: EntityId,
    offset: Vec2<f32>,
    width: f32,
    assets: &StandardAssetsResource,
) -> EntityId {
    let ent_container = ent.create_entity();
    ent.set_components(
        ent_container,
        (
            GlobalRectComponent::default(),
            LocalRectComponent {
                anchor: Vec2::splat(0.0),
                pivot: Vec2::splat(0.0),
                offset: offset.map(UiVal::px),
                scale: Vec2::new(Some(UiVal::px(width)).into(), Some(UiVal::px(ROW_HEIGHT)).into()),
                ..Default::default()
            },
        ),
    );
    set_parent(ent.as_mut(), ent_container, ent_parent);

    spawn_input_area_ent(
        ent.as_mut(),
        ent_container,
        FfiString::new(),
        assets.material_panel.clone(),
        assets.material_text_mono.clone(),
        assets.font_mono.clone(),
    )
}

pub fn spawn_color_picker_system(mut world: WorldDataMut) {
    let (mut res, mut ent, _evt) = world.as_tuple_mut();

    let stale = {
        let picker_res = res.get::<ColorPickerResource>().unwrap();
        ent.query::<(EntityId, &ColorPickerComponent)>()
            .iter()
            .filter(|(_, picker_c)| !picker_res.is_open(picker_c.id))
            .map(|(ent_picker, picker_c)| (ent_picker, picker_c.inputs().collect::<Vec<_>>()))
            .collect::<Vec<_>>()
    };

    for (ent_picker, inputs) in stale {
        // a field of the popup would otherwise stay selected after it is gone
        if let Some(selected_res) = res.get_mut::<SelectedInputFieldResource>()
            && inputs.contains(&selected_res.selected)
        {
            selected_res.selected = EntityId::EMPTY;
        }
        destroy_entity_and_children(ent.as_mut(), ent_picker);
    }

    let picker_res = res.get::<ColorPickerResource>().unwrap();
    if !picker_res.is_open || !ent.query::<&ColorPickerComponent>().is_empty() {
        return;
    }
    let Some(materials) = picker_res.materials.clone() else {
        return;
    };

    let assets = res.get::<StandardAssetsResource>().unwrap();
    let window_size = Vec2::from_array(res.get::<WindowResource>().unwrap().state().render_size().map(|v| v as f32));
    let position = fit_dropdown_into_window(picker_res.position, Vec2::new(PICKER_WIDTH, PICKER_HEIGHT), window_size);
    let panel_material = &assets.material_panel;

    let ent_root = spawn_picker_panel(
        ent.as_mut(),
        EntityId::EMPTY,
        position,
        Vec2::new(PICKER_WIDTH, PICKER_HEIGHT),
        panel_material,
        PAL.surface_overlay,
    );
    ent.get_component_mut::<LocalRectComponent>(ent_root).unwrap().z = -9_000.0;
    // presses on the popup's background must not reach what is under it
    ent.set_components(ent_root, (ParentComponent::default(), ButtonComponent::default()));

    let y_alpha = PAD + SV_HEIGHT + GAP;
    let y_hex = y_alpha + ALPHA_HEIGHT + GAP;
    let y_channels = y_hex + ROW_HEIGHT + GAP;
    let inner_width = PICKER_WIDTH - 2.0 * PAD;

    let areas = [
        (Vec2::splat(PAD), Vec2::new(SV_WIDTH, SV_HEIGHT), &materials.sv),
        (
            Vec2::new(PAD + SV_WIDTH + GAP, PAD),
            Vec2::new(HUE_WIDTH, SV_HEIGHT),
            &materials.hue,
        ),
        (
            Vec2::new(PAD, y_alpha),
            Vec2::new(inner_width, ALPHA_HEIGHT),
            &materials.alpha,
        ),
    ];
    let [ent_sv, ent_hue, ent_alpha] = areas.map(|(offset, scale, material)| {
        let entity = spawn_picker_panel(ent.as_mut(), ent_root, offset, scale, material, Color::WHITE);
        ent.set_components(entity, (ParentComponent::default(), ButtonComponent::default()));
        entity
    });

    let (ent_sv_marker, ent_sv_marker_ring) = spawn_picker_marker(ent.as_mut(), ent_sv, Vec2::splat(SV_MARKER_SIZE), panel_material);
    let ent_sv_marker_center = spawn_picker_panel(
        ent.as_mut(),
        ent_sv_marker_ring,
        Vec2::splat(1.0),
        Vec2::splat(SV_MARKER_SIZE - 4.0),
        panel_material,
        Color::WHITE,
    );
    let (ent_hue_marker, _) = spawn_picker_marker(
        ent.as_mut(),
        ent_hue,
        Vec2::new(HUE_WIDTH + 4.0, BAR_MARKER_THICKNESS),
        panel_material,
    );
    let (ent_alpha_marker, _) = spawn_picker_marker(
        ent.as_mut(),
        ent_alpha,
        Vec2::new(BAR_MARKER_THICKNESS, ALPHA_HEIGHT + 4.0),
        panel_material,
    );

    let ent_preview_border = spawn_picker_panel(
        ent.as_mut(),
        ent_root,
        Vec2::new(PAD, y_hex),
        Vec2::splat(ROW_HEIGHT),
        panel_material,
        PAL.border_default,
    );
    let ent_preview = spawn_picker_panel(
        ent.as_mut(),
        ent_preview_border,
        Vec2::splat(1.0),
        Vec2::splat(ROW_HEIGHT - 2.0),
        panel_material,
        Color::WHITE,
    );

    let ent_hex_input = spawn_picker_input(
        ent.as_mut(),
        ent_root,
        Vec2::new(PAD + ROW_HEIGHT + GAP, y_hex),
        inner_width - ROW_HEIGHT - GAP,
        assets,
    );
    let channel_width = (inner_width - 3.0 * GAP) / 4.0;
    let channel_inputs = std::array::from_fn(|i| {
        let offset = Vec2::new(PAD + i as f32 * (channel_width + GAP), y_channels);
        spawn_picker_input(ent.as_mut(), ent_root, offset, channel_width, assets)
    });

    ent.set_component(
        ent_root,
        ColorPickerComponent {
            id: picker_res.last_id,
            sv: ent_sv,
            sv_marker: ent_sv_marker,
            sv_marker_center: ent_sv_marker_center,
            hue: ent_hue,
            hue_marker: ent_hue_marker,
            alpha: ent_alpha,
            alpha_marker: ent_alpha_marker,
            preview: ent_preview,
            hex_input: ent_hex_input,
            channel_inputs,
        },
    );
}

fn format_channel(v: f32) -> String {
    format!("{}", (v * 1e4).round() / 1e4 + 0.0)
}

pub fn update_color_picker_visuals_system(
    picker_res: Res<ColorPickerResource>,
    selected_input_res: Res<SelectedInputFieldResource>,
    picker_q: WorldQuery<&ColorPickerComponent>,
    input_q: WorldQuery<&InputFieldComponent>,
    mut image_q: WorldQuery<&mut ImageComponent>,
    mut rect_q: WorldQuery<&mut LocalRectComponent>,
    mut text_q: WorldQuery<&mut TextComponent>,
) {
    let Some(picker_c) = picker_q.iter().find(|picker_c| picker_c.id == picker_res.last_id) else {
        return;
    };

    let [h, s, v, a] = picker_res.hsv;
    let color = picker_res.color;
    let opaque = color.with_alpha(1.0);

    for (entity, image_color) in [
        (picker_c.sv, Color::new(h, 0.0, 0.0, 1.0)),
        (picker_c.alpha, opaque),
        (picker_c.preview, opaque),
        (picker_c.sv_marker_center, opaque),
    ] {
        if let Some(image_c) = image_q.get_mut(entity) {
            image_c.color = image_color;
        }
    }

    for (entity, anchor) in [
        (picker_c.sv_marker, Vec2::new(s, 1.0 - v)),
        (picker_c.hue_marker, Vec2::new(0.5, h)),
        (picker_c.alpha_marker, Vec2::new(a, 0.5)),
    ] {
        if let Some(rect_c) = rect_q.get_mut(entity) {
            rect_c.anchor = anchor.map(|v| v.clamp(0.0, 1.0));
            rect_c.pivot = Vec2::splat(0.5);
        }
    }

    let texts = std::iter::once((picker_c.hex_input, color.to_srgba_hex())).chain(
        picker_c
            .channel_inputs
            .into_iter()
            .zip(color.into_array().map(format_channel)),
    );

    for (ent_input, text) in texts {
        if ent_input == selected_input_res.selected {
            continue;
        }
        let Some(text_c) = input_q.get(ent_input).and_then(|input_c| text_q.get_mut(input_c.text)) else {
            continue;
        };
        if text_c.text.as_str() != text {
            text_c.text = text.into();
        }
    }
}
