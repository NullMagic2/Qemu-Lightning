//! Query desktop endpoint metadata only. Never open a recording stream.
use crate::model::{AudioDriver, AudioSettings, MAX_AUDIO_SOURCE_BYTES};
use hextk::{AudioFormat, AudioOutput};
use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[derive(Default, Debug)]
pub(super) struct Devices {
    pub outputs: Vec<(String, String)>,
    pub inputs: Vec<(String, String)>,
}

impl Devices {
    fn add(&mut self, input: bool, name: &str, description: &str) {
        if name.is_empty()
            || name.len() > MAX_AUDIO_SOURCE_BYTES
            || name.chars().any(char::is_control)
            || (input && name.ends_with(".monitor"))
        {
            return;
        }
        let list = if input {
            &mut self.inputs
        } else {
            &mut self.outputs
        };
        if list.len() < 128 && !list.iter().any(|(key, _)| key == name) {
            let label = if description.trim().is_empty() {
                name
            } else {
                description
            };
            list.push((
                name.into(),
                label.split_whitespace().collect::<Vec<_>>().join(" "),
            ));
        }
    }

    fn pipewire(&mut self, nodes: &[Value]) {
        for node in nodes {
            let props = &node["info"]["props"];
            let capture = match props["media.class"].as_str() {
                Some("Audio/Sink") => false,
                Some("Audio/Source") => true,
                _ => continue,
            };
            if let Some(name) = props["node.name"].as_str() {
                self.add(
                    capture,
                    name,
                    props["node.description"].as_str().unwrap_or(name),
                );
            }
        }
    }

    pub fn query() -> Self {
        let mut devices = Self::default();
        for (input, kind) in [(false, "sinks"), (true, "sources")] {
            for entry in list(&["pactl", "--format=json", "list", kind]) {
                if let Some(name) = entry["name"].as_str() {
                    devices.add(input, name, entry["description"].as_str().unwrap_or(name));
                }
            }
        }
        if devices.inputs.is_empty() && devices.outputs.is_empty() {
            devices.pipewire(&list(&["pw-dump"]));
        }
        devices
    }
}

fn list(args: &[&str]) -> Vec<Value> {
    Command::new("timeout")
        .args(["-k", "1", "2"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default()
}

/// HexTk plays the default route. An explicit device needs a player accepting
/// a target argument. Pass the saved identifier as data, never a shell command.
pub(super) fn preview(a: AudioSettings) -> Result<(), String> {
    if a.gain_percent() == 0 {
        return Ok(());
    }
    let format = AudioFormat::new(a.rate, a.channels).map_err(|e| e.to_string())?;
    let gain = f32::from(a.gain_percent()) / 100.;
    let paplay = std::path::Path::new("/usr/bin/paplay").is_file();
    let pulse_pcm =
        a.driver != AudioDriver::Alsa && !paplay && crate::display::sound::pulse_pcm_available();
    if a.driver == AudioDriver::Auto && a.sink.is_empty() && !pulse_pcm {
        let mut output = AudioOutput::new(format);
        output.set_gain(gain * 0.45);
        return output.play_tone(523.25, 380).map_err(|e| e.to_string());
    }
    let rate = a.rate.to_string();
    let channels = a.channels.to_string();
    let mut args = if a.driver == AudioDriver::Alsa || pulse_pcm {
        vec![
            "aplay", "-q", "-t", "raw", "-f", "S16_LE", "-r", &rate, "-c", &channels,
        ]
    } else if paplay {
        vec![
            "paplay",
            "--raw",
            "--format=s16le",
            "--rate",
            &rate,
            "--channels",
            &channels,
        ]
    } else {
        vec![
            "pw-play",
            "--raw",
            "--format=s16",
            "--rate",
            &rate,
            "--channels",
            &channels,
        ]
    };
    if args[0] != "aplay" && !a.sink.is_empty() {
        args.push(if args[0] == "paplay" {
            "--device"
        } else {
            "--target"
        });
        args.push(&a.sink);
    }
    if args[0] == "pw-play" {
        args.push("-");
    }
    let mut command = Command::new("timeout");
    if pulse_pcm {
        args.extend(["-D", "pulse"]);
        if !a.sink.is_empty() {
            command.env("PULSE_SINK", &a.sink);
        }
    }
    let mut child = command
        .args(["-k", "1", "4"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let frames = a.rate * 380 / 1000;
    let mut pcm = Vec::with_capacity(frames as usize * format.frame_bytes());
    for i in 0..frames {
        let fade = i.min(frames - i).min(256) as f32 / 256.;
        let phase = std::f32::consts::TAU * 523.25 * i as f32 / a.rate as f32;
        let sample = (phase.sin() * fade * gain * 5400.) as i16;
        for _ in 0..a.channels {
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let sent = child.stdin.take().unwrap().write_all(&pcm);
    let status = child.wait().map_err(|e| e.to_string())?;
    sent.map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(status.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_audio_endpoints_and_no_monitor_inputs() {
        let mut d = Devices::default();
        let nodes = serde_json::json!([
            {"info":{"props":{"media.class":"Audio/Sink","node.name":"out","node.description":"Desk speakers"}}},
            {"info":{"props":{"media.class":"Audio/Source","node.name":"mic"}}},
            {"info":{"props":{"media.class":"Audio/Source","node.name":"out.monitor"}}},
            {"info":{"props":{"media.class":"Video/Source","node.name":"cam"}}}
        ]);
        d.pipewire(nodes.as_array().unwrap());
        assert_eq!(d.outputs, vec![("out".into(), "Desk speakers".into())]);
        assert_eq!(d.inputs, vec![("mic".into(), "mic".into())]);
    }
}
