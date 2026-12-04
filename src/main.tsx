import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./index.css";

const colorSchemeQuery = window.matchMedia("(prefers-color-scheme: dark)");

function applySystemTheme(isDark: boolean): void {
  document.documentElement.classList.toggle("dark", isDark);
}

applySystemTheme(colorSchemeQuery.matches);
colorSchemeQuery.addEventListener("change", (event) => {
  applySystemTheme(event.matches);
});

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
