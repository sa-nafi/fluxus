import { useEffect, useMemo, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { listInterfaces } from "@/lib/tauri";
import { ALL_INTERFACES_KEY, useNetworkStore } from "@/store/networkStore";

const EMPTY_NAMES: string[] = [];

/** Dropdown selector for choosing `"all"` (aggregate) or a specific network interface. */
export function InterfaceSelect() {
  const selectedInterface = useNetworkStore((state) => state.selectedInterface);
  const selectInterface = useNetworkStore((state) => state.selectInterface);
  const tickInterfaces = useNetworkStore(
    useShallow(
      (state) => state.latestTick?.interfaces.map((i) => i.name) ?? EMPTY_NAMES,
    ),
  );
  const [initialInterfaces, setInitialInterfaces] = useState<string[]>([]);

  useEffect(() => {
    let cancelled = false;
    void listInterfaces()
      .then((names) => {
        if (!cancelled) {
          setInitialInterfaces(names);
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to list interfaces:", err);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  const options = useMemo(() => {
    const merged = new Set<string>([...initialInterfaces, ...tickInterfaces]);
    return Array.from(merged).sort();
  }, [initialInterfaces, tickInterfaces]);

  return (
    <Select value={selectedInterface} onValueChange={selectInterface}>
      <SelectTrigger
        aria-label="Network interface"
        className="w-48 bg-background"
      >
        <SelectValue placeholder="All interfaces" />
      </SelectTrigger>
      <SelectContent position="popper">
        <SelectItem value={ALL_INTERFACES_KEY}>All interfaces</SelectItem>
        {options.map((name) => (
          <SelectItem key={name} value={name}>
            {name}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
