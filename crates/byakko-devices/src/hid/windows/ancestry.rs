//! Classify the nearest transport in a Windows HID collection's PnP ancestry.
use super::Bus;

// IDs come from CM_Get_Device_IDW, starting at the HID node. Stop at the
// Bluetooth enumerator before a radio's own USB parent can be mistaken for
// the keyboard. Keep only the composite USB device as a sibling identifier.
pub(super) fn transport(ids: impl Iterator<Item = String>) -> (Bus, Option<String>) {
    let mut bus = Bus::Other;
    for mut id in ids {
        id.make_ascii_uppercase();
        match id.split_once('\\') {
            Some(("BTHENUM" | "BTHLEDEVICE" | "BTHLE" | "BTH", _)) => {
                return (Bus::Bluetooth, None);
            }
            Some(("USB", instance)) if instance.starts_with("VID_") => {
                bus = Bus::Usb;
                if !instance
                    .split('\\')
                    .next()
                    .unwrap_or_default()
                    .contains("&MI_")
                {
                    return (bus, Some(id));
                }
            }
            _ => {}
        }
    }
    (bus, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluetooth_classic_and_le_stop_at_the_radio_boundary() {
        for node in [r"BTHENUM\service", r"bthledevice\service", r"BTHLE\device"] {
            let ids = [r"HID\collection", node, r"USB\VID_1234&PID_5678\radio"];
            assert_eq!(
                transport(ids.into_iter().map(String::from)),
                (Bus::Bluetooth, None)
            );
        }
    }

    #[test]
    fn usb_collections_share_the_composite_parent_and_unknowns_stay_unknown() {
        let parent = r"USB\VID_3151&PID_4015\unit";
        let ids = [
            r"HID\collection",
            r"USB\VID_3151&PID_4015&MI_02\interface",
            parent,
        ];
        assert_eq!(
            transport(ids.into_iter().map(String::from)),
            (Bus::Usb, Some(parent.to_ascii_uppercase()))
        );
        assert_eq!(
            transport(std::iter::once(r"HID\VID_3151&PID_4015".into())),
            (Bus::Other, None)
        );
    }
}
