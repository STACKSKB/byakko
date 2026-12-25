//! Portable host-lighting validation and report planning for Nia87.
use super::{lighting as native, lighting_adapter};
use byakko_core::validation;
use byakko_core::{
    contract::{ApplyFailure, Recovery},
    editor::{Feature, lighting::LightingRules},
    model::lighting::{Color, Content, HostMode, HostSource, Setting, Snapshot},
};
pub fn baseline(expected: &Snapshot) -> Result<native::Lighting, ApplyFailure> {
    let reject = |message: String| ApplyFailure {
        message,
        recovery: Recovery::NotAttempted,
    };
    if expected.backend_id != lighting_adapter::BACKEND_ID
        || !matches!(&expected.content, Content::Editable(_))
    {
        return Err(reject(
            "Read an editable Nia87 lighting baseline first".into(),
        ));
    }
    let raw = native::Lighting::decode(&expected.revision).map_err(reject)?;
    if !LightingRules::same_baseline(&lighting_adapter::from_native(&raw), expected) {
        return Err(reject("Lighting baseline differs from its revision".into()));
    }
    Ok(raw)
}

pub fn native_mode(
    mode: &HostMode,
    parameters: Option<&Setting>,
) -> Result<native::LightingSetting, ApplyFailure> {
    let reject = |message: String| ApplyFailure {
        message,
        recovery: Recovery::NotAttempted,
    };
    let catalog = lighting_adapter::capabilities();
    let offered = catalog
        .host_modes
        .iter()
        .find(|offered| offered.id == mode.id)
        .filter(|offered| *offered == mode)
        .ok_or_else(|| reject("Host lighting mode is unavailable on Nia87".into()))?;
    match (&offered.parameters, parameters) {
        (None, None) => {}
        (Some(schema), Some(setting)) => {
            validation::lighting::validate_parameters(&schema.schema, setting).map_err(reject)?
        }
        _ => {
            return Err(reject(
                "Host lighting parameters do not match this mode".into(),
            ));
        }
    }
    let setting = match (mode.id.as_str(), mode.source, parameters) {
        ("screen-average", HostSource::ScreenAverage, None) => native::LightingSetting {
            effect_id: 21,
            value: None,
            speed: None,
            option: None,
            rgb: None,
            dazzle: false,
        },
        (
            "music-follow-2" | "music-follow-3",
            HostSource::PlaybackAudio { bands: 32 },
            Some(parameters),
        ) => {
            let effect_id = if mode.id == "music-follow-2" { 22 } else { 20 };
            let effect = native::effect_by_id(effect_id).expect("known music effect");
            let option = parameters
                .option
                .as_ref()
                .and_then(|id| effect.options.iter().position(|item| item == id));
            let (rgb, dazzle) = match parameters.color.as_ref() {
                Some(Color::Rgb(rgb)) => (Some(*rgb), false),
                Some(Color::Rainbow) => (Some([255; 3]), true),
                None => return Err(reject("Music color is required".into())),
            };
            native::LightingSetting {
                effect_id,
                value: parameters.brightness.map(|value| value as u8),
                speed: None,
                option: option.map(|index| index as u8),
                rgb,
                dazzle,
            }
        }
        _ => return Err(reject("Host lighting mode is unavailable on Nia87".into())),
    };
    native::write_report(&setting).map_err(reject)?;
    Ok(setting)
}

/// Rebuild only advertised setting bytes; keep opaque response bytes in backup.
pub fn lighting_restore_report(original: &native::Lighting) -> [u8; 64] {
    let mut report = [0u8; 64];
    report[0] = native::LED_WRITE_COMMAND;
    report[1..8].copy_from_slice(&original.raw()[1..8]);
    let sum = report[..8]
        .iter()
        .fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    report[8] = 0xffu8.wrapping_sub(sum);
    report
}

pub fn lighting_matches_report(
    actual: &native::Lighting,
    report: &[u8; 64],
    original: &native::Lighting,
) -> bool {
    actual.raw()[1..8] == report[1..8] && actual.raw()[9..] == original.raw()[9..]
}

pub fn submitted_lighting(
    expected: &native::Lighting,
    report: &[u8; 64],
) -> Result<native::Lighting, String> {
    let mut submitted = expected.raw().to_vec();
    submitted[1..8].copy_from_slice(&report[1..8]);
    native::Lighting::decode(&submitted)
}
#[cfg(test)]
mod tests {
    use super::*;
    use byakko_core::model::lighting;

    #[test]
    fn baseline_rejects_opaque_and_forged_values_before_access() {
        let mut raw = [0u8; 64];
        raw[0] = native::LED_READ_COMMAND;
        raw[1] = 21;
        let opaque = lighting_adapter::from_native(&native::Lighting::decode(&raw).unwrap());
        assert!(matches!(opaque.content, Content::Opaque { .. }));
        assert_eq!(
            baseline(&opaque).unwrap_err().recovery,
            Recovery::NotAttempted
        );
        let mut forged = opaque;
        forged.content = Content::Editable(lighting::Setting {
            effect: "1".into(),
            brightness: Some(4),
            speed: None,
            option: None,
            color: Some(lighting::Color::Rgb([255; 3])),
        });
        assert_eq!(
            baseline(&forged).unwrap_err().recovery,
            Recovery::NotAttempted
        );
    }

