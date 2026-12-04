import { Dashboard } from "@/components/Dashboard";
import { useNetworkFeed } from "@/hooks/useNetworkFeed";

function App() {
  useNetworkFeed();
  return <Dashboard />;
}

export default App;
