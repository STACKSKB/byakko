//! Index-zero RGB reads return the layer selected by the global lighting mode.
//! The desktop worker and WebHID planner own the I/O and restoration on error.
use super::{
    adapter::BACKEND_ID,
    configuration::{self, Configuration, LightingLayers},
    host_adapter::lighting_restore_report,
    lighting::{self, Lighting, LightingSetting},
};
use byakko_core::model::archive::NativeArchive;

pub struct Capture {
    original: Configuration,
    layers: LightingLayers,
    state: State,
}

#[derive(PartialEq)]
enum State {
    Selecting,
    Reading(usize),
    Restored,
}

impl Capture {
    pub fn new(original: Configuration) -> Result<Self, String> {
        configuration::validate(&original).map_err(|e| e.to_string())?;
        if original.lighting.recognized_setting().is_none() {
            return Err("Cannot safely switch layers from this lighting mode. Select a supported onboard effect first.".into());
        }
        let mut layers = LightingLayers::default();
        if let [13, index] = original.lighting.picture_context() {
            // This layer was captured as part of the initial archive.
            layers[usize::from(index)] = original.picture.clone();
        }
        Ok(Self {
            original,
            layers,
            state: State::Selecting,
        })
    }

    fn next_layer(&self) -> Option<usize> {
        self.layers.iter().position(Vec::is_empty)
    }

    pub fn select_report(&self) -> Option<[u8; 64]> {
        let layer = self.next_layer()?;
        let setting = LightingSetting {
            effect_id: 13,
            value: Some(self.original.lighting.value().min(4)),
            speed: None,
            option: Some(layer as u8),
            rgb: None,
            dazzle: false,
        };
        Some(lighting::write_report(&setting).expect("Nia87 has three per-key layers"))
    }

    pub fn check_selector(&mut self, observed: &Lighting) -> Result<(), String> {
        let layer = self.next_layer().ok_or("All layers are already captured")?;
        if observed.raw()[0] != lighting::LED_READ_COMMAND
            || observed.picture_context() != [13, layer as u8]
        {
            return Err(format!(
                "Keyboard did not select lighting layer {}.",
                layer + 1
            ));
        }
        self.state = State::Reading(layer);
        Ok(())
    }

    pub fn record(&mut self, colors: Vec<[u8; 3]>) -> Result<(), String> {
        let State::Reading(layer) = self.state else {
            return Err("Read the layer selector before storing its colors".into());
        };
        if colors.len() != 128 {
            return Err(format!(
                "Incomplete picture for lighting layer {}.",
                layer + 1
            ));
        }
        self.layers[layer] = colors;
        self.state = State::Selecting;
        Ok(())
    }

    pub fn restore_report(&self) -> [u8; 64] {
        lighting_restore_report(&self.original.lighting)
    }

    pub fn verify_restore(&mut self, observed: &Lighting) -> Result<(), String> {
        if observed != &self.original.lighting {
            return Err("Keyboard lighting differs from the pre-reset capture.".into());
        }
        self.state = State::Restored;
        Ok(())
    }

    pub fn finish(self) -> Result<NativeArchive, String> {
        if self.state != State::Restored {
            return Err("Original lighting has not been verified".into());
        }
        let bytes =
            configuration::encode_reset(&self.original, self.layers).map_err(|e| e.to_string())?;
        Ok(NativeArchive {
            backend_id: BACKEND_ID.into(),
            format_id: configuration::RESET_FORMAT_ID.into(),
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nia87::archive_adapter;
    use serde_json::Value;

    fn selected(index: u8) -> Lighting {
        let mut raw = [0; 64];
        raw[..8].copy_from_slice(&[0x87, 13, 4, 3, index << 4, 0, 200, 200]);
        Lighting::decode(&raw).unwrap()
    }

    #[test]
    fn reuse_the_original_layer_and_require_an_exact_restore() {
        let mut original = configuration::tests::example();
        assert!(Capture::new(original.clone()).is_err());
        original.lighting = selected(1);
        let mut capture = Capture::new(original.clone()).unwrap();
        assert!(capture.record(vec![[0; 3]; 128]).is_err());
        assert!(capture.check_selector(&selected(1)).is_err());
        for layer in [0, 2] {
            assert_eq!(capture.select_report().unwrap()[4], layer << 4);
            capture.check_selector(&selected(layer)).unwrap();
            assert!(capture.record(vec![[0; 3]; 127]).is_err());
            capture.record(vec![[layer; 3]; 128]).unwrap();
        }
        assert!(capture.select_report().is_none());
        let mut wrong = [0; 64];
        wrong.copy_from_slice(original.lighting.raw());
        wrong[63] = 1;
        assert!(
            capture
                .verify_restore(&Lighting::decode(&wrong).unwrap())
                .is_err()
        );
        assert!(capture.finish().is_err());
        let mut incomplete = Capture::new(original.clone()).unwrap();
        incomplete.verify_restore(&original.lighting).unwrap();
        assert!(incomplete.finish().is_err());
    }

    #[test]
    fn complete_reset_archive_round_trips_without_silent_single_picture_downgrade() {
        let mut original = configuration::tests::example();
        original.lighting = selected(2);
        for slot in &mut original.macros {
            slot.fill(255);
        }
        let mut capture = Capture::new(original.clone()).unwrap();
        for layer in [0, 1] {
            capture.check_selector(&selected(layer)).unwrap();
            capture.record(vec![[255, 255, 254 + layer]; 128]).unwrap();
        }
        capture.verify_restore(&original.lighting).unwrap();
        let backup = capture.finish().unwrap();
        archive_adapter::validate_export(&backup).unwrap();
        assert!(archive_adapter::decode(&backup).is_err());
        assert!(configuration::decode(&backup.bytes).is_err());
        let (decoded, layers) = configuration::decode_reset(&backup.bytes).unwrap();
        assert_eq!(decoded, original);
        assert_eq!(
            layers,
            [
                vec![[255, 255, 254]; 128],
                vec![[255; 3]; 128],
                original.picture
            ]
        );
        let mut doc: Value = serde_json::from_slice(&backup.bytes).unwrap();
        let mut invalid = |value: Value| {
            doc["lighting_layers"] = value;
            assert!(configuration::decode_reset(&serde_json::to_vec(&doc).unwrap()).is_err());
        };
        invalid(Value::Null);
        invalid(serde_json::to_value(&layers[..2]).unwrap());
        let mut damaged = layers;
        damaged[2][0][0] ^= 1;
        invalid(serde_json::to_value(&damaged).unwrap());
        damaged[2][0][0] ^= 1;
        damaged[1].pop();
        invalid(serde_json::to_value(&damaged).unwrap());
    }
}
