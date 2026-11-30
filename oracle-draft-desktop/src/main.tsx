import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import CounterPanel from "./counter_panel/counter_panel";
import PlayerDetail from "./player_detail/player_detail";

const view = new URLSearchParams(window.location.search).get("view");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {view === "counter-panel" ? (
      <CounterPanel />
    ) : view === "player-detail" ? (
      <PlayerDetail />
    ) : (
      <App />
    )}
  </React.StrictMode>,
);
