import { Fragment, memo, useEffect, useMemo, useState } from "react";
import {
  createColumnHelper,
  flexRender,
  tableFeatures,
  useTable,
} from "@tanstack/react-table";
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  Info,
  Network,
  Pause,
  Play,
  Search,
} from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { AppIcon } from "@/components/AppIcon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatBytes, formatRate } from "@/lib/format";
import { getAppTotalUsage } from "@/lib/tauri";
import {
  isOrderFrozen,
  selectTableRows,
  useAppsStore,
  type AppSortColumn,
  type DisplayedAppRow,
} from "@/store/appsStore";
import type { AppSample } from "@/types/generated/AppSample";
import type { TotalUsage } from "@/types/generated/TotalUsage";

const TABLE_FEATURES = tableFeatures({});
const columnHelper = createColumnHelper<
  typeof TABLE_FEATURES,
  DisplayedAppRow
>();

const SPARKLINE_WIDTH = 72;
const SPARKLINE_HEIGHT = 20;

const SparklineSvg = memo(function SparklineSvg({
  values,
}: {
  values: number[];
}) {
  if (values.length < 2) {
    return (
      <span
        aria-hidden="true"
        className="inline-block h-5 w-[72px] rounded bg-muted/40"
      />
    );
  }

  let maxVal = 0;
  for (const v of values) {
    if (v > maxVal) {
      maxVal = v;
    }
  }
  const scaleMax = maxVal > 0 ? maxVal : 1;
  const stepX = SPARKLINE_WIDTH / (values.length - 1);

  const points = values
    .map((v, idx) => {
      const x = (idx * stepX).toFixed(1);
      const y = (
        SPARKLINE_HEIGHT -
        2 -
        (v / scaleMax) * (SPARKLINE_HEIGHT - 4)
      ).toFixed(1);
      return `${x},${y}`;
    })
    .join(" ");

  return (
    <svg
      aria-hidden="true"
      width={SPARKLINE_WIDTH}
      height={SPARKLINE_HEIGHT}
      viewBox={`0 0 ${SPARKLINE_WIDTH} ${SPARKLINE_HEIGHT}`}
      className="inline-block text-sky-500 dark:text-sky-400"
    >
      <polyline
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinejoin="round"
        strokeLinecap="round"
        points={points}
      />
    </svg>
  );
});

function ExpandedAppDetails({
  app,
  onViewConnections,
}: {
  app: AppSample;
  onViewConnections?: (appId: string) => void;
}) {
  const [allTime, setAllTime] = useState<{
    status: "loading" | "ready" | "unavailable";
    total: TotalUsage | null;
  }>({ status: "loading", total: null });

  useEffect(() => {
    let cancelled = false;
    void getAppTotalUsage(app.appId)
      .then((total) => {
        if (!cancelled) {
          setAllTime({ status: "ready", total });
        }
      })
      .catch(() => {
        if (!cancelled) {
          setAllTime({ status: "unavailable", total: null });
        }
      });
    return () => {
      cancelled = true;
    };
  }, [app.appId]);

  return (
    <div className="grid grid-cols-1 gap-3 bg-muted/30 px-4 py-3 text-xs sm:grid-cols-2 lg:grid-cols-4">
      <div>
        <div className="font-medium text-muted-foreground">Active PIDs</div>
        <div className="mt-0.5 font-mono text-foreground">
          {app.pids.length > 0 ? app.pids.join(", ") : "None active"}
        </div>
      </div>
      <div>
        <div className="font-medium text-muted-foreground">Executable Path</div>
        <div
          className="mt-0.5 truncate font-mono text-foreground"
          title={app.exePath ?? undefined}
        >
          {app.exePath ?? "Unavailable"}
        </div>
      </div>
      <div>
        <div className="font-medium text-muted-foreground">
          Session Combined ({app.connectionCount} conn
          {app.connectionCount === 1 ? "" : "s"})
        </div>
        <div className="mt-0.5 text-foreground tabular-nums">
          {formatBytes(app.sessionRx)} down · {formatBytes(app.sessionTx)} up
        </div>
      </div>
      <div>
        <div className="font-medium text-muted-foreground">
          All-Time Persisted Usage
        </div>
        <div className="mt-0.5 text-foreground tabular-nums">
          {allTime.status === "loading" && "Loading..."}
          {allTime.status === "unavailable" && "Unavailable"}
          {allTime.status === "ready" &&
            allTime.total !== null &&
            `${formatBytes(allTime.total.rxBytes)} down · ${formatBytes(allTime.total.txBytes)} up`}
        </div>
      </div>
      {onViewConnections && (
        <div className="sm:col-span-2 lg:col-span-4">
          <Button
            type="button"
            size="xs"
            variant="outline"
            onClick={() => onViewConnections(app.appId)}
          >
            <Network aria-hidden="true" className="size-3.5" />
            View connections
          </Button>
        </div>
      )}
    </div>
  );
}

