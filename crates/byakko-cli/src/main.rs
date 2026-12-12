use byakko_core::{
    model::{keymap::State, macros::Snapshot},
    model::{lighting, picture, settings},
};
use byakko_devices::{
    Executor,
    hid::{Bus, DeviceInfo, HidApi, ReportMetadata},
    nia87::{
        self, BoundNia87Adapter,
        device::{self, Availability, Candidate, Target},
    },
};
use std::{path::PathBuf, time::Duration};

const USAGE: &str = "byakko-cli [--demo | --transport <wired|receiver|bluetooth>] <devices [--bluetooth]|describe|read|plan-keymap FILE|apply-keymap FILE|list-macros|read-macro SLOT|plan-macro FILE|apply-macro FILE|assign-macro SLOT LAYER KEY BINDING|read-lighting|read-picture|read-settings|plan-lighting FILE|apply-lighting FILE|plan-picture FILE|apply-picture FILE|plan-settings FILE|apply-settings FILE|capture-archive NEW_FILE|compare-archives BEFORE TARGET>";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Automatic,
    Demo,
    Transport(Transport),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Transport {
    Wired,
    Receiver,
    Bluetooth,
}

impl Transport {
    fn name(self) -> &'static str {
        match self {
            Self::Wired => "wired",
            Self::Receiver => "receiver",
            Self::Bluetooth => "bluetooth",
        }
    }

    fn matches(self, candidate: &Candidate) -> bool {
        let identity = match self {
            Self::Wired => (Bus::Usb, 0x4015),
            Self::Receiver => (Bus::Usb, 0x4011),
            Self::Bluetooth => (Bus::Bluetooth, 0x4013),
        };
        (candidate.bus, candidate.pid) == identity
    }
}

#[derive(Debug, PartialEq)]
enum Feature {
    Lighting,
    Picture,
    Settings,
}

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    CaptureArchive(PathBuf),
    CompareArchives {
        before: PathBuf,
        target: PathBuf,
    },
    Devices,
    BluetoothDevices,
    Describe,
    Read,
    Keymap {
        apply: bool,
        path: PathBuf,
    },
    ReadFeature(Feature),
    FeatureFile {
        feature: Feature,
        apply: bool,
        path: PathBuf,
    },
    ListMacros,
    ReadMacro(String),
    Macro {
        apply: bool,
        path: PathBuf,
    },
    AssignMacro {
        slot: String,
        layer: String,
        key: String,
        binding: String,
    },
}

