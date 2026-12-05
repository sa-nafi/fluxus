import { useState } from "react";
import { Settings as SettingsIcon } from "lucide-react";
import { AlertToaster } from "@/components/AlertToaster";
import { AlertsPopover } from "@/components/AlertsPopover";
import { AppsView } from "@/components/apps/AppsView";
import { ConnectionsView } from "@/components/connections/ConnectionsView";
import { Dashboard } from "@/components/Dashboard";
import { HistoryView } from "@/components/history/HistoryView";
import { InterfaceSelect } from "@/components/InterfaceSelect";
import { SettingsView } from "@/components/settings/SettingsView";
import { StatusBadge } from "@/components/StatusBadge";
import { WarningToaster } from "@/components/WarningToaster";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useAlertsFeed } from "@/hooks/useAlertsFeed";
import { useAppsFeed } from "@/hooks/useAppsFeed";
import { useNetworkFeed } from "@/hooks/useNetworkFeed";
import { useConnectionsStore } from "@/store/connectionsStore";

type AppTab = "live" | "apps" | "connections" | "history" | "settings";

function App() {
  useNetworkFeed();
  useAppsFeed();
  useAlertsFeed();
  const [activeTab, setActiveTab] = useState<AppTab>("live");

  return (
    <Tabs
      value={activeTab}
      onValueChange={(value) => {
        if (
          value === "live" ||
          value === "apps" ||
          value === "connections" ||
          value === "history" ||
          value === "settings"
        ) {
          setActiveTab(value);
        }
      }}
      className="flex min-h-screen flex-col gap-0 bg-background text-foreground"
    >
      <header className="border-b border-border px-6 py-4">
        <div className="mx-auto flex w-full max-w-6xl flex-wrap items-center justify-between gap-4">
          <div className="flex items-center gap-3">
            <h1 className="text-xl font-semibold tracking-tight">Fluxus</h1>
            <StatusBadge />
          </div>

          <div className="flex flex-wrap items-center gap-3">
            <TabsList aria-label="Dashboard views">
              <TabsTrigger value="live">Live</TabsTrigger>
              <TabsTrigger value="apps">Apps</TabsTrigger>
              <TabsTrigger value="connections">Connections</TabsTrigger>
              <TabsTrigger value="history">History</TabsTrigger>
              <TabsTrigger value="settings" className="gap-1.5">
                <SettingsIcon aria-hidden="true" className="size-3.5" />
                <span>Settings</span>
              </TabsTrigger>
            </TabsList>
            {activeTab === "live" && <InterfaceSelect />}
            <AlertsPopover />
          </div>
        </div>
      </header>

      <main className="mx-auto flex w-full max-w-6xl flex-1 flex-col p-6">
        <TabsContent
          value="live"
          forceMount
          className="data-[state=inactive]:hidden"
        >
          <Dashboard />
        </TabsContent>
        <TabsContent
          value="apps"
          forceMount
          className="data-[state=inactive]:hidden"
        >
          <AppsView
            isActive={activeTab === "apps"}
            onViewConnections={(appId) => {
              useConnectionsStore.getState().setAppId(appId);
              setActiveTab("connections");
            }}
          />
        </TabsContent>
        <TabsContent value="connections">
          <ConnectionsView isActive={activeTab === "connections"} />
        </TabsContent>
        <TabsContent value="history">
          <HistoryView isActive={activeTab === "history"} />
        </TabsContent>
        <TabsContent value="settings">
          <SettingsView isActive={activeTab === "settings"} />
        </TabsContent>
      </main>

      <AlertToaster />
      <WarningToaster />
    </Tabs>
  );
}

export default App;
