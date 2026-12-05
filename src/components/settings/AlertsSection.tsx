import { useState } from "react";
import { Bell, Pencil, Plus, Trash2 } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Separator } from "@/components/ui/separator";
import {
  type CapFormValues,
  type RateRuleFormValues,
  type RateUnit,
  type SizeUnit,
  type ValidationErrors,
  bytesPerSecToRateInput,
  bytesToSizeInput,
  formatCapPreview,
  validateCapForm,
  validateRateRuleForm,
} from "@/lib/alertsValidation";
import { formatBytes, formatRate } from "@/lib/format";
import { useAlertsStore } from "@/store/alertsStore";
import { useSettingsStore } from "@/store/settingsStore";
import type { AlertRule } from "@/types/generated/AlertRule";
import type { CapPeriod } from "@/types/generated/CapPeriod";
import type { DataCap } from "@/types/generated/DataCap";
import type { TrafficDirection } from "@/types/generated/TrafficDirection";
import type { WeekStart } from "@/types/generated/WeekStart";

const MAX_CAPS = 20;
const MAX_RULES = 20;

const PERIOD_LABELS: Record<CapPeriod, string> = {
  daily: "Daily",
  weekly: "Weekly",
  monthly: "Monthly",
  billingCycle: "Billing cycle",
};

const DIRECTION_LABELS: Record<TrafficDirection, string> = {
  total: "Total (down + up)",
  download: "Download",
  upload: "Upload",
};

function createEmptyCapForm(index: number): CapFormValues {
  return {
    id: `cap-${Date.now()}-${index}`,
    name: "",
    enabled: true,
    scopeKind: "total",
    scopeTarget: "",
    direction: "total",
    period: "monthly",
    limitValue: "50",
    limitUnit: "GB",
    thresholdsText: "80, 100",
  };
}

function capToForm(cap: DataCap): CapFormValues {
  const { value, unit } = bytesToSizeInput(cap.limitBytes);
  return {
    id: cap.id,
    name: cap.name,
    enabled: cap.enabled,
    scopeKind: cap.scope.kind,
    scopeTarget: cap.scope.kind === "total" ? "" : cap.scope.target,
    direction: cap.direction,
    period: cap.period,
    limitValue: value,
    limitUnit: unit,
    thresholdsText: cap.thresholdsPercent.join(", "),
  };
}

function createEmptyRuleForm(index: number): RateRuleFormValues {
  return {
    id: `rule-${Date.now()}-${index}`,
    name: "",
    enabled: true,
    scopeKind: "total",
    scopeTarget: "",
    direction: "download",
    thresholdValue: "10",
    thresholdUnit: "MB/s",
    durationSecs: "10",
    cooldownSecs: "300",
  };
}

function ruleToForm(rule: AlertRule): RateRuleFormValues {
  const { value, unit } = bytesPerSecToRateInput(rule.thresholdBytesPerSec);
  return {
    id: rule.id,
    name: rule.name,
    enabled: rule.enabled,
    scopeKind: rule.scope.kind,
    scopeTarget: rule.scope.kind === "total" ? "" : rule.scope.target,
    direction: rule.direction,
    thresholdValue: value,
    thresholdUnit: unit,
    durationSecs: String(rule.durationSecs),
    cooldownSecs: String(rule.cooldownSecs),
  };
}

function describeCapScope(cap: DataCap): string {
  if (cap.scope.kind === "total") return "All interfaces";
  if (cap.scope.kind === "interface") return `Interface: ${cap.scope.target}`;
  return `App: ${cap.scope.target}`;
}

function describeRuleScope(rule: AlertRule): string {
  return rule.scope.kind === "total"
    ? "Host total"
    : `App: ${rule.scope.target}`;
}

