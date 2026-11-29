use crate::*;

// todo: remove, unused since the inspector switched to generic_dropdown

pub fn register_feature(ctx: FeatureInitCtx) {
    let FeatureInitCtx { mut behavior, .. } = ctx;
    let mut update = behavior.get_mut(Schedule::Update);

    update
        .group(SYSTEM_GROUP)
        .insert_child_system(enable_dropdown_variants_system)
        .insert_child_system(select_dropdown_variant_system);

    update
        .order_system(check_ui_interaction_system)
        .before_system(enable_dropdown_variants_system)
        .before_system(select_dropdown_variant_system);
}

#[repr(C)]
#[derive(Component, Debug, Clone)]
pub struct DropdownComponent {
    pub text: EntityId,
    pub variants_container: EntityId,
}

#[derive(Component, Debug, Copy, Clone)]
pub struct DropdownEntryComponent {
    pub dropdown: EntityId,
    pub text: EntityId,
}

fn enable_dropdown_variants_system(mut world: WorldDataMut) {
    let opened = world
        .entities()
        .query::<(EntityId, &DropdownComponent, &ButtonComponent)>()
        .iter()
        .filter(|(_, _, button_c)| button_c.was_clicked_this_frame)
        .map(|(dropdown_ent, dropdown_c, _)| (dropdown_ent, dropdown_c.variants_container))
        .collect::<Vec<_>>();

    let mut ec = world.entities_mut();
    for (dropdown_ent, ent_container) in opened {
        let Some(variants) = ec
            .get_component::<ParentComponent>(ent_container)
            .map(|p| p.children().to_vec())
        else {
            continue;
        };

        set_locally_disabled(ec.as_mut(), ent_container, false);

        for variant_ent in variants {
            if let Some(dropdown_entry_c) = ec.get_component_mut::<DropdownEntryComponent>(variant_ent) {
                dropdown_entry_c.dropdown = dropdown_ent;
            }
        }
    }
}

pub fn select_dropdown_variant_system(mut world: WorldDataMut) {
    let selected = {
        let ec = world.entities();
        world
            .events()
            .get::<ButtonClickEvent>()
            .iter()
            .filter_map(|click_evt| {
                let dropdown_entry_c = ec.get_component::<DropdownEntryComponent>(click_evt.entity)?;
                let dropdown_c = ec.get_component::<DropdownComponent>(dropdown_entry_c.dropdown)?;
                let entry_text = ec
                    .get_component::<TextComponent>(dropdown_entry_c.text)
                    .map(|text_c| text_c.text.to_string())
                    .unwrap_or_default();
                Some((dropdown_c.variants_container, dropdown_c.text, entry_text))
            })
            .collect::<Vec<_>>()
    };

    let mut ec = world.entities_mut();
    for (ent_container, ent_text, entry_text) in selected {
        set_locally_disabled(ec.as_mut(), ent_container, true);

        if let Some(text_c) = ec.get_component_mut::<TextComponent>(ent_text) {
            text_c.text.clear();
            text_c.text.push_str(&entry_text);
        }
    }
}