interface SortHeaderProps {
  label: string;
  column: AppSortColumn;
  alignRight?: boolean;
  activeColumn: AppSortColumn;
  direction: "asc" | "desc";
  onSort: (col: AppSortColumn) => void;
}

function SortHeaderButton({
  label,
  column,
  alignRight = false,
  activeColumn,
  direction,
  onSort,
}: SortHeaderProps) {
  const isActive = activeColumn === column;
  return (
    <button
      type="button"
      onClick={() => onSort(column)}
      className={`inline-flex items-center gap-1 font-medium text-muted-foreground transition-colors hover:text-foreground ${
        alignRight ? "ml-auto justify-end" : ""
      }`}
    >
      <span>{label}</span>
      {isActive &&
        (direction === "asc" ? (
          <ArrowUp aria-hidden="true" className="size-3" />
        ) : (
          <ArrowDown aria-hidden="true" className="size-3" />
        ))}
    </button>
  );
}

const COLUMN_MAP: Record<string, AppSortColumn | undefined> = {
  app: "app",
  rxBytesPerSec: "rxRate",
  txBytesPerSec: "txRate",
  sessionRx: "sessionRx",
  sessionTx: "sessionTx",
  connectionCount: "connections",
};

interface AppsTableProps {
  /** Optional callback to open Connections tab pre-filtered to `appId`. */
  onViewConnections?: (appId: string) => void;
}

/**
 * Interactive per-application bandwidth table built on TanStack Table with
 * freeze-on-hover/expand stability, expandable details, and pinned Other footer.
 */