/** Settings > Alerts section for managing data caps, billing cycle preferences, and rate alert rules. */
export function AlertsSection() {
  const { settings, updating, updateSettings } = useSettingsStore(
    useShallow((state) => ({
      settings: state.settings,
      updating: state.updating,
      updateSettings: state.updateSettings,
    })),
  );
  const capStatuses = useAlertsStore((state) => state.capStatuses);

  const [capForm, setCapForm] = useState<CapFormValues | null>(null);
  const [editingCapId, setEditingCapId] = useState<string | null>(null);
  const [capErrors, setCapErrors] = useState<
    ValidationErrors<"name" | "scopeTarget" | "limitValue" | "thresholdsText">
  >({});

  const [ruleForm, setRuleForm] = useState<RateRuleFormValues | null>(null);
  const [editingRuleId, setEditingRuleId] = useState<string | null>(null);
  const [ruleErrors, setRuleErrors] = useState<
    ValidationErrors<
      | "name"
      | "scopeTarget"
      | "thresholdValue"
      | "durationSecs"
      | "cooldownSecs"
    >
  >({});

  const statusByCapId = new Map(capStatuses.map((s) => [s.capId, s]));

  function handlePatch(patch: Parameters<typeof updateSettings>[0]) {
    void updateSettings(patch).catch(() => {});
  }

  function saveCapForm() {
    if (!capForm) return;
    const { cap, errors } = validateCapForm(capForm);
    if (!cap) {
      setCapErrors(errors);
      return;
    }

    const nextCaps = editingCapId
      ? settings.dataCaps.map((c) => (c.id === editingCapId ? cap : c))
      : [...settings.dataCaps, cap];

    handlePatch({ dataCaps: nextCaps });
    setCapForm(null);
    setEditingCapId(null);
    setCapErrors({});
  }

  function deleteCap(id: string) {
    handlePatch({ dataCaps: settings.dataCaps.filter((c) => c.id !== id) });
    if (editingCapId === id) {
      setCapForm(null);
      setEditingCapId(null);
    }
  }

  function toggleCapEnabled(cap: DataCap) {
    handlePatch({
      dataCaps: settings.dataCaps.map((c) =>
        c.id === cap.id ? { ...c, enabled: !c.enabled } : c,
      ),
    });
  }

  function saveRuleForm() {
    if (!ruleForm) return;
    const { rule, errors } = validateRateRuleForm(ruleForm);
    if (!rule) {
      setRuleErrors(errors);
      return;
    }

    const nextRules = editingRuleId
      ? settings.alertRules.map((r) => (r.id === editingRuleId ? rule : r))
      : [...settings.alertRules, rule];

    handlePatch({ alertRules: nextRules });
    setRuleForm(null);
    setEditingRuleId(null);
    setRuleErrors({});
  }

  function deleteRule(id: string) {
    handlePatch({
      alertRules: settings.alertRules.filter((r) => r.id !== id),
    });
    if (editingRuleId === id) {
      setRuleForm(null);
      setEditingRuleId(null);
    }
  }

  function toggleRuleEnabled(rule: AlertRule) {
    handlePatch({
      alertRules: settings.alertRules.map((r) =>
        r.id === rule.id ? { ...r, enabled: !r.enabled } : r,
      ),
    });
  }

  return (
    <Card>
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          <Bell aria-hidden="true" className="size-4" />
          Alerts &amp; Data Caps
        </CardTitle>
        <CardDescription>
          Configure monthly or billing-cycle bandwidth caps, sustained rate
          alerts, and desktop notifications.
        </CardDescription>
      </CardHeader>

      <CardContent className="space-y-6">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
          <div className="space-y-1.5">
            <label
              htmlFor="alerts-week-start"
              className="text-xs font-medium text-foreground"
            >
              Week starts on
            </label>
            <Select
              value={settings.weekStart}
              disabled={updating}
              onValueChange={(value) =>
                handlePatch({ weekStart: value as WeekStart })
              }
            >
              <SelectTrigger
                id="alerts-week-start"
                aria-label="Week starts on"
                className="w-full bg-background"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="monday">Monday</SelectItem>
                <SelectItem value="sunday">Sunday</SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div className="space-y-1.5">
            <label
              htmlFor="alerts-billing-day"
              className="text-xs font-medium text-foreground"
            >
              Billing cycle day (1–31)
            </label>
            <input
              id="alerts-billing-day"
              type="number"
              min={1}
              max={31}
              disabled={updating}
              value={settings.billingCycleDay}
              onChange={(e) => {
                const parsed = Number(e.target.value);
                if (Number.isInteger(parsed) && parsed >= 1 && parsed <= 31) {
                  handlePatch({ billingCycleDay: parsed });
                }
              }}
              className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
            />
          </div>

          <div className="space-y-1.5">
            <p className="text-xs font-medium text-foreground">
              Desktop notifications
            </p>
            <Button
              type="button"
              size="sm"
              variant={settings.notificationsEnabled ? "default" : "outline"}
              disabled={updating}
              aria-pressed={settings.notificationsEnabled}
              onClick={() =>
                handlePatch({
                  notificationsEnabled: !settings.notificationsEnabled,
                })
              }
              className="w-full"
            >
              {settings.notificationsEnabled
                ? "Enabled (with toast fallback)"
                : "In-app toasts only"}
            </Button>
          </div>
        </div>

        <Separator />

        {/* Data Caps */}
        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-semibold">Data caps</h3>
              <p className="text-xs text-muted-foreground">
                Evaluated every 10 seconds against persisted and unflushed
                deltas ({settings.dataCaps.length}/{MAX_CAPS}).
              </p>
            </div>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={
                updating ||
                capForm !== null ||
                settings.dataCaps.length >= MAX_CAPS
              }
              onClick={() => {
                setEditingCapId(null);
                setCapErrors({});
                setCapForm(createEmptyCapForm(settings.dataCaps.length + 1));
              }}
            >
              <Plus aria-hidden="true" className="size-3.5" />
              Add data cap
            </Button>
          </div>

          {settings.dataCaps.length === 0 && !capForm && (
            <p className="rounded-lg border border-dashed border-border px-4 py-3 text-xs text-muted-foreground">
              No data caps configured yet. Add one to track daily, weekly,
              monthly, or billing-cycle bandwidth budgets.
            </p>
          )}

          {settings.dataCaps.length > 0 && (
            <ul className="space-y-2">
              {settings.dataCaps.map((cap) => {
                const preview = formatCapPreview(
                  cap,
                  statusByCapId.get(cap.id),
                );
                return (
                  <li
                    key={cap.id}
                    className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border px-3.5 py-2.5"
                  >
                    <div className="min-w-0 space-y-0.5">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-sm font-medium">{cap.name}</span>
                        <Badge variant={cap.enabled ? "secondary" : "outline"}>
                          {cap.enabled ? "Enabled" : "Paused"}
                        </Badge>
                        <Badge variant="outline">
                          {PERIOD_LABELS[cap.period]}
                        </Badge>
                      </div>
                      <p className="text-xs text-muted-foreground">
                        {describeCapScope(cap)} ·{" "}
                        {DIRECTION_LABELS[cap.direction]} · Limit{" "}
                        {formatBytes(cap.limitBytes)} · Thresholds{" "}
                        {cap.thresholdsPercent.map((t) => `${t}%`).join(", ")}
                      </p>
                      {preview && (
                        <p className="text-xs font-medium text-foreground">
                          {preview}
                        </p>
                      )}
                    </div>
                    <div className="flex items-center gap-1.5">
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        disabled={updating}
                        onClick={() => toggleCapEnabled(cap)}
                      >
                        {cap.enabled ? "Disable" : "Enable"}
                      </Button>
                      <Button
                        type="button"
                        size="icon-xs"
                        variant="ghost"
                        aria-label={`Edit ${cap.name}`}
                        disabled={updating}
                        onClick={() => {
                          setEditingCapId(cap.id);
                          setCapErrors({});
                          setCapForm(capToForm(cap));
                        }}
                      >
                        <Pencil aria-hidden="true" className="size-3.5" />
                      </Button>
                      <Button
                        type="button"
                        size="icon-xs"
                        variant="ghost"
                        aria-label={`Delete ${cap.name}`}
                        disabled={updating}
                        onClick={() => deleteCap(cap.id)}
                      >
                        <Trash2 aria-hidden="true" className="size-3.5" />
                      </Button>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}

          {capForm && (
            <div className="space-y-3 rounded-lg border border-border bg-muted/20 p-4">
              <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                {editingCapId ? "Edit data cap" : "New data cap"}
              </p>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1">
                  <label
                    htmlFor="cap-name"
                    className="text-xs font-medium text-foreground"
                  >
                    Name
                  </label>
                  <input
                    id="cap-name"
                    type="text"
                    value={capForm.name}
                    placeholder="e.g. Monthly ISP Cap"
                    onChange={(e) =>
                      setCapForm({ ...capForm, name: e.target.value })
                    }
                    className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                  />
                  {capErrors.name && (
                    <p className="text-xs text-destructive">{capErrors.name}</p>
                  )}
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="cap-period"
                    className="text-xs font-medium text-foreground"
                  >
                    Period
                  </label>
                  <Select
                    value={capForm.period}
                    onValueChange={(value) =>
                      setCapForm({ ...capForm, period: value as CapPeriod })
                    }
                  >
                    <SelectTrigger
                      id="cap-period"
                      aria-label="Cap period"
                      className="w-full bg-background"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="daily">Daily</SelectItem>
                      <SelectItem value="weekly">Weekly</SelectItem>
                      <SelectItem value="monthly">Monthly</SelectItem>
                      <SelectItem value="billingCycle">
                        Billing cycle
                      </SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="cap-scope-kind"
                    className="text-xs font-medium text-foreground"
                  >
                    Scope
                  </label>
                  <Select
                    value={capForm.scopeKind}
                    onValueChange={(value) =>
                      setCapForm({
                        ...capForm,
                        scopeKind: value as CapFormValues["scopeKind"],
                      })
                    }
                  >
                    <SelectTrigger
                      id="cap-scope-kind"
                      aria-label="Cap scope"
                      className="w-full bg-background"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="total">All interfaces</SelectItem>
                      <SelectItem value="interface">Interface</SelectItem>
                      <SelectItem value="app">Application</SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                {capForm.scopeKind !== "total" && (
                  <div className="space-y-1">
                    <label
                      htmlFor="cap-scope-target"
                      className="text-xs font-medium text-foreground"
                    >
                      {capForm.scopeKind === "interface"
                        ? "Interface name"
                        : "Application ID"}
                    </label>
                    <input
                      id="cap-scope-target"
                      type="text"
                      value={capForm.scopeTarget}
                      placeholder={
                        capForm.scopeKind === "interface"
                          ? "e.g. wlan0"
                          : "e.g. /usr/bin/curl"
                      }
                      onChange={(e) =>
                        setCapForm({ ...capForm, scopeTarget: e.target.value })
                      }
                      className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                    />
                    {capErrors.scopeTarget && (
                      <p className="text-xs text-destructive">
                        {capErrors.scopeTarget}
                      </p>
                    )}
                  </div>
                )}

                <div className="space-y-1">
                  <label
                    htmlFor="cap-direction"
                    className="text-xs font-medium text-foreground"
                  >
                    Direction
                  </label>
                  <Select
                    value={capForm.direction}
                    onValueChange={(value) =>
                      setCapForm({
                        ...capForm,
                        direction: value as TrafficDirection,
                      })
                    }
                  >
                    <SelectTrigger
                      id="cap-direction"
                      aria-label="Cap direction"
                      className="w-full bg-background"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="total">Total (down + up)</SelectItem>
                      <SelectItem value="download">Download</SelectItem>
                      <SelectItem value="upload">Upload</SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="cap-limit-value"
                    className="text-xs font-medium text-foreground"
                  >
                    Limit
                  </label>
                  <div className="flex gap-2">
                    <input
                      id="cap-limit-value"
                      type="number"
                      step="any"
                      min="0"
                      value={capForm.limitValue}
                      onChange={(e) =>
                        setCapForm({ ...capForm, limitValue: e.target.value })
                      }
                      className="h-9 flex-1 rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                    />
                    <Select
                      value={capForm.limitUnit}
                      onValueChange={(value) =>
                        setCapForm({ ...capForm, limitUnit: value as SizeUnit })
                      }
                    >
                      <SelectTrigger
                        aria-label="Cap limit unit"
                        className="w-24 bg-background"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="MB">MB</SelectItem>
                        <SelectItem value="GB">GB</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                  {capErrors.limitValue && (
                    <p className="text-xs text-destructive">
                      {capErrors.limitValue}
                    </p>
                  )}
                </div>

                <div className="space-y-1 sm:col-span-2">
                  <label
                    htmlFor="cap-thresholds"
                    className="text-xs font-medium text-foreground"
                  >
                    Alert thresholds (%)
                  </label>
                  <input
                    id="cap-thresholds"
                    type="text"
                    value={capForm.thresholdsText}
                    placeholder="80, 100"
                    onChange={(e) =>
                      setCapForm({
                        ...capForm,
                        thresholdsText: e.target.value,
                      })
                    }
                    className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                  />
                  {capErrors.thresholdsText && (
                    <p className="text-xs text-destructive">
                      {capErrors.thresholdsText}
                    </p>
                  )}
                </div>
              </div>

              <div className="flex justify-end gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setCapForm(null);
                    setEditingCapId(null);
                    setCapErrors({});
                  }}
                >
                  Cancel
                </Button>
                <Button type="button" size="sm" onClick={saveCapForm}>
                  {editingCapId ? "Save cap" : "Create cap"}
                </Button>
              </div>
            </div>
          )}
        </div>

        <Separator />

        {/* Rate Alert Rules */}
        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-semibold">Rate alert rules</h3>
              <p className="text-xs text-muted-foreground">
                Fires when live throughput stays above the threshold for the
                configured duration ({settings.alertRules.length}/{MAX_RULES}).
              </p>
            </div>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={
                updating ||
                ruleForm !== null ||
                settings.alertRules.length >= MAX_RULES
              }
              onClick={() => {
                setEditingRuleId(null);
                setRuleErrors({});
                setRuleForm(
                  createEmptyRuleForm(settings.alertRules.length + 1),
                );
              }}
            >
              <Plus aria-hidden="true" className="size-3.5" />
              Add rate rule
            </Button>
          </div>

          {settings.alertRules.length === 0 && !ruleForm && (
            <p className="rounded-lg border border-dashed border-border px-4 py-3 text-xs text-muted-foreground">
              No rate alert rules configured yet.
            </p>
          )}

          {settings.alertRules.length > 0 && (
            <ul className="space-y-2">
              {settings.alertRules.map((rule) => (
                <li
                  key={rule.id}
                  className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border px-3.5 py-2.5"
                >
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-sm font-medium">{rule.name}</span>
                      <Badge variant={rule.enabled ? "secondary" : "outline"}>
                        {rule.enabled ? "Enabled" : "Paused"}
                      </Badge>
                    </div>
                    <p className="text-xs text-muted-foreground">
                      {describeRuleScope(rule)} ·{" "}
                      {DIRECTION_LABELS[rule.direction]} · &ge;{" "}
                      {formatRate(rule.thresholdBytesPerSec)} for{" "}
                      {rule.durationSecs}s (cooldown {rule.cooldownSecs}s)
                    </p>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      disabled={updating}
                      onClick={() => toggleRuleEnabled(rule)}
                    >
                      {rule.enabled ? "Disable" : "Enable"}
                    </Button>
                    <Button
                      type="button"
                      size="icon-xs"
                      variant="ghost"
                      aria-label={`Edit ${rule.name}`}
                      disabled={updating}
                      onClick={() => {
                        setEditingRuleId(rule.id);
                        setRuleErrors({});
                        setRuleForm(ruleToForm(rule));
                      }}
                    >
                      <Pencil aria-hidden="true" className="size-3.5" />
                    </Button>
                    <Button
                      type="button"
                      size="icon-xs"
                      variant="ghost"
                      aria-label={`Delete ${rule.name}`}
                      disabled={updating}
                      onClick={() => deleteRule(rule.id)}
                    >
                      <Trash2 aria-hidden="true" className="size-3.5" />
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          )}

          {ruleForm && (
            <div className="space-y-3 rounded-lg border border-border bg-muted/20 p-4">
              <p className="text-xs font-semibold uppercase tracking-wide text-muted-foreground">
                {editingRuleId ? "Edit rate rule" : "New rate rule"}
              </p>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-1">
                  <label
                    htmlFor="rule-name"
                    className="text-xs font-medium text-foreground"
                  >
                    Name
                  </label>
                  <input
                    id="rule-name"
                    type="text"
                    value={ruleForm.name}
                    placeholder="e.g. High Download Spike"
                    onChange={(e) =>
                      setRuleForm({ ...ruleForm, name: e.target.value })
                    }
                    className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                  />
                  {ruleErrors.name && (
                    <p className="text-xs text-destructive">
                      {ruleErrors.name}
                    </p>
                  )}
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="rule-scope"
                    className="text-xs font-medium text-foreground"
                  >
                    Scope
                  </label>
                  <Select
                    value={ruleForm.scopeKind}
                    onValueChange={(value) =>
                      setRuleForm({
                        ...ruleForm,
                        scopeKind: value as RateRuleFormValues["scopeKind"],
                      })
                    }
                  >
                    <SelectTrigger
                      id="rule-scope"
                      aria-label="Rule scope"
                      className="w-full bg-background"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="total">Host total</SelectItem>
                      <SelectItem value="app">Application</SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                {ruleForm.scopeKind === "app" && (
                  <div className="space-y-1 sm:col-span-2">
                    <label
                      htmlFor="rule-scope-target"
                      className="text-xs font-medium text-foreground"
                    >
                      Application ID
                    </label>
                    <input
                      id="rule-scope-target"
                      type="text"
                      value={ruleForm.scopeTarget}
                      placeholder="e.g. /usr/bin/curl"
                      onChange={(e) =>
                        setRuleForm({
                          ...ruleForm,
                          scopeTarget: e.target.value,
                        })
                      }
                      className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                    />
                    {ruleErrors.scopeTarget && (
                      <p className="text-xs text-destructive">
                        {ruleErrors.scopeTarget}
                      </p>
                    )}
                  </div>
                )}

                <div className="space-y-1">
                  <label
                    htmlFor="rule-direction"
                    className="text-xs font-medium text-foreground"
                  >
                    Direction
                  </label>
                  <Select
                    value={ruleForm.direction}
                    onValueChange={(value) =>
                      setRuleForm({
                        ...ruleForm,
                        direction: value as TrafficDirection,
                      })
                    }
                  >
                    <SelectTrigger
                      id="rule-direction"
                      aria-label="Rule direction"
                      className="w-full bg-background"
                    >
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="total">Total (down + up)</SelectItem>
                      <SelectItem value="download">Download</SelectItem>
                      <SelectItem value="upload">Upload</SelectItem>
                    </SelectContent>
                  </Select>
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="rule-threshold-value"
                    className="text-xs font-medium text-foreground"
                  >
                    Threshold
                  </label>
                  <div className="flex gap-2">
                    <input
                      id="rule-threshold-value"
                      type="number"
                      step="any"
                      min="0"
                      value={ruleForm.thresholdValue}
                      onChange={(e) =>
                        setRuleForm({
                          ...ruleForm,
                          thresholdValue: e.target.value,
                        })
                      }
                      className="h-9 flex-1 rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                    />
                    <Select
                      value={ruleForm.thresholdUnit}
                      onValueChange={(value) =>
                        setRuleForm({
                          ...ruleForm,
                          thresholdUnit: value as RateUnit,
                        })
                      }
                    >
                      <SelectTrigger
                        aria-label="Rule threshold unit"
                        className="w-24 bg-background"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        <SelectItem value="KB/s">KB/s</SelectItem>
                        <SelectItem value="MB/s">MB/s</SelectItem>
                      </SelectContent>
                    </Select>
                  </div>
                  {ruleErrors.thresholdValue && (
                    <p className="text-xs text-destructive">
                      {ruleErrors.thresholdValue}
                    </p>
                  )}
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="rule-duration"
                    className="text-xs font-medium text-foreground"
                  >
                    Duration (seconds)
                  </label>
                  <input
                    id="rule-duration"
                    type="number"
                    min="1"
                    value={ruleForm.durationSecs}
                    onChange={(e) =>
                      setRuleForm({
                        ...ruleForm,
                        durationSecs: e.target.value,
                      })
                    }
                    className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                  />
                  {ruleErrors.durationSecs && (
                    <p className="text-xs text-destructive">
                      {ruleErrors.durationSecs}
                    </p>
                  )}
                </div>

                <div className="space-y-1">
                  <label
                    htmlFor="rule-cooldown"
                    className="text-xs font-medium text-foreground"
                  >
                    Cooldown (seconds)
                  </label>
                  <input
                    id="rule-cooldown"
                    type="number"
                    min="0"
                    value={ruleForm.cooldownSecs}
                    onChange={(e) =>
                      setRuleForm({
                        ...ruleForm,
                        cooldownSecs: e.target.value,
                      })
                    }
                    className="h-9 w-full rounded-md border border-input bg-background px-3 text-sm focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                  />
                  {ruleErrors.cooldownSecs && (
                    <p className="text-xs text-destructive">
                      {ruleErrors.cooldownSecs}
                    </p>
                  )}
                </div>
              </div>

              <div className="flex justify-end gap-2">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  onClick={() => {
                    setRuleForm(null);
                    setEditingRuleId(null);
                    setRuleErrors({});
                  }}
                >
                  Cancel
                </Button>
                <Button type="button" size="sm" onClick={saveRuleForm}>
                  {editingRuleId ? "Save rule" : "Create rule"}
                </Button>
              </div>
            </div>
          )}
        </div>
      </CardContent>
    </Card>
  );
}
