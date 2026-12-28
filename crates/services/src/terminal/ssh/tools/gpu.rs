//! Read driver metrics from the Linux host without entering the interactive shell.
use super::Contexts;
use std::collections::{BTreeMap, BTreeSet};
mod probe;

#[derive(Debug, Clone, PartialEq)]
pub struct GpuSample {
    pub address: String,
    pub name: String,
    pub utilization: Option<u8>,
    pub used_vram: Option<u64>,
    pub total_vram: Option<u64>,
    pub temperature: Option<f32>,
}

const LIMIT: usize = 32;
const MIB: u64 = 1024 * 1024;

pub(super) async fn query(contexts: &Contexts) -> anyhow::Result<Vec<GpuSample>> {
    // Use POSIX sh even when the account's interactive shell uses different syntax.
    let command = format!("sh -c {}", super::management::quote(probe::SCRIPT));
    let text = contexts
        .exec_for(&command, std::time::Duration::from_secs(6))
        .await?;
    Ok(parse(&text))
}

fn parse(text: &str) -> Vec<GpuSample> {
    let mut nvidia = BTreeSet::new();
    let mut cards = BTreeMap::new();
    for line in text.lines() {
        if let Some(address) = line.strip_prefix("NVIDIA\t").and_then(pci_address) {
            if nvidia.len() < LIMIT {
                nvidia.insert(address);
            }
        } else if let Some(fields) = line.strip_prefix("DRM\t")
            && cards.len() < LIMIT
            && let Some(sample) = parse_drm(fields)
        {
            cards.insert(sample.address.clone(), sample);
        }
    }
    for line in text.lines() {
        if cards.len() >= LIMIT {
            break;
        }
        if let Some(csv) = line.strip_prefix("SMI\t")
            && let Some(sample) = parse_nvidia(csv)
            && nvidia.contains(&sample.address)
        {
            cards.insert(sample.address.clone(), sample);
        }
    }
    cards.into_values().collect()
}

fn parse_drm(data: &str) -> Option<GpuSample> {
    let mut fields = data.split('\t');
    let address = pci_address(fields.next()?)?;
    let name = display_name(fields.next()?);
    let utilization = utilization(fields.next()?);
    let used_vram = fields.next()?.parse::<u64>().ok();
    let total_vram = fields
        .next()?
        .parse::<u64>()
        .ok()
        .filter(|bytes| *bytes > 0);
    let temperature = temperature(fields.next()?, 1000.);
    Some(GpuSample {
        address,
        name,
        utilization,
        used_vram,
        total_vram,
        temperature,
    })
}

fn parse_nvidia(data: &str) -> Option<GpuSample> {
    let (address, data) = data.split_once(',')?;
    let address = pci_address(address)?;
    // Read the four numeric columns from the right so a comma in a name is safe.
    let mut fields = data.rsplitn(5, ',').map(str::trim);
    let temperature = temperature(fields.next()?, 1.);
    let total_vram = fields.next()?.parse::<u64>().ok()?.checked_mul(MIB)?;
    let used_vram = fields
        .next()?
        .parse::<u64>()
        .ok()
        .and_then(|v| v.checked_mul(MIB));
    let utilization = utilization(fields.next()?);
    let name = display_name(fields.next()?.trim_matches('"'));
    let model = name.to_ascii_lowercase();
    // These SoCs use shared system memory even if enumerated on a PCI bus.
    if total_vram == 0
        || model
            .split(|character: char| !character.is_ascii_alphanumeric())
            .any(|word| matches!(word, "tegra" | "jetson" | "gb10" | "n1x"))
        || model.contains("rtx spark")
    {
        return None;
    }
    Some(GpuSample {
        address,
        name,
        utilization,
        used_vram,
        total_vram: Some(total_vram),
        temperature,
    })
}

fn pci_address(text: &str) -> Option<String> {
    let mut fields = text.trim().split([':', '.']);
    let domain = fields.next()?;
    let bus = fields.next()?;
    let slot = fields.next()?;
    let function = fields.next()?;
    if !matches!(domain.len(), 4 | 8)
        || bus.len() != 2
        || slot.len() != 2
        || function.len() != 1
        || fields.next().is_some()
    {
        return None;
    }
    let domain = u16::from_str_radix(domain, 16).ok()?;
    let bus = u8::from_str_radix(bus, 16).ok()?;
    let slot = u8::from_str_radix(slot, 16).ok()?;
    let function = u8::from_str_radix(function, 16).ok()?;
    (slot <= 31 && function <= 7).then(|| format!("{domain:04x}:{bus:02x}:{slot:02x}.{function}"))
}

fn display_name(text: &str) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(96)
        .collect()
}

fn utilization(text: &str) -> Option<u8> {
    text.parse::<u8>().ok().filter(|value| *value <= 100)
}

fn temperature(text: &str, scale: f32) -> Option<f32> {
    text.parse::<f32>()
        .ok()
        .map(|value| value / scale)
        .filter(|value| (-100.0..=200.0).contains(value))
}

#[cfg(test)]
mod tests;
