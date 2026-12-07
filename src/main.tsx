import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { AuthDialog } from "./components/AuthDialog";
import { TooltipLayer } from "./components/Tooltip";
import "./styles/tokens.css";
import "./styles/app.css";
import { useLang } from "./i18n";

/** Root: subscribes to language changes; switching re-draws the whole UI in place (no window reload, no white flash) */
function Root() {
  useLang();
  return (
    <>
      <App />
      <AuthDialog />
      <TooltipLayer />
    </>
  );
}

// When a module without its own hot-update boundary changes in development, this file runs again: draw into the same
// root instead of creating a second one on the same element (React warns about that)
const root: ReactDOM.Root = import.meta.hot?.data.root ?? ReactDOM.createRoot(document.getElementById("root") as HTMLElement);
if (import.meta.hot) import.meta.hot.data.root = root;
root.render(
  <React.StrictMode>
    <Root />
  </React.StrictMode>,
);
