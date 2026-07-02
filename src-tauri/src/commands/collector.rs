//! Hardware & software inventory collector (roadmap Feature 28).
//!
//! Collects a hardware profile + installed-software list from a machine over
//! SSH, stores it as a timestamped snapshot, and can diff two snapshots to show
//! what changed. Follows the same SSH-exec pattern as `commands/sysinfo.rs`.

use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use crate::{
    audit::{self, AuditResult},
    error::{CmdError, CmdResult},
    inventory,
    protocols::ssh::{self, SshAuth},
    vault::{self, VaultSecret},
    AppState,
};

fn require_operator(state: &AppState) -> Result<crate::iam::AuthenticatedUser, CmdError> {
    state
        .current_user
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| CmdError { code: "UNAUTHENTICATED", message: "Not logged in".into() })
        .and_then(|u| {
            if u.role.can_connect() {
                Ok(u)
            } else {
                Err(CmdError { code: "FORBIDDEN", message: "Operator or Admin required".into() })
            }
        })
}

struct SshCreds {
    host: String,
    port: u16,
    username: String,
    auth: SshAuth,
}

fn resolve_ssh_creds(state: &AppState, machine_id: &str) -> Result<SshCreds, CmdError> {
    let conn = state.db.lock().unwrap();
    let profiles = inventory::list_profiles(&conn, machine_id).map_err(CmdError::from)?;
    let profile = profiles
        .into_iter()
        .find(|p| p.protocol == "SSH" || p.protocol == "SFTP")
        .ok_or_else(|| CmdError {
            code: "NO_SSH_PROFILE",
            message: format!("No SSH profile found for machine {machine_id}"),
        })?;
    let cred_id = profile.credential_set_id.as_ref().ok_or_else(|| CmdError {
        code: "NO_CREDENTIAL",
        message: "SSH profile has no credential set".into(),
    })?;
    let cred_sets = inventory::list_credential_sets(&conn).map_err(CmdError::from)?;
    let cred_meta = cred_sets
        .into_iter()
        .find(|s| &s.id == cred_id)
        .ok_or_else(|| CmdError { code: "CRED_NOT_FOUND", message: "Credential not found".into() })?;
    let secret = vault::retrieve(&cred_meta.vault_ref).map_err(CmdError::from)?;
    let (username, auth) = match secret {
        VaultSecret::Password { username, password } => (username, SshAuth::Password(password)),
        VaultSecret::SshKey { username, private_key, passphrase } => {
            (username, SshAuth::PublicKey { private_key_pem: private_key, passphrase })
        }
        VaultSecret::Totp { .. } => {
            return Err(CmdError {
                code: "INVALID_CREDENTIAL",
                message: "TOTP secrets cannot be used as SSH credentials".into(),
            })
        }
    };
    Ok(SshCreds { host: profile.host, port: profile.port, username, auth })
}

