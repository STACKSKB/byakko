use super::*;
use byakko_protocol::nia87::board::FirmwareProfile;
use std::sync::{Arc, Mutex};

type IdentityRead = std::result::Result<FirmwareProfile, String>;

/// Shared only by handles for one selected connection. An explicit reconnect
/// starts empty, even if the OS has reused the same path.
#[derive(Clone, Debug, Default)]
pub(in crate::nia87) struct WriteIdentity {
    observed: Arc<Mutex<Option<IdentityRead>>>,
}

impl WriteIdentity {
    fn observation(&self) -> std::sync::MutexGuard<'_, Option<IdentityRead>> {
        self.observed.lock().expect("Nia87 identity")
    }

    pub(in crate::nia87) fn invalidate(&self) {
        *self.observation() = None;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Selection<'a> {
    Unique,
    Expected(&'a Access),
}

impl Selection<'_> {
    pub(super) fn host_link(self) -> lighting::HostLink {
        match self {
            Self::Expected(access)
                if access.target.identity().bus == crate::hid::Bus::Bluetooth =>
            {
                lighting::HostLink::Bluetooth
            }
            Self::Expected(access) if access.target.product_id() == transport::RECEIVER_PID => {
                lighting::HostLink::Receiver
            }
            _ => lighting::HostLink::Wired,
        }
    }

    pub(super) fn is_wireless(self) -> bool {
        matches!(self, Self::Expected(access) if matches!(access.target.product_id(), 0x4011 | 0x4013))
    }

    pub(super) fn open(self) -> Result<(Candidate, Handle)> {
        let opened = match self {
            Self::Unique => open_unique().map(|(candidate, usb)| (candidate, Handle::Usb(usb))),
            Self::Expected(access)
                if access.target.identity().bus == crate::hid::Bus::Bluetooth =>
            {
                open_bluetooth(&access.target)
                    .map(|(candidate, radio)| (candidate, Handle::Bluetooth(radio)))
            }
            Self::Expected(access) => {
                open_expected(&access.target).map(|(candidate, usb)| (candidate, Handle::Usb(usb)))
            }
        }?;
        self.validate_product(opened.0.pid)?;
        Ok(opened)
    }

    fn validate_product(self, product_id: u16) -> Result<()> {
        if matches!(self, Self::Unique) && product_id == 0x4011 {
            return Err(TargetSelectionError::ReceiverSelectionRequired.into());
        }
        Ok(())
    }

    /// A normal keymap read or readback always observes the current profile.
    /// Replace older evidence even if this observation fails or later matrix
    /// pages cannot be read.
    pub(super) fn read_identity(self, read: impl FnMut(u8) -> Result<[u8; 64]>) -> IdentityRead {
        match self {
            Self::Unique => read_identity(read),
            Self::Expected(access) => {
                let mut cached = access.identity.observation();
                let observed = read_identity(read);
                *cached = Some(observed.clone());
                observed
            }
        }
    }

    /// A feature-only client can submit a save without ever reading keymaps.
    /// Obtain missing evidence on the already selected write handle.
    pub(super) fn validate_write(
        self,
        read: impl FnMut(u8) -> Result<[u8; 64]>,
    ) -> ApplyResult<()> {
        let observed = match self {
            Self::Unique => read_identity(read),
            Self::Expected(access) => access
                .identity
                .observation()
                .get_or_insert_with(|| read_identity(read))
                .clone(),
        };
        observed
            .and_then(FirmwareProfile::validate)
            .map_err(apply_error::not_attempted)
    }
}

fn read_identity(mut read: impl FnMut(u8) -> Result<[u8; 64]>) -> IdentityRead {
    let firmware = read(0x80).map_err(|error| error.to_string())?;
    let profile = read(0x85).map_err(|error| error.to_string())?;
    FirmwareProfile::decode(&firmware, &profile)
}

/// Immutable selected HID collection shared by adapters and feature reads.
#[derive(Clone, Debug)]
pub struct Access {
    pub(in crate::nia87) target: Target,
    pub(in crate::nia87) identity: WriteIdentity,
}

impl Access {
    pub(crate) fn bound(target: Target) -> Self {
        Self {
            target,
            identity: WriteIdentity::default(),
        }
    }

    /// Explicit synchronous connection for native research clients. Wireless
    /// board identity is checked once before this selected access is returned.
    /// Desktop clients use BoundNia87Adapter to perform this on their worker.
    pub fn connect(target: Target) -> Result<Self> {
        let access = Self::bound(target);
        access.validate_connection()?;
        Ok(access)
    }

