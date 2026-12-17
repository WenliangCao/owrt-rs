//! Resolve aliases exactly at the device-tree boundary. Numeric properties
//! are big-endian cells, not native-endian text.
use super::{Led, name, read};
use std::fs;
use std::io::{self, Error, ErrorKind};
use std::path::{Component, Path};

const COLORS: &[&str] = &[
    "white",
    "red",
    "green",
    "blue",
    "amber",
    "violet",
    "yellow",
    "ir",
    "multicolor",
    "rgb",
    "purple",
    "orange",
    "pink",
    "cyan",
    "lime",
];

fn text(path: &Path) -> io::Result<Option<String>> {
    match read(path) {
        Ok(v) => Ok(Some(v.trim_end_matches('\0').into())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn cell(path: &Path) -> io::Result<Option<u32>> {
    match fs::read(path) {
        Ok(bytes) => {
            let cell = bytes
                .try_into()
                .map_err(|_| Error::other("invalid LED device-tree cell"))?;
            Ok(Some(u32::from_be_bytes(cell)))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn label(node: &Path) -> io::Result<String> {
    for key in ["label", "chan-name"] {
        if let Some(label) = text(&node.join(key))? {
            return Ok(label);
        }
    }
    let color = cell(&node.join("color"))?;
    let function = text(&node.join("function"))?;
    if color.is_none() && function.is_none() {
        return node
            .file_name()
            .and_then(|v| v.to_str())
            .map(str::to_owned)
            .ok_or_else(|| Error::other("invalid LED node"));
    }
    let color = color
        .and_then(|i| COLORS.get(i as usize))
        .copied()
        .unwrap_or("");
    let mut id = format!("{color}:{}", function.unwrap_or_default());
    if let Some(n) = cell(&node.join("function-enumerator"))? {
        id.push_str(&format!("-{n}"));
    }
    Ok(id)
}

struct Device {
    id: String,
    trigger: Option<String>,
}

fn resolve(tree: &Path, role: &str) -> io::Result<Option<Device>> {
    let Some(alias) = text(&tree.join("aliases").join(format!("led-{role}")))? else {
        return Ok(None);
    };
    let path = Path::new(&alias)
        .strip_prefix("/")
        .map_err(|_| Error::other("relative LED alias"))?;
    if !path.components().all(|v| matches!(v, Component::Normal(_))) {
        return Err(Error::other("invalid LED alias"));
    }
    let node = tree.join(path);
    let id = label(&node)?;
    Ok(Some(Device {
        id: name(&id)?.into(),
        trigger: text(&node.join("linux,default-trigger"))?,
    }))
}

pub(super) fn done(tree: &Path, leds: &Path) -> io::Result<()> {
    let boot = resolve(tree, "boot")?;
    let running = resolve(tree, "running")?;
    if let Some(device) = boot {
        let led = Led(leds.join(&device.id));
        led.optional("trigger", "none")?;
        led.optional("brightness", "0")?;
        if running.as_ref().is_none_or(|r| r.id != device.id)
            && let Some(trigger) = device.trigger.filter(|s| !s.is_empty())
        {
            led.optional("trigger", &trigger)?;
        }
    }
    if let Some(device) = running {
        let led = Led(leds.join(device.id));
        led.optional("trigger", "none")?;
        led.optional("brightness", "255")?;
    }
    Ok(())
}
