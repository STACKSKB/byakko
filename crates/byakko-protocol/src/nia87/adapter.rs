//! Nia87-specific translation between generic actions and complete raw snapshots.
use super::{actions, board, layout};
use byakko_core::{
    model::keymap::{
        Action, ActionCategory, ActionChoice, Bindings, Change, Descriptor, Layer, PhysicalKey,
        ShortcutCapabilities, State, UsageChoice,
    },
    session::{Connection, Session},
    validation::keymap::{validate_changes, validate_edit, validate_state},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const BACKEND_ID: &str = "nia87";
const LAYERS: [&str; 2] = ["base", "fn"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub format_version: u32,
    pub firmware: u16,
    pub profile: u8,
    pub base: Vec<[u8; 4]>,
    pub function: Vec<[u8; 4]>,
}

impl Snapshot {
    pub fn identity(&self) -> board::FirmwareProfile {
        board::FirmwareProfile {
            firmware: self.firmware,
            profile: self.profile,
        }
    }
}

pub fn key_id(slot: usize) -> String {
    format!("slot-{slot:03}")
}

/// The Nia87 base matrix uses the physical usage for each ordinary ANSI key.
/// A physical position alone does not describe its Fn-layer assignment.
pub fn base_key_default(descriptor: &Descriptor, layer: &str, key: &str) -> Option<Change> {
    if descriptor.backend_id != BACKEND_ID || layer != LAYERS[0] {
        return None;
    }
    let usage = descriptor
        .keys
        .iter()
        .find(|k| k.id == key && k.visible)?
        .position?;
    let change = Change {
        layer: layer.into(),
        key: key.into(),
        action: Action::Key(usage),
    };
    validate_edit(descriptor, &change).ok()?;
    Some(change)
}

/// Stage the factory binding of a visible, editable key.
pub fn key_default(session: &Session, layer: &str, key: &str) -> Option<Change> {
    let descriptor = session.descriptor();
    if layer != LAYERS[1] {
        return base_key_default(descriptor, layer, key);
    }
    let identity = verified_identity(session)?;
    fn_key_default(descriptor, identity, key)
}

/// Project factory bindings for both layers once the current keymap is loaded.
pub fn key_defaults(session: &Session) -> Bindings {
    let Some(identity) = verified_identity(session) else {
        return Bindings::new();
    };
    let descriptor = session.descriptor();
    let mut defaults = Bindings::new();
    for key in descriptor.keys.iter().filter(|key| key.visible) {
        for change in [
            base_key_default(descriptor, LAYERS[0], &key.id),
            fn_key_default(descriptor, identity, &key.id),
        ]
        .into_iter()
        .flatten()
        {
            defaults
                .entry(change.layer)
                .or_default()
                .insert(change.key, change.action);
        }
    }
    defaults
}

/// Use the same staging rules as other presets, including retaining macro
/// references and unknown assignments already present on the keyboard.
pub fn stage_fn_defaults(session: &mut Session) -> Result<(), String> {
    let mut bindings = key_defaults(session);
    bindings.remove(LAYERS[0]);
    if bindings.is_empty() {
        return Err("Read a supported Nia87 keymap before staging Fn defaults".into());
    }
    let preset =
        byakko_core::editor::keymap_presets::KeyPreset::capture(session.descriptor(), &bindings)?;
    session.stage_key_preset(preset)
}

fn fn_key_default(
    descriptor: &Descriptor,
    identity: board::FirmwareProfile,
    key: &str,
) -> Option<Change> {
    // The eight Fn pages after the observed physical factory reset matched
    // the initial stock 0x0100/profile 0 capture. See onboard-observation-20260927.md.
    if identity.firmware != 0x0100 || identity.profile != 0 {
        return None;
    }
    let usage = descriptor
        .keys
        .iter()
        .find(|entry| entry.id == key && entry.visible)?
        .position?;
    let raw = match usage {
        0x3a => [3, 0, 0x70, 0],    // F1: Display Brightness Down
        0x3b => [3, 0, 0x6f, 0],    // F2: Display Brightness Up
        0x3c => [0, 0, 0xe3, 0x2b], // F3: Win+Tab
        0x3d => [0, 0, 0xe3, 0x08], // F4: Win+E
        0x3e => [3, 0, 0x8a, 1],    // F5: Email
        0x3f => [3, 0, 0x23, 2],    // F6: Browser Home
        0x40 => [3, 0, 0xb6, 0],    // F7: Previous Track
        0x41 => [3, 0, 0xcd, 0],    // F8: Play/Pause
        0x42 => [3, 0, 0xb5, 0],    // F9: Next Track
        0x43 => [3, 0, 0xe2, 0],    // F10: Mute
        0x44 => [3, 0, 0xea, 0],    // F11: Volume Down
        0x45 => [3, 0, 0xe9, 0],    // F12: Volume Up
        _ => [0; 4],
    };
    let change = Change {
        layer: LAYERS[1].into(),
        key: key.into(),
        action: action_from_raw(raw),
    };
    validate_edit(descriptor, &change).ok()?;
    Some(change)
}

fn preset_id(bytes: [u8; 4]) -> String {
    format!(
        "{BACKEND_ID}:{:02X}{:02X}{:02X}{:02X}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    )
}

pub fn action_from_raw(raw: [u8; 4]) -> Action {
    if raw == [0; 4] {
        return Action::Disabled;
    }
    if raw == [0, 0, 3, 0] {
        // The selected OEM decoder displays this as disabled. Keep its distinct
        // stored form intact instead of normalizing it to the zero setter.
        return Action::Opaque {
            backend_id: BACKEND_ID.into(),
            data: raw.into(),
            label: "Disabled (stored form 00 00 03 00)".into(),
        };
    }
    if raw[0] == 0 && raw[1] == 0 && raw[3] == 0 && raw[2] != 0 {
        return Action::Key(raw[2] as u16);
    }
    if raw[0] == 9 && raw[1] <= 2 && raw[2] < 50 && raw[3] == 0 {
        return Action::Macro {
            slot: raw[2] as u16,
            mode: raw[1],
        };
    }
    if let Some(preset) = actions::presets().iter().find(|p| p.bytes == raw) {
        return Action::Named {
            id: preset_id(preset.bytes),
        };
    }
    if raw[0] == 0 && (224..=227).contains(&raw[1]) {
        if raw[3] == 0 && raw[2] != 0 && raw[2] < 224 {
            return Action::Shortcut {
                modifiers: vec![raw[1] as u16],
                key: raw[2] as u16,
            };
        }
        if (224..=227).contains(&raw[2]) && raw[1] != raw[2] && raw[3] != 0 && raw[3] < 224 {
            return Action::Shortcut {
                modifiers: vec![raw[1] as u16, raw[2] as u16],
                key: raw[3] as u16,
            };
        }
    }
    Action::Opaque {
        backend_id: BACKEND_ID.into(),
        data: raw.into(),
        label: format!("Raw {:02X?}", raw),
    }
}

pub fn raw_from_action(action: &Action) -> Result<[u8; 4], String> {
    match action {
        Action::Key(usage) if *usage > 0 && *usage <= u8::MAX as u16 => {
            Ok(actions::key_binding(*usage as u8))
        }
        Action::Key(_) => Err("Nia87 key usage must be 1..=255".into()),
        Action::Disabled => Ok([0; 4]),
        Action::Macro { slot, mode } => {
            let slot = u8::try_from(*slot).map_err(|_| "Macro slot exceeds Nia87 range")?;
            actions::macro_binding(slot, *mode)
        }
        Action::Shortcut { modifiers, key } => {
            let key = u8::try_from(*key).map_err(|_| "Shortcut key exceeds Nia87 range")?;
            if key == 0 || key >= 224 {
                return Err("Shortcut target must be an ordinary keyboard usage".into());
            }
            match modifiers.as_slice() {
                [modifier] => {
                    let modifier = u8::try_from(*modifier)
                        .map_err(|_| "Shortcut modifier exceeds Nia87 range")?;
                    actions::combo_binding(modifier, key)
                }
                [first, second] => {
                    let first = u8::try_from(*first)
                        .map_err(|_| "Shortcut modifier exceeds Nia87 range")?;
                    let second = u8::try_from(*second)
                        .map_err(|_| "Shortcut modifier exceeds Nia87 range")?;
                    actions::two_modifier_binding(first, second, key)
                }
                _ => Err("Nia87 shortcuts need one or two modifiers".into()),
            }
        }
        Action::Named { id } => actions::presets()
            .iter()
            .find(|preset| preset_id(preset.bytes) == *id || preset.label == id)
            .map(|preset| preset.bytes)
            .ok_or_else(|| format!("Unknown Nia87 action: {id}")),
        Action::Opaque {
            backend_id, data, ..
        } if backend_id == BACKEND_ID && data.len() == 4 => {
            Ok(data.as_slice().try_into().expect("length checked"))
        }
        Action::Opaque { .. } => {
            Err("Opaque action belongs to another backend or has invalid length".into())
        }
    }
}

pub fn descriptor() -> Descriptor {
    let writable = board::writable_keymap_slot_mask();
    let mut keys: Vec<PhysicalKey> = (0..128)
        .map(|slot| PhysicalKey {
            id: key_id(slot),
            label: format!("Reserved {slot}"),
            position: None,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            visible: false,
            writable: writable[slot],
        })
        .collect();
    for key in layout::nia87_keys() {
        if let Some(slot) = board::slot_for_usage(key.usage) {
            keys[slot] = PhysicalKey {
                id: key_id(slot),
                label: key.label.into(),
                position: (key.usage != layout::FN_PLACEHOLDER_USAGE)
                    .then_some(u16::from(key.usage)),
                x: key.x,
                y: key.y,
                width: key.width,
                height: 1.0,
                visible: true,
                writable: writable[slot],
            };
        }
    }
    let mut choices = vec![ActionChoice {
        label: "Disabled".into(),
        action: Action::Disabled,
        category: ActionCategory::Other,
    }];
    choices.extend(actions::presets().iter().map(|preset| ActionChoice {
        label: preset.label.into(),
        action: action_from_raw(preset.bytes),
        category: preset.category(),
    }));
    let mut usages: Vec<u8> = layout::nia87_keys()
        .into_iter()
        .filter(|key| key.usage != layout::FN_PLACEHOLDER_USAGE)
        .map(|key| key.usage)
        .collect();
    usages.extend(0x68..=0x73); // F13 through F24.
    // Standard keyboard-page outputs absent from the physical TKL board.
    // These use the ordinary four-byte key action, not a new firmware opcode.
    usages.extend(0x53..=0x63); // Numeric keypad through decimal.
    usages.extend([0x32, 0x64, 0x67, 0xe7]); // ISO keys, keypad equals, right Win.
    usages.sort_unstable();
    usages.dedup();
    choices.extend(usages.into_iter().map(|usage| ActionChoice {
        label: layout::usage_label(usage),
        action: Action::Key(usage as u16),
        category: ActionCategory::for_keyboard_usage(usage as u16),
    }));
    for (label, modifier) in [("Ctrl", 224), ("Shift", 225), ("Alt", 226), ("Win", 227)] {
        choices.push(ActionChoice {
            label: format!("{label}+A"),
            action: Action::Shortcut {
                modifiers: vec![modifier],
                key: 4,
            },
            category: ActionCategory::Shortcuts,
        });
    }
    let shortcut_keys = choices
        .iter()
        .filter_map(|choice| match choice.action {
            Action::Key(usage) if usage < 224 => Some(UsageChoice {
                label: choice.label.clone(),
                usage,
            }),
            _ => None,
        })
        .collect();
    Descriptor {
        backend_id: BACKEND_ID.into(),
        device_name: "Nia87".into(),
        keys,
        layers: vec![
            Layer {
                id: LAYERS[0].into(),
                label: "Base".into(),
                read_only_keys: vec![],
            },
            Layer {
                id: LAYERS[1].into(),
                label: "Fn".into(),
                read_only_keys: board::FN_SYSTEM_SLOTS.into_iter().map(key_id).collect(),
            },
        ],
        actions: choices,
        shortcuts: Some(ShortcutCapabilities {
            modifiers: [("Ctrl", 224), ("Shift", 225), ("Alt", 226), ("Win", 227)]
                .into_iter()
                .map(|(label, usage)| UsageChoice {
                    label: label.into(),
                    usage,
                })
                .collect(),
            keys: shortcut_keys,
            min_modifiers: 1,
            max_modifiers: 2,
        }),
    }
}

fn validate_snapshot(snapshot: &Snapshot) -> Result<(), String> {
    if snapshot.format_version != 1 || snapshot.base.len() != 128 || snapshot.function.len() != 128
    {
        return Err("Unsupported Nia87 snapshot format or keymap size".into());
    }
    snapshot.identity().validate()
}

pub fn from_snapshot(snapshot: &Snapshot) -> Result<State, String> {
    validate_snapshot(snapshot)?;
    let mut bindings = BTreeMap::new();
    for (layer, records) in [(LAYERS[0], &snapshot.base), (LAYERS[1], &snapshot.function)] {
        bindings.insert(
            layer.into(),
            records
                .iter()
                .enumerate()
                .map(|(slot, &raw)| (key_id(slot), action_from_raw(raw)))
                .collect(),
        );
    }
    Ok(State {
        revision: serde_json::to_vec(snapshot).map_err(|e| e.to_string())?,
        bindings,
    })
}

pub fn revision_snapshot(state: &State) -> Result<Snapshot, String> {
    let snapshot: Snapshot = serde_json::from_slice(&state.revision)
        .map_err(|_| "Invalid Nia87 revision token".to_owned())?;
    validate_snapshot(&snapshot)?;
    Ok(snapshot)
}

fn verified_identity(session: &Session) -> Option<board::FirmwareProfile> {
    if session.descriptor().backend_id != BACKEND_ID
        || !matches!(session.connection(), Connection::Connected { .. })
        || session.keymap().status() != &byakko_core::editor::Status::Ready
    {
        return None;
    }
    Some(
        revision_snapshot(session.keymap().baseline()?)
            .ok()?
            .identity(),
    )
}

/// Only identify a board from a verified keymap for the current connection.
pub fn firmware_summary(session: &Session) -> Option<String> {
    let id = verified_identity(session)?;
    Some(format!(
        "Nia87 · Firmware 0x{:04X} · Profile {}",
        id.firmware, id.profile
    ))
}

/// Translate a complete state into a raw snapshot, retaining identity and every reserved slot.
pub fn to_snapshot(state: &State) -> Result<Snapshot, String> {
    let descriptor = descriptor();
    validate_state(&descriptor, state)?;
    let mut snapshot = revision_snapshot(state)?;
    for (layer, records) in [
        (LAYERS[0], &mut snapshot.base),
        (LAYERS[1], &mut snapshot.function),
    ] {
        for (slot, raw) in records.iter_mut().enumerate() {
            let action = &state.bindings[layer][&key_id(slot)];
            let encoded = raw_from_action(action)?;
            if !descriptor.key_is_writable(layer, &key_id(slot)) && encoded != *raw {
                return Err(format!("Cannot modify reserved slot {slot}"));
            }
            *raw = encoded;
        }
    }
    Ok(snapshot)
}

pub fn draft_snapshot(expected: &State, changes: &[Change]) -> Result<Snapshot, String> {
    let descriptor = descriptor();
    validate_changes(&descriptor, changes)?;
    // Match the complete wire state represented by the revision. This also
    // accepts older clients whose named IDs were English display labels.
    let original = revision_snapshot(expected)?;
    if to_snapshot(expected)? != original {
        return Err("Nia87 state differs from its revision; reload before editing".into());
    }
    let mut draft = expected.clone();
    for change in changes {
        match &change.action {
            Action::Opaque { .. } => {
                return Err("Opaque Nia87 bindings are archival and cannot be staged".into());
            }
            Action::Key(_)
                if !descriptor
                    .actions
                    .iter()
                    .any(|choice| choice.action == change.action) =>
            {
                return Err("Nia87 key usage is not in the advertised action catalog".into());
            }
            Action::Shortcut { key, .. }
                if !descriptor.shortcuts.as_ref().is_some_and(|shortcuts| {
                    shortcuts.keys.iter().any(|choice| choice.usage == *key)
                }) =>
            {
                return Err("Nia87 shortcut key is not in the advertised action catalog".into());
            }
            _ => {}
        }
        raw_from_action(&change.action)?;
        draft
            .bindings
            .get_mut(&change.layer)
            .expect("validated layer")
            .insert(change.key.clone(), change.action.clone());
    }
    to_snapshot(&draft)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_is_a_single_base_edit_from_the_physical_position() {
        let descriptor = descriptor();
        let mut count = 0;
        for key in &descriptor.keys {
            assert!(base_key_default(&descriptor, "fn", &key.id).is_none());
            let change = base_key_default(&descriptor, "base", &key.id);
            if !key.visible || !key.writable {
                assert!(change.is_none());
                continue;
            }
            let change = change.unwrap();
            let [0, 0, usage, 0] = raw_from_action(&change.action).unwrap() else {
                panic!("Expected an ordinary key");
            };
            assert_eq!(change.key, key_id(board::slot_for_usage(usage).unwrap()));
            count += 1;
        }
        assert_eq!(count, 86);
        let expected = snapshot();
        let state = from_snapshot(&expected).unwrap();
        for (slot, usage) in [(9, 4), (4, 225), (71, 228), (91, 72)] {
            let change = base_key_default(&descriptor, "base", &key_id(slot)).unwrap();
            let mut after = expected.clone();
            after.base[slot] = [0, 0, usage, 0];
            assert_eq!(draft_snapshot(&state, &[change]).unwrap(), after);
        }
        assert!(base_key_default(&descriptor, "base", "missing").is_none());
    }

    #[test]
    fn fn_reset_stages_factory_bytes_and_preserves_protected_slots() {
        use byakko_core::{
            contract::{CommandPayload, CompletionPayload, FeatureCommand, FeatureResult},
            session::Outcome,
        };

        let mut session = Session::new(descriptor()).unwrap();
        let pause = key_id(91);
        assert!(key_default(&session, "base", &pause).is_some());
        assert!(key_default(&session, "fn", &pause).is_none());
        assert!(key_defaults(&session).is_empty());
        session.connect().unwrap();
        assert!(key_default(&session, "fn", &pause).is_none());

        let before = snapshot();
        let read = session.read().unwrap();
        let completion =
            read.map(|_| CompletionPayload::Keymap(FeatureResult::Read(from_snapshot(&before))));
        assert_eq!(session.accept(completion), Outcome::Loaded);

        let defaults = key_defaults(&session);
        assert_eq!(defaults["base"].len(), 86);
        assert_eq!(defaults["fn"].len(), 66);
        for slot in board::FN_SYSTEM_SLOTS.into_iter().chain([10, 75, 126]) {
            let key = key_id(slot);
            assert!(key_default(&session, "fn", &key).is_none());
            assert!(!defaults["fn"].contains_key(&key));
        }
        let factory_bindings = [
            (12, [3, 0, 112, 0]),
            (18, [3, 0, 111, 0]),
            (24, [0, 0, 227, 43]),
            (30, [0, 0, 227, 8]),
            (36, [3, 0, 138, 1]),
            (42, [3, 0, 35, 2]),
            (48, [3, 0, 182, 0]),
            (54, [3, 0, 205, 0]),
            (60, [3, 0, 181, 0]),
            (66, [3, 0, 226, 0]),
            (72, [3, 0, 234, 0]),
            (78, [3, 0, 233, 0]),
            (91, [0; 4]),
        ];
        let mut after = before.clone();
        for (slot, raw) in factory_bindings {
            let key = key_id(slot);
            let change = key_default(&session, "fn", &key).unwrap();
            assert_eq!(defaults["fn"][&key], change.action);
            session.edit(change).unwrap();
            after.function[slot] = raw;
        }
        let CommandPayload::Keymap(FeatureCommand::Apply { expected, desired }) =
            session.save().unwrap().payload
        else {
            panic!("Expected a staged keymap write");
        };
        assert_eq!(desired.len(), factory_bindings.len());
        assert_eq!(draft_snapshot(&expected, &desired).unwrap(), after);
    }

    #[test]
    fn typing_presets_cover_real_nia87_positions() {
        use byakko_core::editor::keymap_presets::{TypingPreset, plan};
        let descriptor = descriptor();
        for preset in [TypingPreset::Colemak, TypingPreset::Dvorak] {
            let changes = plan(&descriptor, "base", preset).unwrap();
            assert_eq!(changes.len(), 35);
            assert!(changes.iter().all(|change| change.layer == "base"));
        }
    }
    fn snapshot() -> Snapshot {
        let mut base = vec![[0, 0, 4, 0]; 128];
        base[126] = [255, 1, 2, 3];
        base[9] = [3, 0, 205, 0];
        Snapshot {
            format_version: 1,
            firmware: 0x100,
            profile: 0,
            base,
            function: vec![[7, 8, 9, 10]; 128],
        }
    }
    #[test]
    fn fn_system_keys_reject_key_and_macro_changes_and_preserve_raw_snapshots() {
        use byakko_core::validation::keymap::validate_changes;
        let descriptor = descriptor();
        let baseline = from_snapshot(&snapshot()).unwrap();
        for slot in board::FN_SYSTEM_SLOTS {
            for action in [Action::Key(4), Action::Macro { slot: 1, mode: 0 }] {
                let change = Change {
                    layer: "fn".into(),
                    key: key_id(slot),
                    action,
                };
                assert!(validate_changes(&descriptor, std::slice::from_ref(&change)).is_err());
                assert!(draft_snapshot(&baseline, &[change]).is_err());
            }
        }
        assert!(!descriptor.key_is_writable("fn", &key_id(0)));
        assert!(descriptor.key_is_writable("fn", &key_id(9)));
        assert!(descriptor.key_is_writable("base", &key_id(79)));
        assert_eq!(to_snapshot(&baseline).unwrap(), snapshot());
    }
    #[test]
    fn round_trips_every_raw_slot() {
        let raw = snapshot();
        let state = from_snapshot(&raw).unwrap();
        assert_eq!(
            state.bindings["base"]["slot-009"],
            Action::Named {
                id: "nia87:0300CD00".into()
            }
        );
        assert_eq!(to_snapshot(&state).unwrap(), raw);
        assert_eq!(descriptor().keys.iter().filter(|k| k.visible).count(), 87);
        assert!(!descriptor().keys[6].writable);
        assert!(descriptor().keys[10].writable);
        assert!(!descriptor().keys[59].writable);
        assert!(descriptor().keys[75].writable);
    }
    #[test]
    fn alternate_disabled_form_is_visible_without_rewriting_its_raw_bytes() {
        let mut raw = snapshot();
        raw.base[9] = [0, 0, 3, 0];
        let state = from_snapshot(&raw).unwrap();
        assert!(matches!(
            &state.bindings["base"]["slot-009"],
            Action::Opaque { label, .. } if label.starts_with("Disabled")
        ));
        assert_eq!(to_snapshot(&state).unwrap(), raw);
        assert_eq!(draft_snapshot(&state, &[]).unwrap(), raw);
        assert_eq!(
            draft_snapshot(
                &state,
                &[Change {
                    layer: "base".into(),
                    key: key_id(9),
                    action: Action::Disabled,
                }],
            )
            .unwrap()
            .base[9],
            [0; 4]
        );
    }
    #[test]
    fn rejects_stale_or_hidden_edit() {
        let mut state = from_snapshot(&snapshot()).unwrap();
        state
            .bindings
            .get_mut("base")
            .unwrap()
            .insert(key_id(9), Action::Disabled);
        assert!(draft_snapshot(&state, &[]).is_err());
        let state = from_snapshot(&snapshot()).unwrap();
        assert!(
            draft_snapshot(
                &state,
                &[Change {
                    layer: "base".into(),
                    key: key_id(126),
                    action: Action::Disabled
                }]
            )
            .is_err()
        );
        assert!(
            draft_snapshot(
                &state,
                &[Change {
                    layer: "other".into(),
                    key: key_id(9),
                    action: Action::Disabled
                }]
            )
            .is_err()
        );
    }
    #[test]
    fn rejects_new_opaque_and_unadvertised_actions_but_preserves_raw_baseline() {
        let mut raw = snapshot();
        raw.base[9] = [250, 0, 0, 0];
        let state = from_snapshot(&raw).unwrap();
        assert_eq!(to_snapshot(&state).unwrap(), raw);
        for action in [
            Action::Opaque {
                backend_id: BACKEND_ID.into(),
                data: vec![251, 0, 0, 0],
                label: "Raw [FB, 00, 00, 00]".into(),
            },
            Action::Key(255),
            Action::Shortcut {
                modifiers: vec![224],
                key: 222,
            },
        ] {
            assert!(
                draft_snapshot(
                    &state,
                    &[Change {
                        layer: "base".into(),
                        key: key_id(9),
                        action,
                    }]
                )
                .is_err()
            );
        }
        assert_eq!(
            draft_snapshot(
                &state,
                &[Change {
                    layer: "base".into(),
                    key: key_id(9),
                    action: Action::Key(5),
                }]
            )
            .unwrap()
            .base[9],
            [0, 0, 5, 0]
        );
    }
    #[test]
    fn shortcuts_round_trip_and_validate() {
        let state = from_snapshot(&snapshot()).unwrap();
        for modifiers in [vec![224], vec![224, 225]] {
            let change = Change {
                layer: "base".into(),
                key: key_id(9),
                action: Action::Shortcut {
                    modifiers: modifiers.clone(),
                    key: 4,
                },
            };
            let draft = draft_snapshot(&state, &[change]).unwrap();
            assert_eq!(
                from_snapshot(&draft).unwrap().bindings["base"][&key_id(9)],
                Action::Shortcut { modifiers, key: 4 }
            );
        }
        assert!(
            draft_snapshot(
                &state,
                &[Change {
                    layer: "base".into(),
                    key: key_id(59),
                    action: Action::Disabled
                }]
            )
            .is_err()
        );
    }
    #[test]
    fn catalog_choices_match_decoded_bindings() {
        let choices = descriptor().actions;
        for (label, expected) in [
            ("Browser Back", [3, 0, 0x24, 2]),
            ("(", [0, 0, 0xe5, 0x26]),
            (")", [0, 0, 0xe5, 0x27]),
            ("Win+E", [0, 0, 0xe3, 0x08]),
            ("Win+Tab", [0, 0, 0xe3, 0x2b]),
            ("Win+D", [0, 0, 0xe3, 0x07]),
            ("Lock Screen", [0, 0, 0xe3, 0x0f]),
        ] {
            let choice = choices
                .iter()
                .find(|choice| choice.label == label)
                .expect("selected Nia87 keyboard catalog action");
            assert_eq!(raw_from_action(&choice.action).unwrap(), expected);
        }
        for choice in choices {
            assert_eq!(
                action_from_raw(raw_from_action(&choice.action).unwrap()),
                choice.action,
                "{}",
                choice.label
            );
        }
    }
    #[test]
    fn preset_identity_is_independent_of_its_display_label() {
        let raw = [3, 0, 205, 0];
        let named = action_from_raw(raw);
        assert_eq!(
            named,
            Action::Named {
                id: "nia87:0300CD00".into()
            }
        );
        assert_eq!(raw_from_action(&named).unwrap(), raw);
        assert_eq!(
            raw_from_action(&Action::Named {
                id: "Play/Pause".into()
            })
            .unwrap(),
            raw
        );
        let choice = descriptor()
            .actions
            .into_iter()
            .find(|choice| choice.label == "Play/Pause")
            .unwrap();
        assert_eq!(choice.action, named);
    }
    #[test]
    fn legacy_named_expected_state_still_passes_exact_revision_preflight() {
        let mut state = from_snapshot(&snapshot()).unwrap();
        state.bindings.get_mut("base").unwrap().insert(
            key_id(9),
            Action::Named {
                id: "Play/Pause".into(),
            },
        );
        let change = Change {
            layer: "base".into(),
            key: key_id(9),
            action: Action::Disabled,
        };
        assert_eq!(draft_snapshot(&state, &[change]).unwrap().base[9], [0; 4]);

        state
            .bindings
            .get_mut("base")
            .unwrap()
            .insert(key_id(9), Action::Named { id: "Mute".into() });
        assert!(draft_snapshot(&state, &[]).is_err());
    }
    #[test]
    fn shortcut_choices_cover_editable_ordinary_keys_and_round_trip() {
        let descriptor = descriptor();
        let shortcuts = descriptor.shortcuts.as_ref().unwrap();
        assert_eq!((shortcuts.min_modifiers, shortcuts.max_modifiers), (1, 2));
        assert_eq!(
            shortcuts
                .modifiers
                .iter()
                .map(|choice| choice.usage)
                .collect::<Vec<_>>(),
            vec![224, 225, 226, 227]
        );
        let advertised_keys: Vec<_> = descriptor
            .actions
            .iter()
            .filter_map(|choice| match choice.action {
                Action::Key(usage) if usage < 224 => Some((choice.label.as_str(), usage)),
                _ => None,
            })
            .collect();
        assert_eq!(
            shortcuts
                .keys
                .iter()
                .map(|choice| (choice.label.as_str(), choice.usage))
                .collect::<Vec<_>>(),
            advertised_keys
        );
        assert!(byakko_core::session::Session::new(descriptor).is_ok());
        for modifiers in [vec![224], vec![224, 225]] {
            let action = Action::Shortcut { modifiers, key: 6 };
            assert_eq!(action_from_raw(raw_from_action(&action).unwrap()), action);
        }
    }
    #[test]
    fn standard_non_tkl_key_choices_use_ordinary_action_encoding() {
        let descriptor = descriptor();
        for (label, usage) in [
            ("Non-US #", 0x32),
            ("Numpad 1", 0x59),
            ("Numpad 0", 0x62),
            ("Numpad =", 0x67),
            ("RWin", 0xe7),
        ] {
            let choice = descriptor
                .actions
                .iter()
                .find(|choice| choice.label == label)
                .expect("assignable standard keyboard usage");
            assert_eq!(choice.action, Action::Key(usage));
            assert_eq!(
                raw_from_action(&choice.action).unwrap(),
                [0, 0, usage as u8, 0]
            );
            assert_eq!(action_from_raw([0, 0, usage as u8, 0]), choice.action);
        }
        assert_eq!(descriptor.keys.iter().filter(|key| key.visible).count(), 87);
    }
    #[test]
    fn rejects_unvalidated_identity() {
        let mut raw = snapshot();
        raw.firmware = 0x0101;
        assert!(from_snapshot(&raw).is_err());
        raw.firmware = 0x0100;
        raw.profile = 1;
        assert!(from_snapshot(&raw).is_err());
    }
}