export function AppsTable({ onViewConnections }: AppsTableProps = {}) {
  const {
    latestTick,
    sparklines,
    search,
    sortColumn,
    sortDirection,
    hideIdle,
    smooth,
    paused,
    isHoveringTable,
    expandedAppIds,
    frozenOrder,
    setSort,
    setSearch,
    setHideIdle,
    setSmooth,
    setPaused,
    setHoveringTable,
    toggleExpanded,
  } = useAppsStore(
    useShallow((state) => ({
      latestTick: state.latestTick,
      sparklines: state.sparklines,
      search: state.search,
      sortColumn: state.sortColumn,
      sortDirection: state.sortDirection,
      hideIdle: state.hideIdle,
      smooth: state.smooth,
      paused: state.paused,
      isHoveringTable: state.isHoveringTable,
      expandedAppIds: state.expandedAppIds,
      frozenOrder: state.frozenOrder,
      setSort: state.setSort,
      setSearch: state.setSearch,
      setHideIdle: state.setHideIdle,
      setSmooth: state.setSmooth,
      setPaused: state.setPaused,
      setHoveringTable: state.setHoveringTable,
      toggleExpanded: state.toggleExpanded,
    })),
  );

  const rowsData = useMemo(
    () =>
      selectTableRows({
        latestTick,
        sparklines,
        search,
        sortColumn,
        sortDirection,
        hideIdle,
        smooth,
        paused,
        isHoveringTable,
        expandedAppIds,
        frozenOrder,
      } as Parameters<typeof selectTableRows>[0]),
    [
      latestTick,
      sparklines,
      search,
      sortColumn,
      sortDirection,
      hideIdle,
      smooth,
      paused,
      isHoveringTable,
      expandedAppIds,
      frozenOrder,
    ],
  );

  const columns = useMemo(
    () =>
      columnHelper.columns([
        columnHelper.accessor((row) => row.app.name, {
          id: "app",
          header: () => (
            <SortHeaderButton
              label="App"
              column="app"
              activeColumn={sortColumn}
              direction={sortDirection}
              onSort={setSort}
            />
          ),
          cell: (info) => {
            const { app } = info.row.original;
            const isExpanded = Boolean(expandedAppIds[app.appId]);
            const isUidFallback = !app.attributed;
            return (
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  aria-expanded={isExpanded}
                  aria-label={
                    isExpanded
                      ? `Collapse details for ${app.name}`
                      : `Expand details for ${app.name}`
                  }
                  onClick={() => toggleExpanded(app.appId)}
                  className="inline-flex size-5 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                >
                  {isExpanded ? (
                    <ChevronDown aria-hidden="true" className="size-3.5" />
                  ) : (
                    <ChevronRight aria-hidden="true" className="size-3.5" />
                  )}
                </button>
                <AppIcon appId={app.appId} name={app.name} />
                <span
                  className="max-w-48 truncate font-medium text-foreground"
                  title={app.exePath ?? app.appId}
                >
                  {app.name}
                </span>
                {isUidFallback && (
                  <Badge
                    variant="secondary"
                    className="text-[10px]"
                    title="Grouped by user ID because this process is owned by another user or exited before socket attribution."
                  >
                    {app.appId === "uid:0" ? "Root" : "UID"}
                  </Badge>
                )}
              </div>
            );
          },
        }),
        columnHelper.accessor("rxBytesPerSec", {
          id: "rxBytesPerSec",
          header: () => (
            <SortHeaderButton
              label="Download"
              column="rxRate"
              alignRight
              activeColumn={sortColumn}
              direction={sortDirection}
              onSort={setSort}
            />
          ),
          cell: (info) => (
            <span className="tabular-nums">{formatRate(info.getValue())}</span>
          ),
        }),
        columnHelper.accessor("txBytesPerSec", {
          id: "txBytesPerSec",
          header: () => (
            <SortHeaderButton
              label="Upload"
              column="txRate"
              alignRight
              activeColumn={sortColumn}
              direction={sortDirection}
              onSort={setSort}
            />
          ),
          cell: (info) => (
            <span className="tabular-nums">{formatRate(info.getValue())}</span>
          ),
        }),
        columnHelper.accessor((row) => row.app.sessionRx, {
          id: "sessionRx",
          header: () => (
            <SortHeaderButton
              label="Session down"
              column="sessionRx"
              alignRight
              activeColumn={sortColumn}
              direction={sortDirection}
              onSort={setSort}
            />
          ),
          cell: (info) => (
            <span className="tabular-nums">{formatBytes(info.getValue())}</span>
          ),
        }),
        columnHelper.accessor((row) => row.app.sessionTx, {
          id: "sessionTx",
          header: () => (
            <SortHeaderButton
              label="Session up"
              column="sessionTx"
              alignRight
              activeColumn={sortColumn}
              direction={sortDirection}
              onSort={setSort}
            />
          ),
          cell: (info) => (
            <span className="tabular-nums">{formatBytes(info.getValue())}</span>
          ),
        }),
        columnHelper.accessor((row) => row.app.connectionCount, {
          id: "connectionCount",
          header: () => (
            <SortHeaderButton
              label="Connections"
              column="connections"
              alignRight
              activeColumn={sortColumn}
              direction={sortDirection}
              onSort={setSort}
            />
          ),
          cell: (info) => (
            <span className="tabular-nums">{info.getValue()}</span>
          ),
        }),
        columnHelper.display({
          id: "trend",
          header: () => (
            <span className="text-xs font-medium text-muted-foreground">
              Trend
            </span>
          ),
          cell: (info) => <SparklineSvg values={info.row.original.sparkline} />,
        }),
      ]),
    [expandedAppIds, setSort, sortColumn, sortDirection, toggleExpanded],
  );

  const table = useTable({
    features: TABLE_FEATURES,
    data: rowsData,
    columns,
    getRowId: (row) => row.app.appId,
  });

  const orderFrozen = isOrderFrozen({
    paused,
    isHoveringTable,
    expandedAppIds,
  });
  const hasExpanded = Object.keys(expandedAppIds).length > 0;

  return (
    <Card>
      <CardHeader className="flex flex-col gap-3 pb-3 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex flex-wrap items-center gap-2">
          <CardTitle className="text-sm font-medium text-muted-foreground">
            Active Applications
          </CardTitle>
          {orderFrozen && !paused && (
            <span className="text-xs text-muted-foreground">
              {isHoveringTable
                ? "paused while hovering"
                : hasExpanded
                  ? "paused while row expanded"
                  : null}
            </span>
          )}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="relative">
            <Search
              aria-hidden="true"
              className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-muted-foreground"
            />
            <input
              type="search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="Search app or path..."
              aria-label="Search apps by name or executable path"
              className="h-8 w-48 rounded-md border border-input bg-background pr-2.5 pl-8 text-xs placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none sm:w-56"
            />
          </div>

          <Button
            type="button"
            variant={hideIdle ? "default" : "outline"}
            size="sm"
            aria-pressed={hideIdle}
            onClick={() => setHideIdle(!hideIdle)}
            className="h-8 text-xs"
          >
            Hide idle
          </Button>

          <Button
            type="button"
            variant={smooth ? "default" : "outline"}
            size="sm"
            aria-pressed={smooth}
            onClick={() => setSmooth(!smooth)}
            className="h-8 text-xs"
          >
            Smooth (3 s average)
          </Button>

          <Button
            type="button"
            variant={paused ? "default" : "outline"}
            size="sm"
            aria-pressed={paused}
            onClick={() => setPaused(!paused)}
            className="h-8 gap-1.5 text-xs"
          >
            {paused ? (
              <Play aria-hidden="true" className="size-3" />
            ) : (
              <Pause aria-hidden="true" className="size-3" />
            )}
            <span>{paused ? "Paused" : "Pause"}</span>
          </Button>
        </div>
      </CardHeader>

      <CardContent className="p-0">
        <div
          className="overflow-x-auto"
          onMouseEnter={() => setHoveringTable(true)}
          onMouseLeave={() => setHoveringTable(false)}
        >
          <table
            aria-label="Per-application network activity"
            className="w-full border-collapse text-sm"
          >
            <thead>
              {table.getHeaderGroups().map((headerGroup) => (
                <tr
                  key={headerGroup.id}
                  className="border-y border-border bg-muted/30 text-xs"
                >
                  {headerGroup.headers.map((header) => {
                    const mappedCol = COLUMN_MAP[header.id];
                    const isSorted =
                      mappedCol !== undefined && sortColumn === mappedCol;
                    const ariaSort =
                      mappedCol === undefined
                        ? undefined
                        : isSorted
                          ? sortDirection === "asc"
                            ? "ascending"
                            : "descending"
                          : "none";
                    const isNumeric =
                      header.id !== "app" && header.id !== "trend";

                    return (
                      <th
                        key={header.id}
                        scope="col"
                        aria-sort={ariaSort}
                        className={`px-4 py-2.5 ${
                          isNumeric ? "text-right" : "text-left"
                        }`}
                      >
                        {flexRender(
                          header.column.columnDef.header,
                          header.getContext(),
                        )}
                      </th>
                    );
                  })}
                </tr>
              ))}
            </thead>

            <tbody>
              {table.getRowModel().rows.length === 0 ? (
                <tr>
                  <td
                    colSpan={columns.length}
                    className="px-4 py-6 text-center text-sm text-muted-foreground"
                  >
                    No apps match the current filter.
                  </td>
                </tr>
              ) : (
                table.getRowModel().rows.map((row) => {
                  const isExpanded = Boolean(
                    expandedAppIds[row.original.app.appId],
                  );
                  return (
                    <Fragment key={row.id}>
                      <tr className="border-b border-border/60 transition-colors hover:bg-muted/20">
                        {row.getAllCells().map((cell) => {
                          const isNumeric =
                            cell.column.id !== "app" &&
                            cell.column.id !== "trend";
                          return (
                            <td
                              key={cell.id}
                              className={`px-4 py-2.5 ${
                                isNumeric ? "text-right" : "text-left"
                              }`}
                            >
                              {flexRender(
                                cell.column.columnDef.cell,
                                cell.getContext(),
                              )}
                            </td>
                          );
                        })}
                      </tr>
                      {isExpanded && (
                        <tr className="border-b border-border/60">
                          <td colSpan={columns.length} className="p-0">
                            <ExpandedAppDetails
                              app={row.original.app}
                              onViewConnections={onViewConnections}
                            />
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  );
                })
              )}
            </tbody>

            {latestTick && (
              <tfoot>
                <tr
                  data-testid="other-footer-row"
                  className="border-t border-border bg-muted/40 font-medium"
                >
                  <td className="px-4 py-2.5 text-left">
                    <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                      <span>Other / unattributed</span>
                      <span
                        title="Includes non-TCP traffic (UDP/QUIC, DNS, VoIP), packet headers, TCP retransmissions, and short-lived sockets."
                        aria-label="Other traffic explanation: includes non-TCP traffic such as UDP/QUIC, DNS, VoIP, packet headers, TCP retransmissions, and short-lived sockets."
                        className="inline-flex items-center text-muted-foreground"
                      >
                        <Info aria-hidden="true" className="size-3.5" />
                      </span>
                    </span>
                  </td>
                  <td className="px-4 py-2.5 text-right tabular-nums">
                    {formatRate(latestTick.other.rxBytesPerSec)}
                  </td>
                  <td className="px-4 py-2.5 text-right tabular-nums">
                    {formatRate(latestTick.other.txBytesPerSec)}
                  </td>
                  <td className="px-4 py-2.5 text-right text-muted-foreground">
                    —
                  </td>
                  <td className="px-4 py-2.5 text-right text-muted-foreground">
                    —
                  </td>
                  <td className="px-4 py-2.5 text-right text-muted-foreground">
                    —
                  </td>
                  <td className="px-4 py-2.5 text-left text-muted-foreground">
                    —
                  </td>
                </tr>
              </tfoot>
            )}
          </table>
        </div>
      </CardContent>
    </Card>
  );
}