// ── Types ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiskInfo {
    pub model: Option<String>,
    pub size_gb: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HardwareSnapshot {
    pub hostname: Option<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub os: Option<String>,
    pub os_version: Option<String>,
    pub cpu: Option<String>,
    pub cpu_cores: Option<u32>,
    pub ram_mb: Option<u64>,
    #[serde(default)]
    pub disks: Vec<DiskInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoftwareEntry {
    pub name: String,
    pub version: Option<String>,
    pub vendor: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CollectedInventory {
    hardware: HardwareSnapshot,
    #[serde(default)]
    software: Vec<SoftwareEntry>,
}

#[derive(Debug, Serialize)]
pub struct InventorySnapshot {
    pub id: String,
    pub machine_id: String,
    pub collected_at: String,
    pub hardware: HardwareSnapshot,
    pub software: Vec<SoftwareEntry>,
}

// ── Remote collection scripts ─────────────────────────────────────────────────

// PowerShell (piped via stdin). Reads installed software from the registry
// uninstall keys (fast + side-effect free, unlike Win32_Product).
const WIN_COLLECT_PS: &str = r#"
$cs = Get-CimInstance Win32_ComputerSystem
$os = Get-CimInstance Win32_OperatingSystem
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$hw = [ordered]@{
  hostname     = $cs.Name
  manufacturer = $cs.Manufacturer
  model        = $cs.Model
  os           = $os.Caption
  os_version   = $os.Version
  cpu          = if ($cpu) { $cpu.Name } else { $null }
  cpu_cores    = [int]$cs.NumberOfLogicalProcessors
  ram_mb       = [long][math]::Round($cs.TotalPhysicalMemory / 1MB)
  disks        = @(Get-CimInstance Win32_DiskDrive | ForEach-Object {
    [ordered]@{ model = $_.Model; size_gb = [double][math]::Round($_.Size / 1GB, 1) }
  })
}
$keys = @(
  'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
  'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
$sw = @(Get-ItemProperty $keys -ErrorAction SilentlyContinue |
  Where-Object { $_.DisplayName } |
  Select-Object @{N='name';E={$_.DisplayName}},
                @{N='version';E={$_.DisplayVersion}},
                @{N='vendor';E={$_.Publisher}} |
  Sort-Object name -Unique)
[ordered]@{ hardware = $hw; software = $sw } | ConvertTo-Json -Depth 6 -Compress
"#;

// Linux: single python3 program that shells out to standard tools.
const LIN_COLLECT_CMD: &str = concat!(
    r#"python3 -c "#,
    r#"import json,os,subprocess,re",
    "def sh(c):",
    " try:return subprocess.check_output(c,shell=True,text=True,stderr=subprocess.DEVNULL)",
    " except Exception:return ''",
    "osr={}",
    "for l in sh('cat /etc/os-release').splitlines():",
    " if '=' in l:k,v=l.split('=',1);osr[k]=v.strip('\"')",
    "cpu=None;cores=0",
    "for l in sh('cat /proc/cpuinfo').splitlines():",
    " if l.startswith('model name'):cpu=cpu or l.split(':',1)[1].strip()",
    " if l.startswith('processor'):cores+=1",
    "mem=0",
    "for l in sh('cat /proc/meminfo').splitlines():",
    " if l.startswith('MemTotal'):mem=int(l.split()[1])//1024",
    "disks=[]",
    "try:",
    " lb=json.loads(sh('lsblk -b -d -o NAME,MODEL,SIZE -J') or '{}')",
    " for d in lb.get('blockdevices',[]):disks.append({'model':(d.get('model') or d.get('name')),'size_gb':round(int(d.get('size',0))/1e9,1)})",
    "except Exception:pass",
    "hw={'hostname':sh('hostname').strip() or None,'manufacturer':sh('cat /sys/class/dmi/id/sys_vendor').strip() or None,'model':sh('cat /sys/class/dmi/id/product_name').strip() or None,'os':osr.get('PRETTY_NAME') or osr.get('NAME'),'os_version':osr.get('VERSION_ID'),'cpu':cpu,'cpu_cores':cores,'ram_mb':mem,'disks':disks}",
    "sw=[]",
    "dpkg=sh(\"dpkg-query -W -f='${Package}\\t${Version}\\t${Maintainer}\\n'\")",
    "if dpkg.strip():",
    " for l in dpkg.splitlines():",
    "  p=l.split('\\t');",
    "  if p and p[0]:sw.append({'name':p[0],'version':p[1] if len(p)>1 else None,'vendor':p[2] if len(p)>2 else None})",
    "else:",
    " rpm=sh(\"rpm -qa --qf '%{NAME}\\t%{VERSION}-%{RELEASE}\\t%{VENDOR}\\n'\")",
    " for l in rpm.splitlines():",
    "  p=l.split('\\t');",
    "  if p and p[0]:sw.append({'name':p[0],'version':p[1] if len(p)>1 else None,'vendor':p[2] if len(p)>2 else None})",
    "sw=sorted(sw,key=lambda x:x['name'].lower())",
    "print(json.dumps({'hardware':hw,'software':sw}))",
    r#"""#
);

// ── DB helpers ────────────────────────────────────────────────────────────────

fn store_snapshot(
    conn: &Connection,
    machine_id: &str,
    collected: &CollectedInventory,
) -> Result<InventorySnapshot, CmdError> {
    let id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let hw_json = serde_json::to_string(&collected.hardware)
        .map_err(|e| CmdError { code: "SERIALIZE", message: e.to_string() })?;
    let sw_json = serde_json::to_string(&collected.software)
        .map_err(|e| CmdError { code: "SERIALIZE", message: e.to_string() })?;
    conn.execute(
        "INSERT INTO inventory_snapshots(id,machine_id,collected_at,hardware_json,software_json)
         VALUES(?1,?2,?3,?4,?5)",
        params![id, machine_id, now, hw_json, sw_json],
    )
    .map_err(|e| CmdError { code: "DB_ERROR", message: e.to_string() })?;

    Ok(InventorySnapshot {
        id,
        machine_id: machine_id.to_string(),
        collected_at: now,
        hardware: collected.hardware.clone(),
        software: collected.software.clone(),
    })
}

fn load_snapshot(conn: &Connection, snapshot_id: &str) -> Result<InventorySnapshot, CmdError> {
    conn.query_row(
        "SELECT id,machine_id,collected_at,hardware_json,software_json
         FROM inventory_snapshots WHERE id=?1",
        params![snapshot_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        },
    )
    .map_err(|_| CmdError { code: "NOT_FOUND", message: "Snapshot not found".into() })
    .map(|(id, machine_id, collected_at, hw, sw)| InventorySnapshot {
        id,
        machine_id,
        collected_at,
        hardware: serde_json::from_str(&hw).unwrap_or_default(),
        software: serde_json::from_str(&sw).unwrap_or_default(),
    })
}

// ── Commands ──────────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn cmd_collect_inventory(
    state: State<'_, AppState>,
    machine_id: String,
    platform: String,
) -> CmdResult<InventorySnapshot> {
    let actor = require_operator(&state)?;
    let creds = resolve_ssh_creds(&state, &machine_id)?;

    let (command, stdin): (&str, Option<Vec<u8>>) = if platform == "windows" {
        ("powershell.exe -NonInteractive -", Some(WIN_COLLECT_PS.as_bytes().to_vec()))
    } else {
        (LIN_COLLECT_CMD, None)
    };

    let (stdout, stderr, exit) = ssh::run_command(
        &creds.host,
        creds.port,
        &creds.username,
        creds.auth,
        command,
        stdin.as_deref(),
        None,
        None,
    )
    .await
    .map_err(|e| CmdError { code: "SSH_EXEC", message: e.to_string() })?;

    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err(CmdError {
            code: "COLLECT_FAILED",
            message: format!(
                "Collector returned no data (exit {exit}): {}",
                stderr.trim()
            ),
        });
    }

    let collected: CollectedInventory = serde_json::from_str(trimmed).map_err(|e| CmdError {
        code: "PARSE",
        message: format!("{e}: {}", &trimmed[..trimmed.len().min(400)]),
    })?;

    let snapshot = {
        let conn = state.db.lock().unwrap();
        let snap = store_snapshot(&conn, &machine_id, &collected)?;
        audit::log(
            &conn,
            &actor.username,
            "INV_COLLECT_SNAPSHOT",
            Some(&machine_id),
            AuditResult::Ok,
            Some(&format!("{} packages", collected.software.len())),
        )
        .ok();
        snap
    };

    Ok(snapshot)
}

#[derive(Debug, Serialize)]
pub struct SnapshotMeta {
    pub id: String,
    pub machine_id: String,
    pub collected_at: String,
    pub software_count: usize,
    pub os: Option<String>,
}

#[tauri::command]
pub fn cmd_list_inventory_snapshots(
    state: State<'_, AppState>,
    machine_id: String,
) -> CmdResult<Vec<SnapshotMeta>> {
    require_operator(&state)?;
    let conn = state.db.lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT id,machine_id,collected_at,hardware_json,software_json
             FROM inventory_snapshots WHERE machine_id=?1 ORDER BY collected_at DESC LIMIT 50",
        )
        .map_err(|e| CmdError { code: "DB_ERROR", message: e.to_string() })?;
    let rows = stmt
        .query_map(params![machine_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .map_err(|e| CmdError { code: "DB_ERROR", message: e.to_string() })?;

    let metas = rows
        .filter_map(|r| r.ok())
        .map(|(id, machine_id, collected_at, hw, sw)| {
            let hardware: HardwareSnapshot = serde_json::from_str(&hw).unwrap_or_default();
            let software: Vec<SoftwareEntry> = serde_json::from_str(&sw).unwrap_or_default();
            SnapshotMeta {
                id,
                machine_id,
                collected_at,
                software_count: software.len(),
                os: hardware.os,
            }
        })
        .collect();
    Ok(metas)
}

#[tauri::command]
pub fn cmd_get_inventory_snapshot(
    state: State<'_, AppState>,
    snapshot_id: String,
) -> CmdResult<InventorySnapshot> {
    require_operator(&state)?;
    let conn = state.db.lock().unwrap();
    load_snapshot(&conn, &snapshot_id)
}

#[tauri::command]
pub fn cmd_delete_inventory_snapshot(
    state: State<'_, AppState>,
    snapshot_id: String,
) -> CmdResult<()> {
    require_operator(&state)?;
    let conn = state.db.lock().unwrap();
    conn.execute("DELETE FROM inventory_snapshots WHERE id=?1", params![snapshot_id])
        .map_err(|e| CmdError { code: "DB_ERROR", message: e.to_string() })?;
    Ok(())
}

// ── Diff ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct SoftwareChange {
    pub name: String,
    pub old_version: Option<String>,
    pub new_version: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct HardwareChange {
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct InventoryDiff {
    pub software_added: Vec<SoftwareEntry>,
    pub software_removed: Vec<SoftwareEntry>,
    pub software_changed: Vec<SoftwareChange>,
    pub hardware_changes: Vec<HardwareChange>,
}

fn push_hw_change(
    changes: &mut Vec<HardwareChange>,
    field: &str,
    old: Option<String>,
    new: Option<String>,
) {
    if old != new {
        changes.push(HardwareChange {
            field: field.to_string(),
            old_value: old,
            new_value: new,
        });
    }
}

/// Diff two snapshots. `from_id` is the older/baseline; `to_id` is the newer.
#[tauri::command]
pub fn cmd_diff_inventory_snapshots(
    state: State<'_, AppState>,
    from_id: String,
    to_id: String,
) -> CmdResult<InventoryDiff> {
    require_operator(&state)?;
    let conn = state.db.lock().unwrap();
    let from = load_snapshot(&conn, &from_id)?;
    let to = load_snapshot(&conn, &to_id)?;
    drop(conn);

    use std::collections::HashMap;
    let from_map: HashMap<&str, &SoftwareEntry> =
        from.software.iter().map(|s| (s.name.as_str(), s)).collect();
    let to_map: HashMap<&str, &SoftwareEntry> =
        to.software.iter().map(|s| (s.name.as_str(), s)).collect();

    let mut software_added = Vec::new();
    let mut software_changed = Vec::new();
    for s in &to.software {
        match from_map.get(s.name.as_str()) {
            None => software_added.push(s.clone()),
            Some(prev) if prev.version != s.version => software_changed.push(SoftwareChange {
                name: s.name.clone(),
                old_version: prev.version.clone(),
                new_version: s.version.clone(),
            }),
            _ => {}
        }
    }
    let software_removed: Vec<SoftwareEntry> = from
        .software
        .iter()
        .filter(|s| !to_map.contains_key(s.name.as_str()))
        .cloned()
        .collect();

    let mut hardware_changes = Vec::new();
    let (a, b) = (&from.hardware, &to.hardware);
    push_hw_change(&mut hardware_changes, "os", a.os.clone(), b.os.clone());
    push_hw_change(
        &mut hardware_changes,
        "os_version",
        a.os_version.clone(),
        b.os_version.clone(),
    );
    push_hw_change(&mut hardware_changes, "cpu", a.cpu.clone(), b.cpu.clone());
    push_hw_change(
        &mut hardware_changes,
        "cpu_cores",
        a.cpu_cores.map(|v| v.to_string()),
        b.cpu_cores.map(|v| v.to_string()),
    );
    push_hw_change(
        &mut hardware_changes,
        "ram_mb",
        a.ram_mb.map(|v| v.to_string()),
        b.ram_mb.map(|v| v.to_string()),
    );
    push_hw_change(&mut hardware_changes, "model", a.model.clone(), b.model.clone());

    Ok(InventoryDiff {
        software_added,
        software_removed,
        software_changed,
        hardware_changes,
    })
}
