import { useEffect, useMemo, useState } from "react";
import {
  createColumnHelper,
  flexRender,
  tableFeatures,
  useTable,
} from "@tanstack/react-table";
import {
  ChevronDown,
  ChevronRight,
  Copy,
  Info,
  Network,
  Pause,
  Search,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { formatBytes, formatRate } from "@/lib/format";
import { useAppsStore } from "@/store/appsStore";
import {
  selectOrderedConnections,
  useConnectionsStore,
} from "@/store/connectionsStore";
import { useSettingsStore } from "@/store/settingsStore";
import type { ConnectionInfo } from "@/types/generated/ConnectionInfo";

const POLL_INTERVAL_MS = 2_000;
const ALL_APPS_VALUE = "__all__";

const TCP_STATE_OPTIONS = [
  "ESTABLISHED",
  "TIME_WAIT",
  "CLOSE_WAIT",
  "SYN_SENT",
  "SYN_RECV",
  "FIN_WAIT1",
  "FIN_WAIT2",
  "LAST_ACK",
  "CLOSING",
] as const;

const TCP_STATE_EXPLAINER: { state: string; description: string }[] = [
  {
    state: "ESTABLISHED",
    description: "Active connection exchanging data.",
  },
  {
    state: "SYN_SENT",
    description: "Client sent SYN and is waiting for server acknowledgement.",
  },
  {
    state: "SYN_RECV",
    description: "Server received SYN and is completing the 3-way handshake.",
  },
  {
    state: "FIN_WAIT1",
    description: "Local side closed the socket and awaits peer FIN/ACK.",
  },
  {
    state: "FIN_WAIT2",
    description: "Local close acknowledged; waiting for remote peer to close.",
  },
  {
    state: "TIME_WAIT",
    description: "Closed socket waiting briefly so delayed packets expire.",
  },
  {
    state: "CLOSE_WAIT",
    description: "Remote peer closed; waiting for local app to close socket.",
  },
  {
    state: "LAST_ACK",
    description: "Local side sent final FIN and awaits final ACK.",
  },
  {
    state: "CLOSING",
    description: "Both sides initiated close simultaneously.",
  },
  {
    state: "CLOSE",
    description: "Socket is closed and no longer active.",
  },
  {
    state: "LISTEN",
    description: "Server socket waiting for incoming connections.",
  },
];

function formatEndpoint(addr: string, port: number, family: string): string {
  return family === "ipv6" ? `[${addr}]:${port}` : `${addr}:${port}`;
}

function formatAge(secs: number): string {
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return `${mins}m ${secs % 60}s`;
  const hours = Math.floor(mins / 60);
  return `${hours}h ${mins % 60}m`;
}

function copyText(text: string) {
  if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
    void navigator.clipboard.writeText(text).catch(() => {});
  }
}

const TABLE_FEATURES = tableFeatures({});
const columnHelper = createColumnHelper<
  typeof TABLE_FEATURES,
  ConnectionInfo
>();

interface ConnectionsViewProps {
  /** Whether the Connections tab is currently active. */
  isActive: boolean;
}

/**
 * On-demand Connection Inspector polling `get_connections` every 2s only while
 * visible and focused, with hover-freeze stability and read-only copy actions.
 */