    #[test]
    fn accepted_setter_evidence_does_not_change_the_cached_host_before_image() {
        let mut raw = [0u8; 64];
        raw[..8].copy_from_slice(&[native::LED_READ_COMMAND, 1, 4, 4, 7, 9, 8, 7]);
        let original = native::Lighting::decode(&raw).unwrap();
        let readback = lighting_adapter::from_native(&original);
        let mut accepted = readback.clone();
        accepted.evidence = lighting::Evidence::TransportAccepted;
        assert_eq!(baseline(&accepted).unwrap(), original);
        assert!(LightingRules::same_baseline(&readback, &accepted));

        accepted.picture_context.push(1);
        assert_eq!(
            baseline(&accepted).unwrap_err().recovery,
            Recovery::NotAttempted
        );
        accepted = readback;
        if let Content::Editable(setting) = &mut accepted.content {
            setting.brightness = Some(3);
        }
        assert_eq!(
            baseline(&accepted).unwrap_err().recovery,
            Recovery::NotAttempted
        );
    }

    #[test]
    fn neon_to_green_music_and_back_uses_configuration_reports_around_stream_frames() {
        use crate::nia87::{bluetooth, host_lighting::Frame};
        let mut raw = [0; 64];
        raw[..5].copy_from_slice(&[0x87, 3, 4, 4, 7]);
        let snapshot = lighting_adapter::from_bytes(&raw).unwrap();
        let saved = baseline(&snapshot).unwrap();
        let mode = lighting_adapter::capabilities()
            .host_modes
            .into_iter()
            .find(|mode| mode.id == "music-follow-2")
            .unwrap();
        let setting = native_mode(&mode, Some(&mode.parameters.as_ref().unwrap().default)).unwrap();
        let start = native::write_report(&setting).unwrap();
        assert_eq!(
            &bluetooth::command(&start)[..10],
            &[6, 0x55, 7, 22, 4, 4, 4, 0, 255, 0]
        );
        assert!(!lighting_matches_report(&saved, &start, &saved));
        let active = submitted_lighting(&saved, &start).unwrap();
        assert!(lighting_matches_report(&active, &start, &saved));

        let mut levels = [0; 32];
        levels[..4].copy_from_slice(&[1, 6, 3, 4]);
        let frame = bluetooth::host_frame(&Frame::Music(levels).bluetooth());
        assert_eq!(&frame[..6], &[6, 0x56, 0x0c, 0x0d, 0x61, 0x43]);
        let restore = native::write_report(&saved.recognized_setting().unwrap()).unwrap();
        assert_eq!(restore, lighting_restore_report(&saved));
        assert_eq!(
            &bluetooth::command(&restore)[..7],
            &[6, 0x55, 7, 3, 4, 4, 7]
        );
        assert!(!lighting_matches_report(&active, &restore, &active));
        assert!(lighting_matches_report(&saved, &restore, &active));
    }

    #[test]
    fn advertised_music_modes_select_distinct_native_effects() {
        let modes = lighting_adapter::capabilities().host_modes;
        for (id, effect) in [("music-follow-2", 22), ("music-follow-3", 20)] {
            let mode = modes.iter().find(|mode| mode.id == id).unwrap();
            let setting = native_mode(
                mode,
                mode.parameters
                    .as_ref()
                    .map(|parameters| &parameters.default),
            )
            .unwrap();
            assert_eq!(setting.effect_id, effect);
            assert_eq!(setting.value, Some(4));
            assert_eq!(setting.option, Some(0));
            assert_eq!(setting.rgb, Some([0, 255, 0]));
            assert_eq!(native::write_report(&setting).unwrap()[1], effect);
        }
        let unsupported = HostMode {
            requires_enabled_setting: None,
            id: "other-backend-mode".into(),
            label: "Other".into(),
            source: HostSource::PlaybackAudio { bands: 32 },
            parameters: None,
        };
        assert_eq!(
            native_mode(&unsupported, None).unwrap_err().recovery,
            Recovery::NotAttempted
        );
    }

    #[test]
    fn music_parameters_encode_each_option_brightness_and_color_mode() {
        for mode in lighting_adapter::capabilities()
            .host_modes
            .into_iter()
            .filter(|mode| mode.parameters.is_some())
        {
            let mut setting = mode.parameters.as_ref().unwrap().default.clone();
            for brightness in [0, 4] {
                for (option, index) in [("upright", 0), ("separate", 1), ("intersect", 2)] {
                    setting.brightness = Some(brightness);
                    setting.option = Some(option.into());
                    setting.color = Some(Color::Rgb([7, 8, 9]));
                    let native = native_mode(&mode, Some(&setting)).unwrap();
                    let report = native::write_report(&native).unwrap();
                    assert_eq!(report[3], brightness as u8);
                    assert_eq!(report[4], (index << 4) | 4);
                    assert_eq!(&report[5..8], &[7, 8, 9]);
                }
            }
            setting.color = Some(Color::Rainbow);
            let report =
                native::write_report(&native_mode(&mode, Some(&setting)).unwrap()).unwrap();
            assert_eq!(report[4], 2 << 4);
            setting.brightness = Some(5);
            assert_eq!(
                native_mode(&mode, Some(&setting)).unwrap_err().recovery,
                Recovery::NotAttempted
            );
            assert_eq!(
                native_mode(&mode, None).unwrap_err().recovery,
                Recovery::NotAttempted
            );
            let mut forged = mode.clone();
            forged.source = HostSource::ScreenAverage;
            assert_eq!(
                native_mode(&forged, Some(&setting)).unwrap_err().recovery,
                Recovery::NotAttempted
            );
        }
    }
}
