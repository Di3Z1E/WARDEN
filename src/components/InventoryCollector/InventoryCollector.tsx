import { useCallback, useEffect, useMemo, useState } from "react";
import {
  HardDrive, Loader2, RefreshCw, Trash2, X, Search, GitCompare, Package, Cpu,
} from "lucide-react";
import clsx from "clsx";
import {
  collectInventory,
  deleteInventorySnapshot,
  diffInventorySnapshots,
  getInventorySnapshot,
  listInventorySnapshots,
} from "../../lib/tauri";
import { useInventoryStore } from "../../store";
import type {
  InventoryDiff,
  InventorySnapshot,
  Machine,
  SnapshotMeta,
} from "../../types";

interface Props { onClose: () => void }

function platformOf(m: Machine): string {
  return m.machine_type === "WindowsServer" || m.machine_type === "WindowsClient"
    ? "windows"
    : "linux";
}

function fmtDate(iso: string): string {
  const d = new Date(iso);
  return isNaN(d.getTime()) ? iso : d.toLocaleString();
}

export default function InventoryCollector({ onClose }: Props) {
  const { machines } = useInventoryStore();
  const [machineId, setMachineId] = useState<string>(machines[0]?.id ?? "");
  const [snapshots, setSnapshots] = useState<SnapshotMeta[]>([]);
  const [selected, setSelected] = useState<InventorySnapshot | null>(null);
  const [collecting, setCollecting] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [search, setSearch] = useState("");

  // Diff state
  const [diffFrom, setDiffFrom] = useState<string>("");
  const [diffTo, setDiffTo] = useState<string>("");
  const [diff, setDiff] = useState<InventoryDiff | null>(null);
  const [diffBusy, setDiffBusy] = useState(false);

  const machine = machines.find((m) => m.id === machineId) ?? null;

  const loadSnapshots = useCallback(async (mid: string) => {
    if (!mid) { setSnapshots([]); return; }
    setLoading(true);
    setError(null);
    try {
      const list = await listInventorySnapshots(mid);
      setSnapshots(list);
      if (list.length > 0) {
        const snap = await getInventorySnapshot(list[0].id);
        setSelected(snap);
        setDiffTo(list[0].id);
        setDiffFrom(list[1]?.id ?? "");
      } else {
        setSelected(null);
      }
    } catch (err: unknown) {
      setError((err as { message?: string })?.message ?? "Failed to load snapshots");
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    setSelected(null);
    setDiff(null);
    loadSnapshots(machineId);
  }, [machineId, loadSnapshots]);

  async function handleCollect() {
    if (!machine) return;
    setCollecting(true);
    setError(null);
    try {
      const snap = await collectInventory(machine.id, platformOf(machine));
      setSelected(snap);
      await loadSnapshots(machine.id);
    } catch (err: unknown) {
      setError((err as { message?: string })?.message ?? "Collection failed");
    } finally {
      setCollecting(false);
    }
  }

  async function handleSelectSnapshot(id: string) {
    setError(null);
    try {
      const snap = await getInventorySnapshot(id);
      setSelected(snap);
    } catch (err: unknown) {
      setError((err as { message?: string })?.message ?? "Failed to load snapshot");
    }
  }

  async function handleDelete(id: string) {
    try {
      await deleteInventorySnapshot(id);
      await loadSnapshots(machineId);
    } catch (err: unknown) {
      setError((err as { message?: string })?.message ?? "Delete failed");
    }
  }

  async function handleDiff() {
    if (!diffFrom || !diffTo || diffFrom === diffTo) {
      setError("Pick two different snapshots to compare");
      return;
    }
    setDiffBusy(true);
    setError(null);
    try {
      const d = await diffInventorySnapshots(diffFrom, diffTo);
      setDiff(d);
    } catch (err: unknown) {
      setError((err as { message?: string })?.message ?? "Diff failed");
    } finally {
      setDiffBusy(false);
    }
  }

  const filteredSoftware = useMemo(() => {
    if (!selected) return [];
    const q = search.trim().toLowerCase();
    if (!q) return selected.software;
    return selected.software.filter(
      (s) =>
        s.name.toLowerCase().includes(q) ||
        (s.vendor ?? "").toLowerCase().includes(q)
    );
  }, [selected, search]);

  const hw = selected?.hardware;

  return (
    <div className="fixed inset-0 bg-black/60 flex items-center justify-center z-50" onClick={onClose}>
      <div
        className="w-[900px] max-h-[88vh] flex flex-col bg-surface-800 rounded-xl border border-surface-600 shadow-2xl"
        onClick={(e) => e.stopPropagation()}
      >
        {/* Header */}
        <div className="flex items-center justify-between px-5 py-4 border-b border-surface-600 flex-shrink-0">
          <div className="flex items-center gap-2">
            <HardDrive className="w-4 h-4 text-accent" />
            <h2 className="text-sm font-semibold text-gray-100">Hardware &amp; Software Inventory</h2>
          </div>
          <button onClick={onClose} className="text-muted hover:text-gray-200 transition-colors">
            <X className="w-4 h-4" />
          </button>
        </div>

        {/* Controls */}
        <div className="px-5 py-3 border-b border-surface-600 flex items-end gap-3 flex-shrink-0">
          <div className="flex-1">
            <label className="text-xs text-muted block mb-1">Machine</label>
            <select
              value={machineId}
              onChange={(e) => setMachineId(e.target.value)}
              className="w-full bg-surface-700 border border-surface-500 rounded-md px-3 py-2 text-sm text-gray-100 focus:outline-none focus:border-accent"
            >
              {machines.length === 0 && <option value="">No machines in inventory</option>}
              {machines.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name} ({m.machine_type})
                </option>
              ))}
            </select>
          </div>
          <button
            onClick={handleCollect}
            disabled={!machine || collecting}
            className="flex items-center gap-2 px-4 py-2 rounded-lg bg-accent hover:bg-blue-500 disabled:opacity-40 disabled:cursor-not-allowed text-white text-xs font-medium transition-colors"
          >
            {collecting ? <Loader2 className="w-4 h-4 animate-spin" /> : <RefreshCw className="w-4 h-4" />}
            {collecting ? "Collecting…" : "Collect Now"}
          </button>
        </div>

        {error && (
          <div className="mx-5 mt-3 text-xs text-red-400 bg-red-900/20 border border-red-900/40 rounded-lg px-3 py-2">
            {error}
          </div>
        )}

        {/* Body */}
        <div className="flex-1 flex min-h-0">
          {/* Snapshot list */}
          <div className="w-56 border-r border-surface-600 flex flex-col flex-shrink-0">
            <div className="px-3 py-2 text-[10px] uppercase tracking-widest text-muted border-b border-surface-700">
              Snapshots
            </div>
            <div className="flex-1 overflow-y-auto">
              {loading && (
                <div className="flex items-center justify-center py-6 text-muted">
                  <Loader2 className="w-4 h-4 animate-spin" />
                </div>
              )}
              {!loading && snapshots.length === 0 && (
                <p className="text-xs text-muted px-3 py-4">No snapshots yet. Click “Collect Now”.</p>
              )}
              {snapshots.map((s) => (
                <div
                  key={s.id}
                  className={clsx(
                    "group flex items-center gap-2 px-3 py-2 text-xs cursor-pointer border-b border-surface-700/50 hover:bg-surface-700",
                    selected?.id === s.id && "bg-surface-700"
                  )}
                  onClick={() => handleSelectSnapshot(s.id)}
                >
                  <div className="flex-1 min-w-0">
                    <div className="text-gray-200 truncate">{fmtDate(s.collected_at)}</div>
                    <div className="text-muted">{s.software_count} packages</div>
                  </div>
                  <button
                    onClick={(e) => { e.stopPropagation(); handleDelete(s.id); }}
                    className="opacity-0 group-hover:opacity-100 text-muted hover:text-red-400 transition-all"
                    title="Delete snapshot"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                </div>
              ))}
            </div>

            {/* Diff picker */}
            {snapshots.length >= 2 && (
              <div className="border-t border-surface-600 p-2 space-y-1.5">
                <div className="text-[10px] uppercase tracking-widest text-muted flex items-center gap-1">
                  <GitCompare className="w-3 h-3" /> Compare
                </div>
                <select value={diffFrom} onChange={(e) => setDiffFrom(e.target.value)}
                  className="w-full bg-surface-700 border border-surface-500 rounded px-2 py-1 text-[11px] text-gray-200">
                  <option value="">Baseline…</option>
                  {snapshots.map((s) => <option key={s.id} value={s.id}>{fmtDate(s.collected_at)}</option>)}
                </select>
                <select value={diffTo} onChange={(e) => setDiffTo(e.target.value)}
                  className="w-full bg-surface-700 border border-surface-500 rounded px-2 py-1 text-[11px] text-gray-200">
                  <option value="">Newer…</option>
                  {snapshots.map((s) => <option key={s.id} value={s.id}>{fmtDate(s.collected_at)}</option>)}
                </select>
                <button
                  onClick={handleDiff}
                  disabled={diffBusy}
                  className="w-full flex items-center justify-center gap-1.5 px-2 py-1 rounded bg-surface-600 hover:bg-surface-500 text-gray-200 text-[11px] transition-colors"
                >
                  {diffBusy ? <Loader2 className="w-3 h-3 animate-spin" /> : <GitCompare className="w-3 h-3" />}
                  Diff
                </button>
              </div>
            )}
          </div>

          {/* Detail / diff */}
          <div className="flex-1 overflow-y-auto min-w-0">
            {diff ? (
              <DiffView diff={diff} onBack={() => setDiff(null)} />
            ) : !selected ? (
              <div className="flex items-center justify-center h-full text-muted text-sm">
                {machine ? "No snapshot selected." : "Add a machine to collect inventory."}
              </div>
            ) : (
              <div className="p-4 space-y-4">
                {/* Hardware */}
                <div>
                  <div className="flex items-center gap-1.5 text-xs font-semibold text-gray-200 mb-2">
                    <Cpu className="w-3.5 h-3.5 text-accent" /> Hardware
                  </div>
                  <div className="grid grid-cols-2 gap-x-6 gap-y-1 text-xs">
                    <Field label="Hostname" value={hw?.hostname} />
                    <Field label="OS" value={hw?.os} />
                    <Field label="Manufacturer" value={hw?.manufacturer} />
                    <Field label="OS version" value={hw?.os_version} />
                    <Field label="Model" value={hw?.model} />
                    <Field label="CPU" value={hw?.cpu} />
                    <Field label="CPU cores" value={hw?.cpu_cores?.toString()} />
                    <Field label="RAM" value={hw?.ram_mb ? `${(hw.ram_mb / 1024).toFixed(1)} GB` : null} />
                  </div>
                  {hw?.disks && hw.disks.length > 0 && (
                    <div className="mt-2 text-xs">
                      <span className="text-muted">Disks: </span>
                      {hw.disks.map((d, i) => (
                        <span key={i} className="text-gray-300">
                          {d.model ?? "disk"}{d.size_gb ? ` (${d.size_gb} GB)` : ""}{i < hw.disks.length - 1 ? ", " : ""}
                        </span>
                      ))}
                    </div>
                  )}
                </div>

                {/* Software */}
                <div>
                  <div className="flex items-center justify-between mb-2">
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-gray-200">
                      <Package className="w-3.5 h-3.5 text-accent" /> Software
                      <span className="text-muted font-normal">({selected.software.length})</span>
                    </div>
                    <div className="relative">
                      <Search className="w-3 h-3 text-muted absolute left-2 top-1/2 -translate-y-1/2" />
                      <input
                        value={search}
                        onChange={(e) => setSearch(e.target.value)}
                        placeholder="Filter…"
                        className="bg-surface-700 border border-surface-500 rounded pl-7 pr-2 py-1 text-xs text-gray-100 focus:outline-none focus:border-accent w-40"
                      />
                    </div>
                  </div>
                  <div className="border border-surface-700 rounded-lg overflow-hidden">
                    <table className="w-full text-xs">
                      <thead className="bg-surface-700/60 text-muted">
                        <tr>
                          <th className="text-left font-medium px-3 py-1.5">Name</th>
                          <th className="text-left font-medium px-3 py-1.5 w-32">Version</th>
                          <th className="text-left font-medium px-3 py-1.5 w-40">Vendor</th>
                        </tr>
                      </thead>
                      <tbody>
                        {filteredSoftware.map((s, i) => (
                          <tr key={i} className="border-t border-surface-700/50">
                            <td className="px-3 py-1 text-gray-200 truncate max-w-0">{s.name}</td>
                            <td className="px-3 py-1 text-muted font-mono">{s.version ?? "—"}</td>
                            <td className="px-3 py-1 text-muted truncate">{s.vendor ?? "—"}</td>
                          </tr>
                        ))}
                        {filteredSoftware.length === 0 && (
                          <tr><td colSpan={3} className="px-3 py-4 text-center text-muted">No matching packages</td></tr>
                        )}
                      </tbody>
                    </table>
                  </div>
                </div>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function Field({ label, value }: { label: string; value?: string | null }) {
  return (
    <div className="flex justify-between gap-2 border-b border-surface-700/40 py-0.5">
      <span className="text-muted">{label}</span>
      <span className="text-gray-200 text-right truncate">{value || "—"}</span>
    </div>
  );
}

function DiffView({ diff, onBack }: { diff: InventoryDiff; onBack: () => void }) {
  const empty =
    diff.software_added.length === 0 &&
    diff.software_removed.length === 0 &&
    diff.software_changed.length === 0 &&
    diff.hardware_changes.length === 0;

  return (
    <div className="p-4 space-y-4">
      <button onClick={onBack} className="text-xs text-accent hover:underline">← Back to snapshot</button>

      {empty && <p className="text-sm text-muted">No differences between the two snapshots.</p>}

      {diff.hardware_changes.length > 0 && (
        <Section title={`Hardware changes (${diff.hardware_changes.length})`}>
          {diff.hardware_changes.map((c, i) => (
            <div key={i} className="text-xs flex gap-2 py-0.5">
              <span className="text-muted w-24">{c.field}</span>
              <span className="text-red-400 line-through">{c.old_value ?? "—"}</span>
              <span className="text-muted">→</span>
              <span className="text-green-400">{c.new_value ?? "—"}</span>
            </div>
          ))}
        </Section>
      )}

      {diff.software_added.length > 0 && (
        <Section title={`Installed (${diff.software_added.length})`}>
          {diff.software_added.map((s, i) => (
            <div key={i} className="text-xs text-green-400 py-0.5">+ {s.name} <span className="text-muted font-mono">{s.version ?? ""}</span></div>
          ))}
        </Section>
      )}

      {diff.software_removed.length > 0 && (
        <Section title={`Removed (${diff.software_removed.length})`}>
          {diff.software_removed.map((s, i) => (
            <div key={i} className="text-xs text-red-400 py-0.5">− {s.name} <span className="text-muted font-mono">{s.version ?? ""}</span></div>
          ))}
        </Section>
      )}

      {diff.software_changed.length > 0 && (
        <Section title={`Updated (${diff.software_changed.length})`}>
          {diff.software_changed.map((c, i) => (
            <div key={i} className="text-xs py-0.5">
              <span className="text-gray-200">{c.name}</span>{" "}
              <span className="text-red-400 font-mono line-through">{c.old_version ?? "—"}</span>{" "}
              <span className="text-muted">→</span>{" "}
              <span className="text-green-400 font-mono">{c.new_version ?? "—"}</span>
            </div>
          ))}
        </Section>
      )}
    </div>
  );
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div>
      <div className="text-[10px] uppercase tracking-widest text-muted mb-1.5">{title}</div>
      <div className="border border-surface-700 rounded-lg p-2 bg-surface-900/30">{children}</div>
    </div>
  );
}