export function ConnectionsView({ isActive }: ConnectionsViewProps) {
  const {
    page,
    appId,
    states,
    search,
    includeListening,
    error,
    isHoveringTable,
    frozenOrder,
    refresh,
    setAppId,
    toggleState,
    clearStates,
    setSearch,
    setIncludeListening,
    setHoveringTable,
  } = useConnectionsStore(
    useShallow((state) => ({
      page: state.page,
      appId: state.appId,
      states: state.states,
      search: state.search,
      includeListening: state.includeListening,
      error: state.error,
      isHoveringTable: state.isHoveringTable,
      frozenOrder: state.frozenOrder,
      refresh: state.refresh,
      setAppId: state.setAppId,
      toggleState: state.toggleState,
      clearStates: state.clearStates,
      setSearch: state.setSearch,
      setIncludeListening: state.setIncludeListening,
      setHoveringTable: state.setHoveringTable,
    })),
  );

  const reverseDnsEnabled = useSettingsStore(
    (state) => state.settings.reverseDnsEnabled,
  );
  const liveApps = useAppsStore(
    useShallow((state) => state.latestTick?.apps ?? []),
  );

  const [explainerOpen, setExplainerOpen] = useState(false);
  const [windowFocused, setWindowFocused] = useState(() =>
    typeof document !== "undefined"
      ? document.visibilityState === "visible" && document.hasFocus()
      : true,
  );

  useEffect(() => {
    const syncVisibility = () => {
      setWindowFocused(
        document.visibilityState === "visible" && document.hasFocus(),
      );
    };
    window.addEventListener("focus", syncVisibility);
    window.addEventListener("blur", syncVisibility);
    document.addEventListener("visibilitychange", syncVisibility);
    return () => {
      window.removeEventListener("focus", syncVisibility);
      window.removeEventListener("blur", syncVisibility);
      document.removeEventListener("visibilitychange", syncVisibility);
    };
  }, []);

  useEffect(() => {
    if (!isActive || !windowFocused) {
      return;
    }

    void refresh();
    const timer = window.setInterval(() => {
      void refresh();
    }, POLL_INTERVAL_MS);

    return () => {
      window.clearInterval(timer);
    };
  }, [isActive, windowFocused, refresh]);

  const appOptions = useMemo(() => {
    const map = new Map<string, string>();
    for (const app of liveApps) {
      map.set(app.appId, app.name);
    }
    for (const conn of page?.items ?? []) {
      if (!map.has(conn.appId)) {
        map.set(conn.appId, conn.appName);
      }
    }
    return Array.from(map.entries()).sort((a, b) => a[1].localeCompare(b[1]));
  }, [liveApps, page?.items]);

  const rows = useMemo(
    () => selectOrderedConnections(page, isHoveringTable, frozenOrder),
    [page, isHoveringTable, frozenOrder],
  );

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor("appName", {
          id: "app",
          header: "App",
          cell: (info) => (
            <div className="min-w-0">
              <div className="truncate font-medium text-foreground">
                {info.row.original.appName}
              </div>
              <div className="truncate font-mono text-[11px] text-muted-foreground">
                {info.row.original.appId}
              </div>
            </div>
          ),
        }),
        columnHelper.accessor("state", {
          id: "state",
          header: "State",
          cell: (info) => (
            <Badge
              variant={
                info.getValue() === "ESTABLISHED" ? "secondary" : "outline"
              }
              className="font-mono text-[10px]"
            >
              {info.getValue()}
            </Badge>
          ),
        }),
        columnHelper.display({
          id: "local",
          header: "Local",
          cell: (info) => {
            const c = info.row.original;
            return (
              <span className="font-mono text-xs text-muted-foreground">
                {formatEndpoint(c.localAddr, c.localPort, c.family)}
              </span>
            );
          },
        }),
        columnHelper.display({
          id: "remote",
          header: "Remote",
          cell: (info) => {
            const c = info.row.original;
            const endpoint = formatEndpoint(
              c.remoteAddr,
              c.remotePort,
              c.family,
            );
            return (
              <div className="space-y-0.5">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-mono text-xs text-foreground">
                    {endpoint}
                  </span>
                  {c.serviceName && (
                    <Badge variant="outline" className="text-[10px]">
                      {c.serviceName}
                    </Badge>
                  )}
                </div>
                {reverseDnsEnabled && c.hostname && (
                  <div className="truncate text-[11px] text-muted-foreground">
                    {c.hostname}
                  </div>
                )}
              </div>
            );
          },
        }),
        columnHelper.accessor("rxBytesPerSec", {
          id: "down",
          header: "Down",
          cell: (info) => (
            <span className="tabular-nums text-foreground">
              {formatRate(info.getValue())}
            </span>
          ),
        }),
        columnHelper.accessor("txBytesPerSec", {
          id: "up",
          header: "Up",
          cell: (info) => (
            <span className="tabular-nums text-foreground">
              {formatRate(info.getValue())}
            </span>
          ),
        }),
        columnHelper.display({
          id: "bytes",
          header: "Bytes",
          cell: (info) => {
            const c = info.row.original;
            return (
              <span className="text-xs tabular-nums text-muted-foreground">
                {formatBytes(c.rxBytes + c.txBytes)}
              </span>
            );
          },
        }),
        columnHelper.accessor("ageSecs", {
          id: "age",
          header: "Age",
          cell: (info) => (
            <span className="text-xs tabular-nums text-muted-foreground">
              {formatAge(info.getValue())}
            </span>
          ),
        }),
        columnHelper.display({
          id: "actions",
          header: "Copy",
          cell: (info) => {
            const c = info.row.original;
            const endpoint = formatEndpoint(
              c.remoteAddr,
              c.remotePort,
              c.family,
            );
            return (
              <div className="flex items-center justify-end gap-1">
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  aria-label={`Copy remote address ${c.remoteAddr}`}
                  onClick={() => copyText(c.remoteAddr)}
                >
                  <Copy aria-hidden="true" className="size-3" />
                  IP
                </Button>
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  aria-label={`Copy endpoint ${endpoint}`}
                  onClick={() => copyText(endpoint)}
                >
                  ip:port
                </Button>
              </div>
            );
          },
        }),
      ]),
    [reverseDnsEnabled],
  );

  const table = useTable({
    features: TABLE_FEATURES,
    data: rows,
    columns,
    getRowId: (row) => row.cookie,
  });

  return (
    <div className="space-y-4">
      <div
        role="note"
        className="flex items-center gap-2.5 rounded-lg border border-border bg-muted/40 px-4 py-2.5 text-xs text-muted-foreground"
      >
        <Info aria-hidden="true" className="size-4 shrink-0" />
        <span>
          Connection details are live only and are never saved. Fluxus is
          read-only and never blocks or kills connections.
        </span>
      </div>

      {/* Filters */}
      <Card>
        <CardContent className="space-y-3 pt-4">
          <div className="flex flex-wrap items-center gap-2.5">
            <Select
              value={appId || ALL_APPS_VALUE}
              onValueChange={(value) =>
                setAppId(value === ALL_APPS_VALUE ? "" : value)
              }
            >
              <SelectTrigger
                aria-label="Filter connections by app"
                className="h-8 w-52 bg-background"
              >
                <SelectValue placeholder="All applications" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ALL_APPS_VALUE}>All applications</SelectItem>
                {appOptions.map(([id, name]) => (
                  <SelectItem key={id} value={id}>
                    {name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>

            <div className="relative flex-1 min-w-48">
              <Search
                aria-hidden="true"
                className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
              />
              <input
                type="search"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Search app, IP, port, service..."
                aria-label="Search connections"
                className="h-8 w-full rounded-md border border-input bg-background pr-2.5 pl-8 text-xs placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
              />
            </div>

            <Button
              type="button"
              size="sm"
              variant={includeListening ? "default" : "outline"}
              aria-pressed={includeListening}
              onClick={() => setIncludeListening(!includeListening)}
            >
              Include listening
            </Button>
          </div>

          <div
            role="group"
            aria-label="Filter by TCP state"
            className="flex flex-wrap items-center gap-1.5"
          >
            <Button
              type="button"
              size="xs"
              variant={states.length === 0 ? "default" : "outline"}
              onClick={clearStates}
            >
              All states
            </Button>
            {TCP_STATE_OPTIONS.map((stateName) => {
              const active = states.includes(stateName);
              return (
                <Button
                  key={stateName}
                  type="button"
                  size="xs"
                  variant={active ? "default" : "outline"}
                  aria-pressed={active}
                  onClick={() => toggleState(stateName)}
                >
                  {stateName}
                </Button>
              );
            })}
          </div>
        </CardContent>
      </Card>

      {/* Connections Table */}
      <Card>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-2 pb-2">
          <CardTitle className="flex items-center gap-2 text-sm font-medium">
            <Network aria-hidden="true" className="size-4" />
            Active TCP Connections ({page?.total ?? 0})
          </CardTitle>
          {isHoveringTable && (
            <Badge variant="outline" className="gap-1 text-[11px]">
              <Pause aria-hidden="true" className="size-3" />
              paused while hovering
            </Badge>
          )}
        </CardHeader>

        <CardContent className="p-0">
          {error && (
            <p role="alert" className="px-4 py-2 text-xs text-destructive">
              {error}
            </p>
          )}

          <div
            className="overflow-x-auto"
            onMouseEnter={() => setHoveringTable(true)}
            onMouseLeave={() => setHoveringTable(false)}
          >
            <table
              aria-label="Live TCP connections"
              className="w-full border-collapse text-left text-xs"
            >
              <thead>
                {table.getHeaderGroups().map((headerGroup) => (
                  <tr
                    key={headerGroup.id}
                    className="border-y border-border bg-muted/40 text-muted-foreground"
                  >
                    {headerGroup.headers.map((header) => (
                      <th
                        key={header.id}
                        className="px-4 py-2 font-medium whitespace-nowrap"
                      >
                        {flexRender(
                          header.column.columnDef.header,
                          header.getContext(),
                        )}
                      </th>
                    ))}
                  </tr>
                ))}
              </thead>

              <tbody>
                {table.getRowModel().rows.length === 0 ? (
                  <tr>
                    <td
                      colSpan={columns.length}
                      className="px-4 py-6 text-center text-muted-foreground"
                    >
                      No active TCP connections match the current filters.
                    </td>
                  </tr>
                ) : (
                  table.getRowModel().rows.map((row) => (
                    <tr
                      key={row.id}
                      className="border-b border-border/60 transition-colors hover:bg-muted/20"
                    >
                      {row.getAllCells().map((cell) => (
                        <td key={cell.id} className="px-4 py-2 align-top">
                          {flexRender(
                            cell.column.columnDef.cell,
                            cell.getContext(),
                          )}
                        </td>
                      ))}
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </CardContent>
      </Card>

      {includeListening && (
        <Card>
          <CardHeader className="pb-2">
            <CardTitle className="text-sm font-medium">
              Listening TCP Ports ({page?.listening.length ?? 0})
            </CardTitle>
          </CardHeader>
          <CardContent className="p-0">
            {!page || page.listening.length === 0 ? (
              <p className="px-4 py-4 text-xs text-muted-foreground">
                No listening TCP sockets reported.
              </p>
            ) : (
              <div className="overflow-x-auto">
                <table
                  aria-label="Listening TCP ports"
                  className="w-full border-collapse text-left text-xs"
                >
                  <thead>
                    <tr className="border-y border-border bg-muted/40 text-muted-foreground">
                      <th className="px-4 py-2 font-medium">App</th>
                      <th className="px-4 py-2 font-medium">Bound Address</th>
                      <th className="px-4 py-2 font-medium">Service</th>
                    </tr>
                  </thead>
                  <tbody>
                    {page.listening.map((item, idx) => (
                      <tr
                        key={`${item.appId}-${item.localAddr}-${item.localPort}-${idx}`}
                        className="border-b border-border/60"
                      >
                        <td className="px-4 py-2 font-medium">
                          {item.appName}
                        </td>
                        <td className="px-4 py-2 font-mono text-muted-foreground">
                          {formatEndpoint(
                            item.localAddr,
                            item.localPort,
                            item.family,
                          )}
                        </td>
                        <td className="px-4 py-2">
                          {item.serviceName ? (
                            <Badge variant="outline" className="text-[10px]">
                              {item.serviceName}
                            </Badge>
                          ) : (
                            "—"
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </CardContent>
        </Card>
      )}

      {/* Collapsible TCP States Explainer */}
      <Card>
        <CardHeader className="py-3">
          <button
            type="button"
            aria-expanded={explainerOpen}
            onClick={() => setExplainerOpen((prev) => !prev)}
            className="flex w-full items-center justify-between text-left text-xs font-medium text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
          >
            <span>TCP connection states reference</span>
            {explainerOpen ? (
              <ChevronDown aria-hidden="true" className="size-4" />
            ) : (
              <ChevronRight aria-hidden="true" className="size-4" />
            )}
          </button>
        </CardHeader>
        {explainerOpen && (
          <CardContent className="pt-0">
            <dl className="grid grid-cols-1 gap-x-6 gap-y-1.5 text-xs sm:grid-cols-2">
              {TCP_STATE_EXPLAINER.map((item) => (
                <div key={item.state} className="flex gap-2">
                  <dt className="w-24 shrink-0 font-mono font-medium text-foreground">
                    {item.state}
                  </dt>
                  <dd className="text-muted-foreground">{item.description}</dd>
                </div>
              ))}
            </dl>
          </CardContent>
        )}
      </Card>
    </div>
  );
}