fn parse(arguments: &[String]) -> Result<(Mode, Command), String> {
    let (mode, arguments) = match arguments {
        [flag, rest @ ..] if flag == "--demo" => (Mode::Demo, rest),
        [flag, rest @ ..] if flag == "--transport" => {
            let (transport, arguments) = match rest {
                [name, arguments @ ..] if name == "wired" => (Transport::Wired, arguments),
                [name, arguments @ ..] if name == "receiver" => (Transport::Receiver, arguments),
                [name, arguments @ ..] if name == "bluetooth" => (Transport::Bluetooth, arguments),
                _ => return Err("--transport requires wired, receiver, or bluetooth".into()),
            };
            (Mode::Transport(transport), arguments)
        }
        _ => (Mode::Automatic, arguments),
    };
    let command = match arguments {
        [] => Command::Help,
        [name] if name == "--help" => Command::Help,
        [name, path] if name == "capture-archive" => Command::CaptureArchive(path.into()),
        [name, before, target] if name == "compare-archives" => Command::CompareArchives {
            before: before.into(),
            target: target.into(),
        },
        [name] if name == "devices" => Command::Devices,
        [name, flag] if name == "devices" && flag == "--bluetooth" => Command::BluetoothDevices,
        [name] if name == "describe" => Command::Describe,
        [name] if name == "read" => Command::Read,
        [name] if name == "read-lighting" => Command::ReadFeature(Feature::Lighting),
        [name] if name == "read-picture" => Command::ReadFeature(Feature::Picture),
        [name] if name == "read-settings" => Command::ReadFeature(Feature::Settings),
        [name, path] if name == "plan-lighting" || name == "apply-lighting" => {
            Command::FeatureFile {
                feature: Feature::Lighting,
                apply: name == "apply-lighting",
                path: path.into(),
            }
        }
        [name, path] if name == "plan-picture" || name == "apply-picture" => Command::FeatureFile {
            feature: Feature::Picture,
            apply: name == "apply-picture",
            path: path.into(),
        },
        [name, path] if name == "plan-settings" || name == "apply-settings" => {
            Command::FeatureFile {
                feature: Feature::Settings,
                apply: name == "apply-settings",
                path: path.into(),
            }
        }
        [name] if name == "list-macros" => Command::ListMacros,
        [name, slot] if name == "read-macro" => Command::ReadMacro(slot.clone()),
        [name, path] if name == "plan-macro" || name == "apply-macro" => Command::Macro {
            apply: name == "apply-macro",
            path: path.into(),
        },
        [name, slot, layer, key, binding] if name == "assign-macro" => Command::AssignMacro {
            slot: slot.clone(),
            layer: layer.clone(),
            key: key.clone(),
            binding: binding.clone(),
        },
        [name, path] if name == "plan-keymap" || name == "apply-keymap" => Command::Keymap {
            apply: name == "apply-keymap",
            path: path.into(),
        },
        _ => return Err(format!("Usage: {USAGE}")),
    };
    if matches!(mode, Mode::Transport(_))
        && matches!(
            command,
            Command::Help
                | Command::CompareArchives { .. }
                | Command::Devices
                | Command::BluetoothDevices
                | Command::Describe
        )
    {
        return Err("--transport requires a command that communicates with the keyboard".into());
    }
    Ok((mode, command))
}

fn select_target(
    availability: &Availability,
    transport: Option<Transport>,
) -> Result<Target, String> {
    let candidate = match availability {
        Availability::Available(candidate) => Some(candidate)
            .filter(|candidate| transport.is_none_or(|choice| choice.matches(candidate))),
        Availability::Unavailable => None,
        Availability::Ambiguous(candidates) => {
            let choices = device::transport_choices(candidates)
                .ok_or("Connect one supported keyboard at a time")?;
            let transport =
                transport.ok_or("Multiple Nia87 transports found. Choose one with --transport.")?;
            choices
                .into_iter()
                .find(|candidate| transport.matches(candidate))
        }
        Availability::EnumerationFailed(reason) => return Err(reason.clone()),
    };
    let candidate = candidate.ok_or_else(|| match transport {
        Some(choice) => format!("No Nia87 connected via {}", choice.name()),
        None => "Nia87 not connected".into(),
    })?;
    Target::from_candidate(candidate).map_err(|error| error.to_string())
}

fn candidate_listing(candidate: &Candidate) -> String {
    if candidate.bus == Bus::Bluetooth {
        format!("Bluetooth {:04x}:{:04x}", candidate.vid, candidate.pid)
    } else {
        format!("{candidate:?}")
    }
}

fn device_listing(availability: &Availability) -> String {
    match availability {
        Availability::Available(candidate) => {
            format!("Available({})", candidate_listing(candidate))
        }
        Availability::Ambiguous(candidates) => {
            let candidates: Vec<_> = candidates.iter().map(candidate_listing).collect();
            format!("Ambiguous([{}])", candidates.join(", "))
        }
        Availability::Unavailable | Availability::EnumerationFailed(_) => {
            format!("{availability:?}")
        }
    }
}

fn report_metadata(reports: &ReportMetadata) -> serde_json::Value {
    match reports {
        ReportMetadata::Descriptor(bytes) => serde_json::json!({
            "descriptor_hex": bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
        }),
        ReportMetadata::Capabilities {
            input_bytes,
            output_bytes,
            feature_bytes,
        } => serde_json::json!({
            "max_input_bytes": input_bytes,
            "max_output_bytes": output_bytes,
            "max_feature_bytes": feature_bytes,
        }),
        ReportMetadata::Unavailable => serde_json::Value::Null,
    }
}

