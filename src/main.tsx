import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initSystemThemeSync } from "./lib/theme";
import "./index.css";

initSystemThemeSync();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