    fn selection(&self) -> Selection<'_> {
        Selection::Expected(self)
    }

    /// Wireless PIDs are shared by other boards. Establish the selected board
    /// once when attaching the executor, rather than preflighting each feature.
    pub(crate) fn validate_connection(&self) -> Result<()> {
        if !self.selection().is_wireless() {
            return Ok(());
        }
        let session = Session::open_for(self.selection())?;
        let reply = read_payload(session.device(), 0x8f, 0, 0)?;
        byakko_protocol::nia87::board::validate_board_identity(&reply)?;
        Ok(())
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        keymaps::snapshot_with(self.selection())
    }

    pub fn read_macro(&self, slot: u8) -> Result<Vec<u8>> {
        macros::read_macro_with(self.selection(), slot)
    }

    pub fn read_macros(&self, slots: &[u8]) -> Result<Vec<Vec<u8>>> {
        macros::read_macros_with(self.selection(), slots)
    }

    pub fn read_picture_with_context(&self) -> Result<(Vec<[u8; 3]>, [u8; 2])> {
        picture::read_picture_with_context(self.selection())
    }

    pub fn read_lighting(&self) -> Result<byakko_protocol::nia87::lighting::Lighting> {
        lighting::read_lighting_with(self.selection())
    }

    pub fn read_settings(&self) -> Result<byakko_protocol::nia87::settings::Settings> {
        settings::read_settings_with(self.selection())
    }

    pub fn apply_keymaps(
        &self,
        expected: &Snapshot,
        base: &[[u8; 4]],
        function: &[[u8; 4]],
        backup_dir: &std::path::Path,
    ) -> ApplyResult<Snapshot> {
        keymaps::apply_keymaps_with(self.selection(), expected, base, function, backup_dir)
    }

    pub fn apply_macro(
        &self,
        slot: u8,
        expected: &[u8],
        new_macro: &byakko_protocol::nia87::macros::Macro,
        backup_dir: &std::path::Path,
    ) -> ApplyResult<Vec<u8>> {
        macros::apply_macro_with(self.selection(), slot, expected, new_macro, backup_dir)
    }

    /// Use a before-image already validated by the portable macro adapter.
    pub fn apply_macro_validated(
        &self,
        slot: u8,
        expected: &byakko_protocol::nia87::macros::ValidatedBeforeImage,
        new_macro: &byakko_protocol::nia87::macros::Macro,
        backup_dir: &std::path::Path,
    ) -> ApplyResult<Vec<u8>> {
        macros::apply_macro_validated_with(self.selection(), slot, expected, new_macro, backup_dir)
    }

    pub fn apply_picture(
        &self,
        expected: &[[u8; 3]],
        desired: &[[u8; 3]],
        expected_context: [u8; 2],
        backup_dir: &std::path::Path,
    ) -> ApplyResult<Vec<[u8; 3]>> {
        picture::apply_picture_with(
            self.selection(),
            expected,
            desired,
            Some(expected_context),
            backup_dir,
        )
    }

    pub fn apply_lighting(
        &self,
        expected: &byakko_protocol::nia87::lighting::Lighting,
        setting: &byakko_protocol::nia87::lighting::LightingSetting,
        backup_dir: &std::path::Path,
    ) -> ApplyResult<byakko_protocol::nia87::lighting::Lighting> {
        lighting::apply_lighting_with(self.selection(), expected, setting, backup_dir)
    }

    pub fn start_host_lighting(
        &self,
        expected: &byakko_protocol::nia87::lighting::Lighting,
        setting: &byakko_protocol::nia87::lighting::LightingSetting,
        backup_dir: &std::path::Path,
    ) -> ApplyResult<lighting::HostLightingSession> {
        lighting::HostLightingSession::start_mode_with(
            self.selection(),
            expected,
            setting,
            backup_dir,
        )
    }

    pub fn apply_setting(
        &self,
        expected: &byakko_protocol::nia87::settings::Settings,
        setting: byakko_protocol::nia87::settings::Setting,
        backup_dir: &std::path::Path,
    ) -> ApplyResult<byakko_protocol::nia87::settings::Settings> {
        settings::apply_setting_with(self.selection(), expected, setting, backup_dir)
    }

    pub fn capture_configuration(
        &self,
        progress: impl FnMut(usize, usize),
    ) -> Result<byakko_protocol::nia87::configuration::Configuration> {
        configuration::capture_selected(self.selection(), progress)
    }

    pub(crate) fn factory_reset(
        &self,
        backup_dir: &std::path::Path,
    ) -> ApplyResult<byakko_core::model::archive::NativeArchive> {
        if !matches!(self.target.product_id(), 0x4015 | 0x4011) {
            return Err(apply_error::not_attempted(
                "Use wired USB or the 2.4 GHz receiver for factory reset",
            ));
        }
        let result = configuration::factory_reset(self.selection(), backup_dir);
        if !matches!(&result, Err(error) if error.recovery == byakko_core::contract::Recovery::NotAttempted)
        {
            self.identity.invalidate();
        }
        result
    }

    pub fn apply_configuration(
        &self,
        expected: &byakko_protocol::nia87::configuration::Configuration,
        target: &byakko_protocol::nia87::configuration::Configuration,
        backup_dir: &std::path::Path,
        progress: impl FnMut(&str),
    ) -> ApplyResult<byakko_protocol::nia87::configuration::Configuration> {
        configuration::apply_configuration_selected(
            self.selection(),
            expected,
            target,
            backup_dir,
            progress,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use byakko_core::contract::Recovery;

    fn selected(pid: u16) -> Access {
        use crate::hid::Bus;
        let (bus, usage_page, usage) = match pid {
            0x4013 => (Bus::Bluetooth, 0xff55, 0x0202),
            _ => (Bus::Usb, 0xffff, 2),
        };
        let target = Target::from_candidate(&Candidate {
            bus,
            path: "selected-collection".into(),
            physical_device: None,
            vid: 0x3151,
            pid,
            interface: 2,
            usage_page,
            usage,
            manufacturer: None,
            product: None,
        })
        .unwrap();
        Access::bound(target)
    }

    #[test]
    fn host_streaming_uses_the_selected_transport() {
        use lighting::HostLink;
        assert!(matches!(
            selected(0x4011).selection().host_link(),
            HostLink::Receiver
        ));
        assert!(matches!(
            selected(0x4015).selection().host_link(),
            HostLink::Wired
        ));
        assert!(matches!(
            selected(0x4013).selection().host_link(),
            HostLink::Bluetooth
        ));
    }

    #[test]
    fn unbound_receiver_access_requires_explicit_board_validation() {
        let error = Selection::Unique.validate_product(0x4011).unwrap_err();
        assert_eq!(
            error.downcast_ref::<TargetSelectionError>(),
            Some(&TargetSelectionError::ReceiverSelectionRequired)
        );
        assert!(Selection::Unique.validate_product(0x4015).is_ok());
        let receiver = selected(0x4011);
        assert!(receiver.selection().validate_product(0x4011).is_ok());
        assert!(receiver.selection().is_wireless());
    }

    fn reply(opcode: u8, firmware: u16, profile: u8) -> Result<[u8; 64]> {
        let mut response = [0; 64];
        response[0] = opcode;
        match opcode {
            0x80 => response[1..3].copy_from_slice(&firmware.to_le_bytes()),
            0x85 => response[1] = profile,
            _ => panic!("unexpected identity request {opcode:02x}"),
        }
        Ok(response)
    }

    #[test]
    fn feature_first_write_checks_once_and_a_reconnect_cannot_inherit_approval() {
        for pid in [0x4015, 0x4011, 0x4013] {
            let access = selected(pid);
            let mut calls = Vec::new();
            for handle in [&access, &access.clone()] {
                handle
                    .selection()
                    .validate_write(|opcode| {
                        calls.push(opcode);
                        reply(opcode, 0x0100, 0)
                    })
                    .unwrap();
            }
            assert_eq!(calls, [0x80, 0x85]);

            for (firmware, profile) in [(0x0101, 0), (0x0100, 1)] {
                let reconnected = selected(pid);
                let error = reconnected
                    .selection()
                    .validate_write(|opcode| reply(opcode, firmware, profile))
                    .unwrap_err();
                assert_eq!(error.recovery, Recovery::NotAttempted);
                assert_eq!(
                    reconnected
                        .selection()
                        .validate_write(|_| panic!("repeated rejected identity"))
                        .unwrap_err(),
                    error
                );
            }
        }
    }

    #[test]
    fn keymap_observation_supplies_and_revokes_write_permission() {
        let access = selected(0x4015);
        let selection = access.selection();
        let supported = |opcode| reply(opcode, 0x0100, 0);
        selection.read_identity(supported).unwrap();
        selection
            .validate_write(|_| panic!("duplicate keymap preflight"))
            .unwrap();

        // A profile change is evidence even if projection rejects the snapshot.
        let observed = selection
            .read_identity(|opcode| reply(opcode, 0x0100, 2))
            .unwrap();
        assert_eq!(observed.profile, 2);
        assert_eq!(
            selection
                .validate_write(|_| panic!("ignored observed profile"))
                .unwrap_err()
                .recovery,
            Recovery::NotAttempted
        );

        selection.read_identity(supported).unwrap();
        access.identity.invalidate();
        let mut calls = Vec::new();
        let failure = selection
            .validate_write(|opcode| {
                calls.push(opcode);
                reply(opcode, 0x0100, 1)
            })
            .unwrap_err();
        assert_eq!(calls, [0x80, 0x85]);
        assert_eq!(failure.recovery, Recovery::NotAttempted);
    }

    #[test]
    fn failed_observation_cannot_reuse_an_earlier_supported_identity() {
        let access = selected(0x4015);
        let selection = access.selection();
        for failed in [0x80, 0x85] {
            selection
                .validate_write(|opcode| reply(opcode, 0x0100, 0))
                .unwrap();
            assert!(
                selection
                    .read_identity(|opcode| {
                        if opcode == failed {
                            return Err("unreadable response".into());
                        }
                        reply(opcode, 0x0100, 0)
                    })
                    .is_err()
            );
            let error = selection
                .validate_write(|_| panic!("unexpected retry"))
                .unwrap_err();
            assert_eq!(error.recovery, Recovery::NotAttempted);
            selection
                .read_identity(|opcode| reply(opcode, 0x0100, 0))
                .unwrap();
        }
        let error = Selection::Unique
            .validate_write(|_| Ok([0; 64]))
            .unwrap_err();
        assert_eq!(error.recovery, Recovery::NotAttempted);
    }
}