// Keep device paths, pairing names and radio addresses out of the diagnostic.
fn bluetooth_collection(device: &DeviceInfo) -> serde_json::Value {
    serde_json::json!({
        "bus": "Bluetooth",
        "vid": format!("{:04x}", device.vendor_id()),
        "pid": format!("{:04x}", device.product_id()),
        "usage_page": format!("{:04x}", device.usage_page()),
        "usage": format!("{:04x}", device.usage()),
        "keyboard": device.has_keyboard_collection(),
        "nia87_vendor_collection": nia87::bluetooth::matches_vendor_collection(device),
        "reports": report_metadata(device.reports()),
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mode, command) = parse(&std::env::args().skip(1).collect::<Vec<_>>())?;
    let demo = mode == Mode::Demo;
    if command == Command::Help {
        println!(
            "Usage: {USAGE}\n\nUse --transport before a device command to require one connection, for example byakko-cli --transport bluetooth read-settings.\ndevices --bluetooth lists OS-visible Bluetooth HID metadata without sending reports. --demo never opens hardware.\n\nRead returns JSON. Edit its bindings while retaining its revision, then plan-keymap and apply-keymap. Apply uses the cached before-image and native pacing. Keymap, macro and settings verify one readback; lighting and picture report transport acceptance. Settings files must change one scalar."
        );
        return Ok(());
    }
    if let Command::CompareArchives { before, target } = &command {
        let before =
            byakko_devices::storage::load_json(before, byakko_cli::archive::MAX_JSON_BYTES)?;
        let target =
            byakko_devices::storage::load_json(target, byakko_cli::archive::MAX_JSON_BYTES)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&byakko_cli::archive::compare_archives(
                &before, &target
            )?)?
        );
        return Ok(());
    }
    if command == Command::BluetoothDevices {
        let collections = if demo {
            Vec::new()
        } else {
            let api = HidApi::new().map_err(|error| error.to_string())?;
            api.bluetooth_devices().map(bluetooth_collection).collect()
        };
        println!("{}", serde_json::to_string_pretty(&collections)?);
        return Ok(());
    }
    if command == Command::Devices {
        if demo {
            println!("Demo keyboard (memory)");
        } else {
            println!("{}", device_listing(&device::availability()));
        }
        return Ok(());
    }
    let capture_output = match &command {
        Command::CaptureArchive(path) => Some(byakko_devices::storage::reserve_new(path)?),
        _ => None,
    };
    let memory = demo.then(byakko_devices::memory::demo).transpose()?;
    let descriptor = if let Some(device) = memory.as_ref() {
        device.descriptor().clone()
    } else {
        nia87::application::session()?.descriptor().clone()
    };
    if command == Command::Describe {
        println!("{}", serde_json::to_string_pretty(&descriptor)?);
        return Ok(());
    }
    // Load only the associated file, before opening a device.
    enum FileInput {
        Keymap(State),
        Macro(Snapshot),
        Lighting(lighting::Snapshot),
        Picture(picture::Snapshot),
        Settings(settings::Snapshot),
    }
    let target = match &command {
        Command::Keymap { path, .. } => Some(FileInput::Keymap(byakko_cli::read_json(
            std::fs::File::open(path)?,
            1024 * 1024,
        )?)),
        Command::Macro { path, .. } => Some(FileInput::Macro(byakko_cli::read_json(
            std::fs::File::open(path)?,
            1024 * 1024,
        )?)),
        Command::FeatureFile { feature, path, .. } => {
            let file = std::fs::File::open(path)?;
            Some(match feature {
                Feature::Lighting => FileInput::Lighting(byakko_cli::read_json(file, 1024 * 1024)?),
                Feature::Picture => FileInput::Picture(byakko_cli::read_json(file, 1024 * 1024)?),
                Feature::Settings => FileInput::Settings(byakko_cli::read_json(file, 1024 * 1024)?),
            })
        }
        _ => None,
    };
    let mut session = if let Some(device) = &memory {
        device.session()?
    } else {
        nia87::application::session()?
    };
    let executor = if let Some(device) = memory {
        Executor::spawn(device, PathBuf::new())?
    } else {
        let transport = match mode {
            Mode::Transport(transport) => Some(transport),
            Mode::Automatic | Mode::Demo => None,
        };
        let target = select_target(&device::availability(), transport)?;
        Executor::spawn(
            BoundNia87Adapter::new(target),
            byakko_devices::storage::user_data_dir()?.join("backups"),
        )?
    };
    let timeout = Duration::from_secs(30);
    match command {
        Command::CaptureArchive(path) => {
            let captured = byakko_cli::archive::capture_archive(
                &mut session,
                &executor,
                Duration::from_secs(180),
            )?;
            byakko_devices::storage::write_json(
                capture_output.expect("capture reserved its output before discovery"),
                &captured,
            )?;
            println!("Diagnostic archive exported to {}", path.display());
        }
        Command::Read => println!(
            "{}",
            serde_json::to_string_pretty(&byakko_cli::read_keymap(
                &mut session,
                &executor,
                timeout
            )?)?
        ),
        Command::Keymap { apply, .. } => {
            let Some(FileInput::Keymap(target)) = target else {
                unreachable!("keymap command loaded its file")
            };
            byakko_cli::read_keymap(&mut session, &executor, timeout)?;
            if apply {
                let actual = byakko_cli::apply_keymap(&mut session, &executor, &target)?;
                println!("{}", serde_json::to_string_pretty(&actual)?);
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&byakko_cli::plan_keymap(&session, &target)?)?
                );
            }
        }
        Command::ReadFeature(feature) => {
            let json = match feature {
                Feature::Lighting => serde_json::to_string_pretty(&byakko_cli::read_lighting(
                    &mut session,
                    &executor,
                    timeout,
                )?)?,
                Feature::Picture => serde_json::to_string_pretty(&byakko_cli::read_picture(
                    &mut session,
                    &executor,
                    timeout,
                )?)?,
                Feature::Settings => serde_json::to_string_pretty(&byakko_cli::read_settings(
                    &mut session,
                    &executor,
                    timeout,
                )?)?,
            };
            println!("{json}");
        }
        Command::FeatureFile { feature, apply, .. } => {
            let json = match (feature, target) {
                (Feature::Lighting, Some(FileInput::Lighting(target))) => {
                    byakko_cli::read_lighting(&mut session, &executor, timeout)?;
                    if apply {
                        serde_json::to_string_pretty(&byakko_cli::apply_lighting(
                            &mut session,
                            &executor,
                            &target,
                        )?)?
                    } else {
                        serde_json::to_string_pretty(&byakko_cli::plan_lighting(
                            &session, &target,
                        )?)?
                    }
                }
                (Feature::Picture, Some(FileInput::Picture(target))) => {
                    byakko_cli::read_picture(&mut session, &executor, timeout)?;
                    if apply {
                        serde_json::to_string_pretty(&byakko_cli::apply_picture(
                            &mut session,
                            &executor,
                            &target,
                        )?)?
                    } else {
                        serde_json::to_string_pretty(&byakko_cli::plan_picture(&session, &target)?)?
                    }
                }
                (Feature::Settings, Some(FileInput::Settings(target))) => {
                    byakko_cli::read_settings(&mut session, &executor, timeout)?;
                    if apply {
                        serde_json::to_string_pretty(&byakko_cli::apply_settings(
                            &mut session,
                            &executor,
                            &target,
                        )?)?
                    } else {
                        serde_json::to_string_pretty(&byakko_cli::plan_settings(
                            &session, &target,
                        )?)?
                    }
                }
                _ => unreachable!("feature command loaded its own typed file"),
            };
            println!("{json}");
        }
        Command::ListMacros => {
            byakko_cli::list_macros(&mut session, &executor, timeout)?;
            for (slot, occupancy) in session
                .macro_library()
                .expect("configured macro feature")
                .slots()
            {
                println!("{slot}: {occupancy:?}");
            }
        }
        Command::ReadMacro(slot) => println!(
            "{}",
            serde_json::to_string_pretty(&byakko_cli::read_macro(
                &mut session,
                &executor,
                &slot,
                timeout
            )?)?
        ),
        Command::Macro { apply, .. } => {
            let Some(FileInput::Macro(target)) = target else {
                unreachable!("macro command loaded its file")
            };
            byakko_cli::read_macro(&mut session, &executor, &target.slot, timeout)?;
            if apply {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&byakko_cli::apply_macro(
                        &mut session,
                        &executor,
                        &target
                    )?)?
                );
            } else {
                session.stage_macro_snapshot(&target)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &session.macros().expect("configured macro feature").draft()
                    )?
                );
            }
        }
        Command::AssignMacro {
            slot,
            layer,
            key,
            binding,
        } => {
            byakko_cli::read_keymap(&mut session, &executor, timeout)?;
            byakko_cli::read_macro(&mut session, &executor, &slot, timeout)?;
            byakko_cli::assign_macro(&mut session, &executor, &layer, &key, &binding)?;
            println!("Macro assigned.");
        }
        _ => unreachable!("offline commands return before device access"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(transport: Transport, path: &str) -> Candidate {
        let (bus, pid, usage_page, usage) = match transport {
            Transport::Wired => (Bus::Usb, 0x4015, 0xffff, 2),
            Transport::Receiver => (Bus::Usb, 0x4011, 0xffff, 2),
            Transport::Bluetooth => (Bus::Bluetooth, 0x4013, 0xff55, 0x0202),
        };
        Candidate {
            bus,
            path: path.into(),
            physical_device: Some("private physical identifier".into()),
            vid: 0x3151,
            pid,
            interface: -1,
            usage_page,
            usage,
            manufacturer: Some("private manufacturer string".into()),
            product: Some("private pairing name".into()),
        }
    }

    #[test]
    fn bluetooth_inventory_is_a_separate_metadata_only_command() {
        for (args, mode) in [
            (vec!["devices", "--bluetooth"], Mode::Automatic),
            (vec!["--demo", "devices", "--bluetooth"], Mode::Demo),
        ] {
            let args: Vec<_> = args.into_iter().map(str::to_owned).collect();
            assert_eq!(parse(&args), Ok((mode, Command::BluetoothDevices)));
        }
        assert!(parse(&["read".into(), "--bluetooth".into()]).is_err());
        assert!(parse(&["devices".into(), "--bluetooth".into(), "extra".into()]).is_err());
    }

    #[test]
    fn report_maps_preserve_bytes_and_distinguish_zero_from_unavailable() {
        assert_eq!(
            report_metadata(&ReportMetadata::Descriptor(vec![6, 255, 0]))["descriptor_hex"],
            "06 ff 00"
        );
        let caps = ReportMetadata::Capabilities {
            input_bytes: 8,
            output_bytes: 2,
            feature_bytes: 0,
        };
        assert_eq!(
            report_metadata(&caps),
            serde_json::json!({
                "max_input_bytes": 8, "max_output_bytes": 2, "max_feature_bytes": 0
            })
        );
        assert!(report_metadata(&ReportMetadata::Unavailable).is_null());
    }

    #[test]
    fn parses_global_transport_for_device_operations_only() {
        for transport in [Transport::Wired, Transport::Receiver, Transport::Bluetooth] {
            let args = ["--transport", transport.name(), "read-settings"].map(str::to_owned);
            assert_eq!(
                parse(&args),
                Ok((
                    Mode::Transport(transport),
                    Command::ReadFeature(Feature::Settings)
                ))
            );
        }
        for args in [
            vec!["--transport"],
            vec!["--transport", "usb", "read"],
            vec!["--transport", "bluetooth"],
            vec!["--transport", "bluetooth", "devices", "--bluetooth"],
            vec!["--transport", "bluetooth", "describe"],
            vec!["--transport", "bluetooth", "compare-archives", "a", "b"],
            vec!["--transport", "bluetooth", "--demo", "read"],
            vec!["--demo", "--transport", "bluetooth", "read"],
            vec!["--transport", "bluetooth", "--transport", "wired", "read"],
        ] {
            let args: Vec<_> = args.into_iter().map(str::to_owned).collect();
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn transport_selects_a_unique_target_without_fallback() {
        let wired = candidate(Transport::Wired, "wired path");
        let receiver = candidate(Transport::Receiver, "receiver path");
        let bluetooth = candidate(Transport::Bluetooth, "bluetooth path");
        let inventory = vec![receiver.clone(), bluetooth.clone(), wired.clone()];
        let mixed = Availability::Ambiguous(inventory.clone());
        assert!(select_target(&mixed, None).is_err());
        for (transport, expected) in [
            (Transport::Wired, &wired),
            (Transport::Receiver, &receiver),
            (Transport::Bluetooth, &bluetooth),
        ] {
            let target = select_target(&mixed, Some(transport)).unwrap();
            assert_eq!(&target.select(&inventory).unwrap(), expected);
        }

        let wired_only = Availability::Available(wired.clone());
        assert_eq!(
            select_target(&wired_only, None).unwrap().product_id(),
            wired.pid
        );
        assert!(select_target(&wired_only, Some(Transport::Bluetooth)).is_err());
        let bluetooth_only = Availability::Available(bluetooth.clone());
        assert_eq!(
            select_target(&bluetooth_only, None).unwrap().product_id(),
            bluetooth.pid
        );
        assert!(select_target(&bluetooth_only, Some(Transport::Receiver)).is_err());
        let usb_only = Availability::Ambiguous(vec![wired.clone(), receiver]);
        assert!(select_target(&usb_only, Some(Transport::Bluetooth)).is_err());

        let another_bluetooth = candidate(Transport::Bluetooth, "other bluetooth path");
        let duplicates = Availability::Ambiguous(vec![wired, bluetooth, another_bluetooth]);
        assert!(select_target(&duplicates, Some(Transport::Bluetooth)).is_err());
        assert!(select_target(&duplicates, Some(Transport::Wired)).is_err());
        assert!(select_target(&Availability::Unavailable, Some(Transport::Bluetooth)).is_err());
    }

    #[test]
    fn device_listing_omits_bluetooth_identifiers() {
        let bluetooth = candidate(Transport::Bluetooth, "private bluetooth path");
        let bluetooth_only = Availability::Available(bluetooth.clone());
        assert_eq!(
            device_listing(&bluetooth_only),
            "Available(Bluetooth 3151:4013)"
        );

        let mut wired = candidate(Transport::Wired, "wired path");
        wired.physical_device = None;
        wired.manufacturer = None;
        wired.product = None;
        let usb_only = Availability::Available(wired.clone());
        assert_eq!(device_listing(&usb_only), format!("{usb_only:?}"));
        let mixed = Availability::Ambiguous(vec![wired.clone(), bluetooth]);
        assert_eq!(
            device_listing(&mixed),
            format!("Ambiguous([{wired:?}, Bluetooth 3151:4013])")
        );
    }

    #[test]
    fn parsing_is_closed_and_does_not_load_files() {
        let args = ["--demo", "plan-keymap", "not-yet-created.json"].map(str::to_owned);
        assert_eq!(
            parse(&args).unwrap(),
            (
                Mode::Demo,
                Command::Keymap {
                    apply: false,
                    path: "not-yet-created.json".into()
                }
            )
        );
        assert!(parse(&["read".into(), "extra".into()]).is_err());
        assert!(parse(&["restore-archive".into()]).is_err());
    }
}
