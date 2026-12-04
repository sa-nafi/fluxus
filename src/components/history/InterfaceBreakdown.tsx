import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { formatBytes } from "@/lib/format";
import { useHistoryStore } from "@/store/historyStore";

/** Per-interface download, upload, and combined totals table for the selected range. */
export function InterfaceBreakdown() {
  const interfaceBreakdown = useHistoryStore(
    (state) => state.interfaceBreakdown,
  );

  return (
    <Card>
      <CardHeader className="pb-2">
        <CardTitle className="text-sm font-medium text-muted-foreground">
          Usage by Interface
        </CardTitle>
      </CardHeader>
      <CardContent>
        {interfaceBreakdown.length === 0 ? (
          <p className="text-sm text-muted-foreground">
            No per-interface traffic recorded for the selected range.
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table
              aria-label="Per-interface usage breakdown"
              className="w-full border-collapse text-sm"
            >
              <thead>
                <tr className="border-b border-border text-left text-xs font-medium text-muted-foreground">
                  <th scope="col" className="py-2 pr-4">
                    Interface
                  </th>
                  <th scope="col" className="px-4 py-2 text-right">
                    Download
                  </th>
                  <th scope="col" className="px-4 py-2 text-right">
                    Upload
                  </th>
                  <th scope="col" className="py-2 pl-4 text-right">
                    Total
                  </th>
                </tr>
              </thead>
              <tbody>
                {interfaceBreakdown.map((item) => (
                  <tr
                    key={item.interface}
                    className="border-b border-border/60 last:border-0"
                  >
                    <td className="py-2 pr-4 font-medium">{item.interface}</td>
                    <td className="px-4 py-2 text-right tabular-nums">
                      {formatBytes(item.rxBytes)}
                    </td>
                    <td className="px-4 py-2 text-right tabular-nums">
                      {formatBytes(item.txBytes)}
                    </td>
                    <td className="py-2 pl-4 text-right font-medium tabular-nums">
                      {formatBytes(item.rxBytes + item.txBytes)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </CardContent>
    </Card>
  );
}
