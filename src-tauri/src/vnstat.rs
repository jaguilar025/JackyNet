use anyhow::{Context, Result};
use serde::Serialize;
use std::process::Stdio;
use tokio::process::Command;

use crate::iface_stats;

#[derive(Debug, Clone, Serialize)]
pub struct UsageEntry {
    pub date: String,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct InterfaceUsage {
    pub name: String,
    pub total_rx: u64,
    pub total_tx: u64,
    pub daily: Vec<UsageEntry>,
    pub monthly: Vec<UsageEntry>,
}

/// Interfaces vnstat won't monitor even if they carry traffic. `AlwaysAddNew`
/// is off by default in vnstat.conf, so USB tethering / RNDIS gadgets — which
/// appear under fresh MAC-derived names like `enx<mac>` every time a new
/// phone or cable is plugged in — never get a database entry on their own.
/// We register them ourselves so they show up in the historical view.
///
/// Returns the names that were newly added (empty if nothing to do).
pub async fn ensure_monitored() -> Vec<String> {
    // Physical, linked interfaces worth tracking. `read_all` already flags
    // virtual devices (lo, docker, veth, …); we skip those and anything
    // without a carrier so we don't register cold/unplugged NICs.
    let active: Vec<String> = iface_stats::read_all()
        .into_iter()
        .filter(|s| !s.is_virtual && s.is_up)
        .map(|s| s.name)
        .collect();
    if active.is_empty() {
        return Vec::new();
    }

    let in_db = db_interfaces().await;
    let missing: Vec<String> = active
        .into_iter()
        .filter(|name| !in_db.contains(name))
        .collect();

    let mut added = Vec::new();
    for name in missing {
        if add_interface(&name).await {
            added.push(name);
        }
    }
    added
}

/// Names currently present in the vnstat database.
/// `vnstat --dbiflist` prints `Interfaces in database: a b c`.
async fn db_interfaces() -> Vec<String> {
    let Ok(out) = Command::new("vnstat").arg("--dbiflist").output().await else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.split(|c: char| c == ':' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        // Drop the leading words of the "Interfaces in database:" label.
        .filter(|s| !matches!(*s, "Interfaces" | "in" | "database"))
        .map(str::to_string)
        .collect()
}

/// Register one interface with vnstat. The database is owned by the `vnstat`
/// user, so writing it needs privilege — we go through `pkexec`, the same
/// path nethogs uses. If the polkit rule (install-polkit-rule.sh) covers
/// vnstat this is silent; otherwise the user gets one auth prompt per new
/// device, which only happens the first time each device is seen.
async fn add_interface(name: &str) -> bool {
    let status = Command::new("pkexec")
        .args(["vnstat", "--add", "-i", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    matches!(status, Ok(s) if s.success())
}

/// Query vnstat JSON output and parse into structured data.
/// `vnstat --json` returns all interfaces with daily/monthly arrays.
pub async fn fetch() -> Result<Vec<InterfaceUsage>> {
    let out = Command::new("vnstat")
        .args(["--json"])
        .output()
        .await
        .context("failed to spawn vnstat (is it installed?)")?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::bail!("vnstat exited with error: {}", err.trim());
    }

    let json: serde_json::Value = serde_json::from_slice(&out.stdout)
        .context("failed to parse vnstat JSON")?;

    let mut interfaces = Vec::new();
    let ifaces = json.get("interfaces").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for iface in ifaces {
        let name = iface.get("name").and_then(|v| v.as_str()).unwrap_or("?").to_string();
        let traffic = iface.get("traffic");
        let total_rx = traffic.and_then(|t| t.get("total")).and_then(|t| t.get("rx")).and_then(|v| v.as_u64()).unwrap_or(0);
        let total_tx = traffic.and_then(|t| t.get("total")).and_then(|t| t.get("tx")).and_then(|v| v.as_u64()).unwrap_or(0);

        let daily = extract_entries(traffic, "day");
        let monthly = extract_entries(traffic, "month");

        interfaces.push(InterfaceUsage { name, total_rx, total_tx, daily, monthly });
    }

    Ok(interfaces)
}

fn extract_entries(traffic: Option<&serde_json::Value>, key: &str) -> Vec<UsageEntry> {
    let arr = traffic
        .and_then(|t| t.get(key))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out: Vec<UsageEntry> = arr.into_iter().filter_map(|entry| {
        let rx = entry.get("rx").and_then(|v| v.as_u64()).unwrap_or(0);
        let tx = entry.get("tx").and_then(|v| v.as_u64()).unwrap_or(0);
        let date = entry.get("date").map(|d| {
            let y = d.get("year").and_then(|v| v.as_i64()).unwrap_or(0);
            let m = d.get("month").and_then(|v| v.as_i64()).unwrap_or(0);
            let day = d.get("day").and_then(|v| v.as_i64());
            match day {
                Some(dd) => format!("{:04}-{:02}-{:02}", y, m, dd),
                None => format!("{:04}-{:02}", y, m),
            }
        }).unwrap_or_else(|| "?".into());
        Some(UsageEntry { date, rx, tx })
    }).collect();

    out.sort_by(|a, b| b.date.cmp(&a.date));
    out
}
