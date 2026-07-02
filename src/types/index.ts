// ── IAM ───────────────────────────────────────────────────────────────────────

export type Role = "Admin" | "Operator" | "Auditor" | "ReadOnly";

export interface AppUser {
  id: string;
  username: string;
  role: Role;
  mfa_secret_ref: string | null;
  mfa_enabled: boolean;
  status: "active" | "disabled";
  created_at: string;
  updated_at: string;
}

export interface CurrentUser {
  id: string;
  username: string;
  role: Role;
  mfa_enabled: boolean;
}

export type LoginResult =
  | { status: "ok"; user: CurrentUser }
  | { status: "mfa_required"; ephemeral_token: string };

export interface MfaProvisionResult {
  otpauth_url: string;
  qr_png_base64: string;
}

export interface MfaStatus {
  enabled: boolean;
  provisioned: boolean;
}

// ── Inventory ─────────────────────────────────────────────────────────────────

export type MachineType =
  | "WindowsServer"
  | "WindowsClient"
  | "Linux"
  | "EsxiVsphere"
  | "IpmiIdrac"
  | "NetworkDevice"
  | "GenericSsh"
  | "Generic";

export interface Folder {
  id: string;
  parent_id: string | null;
  name: string;
  dynamic_filter: string | null;
  created_at: string;
}

export interface Machine {
  id: string;
  name: string;
  machine_type: MachineType;
  folder_id: string | null;
  tags: string[];
  notes: string | null;
  last_connected_at: string | null;
  created_at: string;
  updated_at: string;
}

export type Protocol = "SSH" | "RDP" | "Telnet" | "VNC" | "SFTP" | "HTTP";

export interface ConnectionProfile {
  id: string;
  machine_id: string;
  label: string;
  protocol: Protocol;
  host: string;
  port: number;
  options: Record<string, unknown>;
  credential_set_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface CredentialSet {
  id: string;
  name: string;
  kind: "Password" | "SshKey" | "Totp";
  vault_ref: string;
  username: string | null;
  created_at: string;
  updated_at: string;
  expires_at: string | null;
}

export interface GenerateSshKeyResult {
  credential_set: CredentialSet;
  public_key: string;
}

// ── Sessions ──────────────────────────────────────────────────────────────────

export interface ActiveSession {
  id: string;
  protocol: Protocol;
  profileId: string;
  machineId: string;
  machineName: string;
  profileLabel: string;
}

// ── Audit ─────────────────────────────────────────────────────────────────────

export interface AuditEvent {
  id: string;
  ts: string;
  actor: string;
  action: string;
  target: string | null;
  result: "ok" | "denied" | "error";
  detail: string | null;
  hash_prev: string | null;
}

// ── Scripts ───────────────────────────────────────────────────────────────────

export type ScriptLanguage = "powershell" | "bash" | "python";

export interface Script {
  id: string;
  name: string;
  language: ScriptLanguage;
  body: string;
  parameters_json: string;
  created_at: string;
  updated_at: string;
}

export interface ScriptRun {
  id: string;
  script_id: string | null;
  machine_ids_json: string;
  started_at: string;
  finished_at: string | null;
  triggered_by: string;
}

export interface ScriptRunOutput {
  id: string;
  run_id: string;
  machine_id: string;
  stdout: string | null;
  stderr: string | null;
  exit_code: number | null;
  finished_at: string | null;
}

// ── Cert monitor ──────────────────────────────────────────────────────────────

export interface CertMonitor {
  id: string;
  host: string;
  port: number;
  label: string | null;
  last_checked_at: string | null;
  last_subject: string | null;
  last_not_after: string | null;
  last_days_remaining: number | null;
  created_at: string;
}

export interface CertInfo {
  host: string;
  port: number;
  subject: string;
  issuer: string;
  not_after: string;
  days_remaining: number;
  sans: string[];
}

// ── Monitoring ────────────────────────────────────────────────────────────────

export interface MonitorEvent {
  id: string;
  machine_id: string;
  ts: string;
  state: "up" | "down";
  latency_ms: number | null;
}

export interface MonitorRule {
  machine_id: string;
  check_interval_secs: number;
  enabled: boolean;
  notify_desktop: boolean;
  created_at: string;
}

export interface LivenessResult {
  machine_id: string;
  is_up: boolean;
  latency_ms: number | null;
  checked_at: string;
  host: string;
  port: number;
}

// ── Event log & log tail ──────────────────────────────────────────────────────

export interface EventLogEntry {
  ts: string;
  id: number;
  level: string;
  source: string;
  message: string;
}

export interface StartTailResult {
  tail_id: string;
  event_name: string;
}

// ── Sysinfo (metrics / processes / services) ──────────────────────────────────

export interface MetricsSnapshot {
  cpu_pct: number;
  mem_total_mb: number;
  mem_free_mb: number;
}

export interface ProcessInfo {
  pid: number;
  name: string;
  cpu_val: number;
  mem_mb: number;
}

export interface ServiceInfo {
  name: string;
  display_name: string;
  status: string;
  start_type: string;
}

// ── HTTP monitor ──────────────────────────────────────────────────────────────

export interface HttpMonitor {
  id: string;
  label: string;
  url: string;
  method: string;
  expected_status: number;
  match_body: string | null;
  timeout_secs: number;
  last_checked_at: string | null;
  last_status_code: number | null;
  last_latency_ms: number | null;
  last_ok: boolean | null;
  last_error: string | null;
  created_at: string;
}

export interface HttpCheckResult {
  url: string;
  status_code: number | null;
  latency_ms: number;
  ok: boolean;
  error: string | null;
}

// ── Network scanner ───────────────────────────────────────────────────────────

export interface ScanHost {
  ip: string;
  open_ports: number[];
  latency_ms: number;
}

// ── Inventory collector (hardware & software) ─────────────────────────────────

export interface DiskInfo {
  model: string | null;
  size_gb: number | null;
}

export interface HardwareSnapshot {
  hostname: string | null;
  manufacturer: string | null;
  model: string | null;
  os: string | null;
  os_version: string | null;
  cpu: string | null;
  cpu_cores: number | null;
  ram_mb: number | null;
  disks: DiskInfo[];
}

export interface SoftwareEntry {
  name: string;
  version: string | null;
  vendor: string | null;
}

export interface InventorySnapshot {
  id: string;
  machine_id: string;
  collected_at: string;
  hardware: HardwareSnapshot;
  software: SoftwareEntry[];
}

export interface SnapshotMeta {
  id: string;
  machine_id: string;
  collected_at: string;
  software_count: number;
  os: string | null;
}

export interface SoftwareChange {
  name: string;
  old_version: string | null;
  new_version: string | null;
}

export interface HardwareChange {
  field: string;
  old_value: string | null;
  new_value: string | null;
}

export interface InventoryDiff {
  software_added: SoftwareEntry[];
  software_removed: SoftwareEntry[];
  software_changed: SoftwareChange[];
  hardware_changes: HardwareChange[];
}

// ── API response wrapper ──────────────────────────────────────────────────────

export interface CmdError {
  code: string;
  message: string;
}
